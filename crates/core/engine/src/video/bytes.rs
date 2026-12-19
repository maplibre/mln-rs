//! A video's bytes, read through the map's storage.

use std::io;
use std::mem::MaybeUninit;
use std::sync::Arc;

use parking_lot::{Condvar, Mutex};

use crate::storage::response::Reason;
use crate::storage::{Data, FileSource, LoadingMethod, Request, Resource, Response};

/// The bytes a chunk read asks for. Players read a little at a time, so each
/// chunk serves many reads, and the cache keys chunks of fixed ranges.
const CHUNK_SIZE: u64 = 512 * 1024;
/// The chunks kept in memory, most recently read last.
const CACHED_CHUNKS: usize = 8;

/// A video resource that players read like a file, from any thread but the
/// map's, in aligned chunks fetched through a [`FileSource`] with range
/// requests. Treating the URL as a `Kind::Source` resource applies the map's
/// URL transforms, header rules, provider routes and cache to video too.
pub struct ByteSource {
    file_source: Arc<dyn FileSource>,
    url: String,
    state: Arc<Mutex<State>>,
    wake: Arc<Condvar>,
}

/// What a source knows of its resource's size.
#[derive(Clone, Copy, Default)]
enum Size {
    #[default]
    Unasked,
    Known(u64),
    Unknown,
}

impl Size {
    fn known(self) -> Option<u64> {
        match self {
            Size::Known(size) => Some(size),
            Size::Unasked | Size::Unknown => None,
        }
    }
}

enum FetchState {
    Pending,
    Ready(Response),
    Dropped,
}

#[derive(Default)]
struct State {
    size: Size,
    network_only: bool,
    cancelled: bool,
    chunks: Vec<(u64, Data)>,
    next_fetch: u64,
    in_flight: Vec<(u64, FetchState)>,
}

impl State {
    fn get_chunk(&mut self, index: u64) -> Option<Data> {
        let pos = self.chunks.iter().position(|(cached, _)| *cached == index)?;
        let entry = self.chunks.remove(pos);
        let data = Arc::clone(&entry.1);
        self.chunks.push(entry);
        Some(data)
    }

    fn put_chunk(&mut self, index: u64, data: &Data) {
        self.chunks.retain(|(cached, _)| *cached != index);
        if !data.is_empty() {
            if self.chunks.len() == CACHED_CHUNKS {
                self.chunks.remove(0);
            }
            self.chunks.push((index, Arc::clone(data)));
        }
    }
}

/// Signals a waiting `fetch()` whether its responder replies or drops early.
struct Pending(Option<(u64, Arc<Mutex<State>>, Arc<Condvar>)>);

impl Pending {
    fn finish(&mut self, result: FetchState) {
        if let Some((id, state, wake)) = self.0.take()
            && let Some((_, slot)) = state.lock().in_flight.iter_mut().find(|(k, _)| *k == id)
        {
            *slot = result;
            wake.notify_all();
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.finish(FetchState::Dropped);
    }
}

impl std::fmt::Debug for ByteSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByteSource").finish_non_exhaustive()
    }
}

fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "the video closed")
}

impl ByteSource {
    #[must_use]
    pub fn new(file_source: Arc<dyn FileSource>, url: impl Into<String>) -> ByteSource {
        ByteSource { file_source, url: url.into(), state: Arc::new(Mutex::default()), wake: Arc::new(Condvar::new()) }
    }

    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The resource's size in bytes, or `None` when no source knows it (a
    /// cached response, and no network): then reads end at the first short
    /// chunk.
    ///
    /// # Errors
    ///
    /// The resource's first chunk failed to load, or the source was cancelled.
    pub fn size(&self) -> io::Result<Option<u64>> {
        {
            let state = self.state.lock();
            if state.cancelled {
                return Err(interrupted());
            }
            if !matches!(state.size, Size::Unasked) {
                return Ok(state.size.known());
            }
        }
        let chunk = self.chunk(0)?;
        let size = self.state.lock().size;
        if !matches!(size, Size::Unasked) {
            return Ok(size.known());
        }
        // A cached first chunk omits total_size; probe the network and, if it
        // answers, lock subsequent chunks to NetworkOnly so a changed video
        // never mixes stale cached chunks with a newer version.
        let probed = self.fetch(0, LoadingMethod::NetworkOnly).ok();
        let mut state = self.state.lock();
        if state.cancelled {
            return Err(interrupted());
        }
        if matches!(state.size, Size::Unasked) {
            if let Some((net_data, Some(net_size))) = probed {
                state.size = Size::Known(net_size);
                state.network_only = true;
                state.chunks.clear();
                state.put_chunk(0, &net_data);
            } else {
                let len = chunk.len() as u64;
                state.size = if len < CHUNK_SIZE { Size::Known(len) } else { Size::Unknown };
            }
        }
        Ok(state.size.known())
    }

    /// The resource's total size in bytes, stepping through chunks if storage
    /// couldn't report it up front. Returns `Ok(None)` if `is_cancelled` fires
    /// before the end is reached.
    ///
    /// # Errors
    ///
    /// A chunk failed to load, or the source was cancelled.
    pub fn resolve_size(&self, is_cancelled: impl Fn() -> bool) -> io::Result<Option<u64>> {
        if is_cancelled() {
            return Ok(None);
        }
        if let Some(size) = self.size()? {
            return Ok(Some(size));
        }
        let mut total = 0u64;
        let mut index = 0u64;
        loop {
            if is_cancelled() {
                return Ok(None);
            }
            let chunk = self.chunk(index)?;
            let known = self.state.lock().size.known();
            if let Some(size) = known {
                return Ok(Some(size));
            }
            let len = chunk.len() as u64;
            total = total.saturating_add(len);
            if len < CHUNK_SIZE {
                self.state.lock().size = Size::Known(total);
                return Ok(Some(total));
            }
            index += 1;
        }
    }

    /// Reads bytes from `offset` into `buf`, as many as the chunk at
    /// `offset` has: zero at the end of the resource. It blocks until the
    /// chunk arrives, so it must not run on the map's thread.
    ///
    /// # Errors
    ///
    /// The chunk failed to load, or the source was cancelled.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let Some((chunk, start, count)) = self.read_slice(offset, buf.len())? else {
            return Ok(0);
        };
        buf[..count].copy_from_slice(&chunk[start..start + count]);
        Ok(count)
    }

    /// Like [`read_at`](Self::read_at), writing into an uninitialized buffer
    /// without pre-zeroing it.
    ///
    /// # Errors
    ///
    /// As [`read_at`](Self::read_at).
    pub fn read_uninit(&self, offset: u64, buf: &mut [MaybeUninit<u8>]) -> io::Result<usize> {
        let Some((chunk, start, count)) = self.read_slice(offset, buf.len())? else {
            return Ok(0);
        };
        buf[..count].write_copy_of_slice(&chunk[start..start + count]);
        Ok(count)
    }

    /// Fills `buf` from `offset`, across chunks, up to the end of the
    /// resource; the count read.
    ///
    /// # Errors
    ///
    /// As [`read_at`](Self::read_at).
    pub fn read_full(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let mut filled = 0;
        while filled < buf.len() {
            let Some(next) = offset.checked_add(filled as u64) else { break };
            let count = self.read_at(next, &mut buf[filled..])?;
            if count == 0 {
                break;
            }
            filled += count;
        }
        Ok(filled)
    }

    /// Ends every read, now and later, with an error: the player closes.
    pub fn cancel(&self) {
        self.state.lock().cancelled = true;
        self.wake.notify_all();
    }

    fn read_slice(&self, offset: u64, max_len: usize) -> io::Result<Option<(Data, usize, usize)>> {
        {
            let state = self.state.lock();
            if state.cancelled {
                return Err(interrupted());
            }
            if max_len == 0 || state.size.known().is_some_and(|size| offset >= size) {
                return Ok(None);
            }
        }
        let index = offset / CHUNK_SIZE;
        let chunk = self.chunk(index)?;
        let start = (offset - index * CHUNK_SIZE) as usize;
        let Some(available) = chunk.get(start..) else {
            return Ok(None);
        };
        let limit = self
            .state
            .lock()
            .size
            .known()
            .map_or(usize::MAX, |size| usize::try_from(size.saturating_sub(offset)).unwrap_or(usize::MAX));
        let count = available.len().min(max_len).min(limit);
        Ok((count > 0).then_some((chunk, start, count)))
    }

    /// Chunk `index`, from memory or storage, cut at the resource's end.
    fn chunk(&self, index: u64) -> io::Result<Data> {
        loop {
            let method = {
                let mut state = self.state.lock();
                if state.cancelled {
                    return Err(interrupted());
                }
                if let Some(data) = state.get_chunk(index) {
                    return Ok(data);
                }
                if state.network_only { LoadingMethod::NetworkOnly } else { LoadingMethod::All }
            };
            let (data, fetched_size) = self.fetch(index.saturating_mul(CHUNK_SIZE), method)?;
            let mut state = self.state.lock();
            if state.cancelled {
                return Err(interrupted());
            }
            if method == LoadingMethod::All && state.network_only {
                continue;
            }
            if let Some(total) = fetched_size {
                state.size = Size::Known(total);
                if !state.network_only {
                    state.network_only = true;
                    state.chunks.clear();
                }
            }
            state.put_chunk(index, &data);
            return Ok(data);
        }
    }

    /// One response for the chunk at `offset`, loaded by `method`: its data
    /// and the resource's size, if the response knows it.
    fn fetch(&self, offset: u64, method: LoadingMethod) -> io::Result<(Data, Option<u64>)> {
        let id = {
            let mut state = self.state.lock();
            if state.cancelled {
                return Err(interrupted());
            }
            let id = state.next_fetch;
            state.next_fetch += 1;
            state.in_flight.push((id, FetchState::Pending));
            id
        };
        let mut resource = Resource::source(&self.url);
        resource.data_range = Some((offset, offset.saturating_add(CHUNK_SIZE - 1)));
        resource.loading_method = method;
        let mut pending = Pending(Some((id, Arc::clone(&self.state), Arc::clone(&self.wake))));
        let (request, responder) = Request::once(move |response| pending.finish(FetchState::Ready(response)));
        self.file_source.load(&resource, responder);
        let outcome = {
            let mut state = self.state.lock();
            loop {
                if state.cancelled {
                    state.in_flight.retain(|(k, _)| *k != id);
                    return Err(interrupted());
                }
                if let Some(pos) =
                    state.in_flight.iter().position(|(k, slot)| *k == id && !matches!(slot, FetchState::Pending))
                {
                    break state.in_flight.swap_remove(pos).1;
                }
                self.wake.wait(&mut state);
            }
        };
        drop(request);
        let FetchState::Ready(response) = outcome else {
            return Err(io::Error::other("the video resource produced no response"));
        };
        if let Some(error) = response.error_ref() {
            if response.total_size.is_some_and(|total| offset >= total) {
                return Ok((Data::default(), response.total_size));
            }
            let (kind, message) = match error.reason {
                Reason::NotFound => (io::ErrorKind::NotFound, "the video resource was not found"),
                Reason::Connection => (io::ErrorKind::ConnectionAborted, "could not reach the video resource"),
                Reason::Server => (io::ErrorKind::Other, "the video server returned an error"),
                Reason::RateLimit => (io::ErrorKind::Other, "the video request was rate limited"),
                Reason::Other => (io::ErrorKind::Other, "could not load the video resource"),
            };
            return Err(io::Error::new(kind, message));
        }
        Ok((response.data().cloned().unwrap_or_default(), response.total_size))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::storage::{ResourceError, Responder, ResponseBody};

    enum Mode {
        Known,
        CachedWithNetwork(Vec<u8>),
        CachedOffline,
    }

    /// Serves `bytes` with `total_size` under `Mode::Known`, or serves `bytes`
    /// from cache without a size and handles `NetworkOnly` requests per `mode`.
    struct Bytes {
        bytes: Vec<u8>,
        mode: Mode,
    }

    impl FileSource for Bytes {
        fn load(&self, resource: &Resource, responder: Responder) {
            let (first, last) = resource.data_range.unwrap();
            let net = resource.loading_method == LoadingMethod::NetworkOnly;
            let known_size = matches!(self.mode, Mode::Known) || net;
            let source = match (&self.mode, net) {
                (Mode::CachedWithNetwork(fresh), true) => fresh.as_slice(),
                (Mode::CachedOffline, true) => {
                    let err = Response::error(ResourceError::new(Reason::Connection, "offline"));
                    std::thread::spawn(move || responder.send(err));
                    return;
                }
                _ => self.bytes.as_slice(),
            };
            let total = source.len() as u64;
            let response = if first >= total {
                let base = if known_size {
                    Response::error(ResourceError::new(Reason::Other, "range not satisfiable"))
                } else {
                    Response::ok(Arc::new(Vec::new()))
                };
                Response { total_size: known_size.then_some(total), ..base }
            } else {
                let data: Vec<u8> =
                    source.iter().copied().skip(first as usize).take((last - first + 1) as usize).collect();
                Response {
                    body: ResponseBody::Data(Arc::new(data)),
                    total_size: known_size.then_some(total),
                    ..Response::default()
                }
            };
            std::thread::spawn(move || responder.send(response));
        }

        fn can_request(&self, _resource: &Resource) -> bool {
            true
        }
    }

    fn bytes(length: usize) -> Vec<u8> {
        (0..length).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn reads_cross_chunks_and_stop_at_the_end() {
        let content = bytes(CHUNK_SIZE as usize * 2 + 100);
        let source = ByteSource::new(Arc::new(Bytes { bytes: content.clone(), mode: Mode::Known }), "file://video");
        assert_eq!(Some(content.len() as u64), source.size().unwrap());
        let mut buf = vec![0; 300];
        let offset = CHUNK_SIZE - 50;
        assert_eq!(300, source.read_full(offset, &mut buf).unwrap());
        assert_eq!(&content[offset as usize..offset as usize + 300], &buf[..]);
        let mut uninit = [MaybeUninit::uninit(); 16];
        assert_eq!(16, source.read_uninit(10, &mut uninit).unwrap());
        #[expect(unsafe_code, reason = "reading back bytes initialized by read_uninit")]
        let initialized = uninit.map(|b| unsafe { b.assume_init() });
        assert_eq!(&content[10..26], &initialized);
        let end = content.len() as u64;
        assert_eq!(40, source.read_full(end - 40, &mut buf).unwrap());
        assert_eq!(0, source.read_at(end, &mut buf).unwrap());

        let aligned = bytes(CHUNK_SIZE as usize);
        let boundary = ByteSource::new(Arc::new(Bytes { bytes: aligned, mode: Mode::Known }), "https://video");
        assert_eq!(0, boundary.read_at(CHUNK_SIZE, &mut buf).unwrap());
    }

    #[test]
    fn a_cached_resource_learns_its_size_from_the_network() {
        let cached = vec![1u8; CHUNK_SIZE as usize + 100];
        let fresh = vec![2u8; CHUNK_SIZE as usize + 250];
        let source = ByteSource::new(
            Arc::new(Bytes { bytes: cached, mode: Mode::CachedWithNetwork(fresh.clone()) }),
            "https://video",
        );
        assert_eq!(Some(fresh.len() as u64), source.size().unwrap());
        let mut buf = [0u8; 4];
        assert_eq!(4, source.read_full(CHUNK_SIZE - 2, &mut buf).unwrap());
        assert_eq!([2, 2, 2, 2], buf);
    }

    #[test]
    fn resolve_size_probes_chunks_when_storage_omits_total_size() {
        let cached = bytes(CHUNK_SIZE as usize + 123);
        let source = ByteSource::new(Arc::new(Bytes { bytes: cached.clone(), mode: Mode::CachedOffline }), "https://v");
        assert_eq!(None, source.size().unwrap());
        assert_eq!(None, source.resolve_size(|| true).unwrap());
        assert_eq!(Some(cached.len() as u64), source.resolve_size(|| false).unwrap());
        assert_eq!(Some(cached.len() as u64), source.size().unwrap());
    }

    #[test]
    fn a_cancelled_source_stops_reading() {
        struct Never(mpsc::SyncSender<Responder>);
        impl FileSource for Never {
            fn load(&self, _resource: &Resource, responder: Responder) {
                self.0.try_send(responder).unwrap();
            }
            fn can_request(&self, _resource: &Resource) -> bool {
                true
            }
        }
        let (loading, loads) = mpsc::sync_channel(1);
        let source = Arc::new(ByteSource::new(Arc::new(Never(loading)), "https://video"));
        let reader = Arc::clone(&source);
        let read = std::thread::spawn(move || reader.read_at(0, &mut [0; 4]));
        let pending = loads.recv().unwrap();
        source.cancel();
        assert_eq!(io::ErrorKind::Interrupted, read.join().unwrap().unwrap_err().kind());
        assert!(pending.is_cancelled());
    }

    #[cfg(has_ambient_cache)]
    #[test]
    fn an_abandoned_cached_loader_read_returns_an_error() {
        use crate::exec::pool::Pool;
        use crate::storage::Loader;
        use crate::storage::file_source::Cache;

        struct MissCache;
        impl FileSource for MissCache {
            fn load(&self, _resource: &Resource, responder: Responder) {
                responder.send(Response::not_found("miss"));
            }
            fn can_request(&self, _resource: &Resource) -> bool {
                true
            }
        }
        impl Cache for MissCache {
            fn put(&self, _resource: &Resource, _response: &Response) {}
        }

        struct DropNetwork;
        impl FileSource for DropNetwork {
            fn load(&self, _resource: &Resource, responder: Responder) {
                drop(responder);
            }
            fn can_request(&self, _resource: &Resource) -> bool {
                true
            }
        }

        let pool = Pool::new(1);
        let loader = Loader::builder(&pool).database(Arc::new(MissCache)).network(Arc::new(DropNetwork)).build();
        let source = ByteSource::new(Arc::new(loader), "https://example.test/video.mp4");
        assert_eq!(io::ErrorKind::Other, source.read_at(0, &mut [0; 4]).unwrap_err().kind());
    }
}
