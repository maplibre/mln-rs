//! Shared playback engine for synchronous platform codec players (Android
//! `MediaCodec` and `OpenHarmony` `AVCodec`).

use std::ffi::c_void;
use std::io;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mln_engine::exec::thread;
use mln_engine::video::{ByteSource, CpuPlane, FrameSink, OpenRequest, VideoFrame, VideoPixels, VideoPlayer, YuvColor};
use mln_gfx::Size;
use mln_style::hash::HashMap;
use parking_lot::{Condvar, Mutex};

const OUTPUT_WAIT: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Gpu,
    Cpu,
}

pub(super) struct DecodedOutput<H> {
    pub(super) handle: H,
    pub(super) pts_us: i64,
    pub(super) size: i32,
    pub(super) eos: bool,
}

pub(super) enum Dequeue<H> {
    Buffer(DecodedOutput<H>),
    FormatChanged,
    None,
}

/// Platform-specific container demuxer and video decoder driven by [`Playback`].
pub(super) trait CodecBackend: Sized {
    type Context: Copy;
    type Buffer;

    fn init() -> Result<Self::Context, String>;
    fn open(
        ctx: Self::Context,
        bytes: Arc<ByteSource>,
        is_cancelled: &dyn Fn() -> bool,
        prefer_gpu: bool,
    ) -> Result<Self, String>;
    /// Track start PTS in microseconds if known up front, or `None` to learn it
    /// from the first decoded frame.
    fn start_time_us(&self) -> Option<i64>;
    fn mode(&self) -> Mode;
    fn recreate_decoder(&mut self, mode: Mode) -> Result<(), String>;
    fn seek_demuxer(&mut self, time_us: i64, origin_us: i64) -> Result<(), String>;
    fn flush_decoder(&mut self) -> Result<(), String>;
    /// Feeds demuxer samples into free input buffers; returns `(queued_any, input_ended)`.
    fn feed(&mut self) -> Result<(bool, bool), String>;
    fn dequeue_output(&mut self, timeout: Duration) -> Result<Dequeue<Self::Buffer>, String>;
    /// Refreshes output metadata; returns `true` if GPU output must fall back to CPU.
    fn on_format_changed(&mut self) -> bool;
    fn discard_output(&mut self, buffer: Self::Buffer) -> Result<(), String>;
    /// Produces a [`VideoFrame`] for `buffer`, or `Ok(None)` when GPU output
    /// cannot be used directly and playback should switch to CPU mode.
    fn publish_output(&mut self, buffer: Self::Buffer, time_us: i64) -> Result<Option<VideoFrame>, String>;
}

/// Spawns a player thread driving `B` for `request`.
pub(super) fn spawn<B: CodecBackend + 'static>(request: OpenRequest) -> Result<Box<dyn VideoPlayer>, String> {
    let shared = Arc::new(Shared {
        control: Mutex::new(Control {
            playing: true,
            seek: None,
            closed: false,
            gpu_frames_refused: request.frames.gpu_frames_refused(),
        }),
        changed: Condvar::new(),
        bytes: Mutex::new(None),
    });
    // Wake a paused player immediately when GPU frames are refused.
    let refused: Weak<Shared> = Arc::downgrade(&shared);
    request.frames.on_gpu_frames_refused(move |_| {
        if let Some(shared) = refused.upgrade() {
            shared.update(|control| control.gpu_frames_refused = true);
        }
    });
    let thread_shared = Arc::clone(&shared);
    let thread = thread::spawn("video", move || run::<B>(request, &thread_shared))
        .map_err(|error| format!("starting the video's thread failed: {error}"))?;
    Ok(Box::new(PlayerHandle { shared, thread: Some(thread) }))
}

struct Control {
    playing: bool,
    seek: Option<Duration>,
    closed: bool,
    gpu_frames_refused: bool,
}

impl Control {
    fn unchanged(&self, playing: bool, mode: Mode) -> bool {
        !self.closed
            && self.playing == playing
            && self.seek.is_none()
            && !(mode == Mode::Gpu && self.gpu_frames_refused)
    }
}

struct Shared {
    control: Mutex<Control>,
    changed: Condvar,
    bytes: Mutex<Option<Arc<ByteSource>>>,
}

impl Shared {
    fn update(&self, f: impl FnOnce(&mut Control)) {
        f(&mut self.control.lock());
        self.changed.notify_all();
    }

    fn closed(&self) -> bool {
        self.control.lock().closed
    }
}

struct PlayerHandle {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl VideoPlayer for PlayerHandle {
    fn play(&mut self) {
        self.shared.update(|control| control.playing = true);
    }

    fn pause(&mut self) {
        self.shared.update(|control| control.playing = false);
    }

    fn seek(&mut self, position: Duration) {
        self.shared.update(|control| control.seek = Some(position));
    }
}

impl Drop for PlayerHandle {
    fn drop(&mut self) {
        self.shared.update(|control| control.closed = true);
        if let Some(bytes) = self.shared.bytes.lock().as_ref() {
            bytes.cancel();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run<B: CodecBackend>(request: OpenRequest, shared: &Shared) {
    let OpenRequest { urls, file_source, frames, .. } = request;
    let Some(file_source) = file_source else {
        frames.fail("the map has no file source to read the video from");
        return;
    };
    let ctx = match B::init() {
        Ok(ctx) => ctx,
        Err(error) => {
            frames.fail(error);
            return;
        }
    };
    let mut errors = Vec::new();
    let mut pending_seek = None;
    for url in urls {
        let bytes = Arc::new(ByteSource::new(Arc::clone(&file_source), &url));
        *shared.bytes.lock() = Some(Arc::clone(&bytes));
        if shared.closed() {
            bytes.cancel();
            return;
        }
        let is_cancelled = || shared.closed();
        let prefer_gpu = !frames.gpu_frames_refused() && !shared.control.lock().gpu_frames_refused;
        let backend = match B::open(ctx, bytes, &is_cancelled, prefer_gpu) {
            Ok(backend) => backend,
            Err(error) => {
                if shared.closed() {
                    return;
                }
                errors.push(format!("{url}: {error}"));
                continue;
            }
        };
        let mut playback = Playback::new(backend, frames.clone(), shared, pending_seek);
        match playback.run() {
            Ok(()) => return,
            Err(_) if shared.closed() => return,
            Err(error) if !playback.published_any_frame => {
                pending_seek = playback.pending_seek;
                errors.push(format!("{url}: {error}"));
            }
            Err(error) => {
                frames.fail(format!("{url}: {error}"));
                return;
            }
        }
    }
    if errors.is_empty() {
        frames.fail("the video source has no URLs");
    } else {
        frames.fail(format!("none of the video's URLs plays: {}", errors.join("; ")));
    }
}

/// Wall-clock presentation pacing with explicit timeline discontinuities so
/// seeks and loop wraps never corrupt `frame_interval_us`.
#[derive(Default)]
struct Clock {
    anchor: Option<(Instant, i64)>,
    last_pts_us: Option<i64>,
    frame_interval_us: i64,
}

impl Clock {
    fn due(&mut self, time_us: i64, now: Instant) -> Instant {
        let (start, origin_us) = *self.anchor.get_or_insert((now, time_us));
        start + Duration::from_micros(time_us.saturating_sub(origin_us).max(0) as u64)
    }

    fn on_publish(&mut self, time_us: i64, now: Instant, from_seek: bool) {
        if from_seek {
            self.anchor = Some((now, time_us));
        } else if let Some(prev) = self.last_pts_us
            && time_us > prev
        {
            self.frame_interval_us = time_us - prev;
        }
        self.last_pts_us = Some(time_us);
    }

    fn wrap_to_start(&mut self, last_position_us: i64) {
        self.last_pts_us = None;
        if let Some((start, origin_us)) = self.anchor.take() {
            let next = last_position_us.saturating_add(self.frame_interval_us);
            self.anchor = Some((start + Duration::from_micros(next.saturating_sub(origin_us).max(0) as u64), 0));
        }
    }
}

struct Playback<'a, B: CodecBackend> {
    backend: B,
    frames: FrameSink,
    shared: &'a Shared,
    samples_queued: bool,
    /// Flushing before the first output or format change can discard CSD.
    saw_output_or_format: bool,
    input_ended: bool,
    pending: Option<DecodedOutput<B::Buffer>>,
    skipped: Option<DecodedOutput<B::Buffer>>,
    clock: Clock,
    playing: bool,
    pts_origin_us: Option<i64>,
    position_us: i64,
    seeking_to: Option<i64>,
    deferred_seek: Option<i64>,
    pending_seek: Option<Duration>,
    shown_since_start: bool,
    published_any_frame: bool,
}

impl<'a, B: CodecBackend> Playback<'a, B> {
    fn new(backend: B, frames: FrameSink, shared: &'a Shared, pending_seek: Option<Duration>) -> Self {
        Self {
            pts_origin_us: backend.start_time_us(),
            backend,
            frames,
            shared,
            samples_queued: false,
            saw_output_or_format: false,
            input_ended: false,
            pending: None,
            skipped: None,
            clock: Clock::default(),
            playing: false,
            position_us: 0,
            seeking_to: Some(0),
            deferred_seek: None,
            pending_seek,
            shown_since_start: false,
            published_any_frame: false,
        }
    }

    fn normalize_pts(&self, pts: i64) -> i64 {
        pts.saturating_sub(self.pts_origin_us.unwrap_or(0)).max(0)
    }

    fn recreate_decoder(&mut self, mode: Mode) -> Result<(), String> {
        self.backend.recreate_decoder(mode)?;
        self.pending = None;
        self.skipped = None;
        self.samples_queued = false;
        self.saw_output_or_format = false;
        Ok(())
    }

    fn run(&mut self) -> Result<(), String> {
        let mut initial_seek = self.pending_seek;
        loop {
            let (playing, seek, refused) = {
                let mut control = self.shared.control.lock();
                if control.closed {
                    return Ok(());
                }
                (control.playing, control.seek.take(), control.gpu_frames_refused)
            };
            let seek = seek.or(initial_seek.take());
            if let Some(position) = seek {
                self.pending_seek = Some(position);
            }
            if playing && !self.playing {
                self.clock.anchor = None;
            }
            self.playing = playing;
            if self.backend.mode() == Mode::Gpu && refused {
                let target = if self.pts_origin_us.is_none() {
                    if let Some(position) = seek {
                        let us = micros(position);
                        self.deferred_seek = (us > 0).then_some(us);
                    }
                    0
                } else {
                    seek.map(micros).or(self.seeking_to).unwrap_or(self.position_us)
                };
                self.recreate_decoder(Mode::Cpu)?;
                self.seek(target)?;
            } else if let Some(position) = seek {
                let target = micros(position);
                if self.pts_origin_us.is_none() && target > 0 {
                    self.deferred_seek = Some(target);
                } else {
                    self.deferred_seek = None;
                    self.seek(target)?;
                }
            }
            if !self.playing && self.seeking_to.is_none() {
                let mode = self.backend.mode();
                let mut control = self.shared.control.lock();
                if control.unchanged(self.playing, mode) {
                    self.shared.changed.wait(&mut control);
                }
                continue;
            }
            if !self.input_ended {
                let (queued, ended) = self.backend.feed()?;
                self.samples_queued |= queued;
                self.input_ended |= ended;
            }
            self.step()?;
        }
    }

    fn seek(&mut self, time_us: i64) -> Result<(), String> {
        self.backend.seek_demuxer(time_us, self.pts_origin_us.unwrap_or(0))?;
        if self.samples_queued {
            if self.saw_output_or_format {
                self.backend.flush_decoder()?;
                self.samples_queued = false;
            } else {
                // Flushing before the first output or format change can discard CSD.
                let mode = self.backend.mode();
                self.recreate_decoder(mode)?;
            }
        }
        self.pending = None;
        self.skipped = None;
        self.input_ended = false;
        self.clock.last_pts_us = None;
        self.seeking_to = Some(time_us);
        Ok(())
    }

    fn step(&mut self) -> Result<(), String> {
        let output = match self.pending.take() {
            Some(pending) => pending,
            None => match self.backend.dequeue_output(OUTPUT_WAIT)? {
                Dequeue::Buffer(output) => {
                    self.saw_output_or_format = true;
                    output
                }
                Dequeue::FormatChanged => {
                    self.saw_output_or_format = true;
                    if self.backend.on_format_changed() {
                        self.recreate_decoder(Mode::Cpu)?;
                        self.seek(self.seeking_to.unwrap_or(self.position_us))?;
                    }
                    return Ok(());
                }
                Dequeue::None => return Ok(()),
            },
        };
        if output.eos && output.size <= 0 {
            self.backend.discard_output(output.handle)?;
            if let Some(last) = self.skipped.take()
                && !self.publish(last.handle, self.normalize_pts(last.pts_us), true)?
            {
                return Ok(());
            }
            return self.start_over();
        }
        if self.pts_origin_us.is_none() {
            self.pts_origin_us = Some(output.pts_us);
            if let Some(target) = self.deferred_seek.take() {
                self.backend.discard_output(output.handle)?;
                return self.seek(target);
            }
        }
        let time_us = self.normalize_pts(output.pts_us);
        let eos = output.eos;
        let from_seek = if let Some(target) = self.seeking_to {
            if time_us < target && !eos {
                if let Some(earlier) = self.skipped.replace(output) {
                    self.backend.discard_output(earlier.handle)?;
                }
                return Ok(());
            }
            if let Some(earlier) = self.skipped.take() {
                self.backend.discard_output(earlier.handle)?;
            }
            true
        } else {
            let now = Instant::now();
            let due = self.clock.due(time_us, now);
            if now < due {
                self.pending = Some(output);
                let mode = self.backend.mode();
                let mut control = self.shared.control.lock();
                if control.unchanged(self.playing, mode) {
                    self.shared.changed.wait_until(&mut control, due);
                }
                return Ok(());
            }
            false
        };
        if self.publish(output.handle, time_us, from_seek)? && eos {
            self.start_over()?;
        }
        Ok(())
    }

    fn publish(&mut self, buffer: B::Buffer, time_us: i64, from_seek: bool) -> Result<bool, String> {
        let Some(frame) = self.backend.publish_output(buffer, time_us)? else {
            self.recreate_decoder(Mode::Cpu)?;
            self.seek(time_us)?;
            return Ok(false);
        };
        self.frames.push(frame);
        if from_seek {
            self.seeking_to = None;
        }
        self.clock.on_publish(time_us, Instant::now(), from_seek);
        self.position_us = time_us;
        self.shown_since_start = true;
        self.published_any_frame = true;
        self.pending_seek = None;
        Ok(true)
    }

    fn start_over(&mut self) -> Result<(), String> {
        if !self.shown_since_start {
            return Err("the video has no frames".to_owned());
        }
        self.shown_since_start = false;
        let seeking = self.seeking_to.is_some();
        self.seek(0)?;
        if !seeking {
            self.seeking_to = None;
            self.clock.wrap_to_start(self.position_us);
        }
        Ok(())
    }
}

fn micros(position: Duration) -> i64 {
    i64::try_from(position.as_micros()).unwrap_or(i64::MAX)
}

/// Fills `buf` from `offset`, across chunks, without pre-zeroing `buf`.
pub(super) fn read_full_uninit(bytes: &ByteSource, offset: u64, buf: &mut [MaybeUninit<u8>]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let Some(next) = offset.checked_add(filled as u64) else { break };
        let count = bytes.read_uninit(next, &mut buf[filled..])?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    Ok(filled)
}

#[derive(Default)]
struct Signal {
    ready: Mutex<bool>,
    changed: Condvar,
}

fn callback_signals() -> &'static Mutex<HashMap<usize, Weak<Signal>>> {
    static SIGNALS: OnceLock<Mutex<HashMap<usize, Weak<Signal>>>> = OnceLock::new();
    SIGNALS.get_or_init(|| Mutex::new(HashMap::default()))
}

/// Opaque callback signal backed by a `Weak` registry, avoiding UAF when a
/// platform listener callback races with teardown.
pub(super) struct CallbackSignal {
    id: usize,
    signal: Arc<Signal>,
}

impl CallbackSignal {
    pub(super) fn new() -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
        let signal = Arc::new(Signal::default());
        let id = std::iter::repeat_with(|| NEXT_ID.fetch_add(1, Ordering::Relaxed)).find(|&id| id != 0).unwrap_or(1);
        callback_signals().lock().insert(id, Arc::downgrade(&signal));
        Self { id, signal }
    }

    pub(super) fn context(&self) -> *mut c_void {
        std::ptr::without_provenance_mut(self.id)
    }

    pub(super) fn clear(&self) {
        *self.signal.ready.lock() = false;
    }

    pub(super) fn wait_until(&self, deadline: Instant) -> bool {
        let mut ready = self.signal.ready.lock();
        *ready || !self.signal.changed.wait_until(&mut ready, deadline).timed_out()
    }

    pub(super) fn notify(context: *mut c_void) {
        let signal = callback_signals().lock().get(&context.addr()).and_then(Weak::upgrade);
        if let Some(signal) = signal {
            *signal.ready.lock() = true;
            signal.changed.notify_all();
        }
    }

    pub(super) fn unregister(&self) {
        callback_signals().lock().remove(&self.id);
    }
}

impl Drop for CallbackSignal {
    fn drop(&mut self) {
        self.unregister();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Yuv420Format {
    Nv12,
    Nv21,
    I420,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Yuv420Layout {
    pub(super) format: Yuv420Format,
    pub(super) stride: usize,
    pub(super) slice_height: usize,
    pub(super) left: usize,
    pub(super) top: usize,
    pub(super) size: Size,
    pub(super) color: YuvColor,
}

pub(super) fn copy_rows(
    data: &[u8],
    row_stride: usize,
    (left_bytes, top): (usize, usize),
    (row_bytes, rows): (usize, usize),
) -> Result<CpuPlane, String> {
    if row_bytes == 0 || rows == 0 {
        return Err("a decoded frame has empty dimensions".to_owned());
    }
    let mut out = Vec::with_capacity(row_bytes.checked_mul(rows).ok_or("a decoded frame's size overflows")?);
    for row in 0..rows {
        let start = top
            .checked_add(row)
            .and_then(|y| y.checked_mul(row_stride))
            .and_then(|base| base.checked_add(left_bytes))
            .ok_or("a decoded frame's offset overflows")?;
        let end = start.checked_add(row_bytes).ok_or("a decoded frame's row overflows")?;
        out.extend_from_slice(data.get(start..end).ok_or("a decoded frame is shorter than its rows")?);
    }
    Ok(CpuPlane { data: out, stride: row_bytes })
}

/// Copies a 4:2:0 YUV frame (NV12, NV21 with chroma-pair swap, or I420).
pub(super) fn copy_yuv_420(data: &[u8], layout: &Yuv420Layout) -> Result<VideoPixels, String> {
    let (width, height) = (layout.size.width as usize, layout.size.height as usize);
    let (chroma_w, chroma_h) = (width.div_ceil(2), height.div_ceil(2));
    let (cx, cy) = (layout.left / 2, layout.top / 2);
    let y = copy_rows(data, layout.stride, (layout.left, layout.top), (width, height))?;
    let chroma_offset = layout.stride.checked_mul(layout.slice_height).ok_or("YUV chroma offset overflows")?;
    let chroma = data.get(chroma_offset..).ok_or("YUV output buffer is shorter than its luma plane")?;
    match layout.format {
        Yuv420Format::Nv12 | Yuv420Format::Nv21 => {
            let mut uv = copy_rows(chroma, layout.stride, (cx * 2, cy), (chroma_w * 2, chroma_h))?;
            if layout.format == Yuv420Format::Nv21 {
                for pair in uv.data.as_chunks_mut::<2>().0 {
                    pair.swap(0, 1);
                }
            }
            Ok(VideoPixels::Nv12 { y, uv, color: layout.color })
        }
        Yuv420Format::I420 => {
            let (c_stride, c_slice) = (layout.stride.div_ceil(2), layout.slice_height.div_ceil(2));
            let v_offset = c_stride.checked_mul(c_slice).ok_or("YUV V plane offset overflows")?;
            let v_plane = chroma.get(v_offset..).ok_or("YUV output buffer is shorter than its U plane")?;
            let u = copy_rows(chroma, c_stride, (cx, cy), (chroma_w, chroma_h))?;
            let v = copy_rows(v_plane, c_stride, (cx, cy), (chroma_w, chroma_h))?;
            Ok(VideoPixels::I420 { y, u, v, color: layout.color })
        }
    }
}
