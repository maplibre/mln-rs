//! Video frames of Linux: an NV12 frame in a dmabuf, which the backends that
//! import dmabufs (OpenGL, Vulkan) draw from GPU memory and the others refuse,
//! and GStreamer, the platform's player, playing a video that the map's
//! resource provider serves.
#![expect(unsafe_code, reason = "udmabuf and memfd are system calls")]

use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mln_builtins::sources::video::platform_players;
use mln_engine::storage::Response;
use mln_engine::video::{DmaBufPlane, GpuFrame, OpenRequest, VideoFrame, VideoPixels, VideoPlayer, VideoPlayers};
use mln_gfx::Size;
use mln_runtime::MapOptions;
use parking_lot::Mutex;

use super::{Player, assert_quarters, nv12_frame, video_map, video_style};
use crate::support::still::{StillMap, StillOptions, center_pixel, not_found, serve};

const DRM_FORMAT_NV12: u32 = u32::from_le_bytes(*b"NV12");
const DRM_FORMAT_MOD_LINEAR: u64 = 0;

/// The VP9 video of the GStreamer player's tests: half a second each of
/// red, green and blue.
const VP9: &[u8] = include_bytes!("../../../../crates/core/builtins/testdata/video/colors-vp9.webm");

/// Whether the session renders with a backend that imports dmabufs.
fn backend_imports_dma_bufs() -> bool {
    let backend = std::env::var("MLN_RENDER_BACKEND").unwrap_or_default().to_ascii_lowercase();
    backend.starts_with("gl") || backend == "vulkan"
}

/// `bytes` in a sealed memfd that udmabuf shares, or `None` without
/// udmabuf.
fn udmabuf(bytes: &[u8]) -> Option<OwnedFd> {
    #[repr(C)]
    struct Create {
        memfd: u32,
        flags: u32,
        offset: u64,
        size: u64,
    }
    const UDMABUF_CREATE: libc::Ioctl = 0x4018_7542;
    // SAFETY: plain system calls on descriptors this function owns.
    unsafe {
        let device = libc::open(c"/dev/udmabuf".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if device < 0 {
            return None;
        }
        let device = OwnedFd::from_raw_fd(device);
        let memfd = libc::memfd_create(c"video-test".as_ptr(), libc::MFD_ALLOW_SEALING | libc::MFD_CLOEXEC);
        if memfd < 0 {
            return None;
        }
        let memfd = OwnedFd::from_raw_fd(memfd);
        let page = libc::sysconf(libc::_SC_PAGESIZE).max(4096) as usize;
        let size = bytes.len().div_ceil(page) * page;
        let mut padded = bytes.to_vec();
        padded.resize(size, 0);
        if libc::write(memfd.as_raw_fd(), padded.as_ptr().cast(), size) != size as isize
            || libc::fcntl(memfd.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK) != 0
        {
            return None;
        }
        let create = Create { memfd: memfd.as_raw_fd() as u32, flags: 1, offset: 0, size: size as u64 };
        let fd = libc::ioctl(device.as_raw_fd(), UDMABUF_CREATE, &create);
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))
    }
}

/// Hands its video a frame in a dmabuf, and the same frame in memory once a
/// renderer refuses GPU frames, which it records.
#[derive(Debug)]
struct DmaBufPlayers {
    frames: Mutex<Option<(VideoFrame, VideoFrame)>>,
    refused: Arc<AtomicBool>,
}

impl VideoPlayers for DmaBufPlayers {
    fn open(&self, request: OpenRequest) -> Result<Box<dyn VideoPlayer>, String> {
        let (gpu, cpu) = self.frames.lock().take().ok_or("one video only")?;
        request.frames.push(gpu);
        let (frames, refused) = (request.frames.clone(), Arc::clone(&self.refused));
        request.frames.on_gpu_frames_refused(move || {
            refused.store(true, Ordering::Release);
            frames.push(cpu);
        });
        Ok(Box::new(Player(Arc::default())))
    }
}

#[test]
fn an_nv12_dma_buf_frame_draws_in_place() {
    let size = Size::new(64, 64);
    let VideoPixels::Nv12 { y, uv, color } = nv12_frame(size).pixels else { unreachable!("an NV12 frame") };
    // Both planes in one buffer, rows a stride apart as GPUs align them.
    let stride = 256;
    let chroma = stride * size.height as usize;
    let mut bytes = vec![0; chroma + stride * size.height.div_ceil(2) as usize];
    for (plane, start) in [(&y, 0), (&uv, chroma)] {
        for (row, data) in plane.data.chunks(plane.stride).enumerate() {
            let at = start + row * stride;
            bytes[at..at + data.len()].copy_from_slice(data);
        }
    }
    let Some(fd) = udmabuf(&bytes) else {
        eprintln!("skipped: no udmabuf");
        return;
    };
    let planes = vec![
        DmaBufPlane { fd: fd.try_clone().unwrap(), offset: 0, stride: stride as u32 },
        DmaBufPlane { fd, offset: chroma as u32, stride: stride as u32 },
    ];
    let gpu = VideoFrame {
        size,
        pixels: VideoPixels::Gpu(GpuFrame::DmaBuf {
            fourcc: DRM_FORMAT_NV12,
            modifier: DRM_FORMAT_MOD_LINEAR,
            size,
            planes,
            color,
            lease: None,
        }),
        time: None,
    };
    let refused = Arc::new(AtomicBool::new(false));
    let players = DmaBufPlayers { frames: Mutex::new(Some((gpu, nv12_frame(size)))), refused: Arc::clone(&refused) };
    let map = video_map(Arc::new(players));
    // A still image of a refused frame waits for the frame in memory.
    assert_quarters(&map.render(), "an NV12 dmabuf");
    let refused = refused.load(Ordering::Acquire);
    if backend_imports_dma_bufs() {
        assert!(!refused, "the backend refused the dmabuf");
    } else if refused {
        eprintln!("the backend refused the dmabuf; drawn from memory");
    }
}

/// The platform's players, which record whether a renderer refused their
/// GPU frames.
#[derive(Debug)]
struct Watched {
    refused: Arc<AtomicBool>,
}

impl VideoPlayers for Watched {
    fn open(&self, request: OpenRequest) -> Result<Box<dyn VideoPlayer>, String> {
        let refused = Arc::clone(&self.refused);
        request.frames.on_gpu_frames_refused(move || refused.store(true, Ordering::Release));
        platform_players().open(request)
    }
}

fn gstreamer_installed() -> bool {
    std::process::Command::new("gst-inspect-1.0").arg("--version").output().is_ok_and(|out| out.status.success())
}

fn va_decoder_installed() -> bool {
    std::process::Command::new("gst-inspect-1.0").arg("vavp9dec").output().is_ok_and(|out| out.status.success())
}

/// GStreamer plays the video, and the still shows its first frame, red.
/// Where GStreamer isn't installed the test passes, saying it was skipped.
/// With a VA-API decoder the frames come as dmabufs, which the backends that
/// import them draw without a copy through memory: with
/// `MLN_VIDEO_EXPECT_GPU_FRAMES` set, the test fails if the renderer refused
/// them. A renderer on another GPU than the decoder's, such as lavapipe, may
/// not import the decoder's dmabufs, so the check is for a machine whose
/// decoder and renderer share a GPU.
#[test]
fn gstreamer_plays_a_video_source() {
    if !gstreamer_installed() {
        eprintln!("skipped: GStreamer isn't installed");
        return;
    }
    let refused = Arc::new(AtomicBool::new(false));
    let players = Arc::new(Watched { refused: Arc::clone(&refused) });
    let map = MapOptions { video_players: Some(players), ..StillOptions::default().map };
    let size = mln_style::size::Size::new(512, 512);
    let map = StillMap::new(StillOptions { size, map, ..StillOptions::default() });
    // Ranges padded with zeros and the size known, as a local file source
    // serves them.
    serve(&map.runtime, |resource| match (resource.url.as_str(), resource.data_range) {
        ("fixture://colors.webm", Some((first, last))) => {
            let mut data: Vec<u8> =
                VP9.iter().copied().skip(first as usize).take((last - first + 1) as usize).collect();
            data.resize((last - first + 1) as usize, 0);
            Response { data: Some(Arc::new(data)), total_size: Some(VP9.len() as u64), ..Response::default() }
        }
        _ => not_found(),
    });
    map.load_json(&video_style(r#"["fixture://colors.webm"]"#));
    let pixel = center_pixel(&map.render());
    assert!(pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60 && pixel[3] == 255, "red, not {pixel:?}");

    let refused = refused.load(Ordering::Acquire);
    eprintln!("GPU frames refused: {refused}");
    if std::env::var_os("MLN_VIDEO_EXPECT_GPU_FRAMES").is_some() && va_decoder_installed() {
        assert!(!refused, "the backend imports VA-API's dmabufs");
    }
}
