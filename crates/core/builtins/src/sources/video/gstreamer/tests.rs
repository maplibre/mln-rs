//! The GStreamer player, playing small videos that a test file source
//! serves. Each test passes, saying it was skipped, where GStreamer 1.x
//! isn't installed.
//!
//! The fixtures (testdata/video) are WebM videos of 64 by 48 pixels at 10
//! frames a second: half a second of red, then of green, then of blue. They
//! were made with
//!
//! ```sh
//! gst-launch-1.0 concat name=c ! vp9enc deadline=1 target-bitrate=200000 ! webmmux ! filesink location=colors-vp9.webm \
//!   videotestsrc pattern=red num-buffers=5 ! video/x-raw,format=I420,width=64,height=48,framerate=10/1 ! c. \
//!   videotestsrc pattern=green num-buffers=5 ! video/x-raw,format=I420,width=64,height=48,framerate=10/1 ! c. \
//!   videotestsrc pattern=blue num-buffers=5 ! video/x-raw,format=I420,width=64,height=48,framerate=10/1 ! c.
//! ```
//!
//! and the same with `vp8enc` for `colors-vp8.webm`.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use mln_engine::storage::response::Reason;
use mln_engine::storage::{FileSource, Resource, ResourceError, Responder, Response};
use mln_engine::video::{
    CpuPlane, FrameSink, FrameSlot, GpuFrame, Newest, OpenRequest, VideoFrame, VideoPixels, VideoPlayer, VideoPlayers,
    YuvColor,
};

use super::GstreamerPlayers;

const VP9: &[u8] = include_bytes!("../../../../testdata/video/colors-vp9.webm");
const VP8: &[u8] = include_bytes!("../../../../testdata/video/colors-vp8.webm");

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];

/// Serves only the requested bytes that exist in each file.
struct Files(Vec<(String, Vec<u8>)>);

impl FileSource for Files {
    fn load(&self, resource: &Resource, responder: Responder) {
        let file = self.0.iter().find(|(url, _)| *url == resource.url).map(|(_, bytes)| bytes);
        let response = match (file, resource.data_range) {
            (Some(bytes), Some((first, last))) => {
                let data: Vec<u8> =
                    bytes.iter().copied().skip(first as usize).take((last - first + 1) as usize).collect();
                Response {
                    body: mln_engine::storage::ResponseBody::Data(Arc::new(data)),
                    total_size: Some(bytes.len() as u64),
                    ..Response::default()
                }
            }
            _ => Response {
                body: mln_engine::storage::ResponseBody::Error(Box::new(ResourceError::new(
                    Reason::NotFound,
                    "not found",
                ))),
                ..Response::default()
            },
        };
        responder.send(response);
    }

    fn can_request(&self, _resource: &Resource) -> bool {
        true
    }
}

fn files(entries: &[(&str, &[u8])]) -> Arc<dyn FileSource> {
    Arc::new(Files(entries.iter().map(|(url, bytes)| ((*url).to_owned(), bytes.to_vec())).collect()))
}

/// A player of `urls`, sending frames in memory unless `gpu`, or `None`
/// where GStreamer isn't installed.
fn open(file_source: Arc<dyn FileSource>, urls: &[&str], gpu: bool) -> Option<(Box<dyn VideoPlayer>, Arc<FrameSlot>)> {
    let slot = FrameSlot::new();
    if !gpu {
        slot.refuse_gpu_frames();
    }
    let request = OpenRequest {
        urls: urls.iter().map(|url| (*url).to_owned()).collect(),
        file_source: Some(file_source),
        url_transform: None,
        frames: FrameSink::new(Arc::clone(&slot)),
    };
    match GstreamerPlayers.open(request) {
        Ok(player) => Some((player, slot)),
        Err(error) if error.contains("isn't installed") => {
            eprintln!("skipped: {error}");
            None
        }
        Err(error) => panic!("the player didn't open: {error}"),
    }
}

struct Pending(mpsc::Sender<Responder>);
impl FileSource for Pending {
    fn load(&self, _resource: &Resource, responder: Responder) {
        self.0.send(responder).unwrap();
    }
    fn can_request(&self, _resource: &Resource) -> bool {
        true
    }
}

/// Hold the first read until the driver has both playback commands.
fn paused_at(bytes: &[u8], millis: u64, gpu: bool) -> Option<(Box<dyn VideoPlayer>, Arc<FrameSlot>)> {
    let (tx, rx) = mpsc::channel();
    let (mut player, slot) = open(Arc::new(Pending(tx)), &["v"], gpu)?;
    let responder = rx.recv().unwrap();
    player.pause();
    player.seek(Duration::from_millis(millis));
    responder.send(Response { total_size: Some(bytes.len() as u64), ..Response::ok(Arc::new(bytes.to_vec())) });
    Some((player, slot))
}

fn changes(slot: &FrameSlot) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    slot.set_waker(Some(Arc::new(move || {
        let _ = tx.try_send(());
    })));
    rx
}

fn wait_for(slot: &FrameSlot, wanted: impl Fn(&VideoFrame) -> bool) -> Newest {
    let changed = changes(slot);
    loop {
        if let Some(failure) = slot.failure() {
            panic!("the video failed: {failure}");
        }
        if let Some(newest) = slot.newest().filter(|newest| wanted(&newest.frame)) {
            return newest;
        }
        changed.recv().unwrap();
    }
}

fn time_between(frame: &VideoFrame, start: f64, end: f64) -> bool {
    frame.time.is_some_and(|time| (start..end).contains(&time))
}

/// The straight RGB of the pixel at `x`, `y` of a frame in memory.
fn rgb_at(frame: &VideoFrame, x: usize, y: usize) -> [f32; 3] {
    let yuv = |color: YuvColor, samples: [u8; 3]| {
        let sample = samples.map(|s| f32::from(s) / 255.0);
        color.to_rgb_rows().map(|row| row[0] * sample[0] + row[1] * sample[1] + row[2] * sample[2] + row[3])
    };
    match &frame.pixels {
        VideoPixels::Image(mln_engine::image::ImageFrame::Pixels(plane)) => {
            let at = y * plane.size.width as usize * 4 + x * 4;
            [0, 1, 2].map(|channel| f32::from(plane.data[at + channel]) / 255.0)
        }
        VideoPixels::Nv12 { y: luma, uv, color } => {
            let at = (y / 2) * uv.stride + (x / 2) * 2;
            yuv(*color, [luma.data[y * luma.stride + x], uv.data[at], uv.data[at + 1]])
        }
        VideoPixels::I420 { y: luma, u, v, color } => {
            let at = |plane: &CpuPlane| plane.data[(y / 2) * plane.stride + x / 2];
            yuv(*color, [luma.data[y * luma.stride + x], at(u), at(v)])
        }
        _ => panic!("a frame in memory, not on the GPU"),
    }
}

fn assert_color(frame: &VideoFrame, expected: [f32; 3]) {
    let actual = rgb_at(frame, 32, 24);
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 0.1, "the frame at {:?}s is {actual:?}, not {expected:?}", frame.time);
    }
}

#[test]
fn frames_arrive_in_memory_at_the_videos_size_and_colors() {
    for bytes in [VP9, VP8] {
        let Some((mut player, slot)) = paused_at(bytes, 0, false) else { return };
        let first = wait_for(&slot, |_| true);
        assert_eq!((64, 48), (first.frame.size.width, first.frame.size.height));
        assert!(!matches!(first.frame.pixels, VideoPixels::Gpu(_)));
        assert_color(&first.frame, RED);
        player.seek(Duration::from_millis(600));
        let green = wait_for(&slot, |frame| time_between(frame, 0.55, 0.95));
        assert_color(&green.frame, GREEN);
        player.seek(Duration::from_millis(1200));
        let blue = wait_for(&slot, |frame| time_between(frame, 1.05, 1.45));
        assert_color(&blue.frame, BLUE);
    }
}

#[test]
fn the_video_loops() {
    let Some((_player, slot)) = open(files(&[("v", VP9)]), &["v"], false) else { return };
    wait_for(&slot, |frame| time_between(frame, 1.3, 2.0));
    let again = wait_for(&slot, |frame| time_between(frame, 0.0, 0.3));
    assert_color(&again.frame, RED);
}

#[test]
fn a_paused_video_seeks_and_resumes_from_the_new_position() {
    let Some((mut player, slot)) = paused_at(VP9, 1200, false) else { return };
    let there = wait_for(&slot, |_| true);
    assert_eq!(there.generation, 1);
    assert!(time_between(&there.frame, 1.15, 1.25));
    assert_color(&there.frame, BLUE);

    player.seek(Duration::from_millis(600));
    let there = wait_for(&slot, |frame| time_between(frame, 0.55, 0.65));
    assert_color(&there.frame, GREEN);
    player.play();
    wait_for(&slot, |frame| time_between(frame, 0.75, 2.0));
}

#[test]
fn the_first_url_that_plays_plays() {
    let source = files(&[
        ("not-video", b"this isn't a video, but text: a video player can't play it".repeat(50).as_slice()),
        ("v", VP9),
    ]);
    let Some((_player, slot)) = open(source, &["missing", "not-video", "v"], false) else { return };
    let first = wait_for(&slot, |frame| time_between(frame, 0.0, 0.4));
    assert_color(&first.frame, RED);
}

#[test]
fn a_video_without_a_url_that_plays_fails_through_the_sink() {
    let source = files(&[("not-video", b"this isn't a video".repeat(100).as_slice())]);
    let Some((_player, slot)) = open(source, &["missing?token=private", "not-video"], false) else { return };
    let changed = changes(&slot);
    let failure = loop {
        if let Some(failure) = slot.failure() {
            break failure;
        }
        changed.recv().unwrap();
    };
    assert!(failure.contains("video URL 1: ") && failure.contains("video URL 2: "), "{failure}");
    assert!(!failure.contains("private"));
    assert!(slot.newest().is_none());
}

#[test]
fn dropping_a_player_cancels_an_outstanding_read() {
    let (tx, rx) = mpsc::channel();
    let Some((player, slot)) = open(Arc::new(Pending(tx)), &["v"], false) else { return };
    let pending = rx.recv().unwrap();
    drop(player);
    assert!(pending.is_cancelled());
    assert!(slot.newest().is_none());
}

/// Whether GStreamer has a VA-API VP9 decoder, which only registers for a
/// GPU that decodes VP9.
fn has_va_vp9_decoder() -> bool {
    std::process::Command::new("gst-inspect-1.0").arg("vavp9dec").output().is_ok_and(|output| output.status.success())
}

#[test]
fn a_va_decoder_sends_dmabufs_until_a_renderer_refuses_them() {
    if !has_va_vp9_decoder() {
        eprintln!("skipped: GStreamer has no VA-API VP9 decoder");
        return;
    }
    let Some((_player, slot)) = paused_at(VP9, 1200, true) else { return };
    let first = wait_for(&slot, |_| true);
    let VideoPixels::Gpu(native) = &first.frame.pixels else { panic!("expected a GPU frame") };
    let Some(GpuFrame::DmaBuf { fourcc, modifier, planes, .. }) = native.downcast_ref::<GpuFrame>() else {
        panic!("a dmabuf, not a frame in memory");
    };
    eprintln!(
        "dmabuf: {} modifier {modifier:#018x}, planes {:?}",
        String::from_utf8_lossy(&fourcc.to_le_bytes()),
        planes.iter().map(|plane| (plane.offset, plane.stride)).collect::<Vec<_>>()
    );
    assert!(!planes.is_empty());

    slot.refuse_gpu_frames();
    let in_memory = wait_for(&slot, |frame| !matches!(frame.pixels, VideoPixels::Gpu(_)));
    assert_eq!((64, 48), (in_memory.frame.size.width, in_memory.frame.size.height));
    assert_eq!(in_memory.generation, first.generation + 1);
    assert!(time_between(&in_memory.frame, 1.15, 1.25));
    assert_color(&in_memory.frame, BLUE);
}
