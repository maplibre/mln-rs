//! Video sources: frames that a player hands the map, of each layout a
//! player sends from memory, drawn in place over the whole view; players
//! opened, steered and dropped with their sources; and videos that don't
//! play.
//!
//! Each frame's four quarters are four colors, which must keep their colors
//! and their places on whichever backend the session renders.

use std::sync::{Arc, mpsc};
use std::time::Duration;

#[cfg(any(target_os = "macos", windows))]
use mln_engine::video::GpuFrame;
use mln_engine::video::{
    CpuPlane, OpenRequest, VideoFrame, VideoPixels, VideoPlayer, VideoPlayers, YuvColor, YuvMatrix, YuvRange,
};
use mln_gfx::Size;
use mln_runtime::MapOptions;
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::ErrorKind;
use parking_lot::Mutex;

use crate::support::{TestRuntime, map_with, offscreen, pixel, runtime, send};

struct StillMap {
    map: mln_runtime::Map,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "android", target_env = "ohos")),
        expect(dead_code, reason = "keeps the test runtime alive")
    )]
    runtime: TestRuntime,
}

impl StillMap {
    fn new(players: Option<Arc<dyn VideoPlayers>>) -> Self {
        let runtime = runtime();
        let size = mln_style::size::Size::new(512, 512);
        let options = MapOptions {
            map: mln_engine::map::MapOptions {
                video_players: players,
                size,
                map_mode: mln_engine::map::MapMode::Static,
                ..Default::default()
            },
            ..Default::default()
        };
        let map = map_with(&runtime, options);
        wait(|r| map.attach_target(offscreen(size), mln_runtime::AttachOptions::default(), r));
        Self { map, runtime }
    }

    fn load_json(&self, style: &str) {
        wait(|r| self.map.set_style_json(style, r));
    }

    fn try_render(&self) -> Result<PremultipliedImage, mln_runtime::Error> {
        send(|r| self.map.request_still_image(r))?;
        send(|r| self.map.read_texture(r))
    }

    fn render(&self) -> PremultipliedImage {
        self.try_render().unwrap()
    }
}

impl Drop for StillMap {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            wait(|r| self.map.dispose(r));
        }
    }
}

#[cfg(any(target_os = "android", target_env = "ohos", target_os = "linux"))]
fn serve(
    runtime: &mln_runtime::Runtime,
    answer: impl Fn(&mln_engine::storage::Resource) -> mln_engine::storage::Response + Send + Sync + 'static,
) {
    wait(|r| {
        runtime.set_resource_provider(
            move |request: mln_runtime::ResourceRequest| {
                let response = answer(request.resource());
                let _ = request.respond(response);
            },
            r,
        )
    });
}

fn ll(lat: f64, lon: f64) -> mln_style::geo::LatLng {
    mln_style::geo::LatLng::new(lat, lon).unwrap()
}

use crate::support::{wait, wait_err};

// Frames in dmabufs, and GStreamer's player.
#[cfg(target_os = "linux")]
mod linux;
// The platform's own frames for the GPU, and its player.
#[cfg(any(target_os = "android", target_env = "ohos"))]
mod platform;

/// The quarters' colors: top left, top right, bottom left, bottom right. The
/// last saturates no channel, so a wrong YUV range or matrix shows in it.
const QUARTERS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [64, 128, 192]];

/// Full-range BT.601, as JPEG encodes YUV.
const FULL_BT601: YuvColor = YuvColor { matrix: YuvMatrix::Bt601, range: YuvRange::Full };

/// The color of the quarter that `(x, y)` of a `size` frame is in.
fn quarter(size: Size, x: u32, y: u32) -> [u8; 3] {
    let index = usize::from(x >= size.width / 2) + 2 * usize::from(y >= size.height / 2);
    QUARTERS[index]
}

/// Full-range BT.601 YUV of an RGB color.
fn yuv([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (f64::from(r), f64::from(g), f64::from(b));
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let u = 128.0 + (b - y) / (2.0 * (1.0 - 0.114));
    let v = 128.0 + (r - y) / (2.0 * (1.0 - 0.299));
    [y, u, v].map(|value| value.round().clamp(0.0, 255.0) as u8)
}

fn rgba_frame(size: Size) -> VideoFrame {
    let mut data = Vec::new();
    for y in 0..size.height {
        for x in 0..size.width {
            data.extend(quarter(size, x, y));
            data.push(255);
        }
    }
    VideoFrame { size, pixels: VideoPixels::rgba(size, data), time: None }
}

/// The frame's planes: luma, then each chroma sample of the 2x2 block it
/// covers, with each row `padding` bytes longer than its samples.
fn yuv_planes(size: Size, padding: usize) -> (CpuPlane, CpuPlane, CpuPlane) {
    let (width, height) = (size.width as usize, size.height as usize);
    let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
    let luma_stride = width + padding;
    let chroma_stride = chroma_width + padding;
    let mut y = vec![0; luma_stride * height];
    let mut u = vec![0; chroma_stride * chroma_height];
    let mut v = vec![0; chroma_stride * chroma_height];
    for row in 0..height {
        for column in 0..width {
            y[row * luma_stride + column] = yuv(quarter(size, column as u32, row as u32))[0];
        }
    }
    for row in 0..chroma_height {
        for column in 0..chroma_width {
            let [_, cb, cr] = yuv(quarter(size, (column * 2) as u32, (row * 2) as u32));
            u[row * chroma_stride + column] = cb;
            v[row * chroma_stride + column] = cr;
        }
    }
    (
        CpuPlane { data: y, stride: luma_stride },
        CpuPlane { data: u, stride: chroma_stride },
        CpuPlane { data: v, stride: chroma_stride },
    )
}

fn i420_frame(size: Size) -> VideoFrame {
    let (y, u, v) = yuv_planes(size, 3);
    VideoFrame { size, pixels: VideoPixels::I420 { y, u, v, color: FULL_BT601 }, time: None }
}

fn nv12_frame(size: Size) -> VideoFrame {
    let (y, u, v) = yuv_planes(size, 0);
    let stride = u.stride * 2 + 2;
    let rows = u.data.len() / u.stride;
    let mut uv = vec![0; stride * rows];
    for row in 0..rows {
        for x in 0..u.stride {
            uv[row * stride + x * 2] = u.data[row * u.stride + x];
            uv[row * stride + x * 2 + 1] = v.data[row * v.stride + x];
        }
    }
    VideoFrame {
        size,
        pixels: VideoPixels::Nv12 { y, uv: CpuPlane { data: uv, stride }, color: FULL_BT601 },
        time: None,
    }
}

/// What a test's player was told.
#[derive(Debug, PartialEq)]
enum Call {
    Opened(Vec<String>),
    Played,
    Paused,
    Seeked(Duration),
    Dropped,
}

/// Opens players that hand each video the next of `frames`, at once, and
/// record what the map tells them in `calls`.
#[derive(Debug, Default)]
struct Players {
    frames: Mutex<Vec<VideoFrame>>,
    sink: Mutex<Option<mln_engine::video::FrameSink>>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Players {
    fn of(frames: Vec<VideoFrame>) -> Arc<Players> {
        Arc::new(Players { frames: Mutex::new(frames), ..Self::default() })
    }

    fn calls(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock())
    }
}

struct Player(Arc<Mutex<Vec<Call>>>);

impl VideoPlayer for Player {
    fn play(&mut self) {
        self.0.lock().push(Call::Played);
    }

    fn pause(&mut self) {
        self.0.lock().push(Call::Paused);
    }

    fn seek(&mut self, position: Duration) {
        self.0.lock().push(Call::Seeked(position));
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.0.lock().push(Call::Dropped);
    }
}

impl VideoPlayers for Players {
    fn open(&self, request: OpenRequest) -> Result<Box<dyn VideoPlayer>, String> {
        self.calls.lock().push(Call::Opened(request.urls.clone()));
        let mut frames = self.frames.lock();
        if frames.is_empty() {
            return Err("no frames left".to_owned());
        }
        request.frames.push(frames.remove(0));
        *self.sink.lock() = Some(request.frames);
        Ok(Box::new(Player(Arc::clone(&self.calls))))
    }
}

/// A style whose video, of `urls`, covers the whole view at zoom 0.
fn video_style(urls: &str) -> String {
    format!(
        r#"{{
          "version": 8,
          "center": [0, 0],
          "zoom": 0,
          "sources": {{
            "video": {{
              "type": "video",
              "urls": {urls},
              "coordinates": [[-180, 85], [180, 85], [180, -85], [-180, -85]]
            }}
          }},
          "layers": [{{"id": "video", "type": "raster", "source": "video", "paint": {{"raster-fade-duration": 0}}}}]
        }}"#
    )
}

/// A still map whose video `players` play, at zoom 0, where the world and
/// the video fill the view.
fn video_map(players: Arc<dyn VideoPlayers>) -> StillMap {
    let map = StillMap::new(Some(players));
    map.load_json(&video_style(r#"["fixture://video.mp4", "fixture://video.webm"]"#));
    map
}

/// The colors at the center of each quarter of `image`, in the order of
/// [`QUARTERS`].
fn quarter_colors(image: &PremultipliedImage) -> [[u8; 4]; 4] {
    let size = image.size;
    [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| pixel(image, size.width * x / 4, size.height * y / 4))
}

/// Asserts that each quarter of `image` is opaque and, in each channel,
/// within 3 of its color.
#[track_caller]
fn assert_quarters(image: &PremultipliedImage, what: &str) {
    let colors = quarter_colors(image);
    let shows = colors
        .iter()
        .zip(QUARTERS)
        .all(|(actual, expected)| actual[3] == 255 && actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 3));
    assert!(shows, "{what}: {colors:?}, expected {QUARTERS:?}");
}

#[test]
fn a_frame_of_each_layout_draws_in_place() {
    let cases = [
        ("RGBA", rgba_frame(Size::new(16, 16))),
        ("I420", i420_frame(Size::new(16, 16))),
        ("NV12", nv12_frame(Size::new(16, 16))),
        ("NV12 of odd size", nv12_frame(Size::new(17, 15))),
    ];
    for (what, frame) in cases {
        let map = video_map(Players::of(vec![frame]));
        assert_quarters(&map.render(), what);
    }
}

#[test]
fn a_change_in_video_resolution_replaces_the_displayed_frame() {
    let size = Size::new(1, 1);
    let black = VideoFrame { size, pixels: VideoPixels::rgba(size, vec![0, 0, 0, 255]), time: None };
    let players = Players::of(vec![black]);
    let map = video_map(Arc::<Players>::clone(&players));
    assert_eq!(quarter_colors(&map.render()), [[0, 0, 0, 255]; 4]);
    players.sink.lock().as_ref().unwrap().push(nv12_frame(Size::new(32, 16)));
    assert_quarters(&map.render(), "resized NV12 frame");
}

#[test]
fn a_player_plays_the_urls_until_its_source_goes() {
    let players = Players::of(vec![rgba_frame(Size::new(16, 16))]);
    let map = video_map(Arc::<Players>::clone(&players));
    map.render();
    let urls = vec!["fixture://video.mp4".to_owned(), "fixture://video.webm".to_owned()];
    assert_eq!(vec![Call::Opened(urls)], players.calls());

    wait(|r| map.map.pause_video_source("video", r));
    wait(|r| map.map.seek_video_source("video", Duration::from_millis(1500), r));
    wait(|r| map.map.play_video_source("video", r));
    assert_eq!(vec![Call::Paused, Call::Seeked(Duration::from_millis(1500)), Call::Played], players.calls());

    // Moving the video keeps its player.
    let corners = [ll(85.0, -90.0), ll(85.0, 90.0), ll(-85.0, 90.0), ll(-85.0, -90.0)];
    wait(|r| map.map.set_video_source_coordinates("video", corners, r));
    let json = wait(|r| map.map.style_source_json("video", r)).unwrap();
    let source: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(source["coordinates"][0], serde_json::json!([-90.0, 85.0]));
    map.render();
    assert_eq!(Vec::<Call>::new(), players.calls());

    wait(|r| map.map.remove_style_layer("video", r));
    wait(|r| map.map.remove_style_source("video", r));
    assert_eq!(vec![Call::Dropped], players.calls());
}

#[test]
fn steering_a_source_that_isnt_a_video_fails() {
    let map = video_map(Players::of(vec![rgba_frame(Size::new(16, 16))]));
    let corners = [ll(1.0, 0.0), ll(1.0, 1.0), ll(0.0, 1.0), ll(0.0, 0.0)];
    wait(|r| map.map.add_style_source_json("image", r#"{"type":"image","coordinates":[[0,1],[1,1],[1,0],[0,0]]}"#, r));
    let cases = [("missing", ErrorKind::NotFound), ("image", ErrorKind::InvalidArgument)];
    for (source, kind) in cases {
        assert_eq!(kind, wait_err(|r| map.map.pause_video_source(source, r)).kind, "{source}");
        assert_eq!(kind, wait_err(|r| map.map.set_video_source_coordinates(source, corners, r)).kind, "{source}");
    }
}

#[test]
fn a_video_that_doesnt_play_fails_a_still_image() {
    let map = video_map(Players::of(Vec::new()));
    let error = map.try_render().expect_err("a still image of a video that doesn't play");
    assert!(error.message.contains("no frames left"), "{error}");
}

#[test]
fn an_invalid_video_frame_fails_the_still_request() {
    let mut frame = rgba_frame(Size::new(16, 16));
    frame.size = Size::new(32, 16);
    let map = video_map(Players::of(vec![frame]));
    assert_eq!(map.try_render().unwrap_err().kind, ErrorKind::Failed);
}

#[test]
fn a_hidden_video_lets_a_still_finish() {
    let map = video_map(Players::of(vec![rgba_frame(Size::new(16, 16))]));
    wait(|r| map.map.set_style_layer_property("video", "visibility", r#""none""#, r));
    map.render();
    wait(|r| map.map.set_style_layer_property("video", "visibility", r#""visible""#, r));
    assert_quarters(&map.render(), "shown after it was hidden");
}

/// Hands each video a first GPU frame that no backend imports, and the
/// quarters in memory once the renderer refuses it, which may be before the
/// frame that refused it ends.
#[derive(Debug)]
struct RefusedFirst;

impl VideoPlayers for RefusedFirst {
    fn open(&self, request: OpenRequest) -> Result<Box<dyn VideoPlayer>, String> {
        // No renderer recognizes this producer's texture type.
        struct OtherDevice;
        impl mln_gfx::gpu::GpuImageSource for OtherDevice {}
        let region = mln_gfx::gpu::TextureRegion { x: 0, y: 0, size: Size::new(16, 16) };
        let pixels = VideoPixels::Image(mln_engine::image::ImageFrame::texture(OtherDevice, region));
        request.frames.push(VideoFrame { size: Size::new(16, 16), pixels, time: None });
        let (refused, refusal) = mpsc::sync_channel(1);
        let frames = request.frames;
        frames.on_gpu_frames_refused(move || {
            let _ = refused.try_send(());
        });
        std::thread::spawn(move || {
            if refusal.recv().is_ok() {
                frames.push(rgba_frame(Size::new(16, 16)));
            }
        });
        Ok(Box::new(Player(Arc::default())))
    }
}

#[test]
fn a_still_image_waits_for_the_frame_that_replaces_a_refused_one() {
    let map = video_map(Arc::new(RefusedFirst));
    assert_quarters(&map.render(), "the frame in memory after a refused GPU frame");
}

/// Frames in IOSurface-backed `CVPixelBuffer`s, which the Metal backend
/// imports and the others refuse.
#[cfg(target_os = "macos")]
mod pixel_buffers {
    #![expect(unsafe_code, reason = "CoreVideo's C API")]

    use std::ptr::NonNull;

    use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
    use objc2_core_video::{
        CVAttachmentMode, CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
        CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress, kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVImageBufferYCbCrMatrixKey,
        kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_32BGRA,
        kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVReturnSuccess,
    };

    use super::*;

    /// A retained IOSurface-backed, Metal-compatible pixel buffer of
    /// `format` and `size`, whose planes `fill` writes: each plane's index,
    /// bytes and stride.
    fn pixel_buffer(size: Size, format: u32, fill: &dyn Fn(usize, &mut [u8], usize)) -> NonNull<CVPixelBuffer> {
        let surface = CFDictionary::<CFString, CFType>::empty();
        // SAFETY: CoreVideo's constant keys.
        let keys = unsafe { [kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey] };
        let values: [&CFType; 2] = [surface.as_ref(), CFBoolean::new(true).as_ref()];
        let attributes = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        let mut buffer: *mut CVPixelBuffer = std::ptr::null_mut();
        // SAFETY: the attributes map strings to CF objects, as CoreVideo
        // reads them, and the out pointer is valid.
        let status = unsafe {
            CVPixelBufferCreate(
                None,
                size.width as usize,
                size.height as usize,
                format,
                Some(attributes.as_opaque()),
                NonNull::from(&mut buffer),
            )
        };
        assert_eq!(kCVReturnSuccess, status, "CVPixelBufferCreate");
        let buffer = NonNull::new(buffer).expect("a pixel buffer");
        // SAFETY: CoreVideo made the buffer, which this holds a retain of.
        let pixels = unsafe { buffer.as_ref() };
        // SAFETY: the buffer is valid, and unlocks below.
        assert_eq!(kCVReturnSuccess, unsafe { CVPixelBufferLockBaseAddress(pixels, CVPixelBufferLockFlags(0)) });
        let planes = if format == kCVPixelFormatType_32BGRA { 1 } else { 2 };
        for plane in 0..planes {
            let stride = CVPixelBufferGetBytesPerRowOfPlane(pixels, plane);
            let rows = if plane == 0 { size.height } else { size.height.div_ceil(2) } as usize;
            let base = CVPixelBufferGetBaseAddressOfPlane(pixels, plane).cast::<u8>();
            assert!(!base.is_null(), "plane {plane} has no address");
            // SAFETY: the locked plane has `rows` rows of `stride` bytes.
            fill(plane, unsafe { std::slice::from_raw_parts_mut(base, stride * rows) }, stride);
        }
        // SAFETY: locked above.
        assert_eq!(kCVReturnSuccess, unsafe { CVPixelBufferUnlockBaseAddress(pixels, CVPixelBufferLockFlags(0)) });
        buffer
    }

    /// Full-range NV12 quarters, whose attachment names BT.601.
    fn nv12_buffer(size: Size) -> NonNull<CVPixelBuffer> {
        let buffer = pixel_buffer(size, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, &|plane, data, stride| {
            for (y, row) in data.chunks_mut(stride).enumerate() {
                let y = y as u32;
                if plane == 0 {
                    for x in 0..size.width {
                        row[x as usize] = yuv(quarter(size, x, y))[0];
                    }
                } else {
                    for x in 0..size.width.div_ceil(2) {
                        let [_, u, v] = yuv(quarter(size, x * 2, y * 2));
                        row[x as usize * 2] = u;
                        row[x as usize * 2 + 1] = v;
                    }
                }
            }
        });
        // SAFETY: CoreVideo's constant strings, on a valid buffer.
        unsafe {
            buffer.as_ref().set_attachment(
                kCVImageBufferYCbCrMatrixKey,
                kCVImageBufferYCbCrMatrix_ITU_R_601_4.as_ref(),
                CVAttachmentMode::ShouldPropagate,
            );
        }
        buffer
    }

    fn bgra_buffer(size: Size) -> NonNull<CVPixelBuffer> {
        pixel_buffer(size, kCVPixelFormatType_32BGRA, &|_, data, stride| {
            for (y, row) in data.chunks_mut(stride).enumerate() {
                for x in 0..size.width {
                    let [r, g, b] = quarter(size, x, y as u32);
                    row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&[b, g, r, 255]);
                }
            }
        })
    }

    /// Draws `buffer`'s frame, whose quarters must keep their place, on
    /// Metal from the buffer.
    fn draws_in_place(size: Size, buffer: NonNull<CVPixelBuffer>, what: &str) {
        let pixels = VideoPixels::gpu(GpuFrame::CvPixelBuffer {
            // SAFETY: transfers the reference acquired for this frame.
            buffer: unsafe { mln_gfx::video::NativeBuffer::from_raw(buffer.cast()) },
            // The import reads the range from the pixel format and the
            // matrix from the buffer's attachment.
            color: YuvColor::default(),
        });
        assert_gpu_frame_draws_in_place(VideoFrame { size, pixels, time: None }, mln_runtime::BackendType::Metal, what);
    }

    #[cfg(feature = "metal")]
    #[test]
    fn a_video_can_sample_a_region_of_a_host_texture() {
        use mln_mtl::objc2_metal::{
            MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
        };
        let Some(mln_runtime::Device::Metal(metal)) = crate::support::device_of(mln_runtime::BackendType::Metal) else {
            return;
        };
        // SAFETY: a single level of RGBA8, with room around the frame.
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::RGBA8Unorm,
                32,
                32,
                false,
            )
        };
        descriptor.setStorageMode(MTLStorageMode::Shared);
        let texture = metal.device().newTextureWithDescriptor(&descriptor).unwrap();
        let size = Size::new(16, 16);
        let region =
            MTLRegion { origin: MTLOrigin { x: 12, y: 10, z: 0 }, size: MTLSize { width: 16, height: 16, depth: 1 } };
        let VideoPixels::Image(mln_engine::image::ImageFrame::Pixels(image)) = rgba_frame(size).pixels else {
            unreachable!()
        };
        // SAFETY: the 16 rows of RGBA pixels cover the region and the texture
        // is in shared storage, with no other users yet.
        unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region,
                0,
                NonNull::new(image.data.as_ptr().cast_mut().cast()).unwrap(),
                16 * 4,
            );
        }
        let source = mln_mtl::MetalImage::new(&texture).unwrap();
        let region = mln_gfx::gpu::TextureRegion { x: 12, y: 10, size };
        let pixels = VideoPixels::Image(mln_engine::image::ImageFrame::texture(source, region));
        let map = video_map(Players::of(vec![VideoFrame { size, pixels, time: None }]));
        assert_quarters(&map.render(), "host texture region");
    }

    #[test]
    fn a_pixel_buffer_of_each_format_draws_in_place() {
        let size = Size::new(16, 16);
        draws_in_place(size, nv12_buffer(size), "NV12 CVPixelBuffer");
        draws_in_place(size, bgra_buffer(size), "BGRA CVPixelBuffer");
    }
}

/// Hands each video one GPU frame, and records whether a renderer refused
/// it. As a platform's player does, it answers a refusal with the same
/// picture in memory.
#[cfg(any(target_os = "macos", windows))]
#[derive(Debug, Default)]
struct OneGpuFrame {
    frame: Mutex<Option<VideoFrame>>,
    refused: Arc<Mutex<bool>>,
}

#[cfg(any(target_os = "macos", windows))]
impl VideoPlayers for OneGpuFrame {
    fn open(&self, request: OpenRequest) -> Result<Box<dyn VideoPlayer>, String> {
        let frame = self.frame.lock().take().ok_or("one video only")?;
        let in_memory = rgba_frame(frame.size);
        let frames = request.frames;
        frames.push(frame);
        let (sink, refused) = (frames.clone(), Arc::clone(&self.refused));
        frames.on_gpu_frames_refused(move || {
            *refused.lock() = true;
            sink.push(in_memory);
        });
        Ok(Box::new(Player(Arc::default())))
    }
}

/// Draws `frame`, a GPU frame of the quarters, whose quarters must keep
/// their place: from the frame itself on `importer`, which must not refuse
/// it, and on the other backends from the frame in memory that replaces it.
#[cfg(any(target_os = "macos", windows))]
#[track_caller]
fn assert_gpu_frame_draws_in_place(frame: VideoFrame, importer: mln_runtime::BackendType, what: &str) {
    let players = Arc::new(OneGpuFrame { frame: Mutex::new(Some(frame)), refused: Arc::default() });
    let map = video_map(Arc::<OneGpuFrame>::clone(&players));
    let image = map.render();
    // The session renders on the device that it makes without one.
    let device = crate::support::test_device()
        .unwrap_or_else(|| mln_runtime::Device::new(mln_runtime::DeviceOptions::default()).expect("a device"));
    let imports = device.backend() == importer;
    assert_eq!(!imports, *players.refused.lock(), "{what}: whether the backend refused the frame");
    assert_quarters(&image, what);
}

/// Frames in D3D11 textures that the frame shares through an NT handle, as
/// a Media Foundation player sends them, which the D3D12 backend imports and
/// the others refuse.
#[cfg(windows)]
mod d3d11 {
    #![expect(unsafe_code, reason = "the frames' textures are made through the windows crate's D3D11")]

    use std::os::windows::io::{FromRawHandle as _, OwnedHandle};

    use mln_engine::video::PlaneLayout;
    use mln_runtime::BackendType;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_RESOURCE_MISC_SHARED,
        D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIResource1};
    use windows::core::Interface as _;

    use super::*;

    /// A shared D3D11 texture of `format` and `size` that holds `data`,
    /// rows `pitch` bytes apart (NV12's chroma rows after its luma rows),
    /// and the NT handle that shares it.
    fn shared_texture(format: DXGI_FORMAT, size: Size, data: &[u8], pitch: usize) -> OwnedHandle {
        let (mut device, mut context) = (None, None);
        // SAFETY: the call fills the device and its context.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                Some(&raw mut context),
            )
        }
        .expect("a D3D11 device");
        let (device, context) = (device.expect("a device"), context.expect("a context"));
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.width,
            Height: size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
        };
        let initial =
            D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr().cast(), SysMemPitch: pitch as u32, SysMemSlicePitch: 0 };
        let mut texture: Option<ID3D11Texture2D> = None;
        // SAFETY: the descriptions and data outlive the calls; the handle is
        // then this function's, and the frame's once it owns it.
        unsafe {
            device
                .CreateTexture2D(&raw const desc, Some(&raw const initial), Some(&raw mut texture))
                .expect("a texture");
            let resource: IDXGIResource1 = texture.expect("a texture").cast().expect("a DXGI resource");
            let handle = resource
                .CreateSharedHandle(None, (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0, None)
                .expect("a shared handle");
            // The texture's contents are written as it's made: the frame's
            // reader has nothing to wait for once the device has its work.
            context.Flush();
            OwnedHandle::from_raw_handle(handle.0)
        }
    }

    /// The quarters in a shared NV12 texture.
    fn nv12_texture(size: Size) -> OwnedHandle {
        let pitch = size.width as usize;
        let luma = pitch * size.height as usize;
        let mut data = vec![0; luma * 3 / 2];
        for y in 0..size.height {
            for x in 0..size.width {
                data[y as usize * pitch + x as usize] = yuv(quarter(size, x, y))[0];
            }
        }
        for y in 0..size.height / 2 {
            for x in 0..size.width / 2 {
                let [_, u, v] = yuv(quarter(size, x * 2, y * 2));
                let at = luma + y as usize * pitch + x as usize * 2;
                data[at] = u;
                data[at + 1] = v;
            }
        }
        shared_texture(DXGI_FORMAT_NV12, size, &data, pitch)
    }

    /// The quarters in a shared BGRA texture.
    fn bgra_texture(size: Size) -> OwnedHandle {
        let mut data = Vec::new();
        for y in 0..size.height {
            for x in 0..size.width {
                let [r, g, b] = quarter(size, x, y);
                data.extend([b, g, r, 255]);
            }
        }
        shared_texture(DXGI_FORMAT_B8G8R8A8_UNORM, size, &data, size.width as usize * 4)
    }

    #[test]
    fn a_shared_texture_of_each_format_draws_in_place() {
        let size = Size::new(16, 16);
        let cases = [
            ("shared NV12", nv12_texture(size), PlaneLayout::Nv12, FULL_BT601),
            ("shared BGRA", bgra_texture(size), PlaneLayout::Rgba, YuvColor::default()),
        ];
        for (what, handle, layout, color) in cases {
            let pixels = VideoPixels::gpu(GpuFrame::DxgiSharedHandle { handle, layout, color });
            assert_gpu_frame_draws_in_place(VideoFrame { size, pixels, time: None }, BackendType::D3D12, what);
        }
    }
}
