//! The platform's player on a device or an emulator, which plays
//! `testdata/video/quarters-android.mp4`: a second of 64x48 H.264 at 30
//! frames a second, BT.601 limited range, whose quarters are red, green, blue
//! and white for its first half and cyan, magenta, yellow and black for its
//! second. It was encoded from raw frames with
//! `gst-launch-1.0 filesrc location=quarters.yuv ! rawvideoparse width=64
//! height=48 format=i420 framerate=30/1 ! openh264enc gop-size=10 !
//! h264parse ! mp4mux faststart=true ! filesink location=quarters-android.mp4`.
//!
//! A player plays on the system's clock, so the tests that check its pace
//! and its pauses measure that clock.

use std::sync::Arc;
use std::time::{Duration, Instant};

use mln_engine::storage::response::Reason;
use mln_engine::storage::{FileSource, Resource, ResourceError, Responder, Response};
use mln_engine::video::{
    FrameSink, FrameSlot, GpuFrame, Newest, OpenRequest, VideoFrame, VideoPixels, VideoPlayer, YuvColor,
};
use mln_gfx::Size;
use parking_lot::{Condvar, Mutex};

use super::platform_players;

const FIRST_HALF: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
const SECOND_HALF: [[u8; 3]; 4] = [[0, 255, 255], [255, 0, 255], [255, 255, 0], [0, 0, 0]];

/// The video's bytes, read from the package's directory, which a device has
/// a copy of.
fn video() -> Arc<[u8]> {
    let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").expect("the package's directory"))
        .join("testdata/video/quarters-android.mp4");
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())).into()
}

/// Whether `frame` is one of the platform's buffers, as its player decodes
/// into for the GPU.
fn is_platform_buffer(frame: &GpuFrame) -> bool {
    match frame {
        #[cfg(target_os = "android")]
        GpuFrame::AndroidHardwareBuffer { .. } => true,
        #[cfg(target_env = "ohos")]
        GpuFrame::OhosNativeBuffer { .. } => true,
        _ => false,
    }
}

/// Serves the bytes for every URL as a local file would, or fails each load
/// when it has none.
struct Bytes(Option<Arc<[u8]>>);

impl FileSource for Bytes {
    fn load(&self, resource: &Resource, responder: Responder) {
        let response = match (&self.0, resource.data_range) {
            (Some(bytes), Some((first, last))) => {
                let data = bytes.iter().copied().skip(first as usize).take((last - first + 1) as usize).collect();
                Response {
                    body: mln_engine::storage::ResponseBody::Data(Arc::new(data)),
                    total_size: Some(bytes.len() as u64),
                    ..Response::default()
                }
            }
            _ => Response {
                body: mln_engine::storage::ResponseBody::Error(Box::new(ResourceError::new(
                    Reason::NotFound,
                    "no such video",
                ))),
                ..Response::default()
            },
        };
        std::thread::spawn(move || responder.send(response));
    }

    fn can_request(&self, _resource: &Resource) -> bool {
        true
    }
}

/// Holds each incoming load without answering, handing its responder to the
/// test so the test can wait until the player's worker is blocked on a read.
struct Pending {
    requests: std::sync::mpsc::Sender<Responder>,
}

impl FileSource for Pending {
    fn load(&self, _resource: &Resource, responder: Responder) {
        let _ = self.requests.send(responder);
    }

    fn can_request(&self, _resource: &Resource) -> bool {
        true
    }
}

/// A slot that a player pushes to, and a signal of each frame and failure.
struct Frames {
    slot: Arc<FrameSlot>,
    /// Counts the slot's wakes; changed under its lock, so that a waiter
    /// that checks the slot under it misses none.
    wakes: Arc<(Mutex<u64>, Condvar)>,
}

impl Frames {
    fn new() -> Frames {
        let slot = FrameSlot::new();
        let wakes = Arc::new((Mutex::new(0), Condvar::new()));
        let signal = Arc::clone(&wakes);
        slot.set_waker(Some(Arc::new(move || {
            *signal.0.lock() += 1;
            signal.1.notify_all();
        })));
        Frames { slot, wakes }
    }

    /// The first frame after generation `seen` that `accept` takes.
    #[track_caller]
    fn wait_for(&self, seen: u64, accept: impl Fn(&VideoFrame) -> bool) -> Newest {
        let mut wakes = self.wakes.0.lock();
        loop {
            if let Some(failure) = self.slot.failure() {
                panic!("the video failed: {failure}");
            }
            if let Some(newest) = self.slot.newer_than(seen)
                && newest.generation > seen
                && accept(&newest.frame)
            {
                return newest;
            }
            self.wakes.1.wait(&mut wakes);
        }
    }

    /// Waits until the slot fails.
    fn wait_for_failure(&self) -> String {
        let mut wakes = self.wakes.0.lock();
        loop {
            if let Some(failure) = self.slot.failure() {
                return failure;
            }
            self.wakes.1.wait(&mut wakes);
        }
    }

    /// The newest frame's generation, once `quiet` passed without a frame
    /// or a failure.
    fn generation_after_quiet(&self, quiet: Duration) -> u64 {
        let mut wakes = self.wakes.0.lock();
        while !self.wakes.1.wait_for(&mut wakes, quiet).timed_out() {}
        self.slot.newest().map_or(0, |newest| newest.generation)
    }
}

/// A player of `file_source`'s video, and its frames, which go through
/// memory with `cpu`.
fn open(file_source: impl FileSource + 'static, cpu: bool) -> (Box<dyn VideoPlayer>, Frames) {
    let frames = Frames::new();
    if cpu {
        frames.slot.refuse_gpu_frames();
    }
    let request = OpenRequest {
        urls: vec!["file:///quarters.mp4".to_owned()],
        file_source: Some(Arc::new(file_source)),
        url_transform: None,
        frames: FrameSink::new(Arc::clone(&frames.slot)),
    };
    let player = platform_players().open(request).unwrap();
    (player, frames)
}

fn time_of(frame: &VideoFrame) -> f64 {
    frame.time.expect("the frame's time")
}

/// The RGB color at the center of each quarter of a frame in memory.
fn quarters(frame: &VideoFrame) -> [[f32; 3]; 4] {
    let (width, height) = (frame.size.width as usize, frame.size.height as usize);
    let sample = |x: usize, y: usize| -> ([u8; 3], YuvColor) {
        match &frame.pixels {
            VideoPixels::I420 { y: luma, u, v, color } => {
                let chroma = (y / 2) * u.stride + x / 2;
                ([luma.data[y * luma.stride + x], u.data[chroma], v.data[(y / 2) * v.stride + x / 2]], *color)
            }
            VideoPixels::Nv12 { y: luma, uv, color } => {
                let chroma = (y / 2) * uv.stride + (x / 2) * 2;
                ([luma.data[y * luma.stride + x], uv.data[chroma], uv.data[chroma + 1]], *color)
            }
            other => panic!("a frame in memory, not {other:?}"),
        }
    };
    [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(qx, qy)| {
        let (yuv, color) = sample(width * qx / 4, height * qy / 4);
        let samples = yuv.map(|s| f32::from(s) / 255.0);
        color.to_rgb_rows().map(|row| {
            let rgb = row[0] * samples[0] + row[1] * samples[1] + row[2] * samples[2] + row[3];
            (rgb * 255.0).clamp(0.0, 255.0)
        })
    })
}

fn shows(frame: &VideoFrame, expected: [[u8; 3]; 4]) -> bool {
    quarters(frame)
        .iter()
        .zip(expected)
        .all(|(actual, expected)| actual.iter().zip(expected).all(|(a, e)| (a - f32::from(e)).abs() < 24.0))
}

/// Whether this system's `OH_AVSource` cannot load its own `DataStreamSource`
/// plugin. On the `OpenHarmony` 6.1 `x86_64` emulator image,
/// `libmedia_foundation.z.so` was compiled with `HST_PLUGIN_PATH` set to the
/// 32-bit path `/system/lib/media/media_plugins` even though the plugins live
/// in `/system/lib64/media/media_plugins`, so every `OH_AVSource` call fails
/// before reading any bytes.
fn avsource_plugins_broken() -> bool {
    #[cfg(all(target_env = "ohos", target_arch = "x86_64"))]
    {
        const BROKEN_DIR: &[u8] = b"/system/lib/media/media_plugins";
        let plugin = std::path::Path::new("/system/lib/media/media_plugins/libmedia_plugin_DataStreamSource.z.so");
        if plugin.exists() {
            return false;
        }
        let broken = std::fs::read("/system/lib64/platformsdk/libmedia_foundation.z.so")
            .is_ok_and(|bytes| bytes.windows(BROKEN_DIR.len()).any(|window| window == BROKEN_DIR));
        if broken {
            eprintln!(
                "OpenHarmony x86_64 emulator's libmedia_foundation.z.so looks for plugins in /system/lib/media/media_plugins"
            );
        }
        broken
    }
    #[cfg(not(all(target_env = "ohos", target_arch = "x86_64")))]
    {
        false
    }
}

#[test]
fn frames_in_memory_show_the_video_and_loop() {
    if avsource_plugins_broken() {
        return;
    }
    let (_player, frames) = open(Bytes(Some(video())), true);
    let first = frames.wait_for(0, |_| true);
    assert_eq!(Size::new(64, 48), first.frame.size);
    assert!(shows(&first.frame, FIRST_HALF), "the first frame shows {:?}", quarters(&first.frame));
    let second_half = frames.wait_for(first.generation, |frame| time_of(frame) >= 0.6);
    assert!(shows(&second_half.frame, SECOND_HALF), "a later frame shows {:?}", quarters(&second_half.frame));
    // The video starts over after a second.
    let again = frames.wait_for(second_half.generation, |frame| time_of(frame) < 0.2);
    assert!(shows(&again.frame, FIRST_HALF), "the video started over with {:?}", quarters(&again.frame));
}

#[test]
fn frames_come_at_the_videos_pace() {
    if avsource_plugins_broken() {
        return;
    }
    let (_player, frames) = open(Bytes(Some(video())), true);
    let first = frames.wait_for(0, |_| true);
    let start = Instant::now();
    frames.wait_for(first.generation, |frame| time_of(frame) >= 0.5);
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(400), "half a second of video took {elapsed:?}");
}

#[test]
fn frames_for_the_gpu_are_platform_buffers_until_refused() {
    if avsource_plugins_broken() {
        return;
    }
    let (_player, frames) = open(Bytes(Some(video())), false);
    let first = frames.wait_for(0, |_| true);
    assert_eq!(Size::new(64, 48), first.frame.size);
    match &first.frame.pixels {
        VideoPixels::Gpu(frame) => {
            let gpu_frame = frame.downcast_ref::<GpuFrame>().expect("a GpuFrame");
            assert!(is_platform_buffer(gpu_frame), "a platform buffer, not {gpu_frame:?}");
        }
        other => panic!("a frame for the GPU, not {other:?}"),
    }
    // Frames keep coming, and the old ones go back.
    let later = frames.wait_for(first.generation + 10, |_| true);
    drop(first);
    frames.slot.refuse_gpu_frames();
    let in_memory = frames.wait_for(later.generation, |frame| !matches!(frame.pixels, VideoPixels::Gpu(_)));
    assert_eq!(Size::new(64, 48), in_memory.frame.size);
}

#[test]
fn a_paused_player_sends_its_frame_in_memory_once_refused() {
    if avsource_plugins_broken() {
        return;
    }
    let (mut player, frames) = open(Bytes(Some(video())), false);
    let first = frames.wait_for(0, |_| true).generation;
    player.pause();
    let paused = frames.generation_after_quiet(Duration::from_millis(300));
    assert!(paused >= first);
    frames.slot.refuse_gpu_frames();
    let in_memory = frames.wait_for(paused, |frame| !matches!(frame.pixels, VideoPixels::Gpu(_)));
    assert_eq!(Size::new(64, 48), in_memory.frame.size);
}

#[test]
fn a_paused_seek_shows_the_frame_there() {
    if avsource_plugins_broken() {
        return;
    }
    for cpu in [true, false] {
        // The test keeps no more frames than the map does, which hold the
        // decoder's buffers.
        let (mut player, frames) = open(Bytes(Some(video())), cpu);
        let first = frames.wait_for(0, |_| true).generation;
        player.pause();
        // Frames stop.
        let paused = frames.generation_after_quiet(Duration::from_millis(300));
        assert!(paused >= first);

        player.seek(Duration::from_millis(750));
        let seeked = frames.wait_for(paused, |_| true);
        let time = time_of(&seeked.frame);
        assert!((0.74..0.8).contains(&time), "the seek showed the frame at {time}");
        if cpu {
            assert!(shows(&seeked.frame, SECOND_HALF), "the seek showed {:?}", quarters(&seeked.frame));
        }
        let seeked = seeked.generation;
        assert_eq!(seeked, frames.generation_after_quiet(Duration::from_millis(300)), "frames came after a seek");

        // A seek past the end shows the last frame.
        player.seek(Duration::from_secs(5));
        let last = frames.wait_for(seeked, |_| true);
        let time = time_of(&last.frame);
        assert!((0.95..1.0).contains(&time), "the seek past the end showed the frame at {time}");
        let last = last.generation;

        player.play();
        let first_again = frames.wait_for(last, |_| true);
        let start = Instant::now();
        let time = time_of(&first_again.frame);
        assert!(time < 0.1, "the video didn't start over: it showed the frame at {time}");
        // And plays at its pace from there.
        frames.wait_for(first_again.generation, |frame| time_of(frame) >= 0.5);
        assert!(start.elapsed() >= Duration::from_millis(400), "half a second played in {:?}", start.elapsed());
    }
}

#[test]
fn a_file_that_isnt_a_video_fails() {
    let not_a_video: Arc<[u8]> = vec![7; 4096].into();
    for source in [Bytes(Some(not_a_video)), Bytes(None)] {
        let (_player, frames) = open(source, false);
        frames.wait_for_failure();
        assert!(frames.slot.newest().is_none());
    }
}

#[test]
fn dropping_the_player_is_prompt() {
    let (requests, pending) = std::sync::mpsc::channel();
    let (player, _frames) = open(Pending { requests }, false);
    // Wait until the worker has issued its read and hold the responder alive
    // so the read stays blocked until dropping the player cancels it.
    let _responder = pending.recv().expect("the player started reading");
    drop(player);

    if avsource_plugins_broken() {
        return;
    }
    let (player, frames) = open(Bytes(Some(video())), false);
    frames.wait_for(0, |_| true);
    drop(player);
}
