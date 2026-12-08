// A request starts on a thread pool: header, metadata and directories are
// read with range requests through the file source that loads the archives,
// and each step continues on the thread that answers the one before. A
// request's sub-request replaces the one before, and goes when the request
// is cancelled.
//
// The first read takes the archive's first 16 KiB, which hold the header and
// the root directory. A cache-only request reads only the cache, and a miss
// at any step answers no content and a `NotFound` error, as the cache does.

#[cfg(not(target_family = "wasm"))]
use std::fmt::Write as _;
use std::sync::Arc;

use mln_style::conversion::json_write;
use mln_style::feature::{Value as Json, ValueObject};

use crate::eng_msg;
use crate::exec::pool::Pool;
use crate::exec::sync::Mutex;
use crate::storage::archive_tilejson::finish_archive_tilejson;
use crate::storage::compression::{decompress, is_compressed};
#[cfg(not(target_family = "wasm"))]
use crate::storage::constants::FILE_PROTOCOL;
use crate::storage::constants::PMTILES_PROTOCOL;
use crate::storage::file_source::FileSource;
use crate::storage::request::{Request, Responder};
use crate::storage::resource::{Kind, LoadingMethod, Resource};
use crate::storage::response::{Reason, ResourceError, Response};

// https://github.com/protomaps/PMTiles/blob/main/spec/v3/spec.md#3-header
const PMTILES_HEADER_OFFSET: u64 = 0;
const PMTILES_HEADER_LENGTH: u64 = 127;
/// The bytes that hold the header and the root directory: the spec keeps
/// both in the first 16 KiB.
const PMTILES_FIRST_READ: u64 = 16_384;

/// Maximum valid tile ID at zoom 31 (`sum_{z=0..=31} 4^z - 1`).
const MAX_TILE_ID: u64 = ((1_u64 << 62) - 1) / 3 + ((1_u64 << 62) - 1);

// To avoid allocating lots of memory with PMTiles directory caching, set a
// limit so it doesn't grow unlimited
const MAX_DIRECTORY_CACHE_ENTRIES: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Compression {
    None,
    Gzip,
}

impl Compression {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::None),
            2 => Some(Self::Gzip),
            _ => None,
        }
    }
}

/// Parsed fields of a PMTiles v3 header needed to serve TileJSON and tiles.
struct Header {
    root_offset: u64,
    root_length: u64,
    metadata_offset: u64,
    metadata_length: u64,
    leaf_offset: u64,
    data_offset: u64,
    internal_compression: Compression,
    tile_compression: Compression,
    is_mlt: bool,
    min_zoom: u8,
    max_zoom: u8,
    min_longitude: f64,
    min_latitude: f64,
    max_longitude: f64,
    max_latitude: f64,
    center_zoom: u8,
    center_longitude: f64,
    center_latitude: f64,
}

#[derive(Clone, Copy, Default)]
struct DirEntry {
    tile_id: u64,
    offset: u64,
    length: u32,
    run_length: u32,
}

struct Directory {
    entries: Vec<DirEntry>,
}

fn read_u64_le(bytes: &[u8], offset: usize) -> u64 {
    let mut buf = [0_u8; 8];
    buf.copy_from_slice(&bytes[offset..offset + 8]);
    u64::from_le_bytes(buf)
}

fn read_e7_coord(bytes: &[u8], offset: usize) -> f64 {
    let mut buf = [0_u8; 4];
    buf.copy_from_slice(&bytes[offset..offset + 4]);
    f64::from(i32::from_le_bytes(buf)) / 1e7
}

fn read_varint(buf: &mut &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let (&byte, rest) = buf.split_first()?;
        *buf = rest;
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
        shift += 7;
    }
}

impl Directory {
    fn from_bytes(buf: &[u8]) -> Result<Self, String> {
        Self::parse(buf).ok_or_else(|| eng_msg!("Invalid directory"))
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn parse(mut buf: &[u8]) -> Option<Self> {
        let n_entries = usize::try_from(read_varint(&mut buf)?).ok()?;
        if n_entries > buf.len() / 4 {
            return None;
        }
        let mut entries = vec![DirEntry::default(); n_entries];
        let mut next_tile_id = 0_u64;
        for entry in &mut entries {
            next_tile_id = next_tile_id.checked_add(read_varint(&mut buf)?)?;
            entry.tile_id = next_tile_id;
        }
        for entry in &mut entries {
            let run_length = u32::try_from(read_varint(&mut buf)?).ok()?;
            entry.run_length = run_length;
            if run_length > 0 && entry.tile_id.checked_add(u64::from(run_length - 1))? > MAX_TILE_ID {
                return None;
            }
        }
        for entry in &mut entries {
            let length = u32::try_from(read_varint(&mut buf)?).ok()?;
            if length == 0 {
                return None;
            }
            entry.length = length;
        }
        let mut prev: Option<(u64, u32)> = None;
        for entry in &mut entries {
            let raw = read_varint(&mut buf)?;
            entry.offset = if raw == 0 {
                let (prev_offset, prev_len) = prev?;
                prev_offset.checked_add(u64::from(prev_len))?
            } else {
                raw - 1
            };
            prev = Some((entry.offset, entry.length));
        }
        Some(Self { entries })
    }

    fn find_tile_id(&self, tile_id: u64) -> Option<DirEntry> {
        match self.entries.binary_search_by(|entry| entry.tile_id.cmp(&tile_id)) {
            Ok(idx) => self.entries.get(idx).copied(),
            Err(next_idx) => {
                let prev = self.entries.get(next_idx.checked_sub(1)?)?;
                if prev.run_length == 0 || (tile_id - prev.tile_id) < u64::from(prev.run_length) {
                    Some(*prev)
                } else {
                    None
                }
            }
        }
    }
}

/// Parses a version 3 PMTiles header. A compression or a tile type that the
/// spec doesn't define is an error.
fn deserialize_header(s: &[u8]) -> Result<Header, &'static str> {
    if !s.starts_with(b"PMTiles") {
        return Err("not a PMTiles archive");
    }
    if s.len() != PMTILES_HEADER_LENGTH as usize || s[7] != 0x3 {
        return Err("PMTiles version must be 3");
    }
    let internal_compression = Compression::from_byte(s[97]).ok_or("Compression method not supported")?;
    let tile_compression = Compression::from_byte(s[98]).ok_or("Compression method not supported")?;
    let tile_type = s[99];
    if tile_type > 6 {
        return Err("Invalid tile type");
    }
    Ok(Header {
        root_offset: read_u64_le(s, 8),
        root_length: read_u64_le(s, 16),
        metadata_offset: read_u64_le(s, 24),
        metadata_length: read_u64_le(s, 32),
        leaf_offset: read_u64_le(s, 40),
        data_offset: read_u64_le(s, 56),
        internal_compression,
        tile_compression,
        is_mlt: tile_type == 6,
        min_zoom: s[100],
        max_zoom: s[101],
        min_longitude: read_e7_coord(s, 102),
        min_latitude: read_e7_coord(s, 106),
        max_longitude: read_e7_coord(s, 110),
        max_latitude: read_e7_coord(s, 114),
        center_zoom: s[118],
        center_longitude: read_e7_coord(s, 119),
        center_latitude: read_e7_coord(s, 123),
    })
}

/// The Hilbert-curve tile id of `z/x/y`, or why it has none.
fn zxy_to_tileid(z: u8, x: u32, y: u32) -> Result<u64, &'static str> {
    if z > 31 {
        return Err("tile zoom exceeds 64-bit limit");
    }
    let n = 1_u64 << z;
    if u64::from(x) >= n || u64::from(y) >= n {
        return Err("tile x/y outside zoom level bounds");
    }
    let base = ((1_u64 << (2 * u32::from(z))) - 1) / 3;
    let mut tx = x;
    let mut ty = y;
    let mut d = 0_u64;
    let mut s = if z == 0 { 0_u32 } else { 1_u32 << (z - 1) };
    while s > 0 {
        let rx = u32::from((tx & s) != 0);
        let ry = u32::from((ty & s) != 0);
        d += u64::from(s) * u64::from(s) * u64::from((3 * rx) ^ ry);
        if ry == 0 {
            if rx == 1 {
                tx = !tx;
                ty = !ty;
            }
            std::mem::swap(&mut tx, &mut ty);
        }
        s >>= 1;
    }
    Ok(base + d)
}

fn accepts_url(url: &str) -> bool {
    url.starts_with(PMTILES_PROTOCOL)
}

fn extract_url(url: &str) -> String {
    url[PMTILES_PROTOCOL.len().min(url.len())..].to_owned()
}

type ErrorPtr = Option<Box<ResourceError>>;
/// A request's sub-request in flight.
type Task = Arc<Mutex<Option<Request>>>;

struct JobBase {
    url: String,
    req: Task,
    responder: Responder,
    cache_only: bool,
}

struct TileJob {
    base: JobBase,
    resource: Resource,
}

enum HeaderNext {
    TileJson(JobBase),
    Tile(Box<TileJob>),
}

enum Step {
    Header(HeaderNext),
    Metadata { base: JobBase, header: Arc<Header>, range: (u64, u64) },
    Directory { job: Box<TileJob>, header: Arc<Header>, tile_id: u64, dir: DirectorySlice },
    TileData { job: Box<TileJob>, header: Arc<Header> },
}

fn error(reason: Reason, message: impl Into<String>) -> ResourceError {
    ResourceError::new(reason, message)
}

/// The data range of the `length` bytes at `offset`, or `None` for no
/// bytes or for bytes past the last that a `u64` addresses.
fn byte_range(offset: u64, length: u64) -> Option<(u64, u64)> {
    Some((offset, offset.checked_add(length.checked_sub(1)?)?))
}

#[derive(Default)]
struct ArchiveCache {
    header: Option<Arc<Header>>,
    metadata: Option<String>,
    directories: Directories,
}

/// What a PMTiles file source's requests share: the file source that loads
/// the archives and the parts of them read so far.
struct State {
    /// Loads the archives' bytes.
    file_source: Arc<dyn FileSource>,
    /// Per-archive caches keyed by archive URL.
    archives: Mutex<Vec<(String, ArchiveCache)>>,
}

impl State {
    fn archive<'a>(archives: &'a mut Vec<(String, ArchiveCache)>, url: &str) -> &'a mut ArchiveCache {
        if let Some(pos) = archives.iter().position(|(u, _)| u == url) {
            return &mut archives[pos].1;
        }
        archives.push((url.to_owned(), ArchiveCache::default()));
        let last = archives.len() - 1;
        &mut archives[last].1
    }

    fn find_archive<'a>(archives: &'a mut [(String, ArchiveCache)], url: &str) -> Option<&'a mut ArchiveCache> {
        archives.iter_mut().find(|(u, _)| u == url).map(|(_, cache)| cache)
    }
}

/// The directories of an archive that the cache holds, ordered from least
/// recently used to most recently used.
#[derive(Default)]
struct Directories {
    entries: Vec<((u64, u64), Arc<Directory>)>,
}

impl Directories {
    /// Directory `key`, which becomes the most recently used.
    fn get(&mut self, key: (u64, u64)) -> Option<Arc<Directory>> {
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(pos);
        let dir = Arc::clone(&entry.1);
        self.entries.push(entry);
        Some(dir)
    }

    /// Stores `directory` as `key`, unless one is there already, and
    /// returns the one held, the most recently used: the least recently
    /// used goes once the cache is full.
    fn store(&mut self, key: (u64, u64), directory: Directory) -> Arc<Directory> {
        if let Some(held) = self.get(key) {
            return held;
        }
        let directory = Arc::new(directory);
        self.entries.push((key, Arc::clone(&directory)));
        if self.entries.len() > MAX_DIRECTORY_CACHE_ENTRIES {
            self.entries.remove(0);
        }
        directory
    }
}

/// Answers `r` with `response`. For a cache-only request, an error at any
/// step means that the cache lacks what the request needs, so the answer is
/// a cache miss: no content and a `NotFound` error.
fn answer(r: &Responder, cache_only: bool, response: Response) {
    if cache_only && response.error.is_some() {
        let mut nothing = Response::new();
        nothing.no_content = true;
        nothing.error = Some(Box::new(error(Reason::NotFound, eng_msg!("PMTiles archive data not in the cache"))));
        r.send(nothing);
    } else {
        r.send(response);
    }
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn answer_no_content(r: &Responder, cache_only: bool, err: ErrorPtr) {
    let mut response = Response::new();
    response.no_content = true;
    response.error = err;
    answer(r, cache_only, response);
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn answer_error(base: &JobBase, no_content: bool, reason: Reason, message: String) {
    let mut response = Response::new();
    response.no_content = no_content;
    response.error = Some(Box::new(error(reason, message)));
    answer(&base.responder, base.cache_only, response);
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn range_resource(url: &str, cache_only: bool, range: (u64, u64)) -> Resource {
    let mut resource = Resource::new(Kind::Source, url);
    resource.loading_method = loading_method(cache_only);
    resource.data_range = Some(range);
    resource
}

#[inline(never)]
fn build_tilejson(header: &Header, url: &str, data: &[u8]) -> Result<String, String> {
    // The header's members win over the metadata's, which
    // may be stale or name another tile URL.
    let metadata = if data.is_empty() {
        ValueObject::new()
    } else {
        match core::str::from_utf8(data).map_err(|e| eng_msg!("{e}")).and_then(json_write::parse_value) {
            Ok(Json::Object(metadata)) => metadata,
            Ok(_) => return Err(eng_msg!("Error parsing PMTiles metadata: not a JSON object")),
            Err(e) => return Err(eng_msg!("Error parsing PMTiles metadata: {e}")),
        }
    };
    let mut tilejson = ValueObject::new();
    tilejson.insert("tiles".to_owned(), Json::Array(vec![Json::String([PMTILES_PROTOCOL, url].concat())]));
    tilejson.insert("minzoom".to_owned(), Json::Uint(u64::from(header.min_zoom)));
    tilejson.insert("maxzoom".to_owned(), Json::Uint(u64::from(header.max_zoom)));
    tilejson.insert(
        "bounds".to_owned(),
        Json::Array(vec![
            Json::Double(header.min_longitude),
            Json::Double(header.min_latitude),
            Json::Double(header.max_longitude),
            Json::Double(header.max_latitude),
        ]),
    );
    tilejson.insert(
        "center".to_owned(),
        Json::Array(vec![
            Json::Double(header.center_longitude),
            Json::Double(header.center_latitude),
            Json::Uint(u64::from(header.center_zoom)),
        ]),
    );
    if header.is_mlt {
        tilejson.insert("encoding".to_owned(), Json::String("mlt".to_owned()));
    }
    Ok(finish_archive_tilejson(tilejson, metadata))
}

/// How a request's reads load: only from the cache for a cache-only
/// request, else from the cache and the network, whether the request
/// itself loads from both or only from the network.
fn loading_method(cache_only: bool) -> LoadingMethod {
    if cache_only { LoadingMethod::CacheOnly } else { LoadingMethod::All }
}

impl State {
    /// Requests `resource` for `req`, replacing its prior sub-request, and
    /// routes its response to `step` through a single non-generic callback.
    #[inline(never)]
    fn request_step(self: &Arc<Self>, req: &Task, resource: &Resource, step: Step) {
        let this = Arc::downgrade(self);
        let mut step = Some(step);
        let (request, responder) = Request::new_boxed(Box::new(move |response: Response| {
            let Some(this) = this.upgrade() else { return };
            match step.as_ref() {
                Some(Step::TileData { job, header }) => {
                    finish_tile_response(job, header, response);
                }
                Some(_) if response.not_modified => {}
                Some(_) => {
                    if let Some(step) = step.take() {
                        this.on_step(step, &response);
                    }
                }
                None => {}
            }
        }));
        let previous = req.lock().replace(request);
        drop(previous);
        self.file_source.load(resource, responder);
    }

    fn on_step(self: &Arc<Self>, step: Step, response: &Response) {
        match step {
            Step::Header(next) => self.on_header_response(next, response),
            Step::Metadata { base, header, range } => self.on_metadata_response(&base, &header, range, response),
            Step::Directory { job, header, tile_id, dir } => {
                self.on_directory_response(job, header, tile_id, dir, response);
            }
            Step::TileData { .. } => {}
        }
    }

    fn start_with_header(self: &Arc<Self>, next: HeaderNext) {
        let (url, cache_only, req) = match &next {
            HeaderNext::TileJson(base) => (&base.url, base.cache_only, Arc::clone(&base.req)),
            HeaderNext::Tile(job) => (&job.base.url, job.base.cache_only, Arc::clone(&job.base.req)),
        };
        let cached = Self::find_archive(&mut self.archives.lock(), url).and_then(|a| a.header.clone());
        if let Some(header) = cached {
            self.after_header(next, Ok(header));
            return;
        }
        let resource =
            range_resource(url, cache_only, (PMTILES_HEADER_OFFSET, PMTILES_HEADER_OFFSET + PMTILES_FIRST_READ - 1));
        self.request_step(&req, &resource, Step::Header(next));
    }

    fn on_header_response(self: &Arc<Self>, next: HeaderNext, response: &Response) {
        let url = match &next {
            HeaderNext::TileJson(base) => base.url.clone(),
            HeaderNext::Tile(job) => job.base.url.clone(),
        };
        let parsed = if let Some(response_error) = &response.error {
            #[cfg(target_family = "wasm")]
            let message = eng_msg!("Error fetching PMTiles header");
            #[cfg(not(target_family = "wasm"))]
            let message = {
                let mut message = format!("Error fetching PMTiles header: {}", response_error.message);
                if response_error.message.is_empty() && response_error.reason == Reason::NotFound {
                    if let Some(path) = url.strip_prefix(FILE_PROTOCOL) {
                        let _ = write!(message, "path not found: {path}");
                    } else {
                        let _ = write!(message, "url not found: {url}");
                    }
                }
                message
            };
            Err(Box::new(error(response_error.reason, message)))
        } else if let Some(data) = &response.data {
            match deserialize_header(&data[..data.len().min(PMTILES_HEADER_LENGTH as usize)]) {
                Ok(header) => {
                    this_store_root(self, &url, &header, data);
                    let mut archives = self.archives.lock();
                    let header =
                        Arc::clone(Self::archive(&mut archives, &url).header.get_or_insert_with(|| Arc::new(header)));
                    Ok(header)
                }
                Err(e) => Err(Box::new(error(Reason::Other, eng_msg!("Error parsing PMTiles header: {e}")))),
            }
        } else {
            Err(Box::new(error(Reason::Other, eng_msg!("PMTiles header response has no data"))))
        };
        self.after_header(next, parsed);
    }

    fn after_header(self: &Arc<Self>, next: HeaderNext, header: Result<Arc<Header>, Box<ResourceError>>) {
        match next {
            HeaderNext::TileJson(base) => match header {
                Ok(header) => self.after_header_for_tilejson(base, header),
                Err(err) => {
                    let mut response = Response::new();
                    response.error = Some(err);
                    answer(&base.responder, base.cache_only, response);
                }
            },
            HeaderNext::Tile(job) => match header {
                Ok(header) => self.after_header_for_tile(job, header),
                Err(err) => answer_no_content(&job.base.responder, job.base.cache_only, Some(err)),
            },
        }
    }

    fn after_header_for_tilejson(self: &Arc<Self>, base: JobBase, header: Arc<Header>) {
        if header.metadata_length > 0 {
            let Some(range) = byte_range(header.metadata_offset, header.metadata_length) else {
                answer_error(&base, false, Reason::Other, eng_msg!("PMTiles metadata range overflows"));
                return;
            };
            let resource = range_resource(&base.url, base.cache_only, range);
            let req = Arc::clone(&base.req);
            self.request_step(&req, &resource, Step::Metadata { base, header, range });
            return;
        }
        self.finish_tilejson(&base, &header, &[]);
    }

    fn on_metadata_response(&self, base: &JobBase, header: &Header, range: (u64, u64), response: &Response) {
        if let Some(e) = &response.error {
            answer_error(base, false, e.reason, eng_msg!("Error fetching PMTiles metadata: {}", e.message));
            return;
        }
        let Some(data) = &response.data else {
            answer_error(
                base,
                false,
                Reason::Other,
                eng_msg!("PMTiles metadata response has no data (range={}-{})", range.0, range.1),
            );
            return;
        };
        let decompressed;
        let bytes = if header.internal_compression == Compression::Gzip {
            match decompress(data) {
                Ok(bytes) => {
                    decompressed = bytes;
                    &decompressed[..]
                }
                Err(e) => {
                    answer_error(base, false, Reason::Other, eng_msg!("Error decompressing PMTiles metadata: {e}"));
                    return;
                }
            }
        } else {
            &data[..]
        };
        self.finish_tilejson(base, header, bytes);
    }

    fn finish_tilejson(&self, base: &JobBase, header: &Header, data: &[u8]) {
        let mut response = Response::new();
        match build_tilejson(header, &base.url, data) {
            Ok(tilejson) => {
                let mut archives = self.archives.lock();
                let cached = Self::archive(&mut archives, &base.url).metadata.get_or_insert(tilejson).clone();
                response.data = Some(Arc::new(cached.into_bytes()));
            }
            Err(message) => {
                response.error = Some(Box::new(error(Reason::Other, message)));
            }
        }
        answer(&base.responder, base.cache_only, response);
    }

    /// Stores the directory of the archive at `url` that `directory_data`
    /// holds, and returns the one the cache holds there.
    fn store_directory(
        &self,
        url: &str,
        directory_offset: u64,
        directory_length: u64,
        directory_data: &[u8],
    ) -> Result<Arc<Directory>, String> {
        // A directory with an entry of length 0, a first entry whose offset
        // continues a previous one, or a run past the last tile ID is an
        // error; bytes after its entries are ignored.
        let directory = Directory::from_bytes(directory_data)?;

        let mut archives = self.archives.lock();
        Ok(Self::archive(&mut archives, url).directories.store((directory_offset, directory_length), directory))
    }

    fn after_header_for_tile(self: &Arc<Self>, job: Box<TileJob>, header: Arc<Header>) {
        let Some(tile_data) = &job.resource.tile_data else {
            answer_error(&job.base, true, Reason::Other, eng_msg!("tile resource without tile data"));
            return;
        };
        let z = i32::from(tile_data.z);
        if z < i32::from(header.min_zoom) || z > i32::from(header.max_zoom) {
            answer_no_content(&job.base.responder, job.base.cache_only, None);
            return;
        }
        let tile_id = match zxy_to_tileid(tile_data.z as u8, tile_data.x as u32, tile_data.y as u32) {
            Ok(tile_id) => tile_id,
            Err(e) => {
                answer_error(&job.base, true, Reason::Other, eng_msg!("Invalid tile: {e}"));
                return;
            }
        };
        let Ok(root_length) = u32::try_from(header.root_length) else {
            answer_error(
                &job.base,
                true,
                Reason::Other,
                eng_msg!("Error fetching PMTiles tile: root directory too long"),
            );
            return;
        };
        let dir = DirectorySlice { offset: header.root_offset, length: root_length, depth: 0 };
        self.step_directory(job, header, tile_id, dir);
    }

    fn step_directory(self: &Arc<Self>, job: Box<TileJob>, header: Arc<Header>, tile_id: u64, dir: DirectorySlice) {
        if dir.depth > 3 {
            answer_error(
                &job.base,
                true,
                Reason::Other,
                eng_msg!("Error fetching PMTiles tile address: Maximum directory depth exceeded"),
            );
            return;
        }
        let key = (dir.offset, u64::from(dir.length));
        let cached =
            Self::find_archive(&mut self.archives.lock(), &job.base.url).and_then(|cache| cache.directories.get(key));
        if let Some(directory) = cached {
            self.resolve_in_directory(job, header, tile_id, dir, &directory);
            return;
        }
        let Some(range) = byte_range(dir.offset, u64::from(dir.length)) else {
            let message = eng_msg!("Invalid PMTiles directory range: {} bytes at {}", dir.length, dir.offset);
            answer_error(&job.base, true, Reason::Other, message);
            return;
        };
        let resource = range_resource(&job.base.url, job.base.cache_only, range);
        let req = Arc::clone(&job.base.req);
        self.request_step(&req, &resource, Step::Directory { job, header, tile_id, dir });
    }

    fn on_directory_response(
        self: &Arc<Self>,
        job: Box<TileJob>,
        header: Arc<Header>,
        tile_id: u64,
        dir: DirectorySlice,
        response: &Response,
    ) {
        if let Some(e) = &response.error {
            answer_error(&job.base, true, e.reason, eng_msg!("Error fetching PMTiles directory: {}", e.message));
            return;
        }
        let Some(data) = &response.data else {
            answer_error(&job.base, true, Reason::Other, eng_msg!("PMTiles directory response has no data"));
            return;
        };
        let parsed = (|| -> Result<Arc<Directory>, String> {
            let decompressed;
            let directory_data = if header.internal_compression == Compression::Gzip {
                decompressed = decompress(data)?;
                &decompressed[..]
            } else {
                &data[..]
            };
            self.store_directory(&job.base.url, dir.offset, u64::from(dir.length), directory_data)
        })();
        match parsed {
            Ok(directory) => self.resolve_in_directory(job, header, tile_id, dir, &directory),
            Err(e) => answer_error(&job.base, true, Reason::Other, eng_msg!("Error parsing PMTiles directory: {e}")),
        }
    }

    fn resolve_in_directory(
        self: &Arc<Self>,
        job: Box<TileJob>,
        header: Arc<Header>,
        tile_id: u64,
        dir: DirectorySlice,
        directory: &Directory,
    ) {
        let Some(entry) = directory.find_tile_id(tile_id) else {
            answer_no_content(&job.base.responder, job.base.cache_only, None);
            return;
        };
        let base = if entry.run_length > 0 { header.data_offset } else { header.leaf_offset };
        let Some(offset) = base.checked_add(entry.offset) else {
            answer_error(
                &job.base,
                true,
                Reason::Other,
                eng_msg!("Error fetching PMTiles tile address: entry offset overflows"),
            );
            return;
        };
        if entry.run_length == 0 {
            self.step_directory(
                job,
                header,
                tile_id,
                DirectorySlice { offset, length: entry.length, depth: dir.depth + 1 },
            );
            return;
        }
        let Some(range) = byte_range(offset, u64::from(entry.length)) else {
            answer_error(&job.base, true, Reason::Other, eng_msg!("Error fetching PMTiles tile: range overflows"));
            return;
        };
        let mut tile_resource = range_resource(&job.base.url, job.base.cache_only, range);
        tile_resource.prior_caching = job.resource.prior_caching;
        tile_resource.prior_modified = job.resource.prior_modified;
        tile_resource.prior_etag = job.resource.prior_etag.clone();
        tile_resource.minimum_update_interval = job.resource.minimum_update_interval;
        tile_resource.priority = job.resource.priority;
        tile_resource.order = job.resource.order.clone();
        let req = Arc::clone(&job.base.req);
        self.request_step(&req, &tile_resource, Step::TileData { job, header });
    }
}

/// Stores the root directory of the archive at `url`, whose header is
/// `header`, from `first`, the archive's first bytes, if they hold it.
/// One that doesn't parse is left for its own read, which reports why.
fn this_store_root(state: &State, url: &str, header: &Header, first: &[u8]) {
    let (offset, length) = (header.root_offset, header.root_length);
    let Some(end) = offset.checked_add(length).filter(|&end| end <= first.len() as u64) else { return };
    let slice = &first[offset as usize..end as usize];
    let decompressed;
    let directory = if header.internal_compression == Compression::Gzip {
        let Ok(bytes) = decompress(slice) else { return };
        decompressed = bytes;
        &decompressed[..]
    } else {
        slice
    };
    let _ = state.store_directory(url, offset, length, directory);
}

fn finish_tile_response(job: &TileJob, header: &Header, tile_response: Response) {
    if let Some(e) = &tile_response.error {
        answer_error(&job.base, true, e.reason, eng_msg!("Error fetching PMTiles tile: {}", e.message));
        return;
    }

    let mut response = Response::new();
    if tile_response.not_modified {
        response.not_modified = true;
        response.modified = tile_response.modified;
        response.caching = tile_response.caching;
        response.etag = tile_response.etag;
        answer(&job.base.responder, job.base.cache_only, response);
        return;
    }

    let Some(data) = &tile_response.data else {
        answer_error(&job.base, true, Reason::Other, eng_msg!("Error fetching PMTiles tile: response has no data"));
        return;
    };

    response.data = Some(Arc::clone(data));
    response.modified = tile_response.modified;
    response.caching = tile_response.caching;
    response.etag = tile_response.etag.clone();

    if header.tile_compression == Compression::Gzip && is_compressed(data) {
        match decompress(data) {
            Ok(decompressed) => response.data = Some(Arc::new(decompressed)),
            Err(e) => {
                response.error =
                    Some(Box::new(error(Reason::Other, eng_msg!("Error decompressing PMTiles tile: {e}"))));
            }
        }
    }

    answer(&job.base.responder, job.base.cache_only, response);
}

/// Byte slice and recursion depth of one directory in a PMTiles archive.
#[derive(Clone, Copy)]
struct DirectorySlice {
    offset: u64,
    length: u32,
    depth: u32,
}

impl State {
    /// Generate a tilejson resource from .pmtiles file
    fn request_tilejson(self: &Arc<Self>, req: &Task, resource: &Resource, r: &Responder) {
        let url = extract_url(&resource.url);
        let cache_only = resource.loading_method == LoadingMethod::CacheOnly;
        let cached = Self::find_archive(&mut self.archives.lock(), &url).and_then(|a| a.metadata.clone());
        if let Some(metadata) = cached {
            let mut response = Response::new();
            response.data = Some(Arc::new(metadata.into_bytes()));
            answer(r, cache_only, response);
            return;
        }
        self.start_with_header(HeaderNext::TileJson(JobBase {
            url,
            req: Arc::clone(req),
            responder: r.clone(),
            cache_only,
        }));
    }

    /// Load data for specific tile
    fn request_tile(self: &Arc<Self>, req: &Task, resource: &Resource, r: &Responder) {
        let url = extract_url(&resource.url);
        let cache_only = resource.loading_method == LoadingMethod::CacheOnly;
        if resource.tile_data.is_none() {
            let mut response = Response::new();
            response.error = Some(Box::new(ResourceError::new(Reason::Other, "tile resource without tile data")));
            answer(r, cache_only, response);
            return;
        }
        self.start_with_header(HeaderNext::Tile(Box::new(TileJob {
            base: JobBase { url, req: Arc::clone(req), responder: r.clone(), cache_only },
            resource: resource.clone(),
        })));
    }
}

/// The `Pmtiles` file source: `pmtiles://` URLs of local or remote archives.
pub(crate) struct PMTilesFileSource {
    state: Arc<State>,
    pool: Pool,
}

impl PMTilesFileSource {
    /// A PMTiles file source that reads archives through `archives`, and
    /// starts its requests on `pool`.
    #[must_use]
    pub(crate) fn new(archives: Arc<dyn FileSource>, pool: Pool) -> Self {
        PMTilesFileSource { state: Arc::new(State { file_source: archives, archives: Mutex::new(Vec::new()) }), pool }
    }
}

impl FileSource for PMTilesFileSource {
    fn load(&self, resource: &Resource, responder: Responder) {
        let task: Task = Arc::default();
        let cancelled = Arc::clone(&task);
        responder.on_cancel(move || drop(cancelled.lock().take()));
        let (state, resource) = (Arc::clone(&self.state), resource.clone());
        self.pool.spawn(move || {
            if responder.is_cancelled() {
                return;
            }
            // assume if there is a tile request, that the pmtiles file has
            // been validated
            if resource.kind == Kind::Tile {
                state.request_tile(&task, &resource, &responder);
            } else {
                // return TileJSON
                state.request_tilejson(&task, &resource, &responder);
            }
        });
    }

    fn can_request(&self, resource: &Resource) -> bool {
        accepts_url(&resource.url)
    }
}

#[cfg(test)]
mod tests {
    use mln_style::tileset::Scheme;

    use super::*;
    use crate::storage::local_file_request::read_file;
    use crate::storage::resource::TileFormat;

    /// Holds the archive's reads until the test answers them.
    #[derive(Default)]
    struct Held(Mutex<Vec<(Resource, Responder)>>);

    impl FileSource for Held {
        fn load(&self, resource: &Resource, responder: Responder) {
            self.0.lock().push((resource.clone(), responder));
        }

        fn can_request(&self, _resource: &Resource) -> bool {
            true
        }
    }

    impl Held {
        /// The reads waiting, as their ranges and loading methods.
        fn waiting(&self) -> Vec<((u64, u64), LoadingMethod)> {
            let held = self.0.lock();
            held.iter()
                .filter(|(_, r)| !r.is_cancelled())
                .map(|(res, _)| (res.data_range.unwrap(), res.loading_method))
                .collect()
        }

        /// Answers the reads waiting from the archive, or with `error`.
        fn answer(&self, error: Option<Reason>) {
            let held = std::mem::take(&mut *self.0.lock());
            for (resource, responder) in held {
                let mut response = Response::new();
                match error {
                    Some(reason) => response.error = Some(Box::new(ResourceError::new(reason, "down"))),
                    None => response.data = Some(Arc::new(read_file(&path(), resource.data_range).unwrap())),
                }
                responder.send(response);
            }
        }
    }

    fn path() -> std::path::PathBuf {
        crate::storage::tests::fixture("storage/pmtiles/geography-class-png.pmtiles")
    }

    type Answers = Arc<Mutex<Vec<Response>>>;

    /// Requests tile `x`/`y` of zoom 1, as `method`, of a source over `held`.
    fn request(source: &PMTilesFileSource, x: i32, y: i32, method: LoadingMethod) -> (Task, Request, Answers) {
        let url = format!("{PMTILES_PROTOCOL}{FILE_PROTOCOL}{}", path().display());
        let answers = Answers::default();
        let saved = Arc::clone(&answers);
        let (request, responder) = Request::new(move |response| saved.lock().push(response));
        let task = Task::default();
        source.state.request_tile(
            &task,
            &Resource::tile(&url, 1.0, x, y, 1, Scheme::Xyz, TileFormat::Image, method),
            &responder,
        );
        (task, request, answers)
    }

    fn source() -> (Arc<Held>, PMTilesFileSource) {
        let held = Arc::new(Held::default());
        (Arc::clone(&held), PMTilesFileSource::new(held, crate::storage::tests::pool()))
    }

    /// A tile reads the header and the root directory in one read of the
    /// archive's first 16 KiB, then its own range.
    #[test]
    fn a_tile_reads_the_header_and_root_directory_at_once() {
        let (held, source) = source();
        let (_task, _request, answers) = request(&source, 0, 0, LoadingMethod::All);
        assert_eq!(held.waiting(), [((0, 16_383), LoadingMethod::All)]);
        held.answer(None);
        let tile = held.waiting();
        assert!(matches!(tile[..], [((first, _), _)] if first > 16_383), "the tile's range, not a directory: {tile:?}");
        held.answer(None);
        assert!(answers.lock()[0].data.is_some());
    }

    /// A cache-only request reads only the cache, at every step, and a miss
    /// there answers as a cache miss: no content and a `NotFound` error.
    #[test]
    fn a_cache_only_request_reads_only_the_cache() {
        let (held, archive) = source();
        let (_task, _request, answers) = request(&archive, 0, 0, LoadingMethod::CacheOnly);
        assert_eq!(held.waiting(), [((0, 16_383), LoadingMethod::CacheOnly)]);
        held.answer(None);
        let tile = held.waiting();
        assert!(matches!(tile[..], [((first, _), LoadingMethod::CacheOnly)] if first > 16_383), "{tile:?}");
        held.answer(Some(Reason::NotFound));
        let answers = answers.lock();
        assert!(answers[0].no_content);
        assert_eq!(answers[0].error.as_ref().map(|error| error.reason), Some(Reason::NotFound));

        let (held, archive) = source();
        let (_task, _request, answers) = request(&archive, 0, 0, LoadingMethod::CacheOnly);
        let (_, responder) = held.0.lock().pop().unwrap();
        let mut miss = Response::new();
        miss.no_content = true;
        responder.send(miss);
        let answers = answers.lock();
        assert!(answers[0].no_content, "a miss of the header");
        assert_eq!(answers[0].error.as_ref().map(|error| error.reason), Some(Reason::NotFound));
    }

    /// A directory stored again keeps its one place in the order, and the
    /// directory used most recently goes last.
    #[test]
    fn a_directory_goes_once_the_cache_has_used_the_others_since() {
        let (_, source) = source();
        let archive = std::fs::read(path()).unwrap();
        let header = deserialize_header(&archive[..PMTILES_HEADER_LENGTH as usize]).unwrap();
        let (offset, length) = (header.root_offset as usize, header.root_length as usize);
        let mut root = archive[offset..offset + length].to_vec();
        if header.internal_compression == Compression::Gzip {
            root = decompress(&root).unwrap();
        }
        let state = &source.state;
        let store = |at: u64| state.store_directory("archive", at, 1, &root).unwrap();
        let first = store(0);
        assert!(Arc::ptr_eq(&first, &store(0)), "stored again, it's the one held");
        store(1);
        for at in 2..MAX_DIRECTORY_CACHE_ENTRIES as u64 {
            store(at);
        }
        let mut cache = state.archives.lock();
        let directories = &mut State::find_archive(&mut cache, "archive").unwrap().directories;
        assert!(directories.get((0, 1)).is_some(), "stored twice, listed once");
        drop(cache);
        store(MAX_DIRECTORY_CACHE_ENTRIES as u64);
        let mut cache = state.archives.lock();
        let directories = &mut State::find_archive(&mut cache, "archive").unwrap().directories;
        assert!(directories.get((1, 1)).is_none(), "the least recently used went");
        assert!(directories.get((0, 1)).is_some(), "used since, it stays");
    }

    /// A tile request forwards its caching validators, update interval, and
    /// priority to the archive's byte-range request, and forwards full caching
    /// metadata and 304 responses back to the caller.
    #[test]
    fn a_tile_forwards_caching_validators_and_not_modified() {
        use std::time::Duration;

        use crate::storage::chrono::Timestamp;
        use crate::storage::resource::Priority;
        use crate::storage::response::Caching;

        let (held, archive) = source();
        let url = format!("{PMTILES_PROTOCOL}{FILE_PROTOCOL}{}", path().display());
        let answers = Answers::default();
        let saved = Arc::clone(&answers);
        let (_request, responder) = Request::new(move |response| saved.lock().push(response));
        let task = Task::default();

        let prior_caching = Caching { expires: Some(Timestamp::from_secs(2000)), must_revalidate: true };
        let prior_modified = Some(Timestamp::from_secs(1000));
        let mut resource =
            Resource::tile(&url, 1.0, 0, 0, 1, Scheme::Xyz, TileFormat::Image, LoadingMethod::NetworkOnly);
        resource.prior_caching = prior_caching;
        resource.prior_modified = prior_modified;
        resource.prior_etag = Some("\"v1\"".to_owned());
        resource.minimum_update_interval = Duration::from_secs(60);
        resource.priority = Priority::Low;

        archive.state.request_tile(&task, &resource, &responder);
        // Header + root directory read first (does not carry tile validators).
        held.answer(None);

        let (tile_resource, tile_responder) = held.0.lock().pop().unwrap();
        assert_eq!(tile_resource.prior_caching, prior_caching);
        assert_eq!(tile_resource.prior_modified, prior_modified);
        assert_eq!(tile_resource.prior_etag.as_deref(), Some("\"v1\""));
        assert_eq!(tile_resource.minimum_update_interval, Duration::from_secs(60));
        assert_eq!(tile_resource.priority, Priority::Low);

        let renewed = Caching { expires: Some(Timestamp::from_secs(3000)), must_revalidate: true };
        let mut not_modified = Response::new();
        not_modified.not_modified = true;
        not_modified.caching = renewed;
        not_modified.etag = Some("\"v1\"".to_owned());
        tile_responder.send(not_modified);

        let answers = answers.lock();
        assert_eq!(answers.len(), 1);
        assert!(answers[0].not_modified);
        assert!(!answers[0].no_content);
        assert_eq!(answers[0].caching, renewed);
        assert_eq!(answers[0].etag.as_deref(), Some("\"v1\""));
    }

    #[test]
    fn zxy_to_tileid_matches_pmtiles_v3_hilbert_order() {
        for (z, x, y, expected) in [
            (0, 0, 0, 0),
            (1, 0, 0, 1),
            (1, 0, 1, 2),
            (1, 1, 1, 3),
            (1, 1, 0, 4),
            (2, 0, 0, 5),
            (2, 1, 0, 6),
            (2, 1, 1, 7),
            (2, 0, 1, 8),
            (2, 0, 2, 9),
            (2, 3, 1, 17),
            (2, 2, 1, 18),
            (2, 2, 0, 19),
            (2, 3, 0, 20),
            (31, (1 << 31) - 1, 0, MAX_TILE_ID),
        ] {
            assert_eq!(zxy_to_tileid(z, x, y), Ok(expected), "{z}/{x}/{y}");
        }
        assert!(zxy_to_tileid(32, 0, 0).is_err());
        assert!(zxy_to_tileid(1, 2, 0).is_err());
        assert!(zxy_to_tileid(1, 0, 2).is_err());
    }

    #[test]
    fn header_and_directory_parsing_rejects_malformed_input() {
        assert!(deserialize_header(b"not-pmtiles").is_err());
        let mut header = [0_u8; 127];
        header[..7].copy_from_slice(b"PMTiles");
        header[7] = 2;
        assert!(deserialize_header(&header).is_err());
        header[7] = 3;
        header[97] = 3; // brotli internal compression
        header[98] = 1;
        assert_eq!(deserialize_header(&header).err(), Some("Compression method not supported"));
        header[97] = 1;
        header[99] = 99; // invalid tile type
        assert!(deserialize_header(&header).is_err());
        header[99] = 6; // MLT
        assert!(deserialize_header(&header).unwrap().is_mlt);

        // Directory with 2 entries:
        // entry 0: tile_id=0, run_length=2, length=10, offset=100 (encoded 101)
        // entry 1: tile_id=5 (delta 5), run_length=0 (leaf), length=20, offset=110 (encoded 0 -> contiguous)
        let dir = Directory::from_bytes(&[2, 0, 5, 2, 0, 10, 20, 101, 0]).unwrap();
        let e0 = dir.find_tile_id(1).unwrap();
        assert_eq!((e0.tile_id, e0.offset, e0.length, e0.run_length), (0, 100, 10, 2));
        assert!(dir.find_tile_id(2).is_none());
        let leaf = dir.find_tile_id(7).unwrap();
        assert_eq!((leaf.tile_id, leaf.offset, leaf.length, leaf.run_length), (5, 110, 20, 0));

        // Zero length entry rejected, first entry with offset=0 rejected, truncated rejected.
        assert!(Directory::from_bytes(&[1, 0, 1, 0, 1]).is_err());
        assert!(Directory::from_bytes(&[1, 0, 1, 10, 0]).is_err());
        assert!(Directory::from_bytes(&[1, 0, 1]).is_err());
    }
}
