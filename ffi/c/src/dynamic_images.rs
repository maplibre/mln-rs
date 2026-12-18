//! Dynamic style image and image source frame publication (`style.h`):
//! `mln_map_update_image_source_frame()` and `mln_map_update_dynamic_images()`.

use core::any::Any;
use core::ffi::c_void;
use std::sync::Arc;

use mln_engine::image::{GpuImage, ImageFrame};
use mln_gfx::gpu::{TextureFormat, TextureRegion};
use mln_style::error::ErrorKind;

use crate::callback::Registration;
use crate::error::Error;
use crate::generated::types::{
    MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE, MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE,
    MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER, MLN_GPU_IMAGE_FRAME_KIND_D3D12,
    MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE, MLN_GPU_IMAGE_FRAME_KIND_METAL, MLN_GPU_IMAGE_FRAME_KIND_OPEN_GL,
    MLN_GPU_IMAGE_FRAME_KIND_TEXTURE, MLN_GPU_IMAGE_FRAME_KIND_VULKAN, MLN_GPU_IMAGE_FRAME_KIND_WEB_GL,
    MLN_GPU_IMAGE_FRAME_KIND_WEB_GPU, MLN_GPU_SYNC_CPU_COMPLETE, MLN_GPU_SYNC_D3D12_FENCE,
    MLN_GPU_SYNC_METAL_SHARED_EVENT, MLN_GPU_SYNC_OPEN_GL_FENCE, MLN_GPU_SYNC_QUEUE_ORDER, MLN_GPU_SYNC_SYNC_FD,
    MLN_GPU_SYNC_VULKAN_TIMELINE_SEMAPHORE, mln_buffer_view, mln_completion, mln_diagnostic, mln_dynamic_image_region,
    mln_gpu_image_frame, mln_gpu_image_release, mln_gpu_sync, mln_map, mln_premultiplied_rgba8_image, mln_status,
};
use crate::map::command;
use crate::{abi, acquired_frame, handles, style, texture};

// MARK: - CPU image source frame

/// `mln_map_update_image_source_frame()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_update_image_source_frame(
    map: mln_map,
    source_id: mln_buffer_view,
    image: *const mln_premultiplied_rgba8_image,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe {
            let id = style::required_text(source_id, "source_id")?;
            let frame = ImageFrame::Pixels(style::image(image)?);
            command(map, completion, |map, reply| map.update_image_source_frame(id, frame, reply))
        }
    })
}

// MARK: - Release callback hook

/// A host's `mln_gpu_image_release`, invoked when the last reference to the
/// published [`GpuImage`] drops.
struct ReleaseHook {
    callback: unsafe extern "C" fn(*mut c_void),
    registration: Registration,
}

/// Ownership claim on a [`ReleaseHook`]; dropping it without
/// [`commit`](Self::commit) disarms the hook so a synchronous error never
/// invokes the release callback or releases `user_data`.
#[must_use = "an uncommitted ReleaseClaim disarms the release hook"]
struct ReleaseClaim(Option<Arc<ReleaseHook>>);

impl ReleaseClaim {
    fn commit(mut self) {
        self.0.take();
    }
}

impl Drop for ReleaseClaim {
    fn drop(&mut self) {
        if let Some(hook) = self.0.take() {
            hook.registration.give_back();
        }
    }
}

impl ReleaseHook {
    fn new(release: &mln_gpu_image_release) -> Result<Option<Arc<Self>>, Error> {
        match release.callback {
            None if release.release_user_data.is_some() => {
                Err(Error::invalid_argument("a disabled release callback must not retain user data"))
            }
            None if release.queue != handles::NULL => {
                Err(Error::invalid_argument("a disabled release callback must not name a queue"))
            }
            None => Ok(None),
            Some(cb) => {
                let (callback, registration) = Registration::new(
                    "mln_gpu_image_release",
                    Some(cb),
                    release.user_data,
                    release.release_user_data,
                    release.queue,
                )?;
                Ok(Some(Arc::new(Self { callback, registration })))
            }
        }
    }

    fn claim(this: &Arc<Self>) -> ReleaseClaim {
        this.registration.accept();
        ReleaseClaim(Some(Arc::clone(this)))
    }
}

impl Drop for ReleaseHook {
    fn drop(&mut self) {
        if self.registration.owned() {
            let callback = self.callback;
            self.registration.deliver(move |user_data| {
                // SAFETY: the host's release callback, called once when the
                // published texture is free.
                unsafe { callback(user_data.get()) };
            });
        }
    }
}

/// Combines an optional release hook and an optional extra owner into a single
/// `Arc<dyn Any + Send + Sync>` token kept alive for the frame's lifetime.
#[cfg_attr(
    not(any(
        backend_metal,
        backend_vulkan,
        backend_d3d12,
        backend_gl,
        all(target_family = "wasm", any(feature = "gl", feature = "webgpu")),
        target_os = "android",
    )),
    expect(dead_code, reason = "only used when at least one GPU dynamic image backend is compiled in")
)]
fn combine_owner(
    hook: Option<Arc<ReleaseHook>>,
    extra: Option<Arc<dyn Any + Send + Sync>>,
) -> Option<Arc<dyn Any + Send + Sync>> {
    match (hook, extra) {
        (None, None) => None,
        (Some(hook), None) => Some(hook),
        (None, Some(extra)) => Some(extra),
        (Some(hook), Some(extra)) => Some(Arc::new((hook, extra))),
    }
}

// MARK: - Sync & region validation

fn unsupported_sync(field: &str) -> Error {
    Error::new(ErrorKind::Unsupported, format!("{field} kind is not supported for this frame kind"))
}

fn parse_sync(sync: &mln_gpu_sync, name: &str) -> Result<Option<mln_gpu_sync>, Error> {
    if sync.size == 0 && sync.kind == 0 && sync.handle == 0 && sync.value == 0 {
        return Ok(None);
    }
    if sync.size != 0 && sync.size != size_of::<mln_gpu_sync>() as u32 {
        return Err(Error::invalid_argument(format!("{name}.size is invalid")));
    }
    match sync.kind {
        MLN_GPU_SYNC_CPU_COMPLETE => Ok(None),
        MLN_GPU_SYNC_QUEUE_ORDER => Ok(Some(*sync)),
        MLN_GPU_SYNC_OPEN_GL_FENCE
        | MLN_GPU_SYNC_VULKAN_TIMELINE_SEMAPHORE
        | MLN_GPU_SYNC_METAL_SHARED_EVENT
        | MLN_GPU_SYNC_D3D12_FENCE => {
            if sync.handle == 0 {
                return Err(Error::invalid_argument(format!("{name}.handle must not be 0")));
            }
            Ok(Some(*sync))
        }
        MLN_GPU_SYNC_SYNC_FD => {
            if acquired_frame::sync_file_descriptor(sync.handle)?.is_none() {
                Ok(None)
            } else {
                Ok(Some(*sync))
            }
        }
        _ => Err(Error::invalid_argument(format!("{name}.kind is invalid"))),
    }
}

struct PlacedRegions {
    style_images: Vec<(String, TextureRegion)>,
    image_sources: Vec<(String, TextureRegion)>,
}

/// Validates `regions` against a texture of `size` and checks for duplicate
/// `(target, id)` entries.
///
/// # Safety
/// `regions` points to `region_count` readable entries with valid `id` views
/// when `region_count` is nonzero.
unsafe fn parse_regions(
    regions: *const mln_dynamic_image_region,
    region_count: usize,
    size: mln_gfx::Size,
) -> Result<PlacedRegions, Error> {
    if region_count == 0 {
        return Err(Error::invalid_argument("regions must not be empty"));
    }
    if regions.is_null() {
        return Err(Error::invalid_argument("regions must not be null when region_count is nonzero"));
    }
    // SAFETY: caller's contract.
    let regions = unsafe { core::slice::from_raw_parts(regions, region_count) };
    let mut style_images = Vec::new();
    let mut image_sources = Vec::new();
    let mut seen_style = mln_style::hash::HashSet::default();
    let mut seen_source = mln_style::hash::HashSet::default();
    for region in regions {
        // SAFETY: caller's contract on each region's `id`.
        let id = unsafe { style::required_text(region.id, "id") }?;
        let rect = TextureRegion { x: region.x, y: region.y, size: mln_gfx::Size::new(region.width, region.height) };
        rect.bytes_per_row(size, TextureFormat::Rgba8Unorm).map_err(|e| Error::invalid_argument(e.to_string()))?;
        match region.kind {
            MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE => {
                if !seen_style.insert(id.clone()) {
                    return Err(Error::invalid_argument(format!("regions name style image {id} twice")));
                }
                style_images.push((id, rect));
            }
            MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE => {
                if !seen_source.insert(id.clone()) {
                    return Err(Error::invalid_argument(format!("regions name image source {id} twice")));
                }
                image_sources.push((id, rect));
            }
            _ => return Err(Error::invalid_argument("mln_dynamic_image_region.kind is invalid")),
        }
    }
    Ok(PlacedRegions { style_images, image_sources })
}

// MARK: - Prepared GPU image submission

/// A validated GPU image ready to be submitted in `command(...)`.
///
/// Ownership of `release_sync`, `on_release`, and one-shot sync objects
/// (`SYNC_FD`, `OPEN_GL_FENCE`) is only committed when `map.update_dynamic_frames`
/// accepts the command; a synchronous failure disarms everything without
/// signaling, invoking callbacks, or closing caller-owned handles.
struct PreparedGpuImage {
    source: GpuImage,
    release_hook: Option<Arc<ReleaseHook>>,
    disarm: Box<dyn FnOnce(&GpuImage)>,
}

/// Submits a prepared GPU image atomically for its style images and image
/// sources.
///
/// # Safety
/// `completion` is null or valid for the header's use of it.
unsafe fn submit_prepared(
    map: mln_map,
    completion: *const mln_completion,
    placed: PlacedRegions,
    build: impl FnOnce() -> PreparedGpuImage,
) -> Result<(), Error> {
    // SAFETY: caller's contract on `completion`.
    unsafe {
        command(map, completion, |map, reply| {
            // Build inside `command`'s closure only after `map` and `completion`
            // have been validated, so invalid handles/completions never touch
            // caller-owned sync fds, GL fences, or GPU release objects.
            let PreparedGpuImage { source, release_hook, disarm } = build();
            let claim = release_hook.as_ref().map(ReleaseHook::claim);
            let style_frames = placed
                .style_images
                .into_iter()
                .map(|(id, region)| (id, ImageFrame::texture(source.clone(), region)))
                .collect();
            let source_frames = placed
                .image_sources
                .into_iter()
                .map(|(id, region)| (id, ImageFrame::texture(source.clone(), region)))
                .collect();
            let result = map.update_dynamic_frames(style_frames, source_frames, reply);
            if result.is_ok() {
                if let Some(claim) = claim {
                    claim.commit();
                }
            } else {
                disarm(&source);
                // `claim` drops uncommitted here, disarming `release_hook`
                // before `source` drops.
            }
            result
        })
    }
}

// MARK: - Backend builders

/// Common submission parameters forwarded from `mln_map_update_dynamic_images`
/// into each backend-specific frame builder.
struct SubmitCtx {
    map: mln_map,
    completion: *const mln_completion,
    regions: *const mln_dynamic_image_region,
    region_count: usize,
    ready: Option<mln_gpu_sync>,
    release: Option<mln_gpu_sync>,
    release_hook: Option<Arc<ReleaseHook>>,
    extra_owner: Option<Arc<dyn Any + Send + Sync>>,
}

#[cfg(backend_metal)]
struct MetalSyncs {
    ready: Option<(&'static objc2::runtime::ProtocolObject<dyn mln_mtl::objc2_metal::MTLEvent>, u64)>,
    release: Option<(&'static objc2::runtime::ProtocolObject<dyn mln_mtl::objc2_metal::MTLSharedEvent>, u64)>,
}

#[cfg(backend_metal)]
unsafe fn check_metal_syncs(ready: Option<mln_gpu_sync>, release: Option<mln_gpu_sync>) -> Result<MetalSyncs, Error> {
    use mln_mtl::objc2_metal::{MTLEvent, MTLSharedEvent};
    use objc2::runtime::ProtocolObject;

    let ready_event = match ready {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_QUEUE_ORDER => None,
        Some(s) if s.kind == MLN_GPU_SYNC_METAL_SHARED_EVENT => {
            // SAFETY: caller's contract on `ready_sync.handle` (`MTLSharedEvent` / `MTLEvent`).
            let event = unsafe { (s.handle as usize as *const ProtocolObject<dyn MTLEvent>).as_ref() }
                .ok_or_else(|| Error::invalid_argument("ready_sync.handle must not be null"))?;
            Some((event, s.value))
        }
        Some(_) => return Err(unsupported_sync("ready_sync")),
    };
    let release_event = match release {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_METAL_SHARED_EVENT => {
            // SAFETY: caller's contract on `release_sync.handle` (`MTLSharedEvent`).
            let event = unsafe { (s.handle as usize as *const ProtocolObject<dyn MTLSharedEvent>).as_ref() }
                .ok_or_else(|| Error::invalid_argument("release_sync.handle must not be null"))?;
            Some((event, s.value))
        }
        Some(_) => return Err(unsupported_sync("release_sync")),
    };
    Ok(MetalSyncs { ready: ready_event, release: release_event })
}

#[cfg(backend_metal)]
unsafe fn submit_metal_texture(
    ctx: SubmitCtx,
    texture_ptr: *const objc2::runtime::ProtocolObject<dyn mln_mtl::objc2_metal::MTLTexture>,
) -> Result<(), Error> {
    use mln_mtl::objc2_metal::MTLTexture as _;

    // SAFETY: caller's contract on the Metal texture and optional sync events.
    let texture = unsafe { texture_ptr.as_ref() }.ok_or_else(|| Error::invalid_argument("missing Metal texture"))?;
    let size = mln_gfx::Size::new(texture.width() as u32, texture.height() as u32);
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, size) }?;
    // SAFETY: caller's contract on `ready_sync` and `release_sync`.
    let syncs = unsafe { check_metal_syncs(ctx.ready, ctx.release) }?;
    let mut image = mln_mtl::MetalImage::new(texture)?;
    if let Some((event, value)) = syncs.ready {
        image.wait_for(event, value);
    }
    let SubmitCtx { map, completion, release_hook, extra_owner, .. } = ctx;
    // SAFETY: caller's contract on `completion`.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            if let Some((event, value)) = syncs.release {
                image.signal_release(event, value);
            }
            if let Some(owner) = combine_owner(release_hook.clone(), extra_owner) {
                image = image.with_owner(owner);
            }
            PreparedGpuImage {
                source: GpuImage::new(image),
                release_hook,
                disarm: Box::new(|src| {
                    if let Some(metal) = src.downcast_ref::<mln_mtl::MetalImage>() {
                        metal.cancel_release();
                    }
                }),
            }
        })
    }
}

#[cfg(backend_metal)]
unsafe fn submit_io_surface(ctx: SubmitCtx, surface_ptr: *const c_void) -> Result<(), Error> {
    use mln_mtl::objc2_io_surface::IOSurfaceRef;

    // SAFETY: caller's contract on `IOSurfaceRef`.
    let surface = unsafe { surface_ptr.cast::<IOSurfaceRef>().as_ref() }
        .ok_or_else(|| Error::invalid_argument("missing IOSurface"))?;
    let mut image = mln_mtl::IoSurfaceImage::new(surface)?;
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, image.size()) }?;
    // SAFETY: caller's contract on `ready_sync` and `release_sync`.
    let syncs = unsafe { check_metal_syncs(ctx.ready, ctx.release) }?;
    if let Some((event, value)) = syncs.ready {
        image.wait_for(event, value);
    }
    let SubmitCtx { map, completion, release_hook, .. } = ctx;
    // SAFETY: caller's contract on `completion`.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            if let Some((event, value)) = syncs.release {
                image.signal_release(event, value);
            }
            if let Some(owner) = combine_owner(release_hook.clone(), None) {
                image = image.with_owner(owner);
            }
            PreparedGpuImage {
                source: GpuImage::new(image),
                release_hook,
                disarm: Box::new(|src| {
                    if let Some(surface) = src.downcast_ref::<mln_mtl::IoSurfaceImage>() {
                        surface.cancel_release();
                    }
                }),
            }
        })
    }
}

#[cfg(backend_vulkan)]
enum VulkanReadySpec {
    Timeline(mln_vulkan::ash::vk::Semaphore, u64),
    #[cfg(unix)]
    SyncFd(i32),
}

#[cfg(backend_vulkan)]
struct VulkanSyncs {
    ready: Option<VulkanReadySpec>,
    release: Option<(mln_vulkan::ash::vk::Semaphore, u64)>,
}

#[cfg(backend_vulkan)]
fn check_vulkan_syncs(ready: Option<mln_gpu_sync>, release: Option<mln_gpu_sync>) -> Result<VulkanSyncs, Error> {
    use mln_vulkan::ash::vk::{self, Handle as _};

    let ready_spec = match ready {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_QUEUE_ORDER => None,
        Some(s) if s.kind == MLN_GPU_SYNC_VULKAN_TIMELINE_SEMAPHORE => {
            Some(VulkanReadySpec::Timeline(vk::Semaphore::from_raw(s.handle), s.value))
        }
        #[cfg(unix)]
        Some(s) if s.kind == MLN_GPU_SYNC_SYNC_FD => {
            let fd = acquired_frame::sync_file_descriptor(s.handle)?;
            fd.map(VulkanReadySpec::SyncFd)
        }
        Some(_) => return Err(unsupported_sync("ready_sync")),
    };
    let release_spec = match release {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_VULKAN_TIMELINE_SEMAPHORE => {
            Some((vk::Semaphore::from_raw(s.handle), s.value))
        }
        Some(_) => return Err(unsupported_sync("release_sync")),
    };
    Ok(VulkanSyncs { ready: ready_spec, release: release_spec })
}

#[cfg(backend_vulkan)]
unsafe fn submit_vulkan_image(
    ctx: SubmitCtx,
    device: mln_vulkan::Device,
    vk_image: mln_vulkan::ash::vk::Image,
    size: mln_gfx::Size,
    layout: mln_vulkan::ash::vk::ImageLayout,
) -> Result<(), Error> {
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, size) }?;
    let syncs = check_vulkan_syncs(ctx.ready, ctx.release)?;
    let SubmitCtx { map, completion, release_hook, extra_owner, .. } = ctx;
    // SAFETY: caller's contract on `completion`, the Vulkan image handle, and
    // sync objects (handed over on success).
    unsafe {
        submit_prepared(map, completion, placed, move || {
            let owner = combine_owner(release_hook.clone(), extra_owner).unwrap_or_else(|| Arc::new(()));
            let mut image = mln_vulkan::VulkanImage::new(&device, vk_image, size, owner).with_layout(layout);
            match syncs.ready {
                None => {}
                Some(VulkanReadySpec::Timeline(sem, value)) => {
                    image.wait_semaphore(sem, Some(value));
                }
                #[cfg(unix)]
                Some(VulkanReadySpec::SyncFd(fd)) => {
                    use std::os::fd::FromRawFd as _;
                    image.wait_sync_fd(std::os::fd::OwnedFd::from_raw_fd(fd));
                }
            }
            if let Some((sem, value)) = syncs.release {
                image.signal_release(&device, sem, value);
            }
            PreparedGpuImage {
                source: GpuImage::new(image),
                release_hook,
                disarm: Box::new(|src| {
                    if let Some(vk) = src.downcast_ref::<mln_vulkan::VulkanImage>() {
                        vk.cancel_release();
                        #[cfg(unix)]
                        if let Some(fd) = vk.take_ready_sync_fd() {
                            use std::os::fd::IntoRawFd as _;
                            // Return ownership of the fd to the caller without closing it.
                            let _ = fd.into_raw_fd();
                        }
                    }
                }),
            }
        })
    }
}

#[cfg(backend_d3d12)]
use mln_d3d12::windows::Win32::Foundation::HANDLE as D3d12Handle;
#[cfg(backend_d3d12)]
use mln_d3d12::windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_STATES, ID3D12Device, ID3D12Fence, ID3D12Resource,
};
#[cfg(backend_d3d12)]
use mln_d3d12::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;

#[cfg(backend_d3d12)]
unsafe fn open_d3d12_fence(device: &ID3D12Device, handle: u64, field: &str) -> Result<ID3D12Fence, Error> {
    let mut fence: Option<ID3D12Fence> = None;
    // SAFETY: caller's contract on the shared NT handle to an `ID3D12Fence`.
    unsafe { device.OpenSharedHandle(D3d12Handle(handle as usize as *mut c_void), &raw mut fence) }
        .map_err(|e| Error::invalid_argument(format!("{field} could not open D3D12 shared fence handle: {e}")))?;
    fence.ok_or_else(|| Error::invalid_argument(format!("{field} did not resolve to an ID3D12Fence")))
}

#[cfg(backend_d3d12)]
unsafe fn submit_d3d12_resource(
    ctx: SubmitCtx,
    resource: ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
) -> Result<(), Error> {
    // SAFETY: `resource` is a valid retained `ID3D12Resource`.
    let desc = unsafe { resource.GetDesc() };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
        || desc.SampleDesc.Count != 1
    {
        return Err(Error::invalid_argument("expected a single-sample 2D DXGI_FORMAT_R8G8B8A8_UNORM ID3D12Resource"));
    }
    let width = u32::try_from(desc.Width).map_err(|_| Error::invalid_argument("D3D12 resource width overflows u32"))?;
    let size = mln_gfx::Size::new(width, desc.Height);
    if size.is_empty() {
        return Err(Error::invalid_argument("D3D12 resource dimensions must be positive"));
    }
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, size) }?;
    let need_device = ctx.ready.is_some_and(|s| s.kind == MLN_GPU_SYNC_D3D12_FENCE)
        || ctx.release.is_some_and(|s| s.kind == MLN_GPU_SYNC_D3D12_FENCE);
    let device = if need_device {
        let mut dev: Option<ID3D12Device> = None;
        // SAFETY: `resource` is valid.
        unsafe { resource.GetDevice(&raw mut dev) }
            .map_err(|e| Error::failed(format!("reading ID3D12Device from resource failed: {e}")))?;
        Some(dev.ok_or_else(|| Error::failed("ID3D12Resource returned no ID3D12Device"))?)
    } else {
        None
    };
    let ready_fence = match ctx.ready {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_QUEUE_ORDER => None,
        Some(s) if s.kind == MLN_GPU_SYNC_D3D12_FENCE => {
            let dev = device.as_ref().ok_or_else(|| Error::failed("missing ID3D12Device"))?;
            // SAFETY: caller's contract on `ready_sync.handle`.
            Some((unsafe { open_d3d12_fence(dev, s.handle, "ready_sync") }?, s.value))
        }
        Some(_) => return Err(unsupported_sync("ready_sync")),
    };
    let release_fence = match ctx.release {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_D3D12_FENCE => {
            let dev = device.as_ref().ok_or_else(|| Error::failed("missing ID3D12Device"))?;
            // SAFETY: caller's contract on `release_sync.handle`.
            Some((unsafe { open_d3d12_fence(dev, s.handle, "release_sync") }?, s.value))
        }
        Some(_) => return Err(unsupported_sync("release_sync")),
    };
    let SubmitCtx { map, completion, release_hook, extra_owner, .. } = ctx;
    // SAFETY: caller's contract on `completion` and validated single-sample 2D RGBA8 resource.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            let mut image = mln_d3d12::D3d12Image::new(resource).with_state(state);
            if let Some((fence, value)) = ready_fence {
                image.wait_for(fence, value);
            }
            if let Some((fence, value)) = release_fence {
                image.signal_release(fence, value);
            }
            if let Some(owner) = combine_owner(release_hook.clone(), extra_owner) {
                image = image.with_owner(owner);
            }
            PreparedGpuImage {
                source: GpuImage::new(image),
                release_hook,
                disarm: Box::new(|src| {
                    if let Some(d3d) = src.downcast_ref::<mln_d3d12::D3d12Image>() {
                        d3d.cancel_release();
                    }
                }),
            }
        })
    }
}

#[cfg(backend_gl)]
unsafe fn submit_open_gl_texture(
    ctx: SubmitCtx,
    tex_name: std::num::NonZeroU32,
    size: mln_gfx::Size,
    gl_device: Option<mln_gl::Device>,
) -> Result<(), Error> {
    if ctx.release.is_some() {
        return Err(unsupported_sync("release_sync"));
    }
    let ready_fence = match ctx.ready {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_QUEUE_ORDER => None,
        Some(s) if s.kind == MLN_GPU_SYNC_OPEN_GL_FENCE => Some(s.handle as usize as *mut c_void),
        Some(_) => return Err(unsupported_sync("ready_sync")),
    };
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, size) }?;
    let SubmitCtx { map, completion, release_hook, extra_owner, .. } = ctx;
    // SAFETY: caller's contract on `completion`, texture name, and optional `GLsync`.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            let mut image = mln_gl::GlImage::new(tex_name, size);
            if let Some(fence_ptr) = ready_fence {
                let fence = mln_gl::glow::NativeFence(fence_ptr.cast());
                image.wait_fence(fence, gl_device.as_ref());
            }
            if let Some(owner) = combine_owner(release_hook.clone(), extra_owner) {
                image = image.with_owner(owner);
            }
            PreparedGpuImage {
                source: GpuImage::new(image),
                release_hook,
                disarm: Box::new(|src| {
                    if let Some(gl) = src.downcast_ref::<mln_gl::GlImage>() {
                        gl.cancel_ready_fence();
                    }
                }),
            }
        })
    }
}

#[cfg(all(target_family = "wasm", feature = "gl"))]
unsafe fn submit_web_gl_texture(ctx: SubmitCtx, texture: mln_gl::WebTexture, size: mln_gfx::Size) -> Result<(), Error> {
    if ctx.release.is_some() {
        return Err(unsupported_sync("release_sync"));
    }
    if ctx.ready.is_some_and(|s| s.kind != MLN_GPU_SYNC_QUEUE_ORDER) {
        return Err(unsupported_sync("ready_sync"));
    }
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, size) }?;
    let SubmitCtx { map, completion, release_hook, extra_owner, .. } = ctx;
    // SAFETY: caller's contract on `completion`.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            let mut image = mln_gl::GlImage::new(texture, size);
            if let Some(owner) = combine_owner(release_hook.clone(), extra_owner) {
                image = image.with_owner(owner);
            }
            PreparedGpuImage { source: GpuImage::new(image), release_hook, disarm: Box::new(|_| {}) }
        })
    }
}

#[cfg(all(target_family = "wasm", feature = "webgpu"))]
unsafe fn submit_web_gpu_texture(
    ctx: SubmitCtx,
    device: &mln_webgpu::Device,
    texture_js: &wasm_bindgen::JsValue,
) -> Result<(), Error> {
    if ctx.release.is_some() {
        return Err(unsupported_sync("release_sync"));
    }
    if ctx.ready.is_some_and(|s| s.kind != MLN_GPU_SYNC_QUEUE_ORDER) {
        return Err(unsupported_sync("ready_sync"));
    }
    let mut image = mln_webgpu::WebGpuImage::new(device, texture_js)?;
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, image.size()) }?;
    let SubmitCtx { map, completion, release_hook, extra_owner, .. } = ctx;
    // SAFETY: caller's contract on `completion`.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            if let Some(owner) = combine_owner(release_hook.clone(), extra_owner) {
                image = image.with_owner(owner);
            }
            PreparedGpuImage { source: GpuImage::new(image), release_hook, disarm: Box::new(|_| {}) }
        })
    }
}

#[cfg(target_os = "android")]
mod ahb {
    use core::ffi::c_void;
    use core::ptr::NonNull;
    use std::sync::OnceLock;

    use crate::error::Error;

    /// `AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM`.
    const FORMAT_R8G8B8A8_UNORM: u32 = 1;

    #[repr(C)]
    #[derive(Default)]
    struct Desc {
        width: u32,
        height: u32,
        layers: u32,
        format: u32,
        usage: u64,
        stride: u32,
        rfu0: u32,
        rfu1: u64,
    }

    type Acquire = unsafe extern "C" fn(*mut c_void);
    type Release = unsafe extern "C" fn(*mut c_void);
    type Describe = unsafe extern "C" fn(*const c_void, *mut Desc);

    struct Functions {
        acquire: Acquire,
        release: Release,
        describe: Describe,
    }

    fn functions() -> Option<&'static Functions> {
        static FUNCTIONS: OnceLock<Option<Functions>> = OnceLock::new();
        FUNCTIONS
            .get_or_init(|| {
                // SAFETY: libnativewindow is a system library on Android API 26+.
                unsafe {
                    let lib = libc::dlopen(c"libnativewindow.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
                    if lib.is_null() {
                        return None;
                    }
                    let acquire = libc::dlsym(lib, c"AHardwareBuffer_acquire".as_ptr());
                    let release = libc::dlsym(lib, c"AHardwareBuffer_release".as_ptr());
                    let describe = libc::dlsym(lib, c"AHardwareBuffer_describe".as_ptr());
                    if acquire.is_null() || release.is_null() || describe.is_null() {
                        return None;
                    }
                    Some(Functions {
                        acquire: core::mem::transmute::<*mut c_void, Acquire>(acquire),
                        release: core::mem::transmute::<*mut c_void, Release>(release),
                        describe: core::mem::transmute::<*mut c_void, Describe>(describe),
                    })
                }
            })
            .as_ref()
    }

    /// RAII guard holding one `AHardwareBuffer_acquire` reference.
    pub(super) struct Guard {
        buffer: NonNull<c_void>,
        release: Release,
    }

    // SAFETY: `AHardwareBuffer_release` may be called on any thread.
    unsafe impl Send for Guard {}
    // SAFETY: `Guard` never mutates through the pointer.
    unsafe impl Sync for Guard {}

    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: `acquire` retained this reference.
            unsafe { (self.release)(self.buffer.as_ptr()) };
        }
    }

    /// Validates an `AHardwareBuffer*`, acquires a reference to it, and returns
    /// `(size, guard)`.
    ///
    /// # Safety
    /// `buffer` is a live `AHardwareBuffer*`.
    pub(super) unsafe fn acquire(buffer: NonNull<c_void>) -> Result<(mln_gfx::Size, Guard), Error> {
        let fns = functions().ok_or_else(|| {
            Error::new(mln_style::error::ErrorKind::Unsupported, "Android hardware buffers need API level 26 or later")
        })?;
        let mut desc = Desc::default();
        // SAFETY: `buffer` is a live `AHardwareBuffer*` by caller's contract.
        unsafe { (fns.describe)(buffer.as_ptr(), &raw mut desc) };
        if desc.format != FORMAT_R8G8B8A8_UNORM {
            return Err(Error::invalid_argument("expected an AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM AHardwareBuffer"));
        }
        let size = mln_gfx::Size::new(desc.width, desc.height);
        if size.is_empty() {
            return Err(Error::invalid_argument("AHardwareBuffer dimensions must be positive"));
        }
        // SAFETY: as above.
        unsafe { (fns.acquire)(buffer.as_ptr()) };
        Ok((size, Guard { buffer, release: fns.release }))
    }
}

#[cfg(target_os = "android")]
unsafe fn submit_android_hardware_buffer(ctx: SubmitCtx, buffer_ptr: *mut c_void) -> Result<(), Error> {
    use core::ptr::NonNull;
    use std::os::fd::{FromRawFd as _, IntoRawFd as _, OwnedFd};

    if ctx.release.is_some() {
        return Err(unsupported_sync("release_sync"));
    }
    let sync_fd = match ctx.ready {
        None => None,
        Some(s) if s.kind == MLN_GPU_SYNC_SYNC_FD => acquired_frame::sync_file_descriptor(s.handle)?,
        Some(_) => return Err(unsupported_sync("ready_sync")),
    };
    let buffer = NonNull::new(buffer_ptr).ok_or_else(|| Error::invalid_argument("missing AHardwareBuffer"))?;
    // SAFETY: caller's contract on the live `AHardwareBuffer*`.
    let (size, guard) = unsafe { ahb::acquire(buffer) }?;
    // SAFETY: caller's contract on `regions`.
    let placed = unsafe { parse_regions(ctx.regions, ctx.region_count, size) }?;
    let SubmitCtx { map, completion, release_hook, .. } = ctx;
    // SAFETY: caller's contract on `completion` and sync fd handed over on success.
    unsafe {
        submit_prepared(map, completion, placed, move || {
            let guard_arc: Arc<dyn Any + Send + Sync> = Arc::new(guard);
            let owner = combine_owner(release_hook.clone(), Some(guard_arc)).unwrap_or_else(|| Arc::new(()));
            let mut image = mln_gfx::gpu::AndroidHardwareBufferImage::new(buffer.as_ptr() as usize, size, owner);
            if let Some(fd) = sync_fd {
                image = image.with_sync_fd(OwnedFd::from_raw_fd(fd));
            }
            PreparedGpuImage {
                source: GpuImage::new(image),
                release_hook,
                disarm: Box::new(|src| {
                    if let Some(ahb) = src.downcast_ref::<mln_gfx::gpu::AndroidHardwareBufferImage>()
                        && let Some(fd) = ahb.take_sync_fd()
                    {
                        let _ = fd.into_raw_fd();
                    }
                }),
            }
        })
    }
}

// MARK: - C export

/// `mln_map_update_dynamic_images()`.
///
/// # Safety
///
/// All views, regions, and native handles follow the contract of
/// `mln_map_update_dynamic_images`.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_update_dynamic_images(
    map: mln_map,
    frame: *const mln_gpu_image_frame,
    regions: *const mln_dynamic_image_region,
    region_count: usize,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: caller's contract on `frame`.
        let f = unsafe { abi::read_sized(frame) }?;
        let ready = parse_sync(&f.ready_sync, "mln_gpu_image_frame.ready_sync")?;
        let release = parse_sync(&f.release_sync, "mln_gpu_image_frame.release_sync")?;
        let release_hook = ReleaseHook::new(&f.on_release)?;
        let ctx = SubmitCtx { map, completion, regions, region_count, ready, release, release_hook, extra_owner: None };

        match f.kind {
            MLN_GPU_IMAGE_FRAME_KIND_TEXTURE => {
                // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_TEXTURE`.
                let handle = unsafe { f.data.texture.texture };
                let obj = texture::resolve(handle)?;
                let cloned = Arc::clone(&obj);
                let ctx = SubmitCtx { extra_owner: Some(cloned), ..ctx };
                match &obj.inner {
                    #[cfg(backend_metal)]
                    texture::GpuTextureInner::Metal { image, .. } => {
                        let texture_ptr = core::ptr::from_ref(image.texture());
                        // SAFETY: `obj` keeps the Metal texture alive.
                        unsafe { submit_metal_texture(ctx, texture_ptr) }
                    }
                    #[cfg(backend_vulkan)]
                    texture::GpuTextureInner::Vulkan(allocated) => {
                        // SAFETY: `obj` keeps the Vulkan image alive.
                        unsafe {
                            submit_vulkan_image(
                                ctx,
                                allocated.device().clone(),
                                allocated.image(),
                                allocated.size(),
                                allocated.layout(),
                            )
                        }
                    }
                    #[cfg(backend_d3d12)]
                    texture::GpuTextureInner::D3d12(allocated) => {
                        // SAFETY: `obj` keeps the D3D12 resource alive.
                        unsafe { submit_d3d12_resource(ctx, allocated.resource().clone(), allocated.state()) }
                    }
                    #[cfg(backend_gl)]
                    texture::GpuTextureInner::Gl(allocated) => {
                        // SAFETY: `obj` keeps the GL texture alive.
                        unsafe {
                            submit_open_gl_texture(
                                ctx,
                                allocated.texture(),
                                allocated.size(),
                                Some(allocated.device().clone()),
                            )
                        }
                    }
                    #[cfg(all(target_family = "wasm", feature = "gl"))]
                    texture::GpuTextureInner::WebGl { texture, .. } => {
                        // SAFETY: `obj` keeps the WebGLTexture alive.
                        unsafe { submit_web_gl_texture(ctx, texture.texture().clone(), texture.size()) }
                    }
                    #[cfg(all(target_family = "wasm", feature = "webgpu"))]
                    texture::GpuTextureInner::WebGpu { device, image, .. } => {
                        let tex_js = image.texture();
                        // SAFETY: `obj` keeps the GPUTexture alive.
                        unsafe { submit_web_gpu_texture(ctx, device, &tex_js) }
                    }
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_METAL => {
                #[cfg(backend_metal)]
                {
                    use mln_mtl::objc2::runtime::ProtocolObject;
                    use mln_mtl::objc2_metal::MTLTexture;

                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_METAL`.
                    let metal = unsafe { f.data.metal };
                    // SAFETY: caller's contract on the Metal texture and events.
                    unsafe { submit_metal_texture(ctx, metal.texture.cast::<ProtocolObject<dyn MTLTexture>>()) }
                }
                #[cfg(not(backend_metal))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("Metal dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_VULKAN => {
                #[cfg(backend_vulkan)]
                {
                    use mln_vulkan::ash::vk::{self, Handle as _};

                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_VULKAN`.
                    let vulkan = unsafe { f.data.vulkan };
                    let device = crate::gpu_device::get(vulkan.device)?;
                    let ::mln_runtime::Device::Vulkan(vk_device) = device else {
                        return Err(Error::invalid_argument(
                            "mln_vulkan_image_frame.device must be a Vulkan mln_gpu_device",
                        ));
                    };
                    if vulkan.image == 0 {
                        return Err(Error::invalid_argument("mln_vulkan_image_frame.image must not be 0"));
                    }
                    let size = mln_gfx::Size::new(vulkan.width, vulkan.height);
                    if size.is_empty() {
                        return Err(Error::invalid_argument("mln_vulkan_image_frame dimensions must be positive"));
                    }
                    let layout = if vulkan.layout == 0 {
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL
                    } else {
                        vk::ImageLayout::from_raw(vulkan.layout as i32)
                    };
                    // SAFETY: caller's contract on the Vulkan image handle.
                    unsafe { submit_vulkan_image(ctx, vk_device, vk::Image::from_raw(vulkan.image), size, layout) }
                }
                #[cfg(not(backend_vulkan))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("Vulkan dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_D3D12 => {
                #[cfg(backend_d3d12)]
                {
                    use mln_d3d12::windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATES, ID3D12Resource};
                    use mln_d3d12::windows::core::{IUnknown, Interface as _};

                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_D3D12`.
                    let d3d12 = unsafe { f.data.d3d12 };
                    if d3d12.resource.is_null() {
                        return Err(Error::invalid_argument("mln_d3d12_image_frame.resource must not be null"));
                    }
                    // SAFETY: caller's contract on the live `ID3D12Resource`.
                    let resource = unsafe { IUnknown::from_raw_borrowed(&d3d12.resource) }
                        .and_then(|u| u.cast::<ID3D12Resource>().ok())
                        .ok_or_else(|| {
                            Error::invalid_argument("mln_d3d12_image_frame.resource is no ID3D12Resource")
                        })?;
                    // SAFETY: caller's contract on `regions` and `completion`.
                    unsafe { submit_d3d12_resource(ctx, resource, D3D12_RESOURCE_STATES(d3d12.state as i32)) }
                }
                #[cfg(not(backend_d3d12))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("D3D12 dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_OPEN_GL => {
                #[cfg(backend_gl)]
                {
                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_OPEN_GL`.
                    let gl = unsafe { f.data.open_gl };
                    let tex_name = std::num::NonZeroU32::new(gl.texture)
                        .ok_or_else(|| Error::invalid_argument("mln_open_gl_image_frame.texture must not be 0"))?;
                    let size = mln_gfx::Size::new(gl.width, gl.height);
                    if size.is_empty() {
                        return Err(Error::invalid_argument("mln_open_gl_image_frame dimensions must be positive"));
                    }
                    let gl_device = match crate::gpu_device::resolve(gl.device)? {
                        None => None,
                        Some(::mln_runtime::Device::Gl(dev)) => Some(dev),
                        Some(_) => {
                            return Err(Error::invalid_argument(
                                "mln_open_gl_image_frame.device must be an OpenGL mln_gpu_device",
                            ));
                        }
                    };
                    // SAFETY: caller's contract on the OpenGL texture name.
                    unsafe { submit_open_gl_texture(ctx, tex_name, size, gl_device) }
                }
                #[cfg(not(backend_gl))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("OpenGL dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_WEB_GL => {
                #[cfg(all(target_family = "wasm", feature = "gl"))]
                {
                    use wasm_bindgen::JsCast as _;

                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_WEB_GL`.
                    let web_gl = unsafe { f.data.web_gl };
                    let size = mln_gfx::Size::new(web_gl.width, web_gl.height);
                    if size.is_empty() {
                        return Err(Error::invalid_argument("WebGL texture dimensions must be positive"));
                    }
                    let texture = crate::web::required(web_gl.texture, "texture")?
                        .dyn_into::<web_sys::WebGlTexture>()
                        .map_err(|_| Error::invalid_argument("expected a WebGLTexture"))?;
                    // SAFETY: caller's contract on `regions` and `completion`.
                    unsafe { submit_web_gl_texture(ctx, mln_gl::WebTexture::new(texture), size) }
                }
                #[cfg(not(all(target_family = "wasm", feature = "gl")))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("WebGL dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_WEB_GPU => {
                #[cfg(all(target_family = "wasm", feature = "webgpu"))]
                {
                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_WEB_GPU`.
                    let web_gpu = unsafe { f.data.web_gpu };
                    let device = crate::gpu_device::get(web_gpu.device)?;
                    let ::mln_runtime::Device::WebGpu(dev) = device else {
                        return Err(Error::invalid_argument(
                            "mln_web_gpu_image_frame.device must be a WebGPU mln_gpu_device",
                        ));
                    };
                    let texture = crate::web::required(web_gpu.texture, "texture")?;
                    // SAFETY: caller's contract on `regions` and `completion`.
                    unsafe { submit_web_gpu_texture(ctx, &dev, &texture) }
                }
                #[cfg(not(all(target_family = "wasm", feature = "webgpu")))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("WebGPU dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER => {
                #[cfg(target_os = "android")]
                {
                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER`.
                    let ahb = unsafe { f.data.android_hardware_buffer };
                    // SAFETY: caller's contract on the `AHardwareBuffer*`.
                    unsafe { submit_android_hardware_buffer(ctx, ahb.buffer) }
                }
                #[cfg(not(target_os = "android"))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("Android hardware buffer dynamic images").into())
                }
            }
            MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE => {
                #[cfg(backend_metal)]
                {
                    // SAFETY: `f.kind == MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE`.
                    let io = unsafe { f.data.io_surface };
                    // SAFETY: caller's contract on the `IOSurfaceRef`.
                    unsafe { submit_io_surface(ctx, io.surface) }
                }
                #[cfg(not(backend_metal))]
                {
                    let _ = ctx;
                    Err(mln_gfx::Error::unsupported("IOSurface dynamic images").into())
                }
            }
            _ => Err(Error::invalid_argument("unknown mln_gpu_image_frame.kind")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(backend_metal)]
    use crate::delivery::mln_delivery_queue_dispatch;
    #[cfg(backend_metal)]
    use crate::generated::types::{
        MLN_ACQUIRED_FRAME_TEXTURE_KIND_IO_SURFACE, MLN_ACQUIRED_FRAME_TEXTURE_KIND_METAL,
        MLN_GPU_EXPORT_KIND_IO_SURFACE, MLN_GPU_TEXTURE_OPTION_EXPORT_KIND, MLN_RENDER_BACKEND_METAL,
        MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_NOT_FOUND, MLN_STATUS_UNSUPPORTED, mln_completion_result,
        mln_gpu_texture_options, mln_io_surface_image_frame, mln_metal_image_frame, mln_render_abandon_result,
        mln_texture_readback_result,
    };
    #[cfg(backend_gl)]
    use crate::generated::types::{MLN_ACQUIRED_FRAME_TEXTURE_KIND_OPEN_GL, MLN_RENDER_BACKEND_OPEN_GL};
    #[cfg(backend_vulkan)]
    use crate::generated::types::{MLN_ACQUIRED_FRAME_TEXTURE_KIND_VULKAN, MLN_RENDER_BACKEND_VULKAN};
    use crate::generated::types::{
        MLN_FRAME_DEMAND_FORCE, MLN_GPU_DEVICE_OPTION_BACKEND, MLN_RENDER_RESULT_RENDERED,
        MLN_RENDER_TARGET_KIND_OFFSCREEN, MLN_STATUS_OK, mln_acquired_frame_texture, mln_gpu_device,
        mln_gpu_device_options, mln_gpu_image_frame_data, mln_gpu_texture, mln_gpu_texture_image_frame,
        mln_logical_size, mln_offscreen_target, mln_render_target, mln_render_target_data,
    };
    use crate::gpu_device::mln_gpu_device_create;
    use crate::handles::NULL as MLN_HANDLE_NULL;
    use crate::map::mln_map_set_style;
    use crate::map::tests::{create_map, options, release_map, style_text, view};
    #[cfg(backend_metal)]
    use crate::render_session::mln_map_abandon_target;
    use crate::render_session::tests::{attach_options, demand, detach_target, sized, wait_for_result};
    use crate::render_target::mln_map_attach_target;
    use crate::runtime::tests::{Waiter, create, release};
    use crate::style::mln_map_set_dynamic_style_image;
    #[cfg(backend_metal)]
    use crate::texture::mln_map_read_texture;
    use crate::texture::{mln_gpu_texture_create, mln_gpu_texture_get_handle};

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// Tracks `on_release` callback and `release_user_data` invocations with a
    /// condvar so tests wait deterministically on events rather than races.
    struct ReleaseTracker {
        events: parking_lot::Mutex<String>,
        changed: parking_lot::Condvar,
    }

    impl ReleaseTracker {
        fn new() -> Arc<Self> {
            Arc::new(Self { events: parking_lot::Mutex::new(String::new()), changed: parking_lot::Condvar::new() })
        }

        fn registration(
            self: &Arc<Self>,
            tag: char,
            queue: crate::generated::types::mln_delivery_queue,
        ) -> mln_gpu_image_release {
            let entry = Box::into_raw(Box::new((Arc::clone(self), tag))).cast::<c_void>();
            mln_gpu_image_release {
                callback: Some(Self::on_callback),
                user_data: entry,
                release_user_data: Some(Self::on_release_data),
                queue,
            }
        }

        unsafe extern "C" fn on_callback(user_data: *mut c_void) {
            // SAFETY: `user_data` is the boxed `(Arc<ReleaseTracker>, char)` kept alive until `on_release_data`.
            let (tracker, tag) = unsafe { &*user_data.cast::<(Arc<Self>, char)>() };
            let mut events = tracker.events.lock();
            events.push(*tag);
            events.push('c');
            tracker.changed.notify_all();
        }

        unsafe extern "C" fn on_release_data(user_data: *mut c_void) {
            // SAFETY: `on_release_data` runs once after the last callback.
            let (tracker, tag) = *unsafe { Box::from_raw(user_data.cast::<(Arc<Self>, char)>()) };
            let mut events = tracker.events.lock();
            events.push(tag);
            events.push('r');
            tracker.changed.notify_all();
        }

        #[cfg(backend_metal)]
        fn snapshot(&self) -> String {
            self.events.lock().clone()
        }

        fn wait_for(&self, expected: &str) {
            let mut events = self.events.lock();
            while events.as_str() != expected {
                self.changed.wait(&mut events);
            }
        }

        #[cfg(backend_metal)]
        fn take(&self) -> String {
            core::mem::take(&mut *self.events.lock())
        }
    }

    /// Dispatches `queue` until `tracker` reaches `expected`, waiting on the
    /// queue's wake signal between dispatches.
    #[cfg(backend_metal)]
    fn dispatch_until(
        queue: crate::generated::types::mln_delivery_queue,
        wake: &Arc<(parking_lot::Mutex<usize>, parking_lot::Condvar)>,
        tracker: &ReleaseTracker,
        expected: &str,
    ) {
        loop {
            let seen = *wake.0.lock();
            // SAFETY: live queue handle.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
            if tracker.snapshot() == expected {
                return;
            }
            let mut count = wake.0.lock();
            while *count == seen && tracker.snapshot() != expected {
                wake.1.wait(&mut count);
            }
        }
    }

    #[cfg(backend_metal)]
    fn waking_queue()
    -> (crate::generated::types::mln_delivery_queue, Arc<(parking_lot::Mutex<usize>, parking_lot::Condvar)>) {
        use crate::delivery::mln_delivery_queue_create;
        use crate::generated::types::{mln_delivery_queue_options, mln_wake};
        unsafe extern "C" fn on_wake(user_data: *mut c_void) {
            // SAFETY: `user_data` is the leaked `Arc` pair.
            let wake = unsafe { &*user_data.cast::<(parking_lot::Mutex<usize>, parking_lot::Condvar)>() };
            *wake.0.lock() += 1;
            wake.1.notify_all();
        }
        unsafe extern "C" fn drop_wake(user_data: *mut c_void) {
            // SAFETY: matches `Arc::into_raw` below.
            let _ = unsafe { Arc::from_raw(user_data.cast::<(parking_lot::Mutex<usize>, parking_lot::Condvar)>()) };
        }
        let wake = Arc::new((parking_lot::Mutex::new(0usize), parking_lot::Condvar::new()));
        let opts = mln_delivery_queue_options {
            size: size_of::<mln_delivery_queue_options>() as u32,
            wake: mln_wake {
                callback: Some(on_wake),
                user_data: Arc::into_raw(Arc::clone(&wake)).cast_mut().cast(),
                release_user_data: Some(drop_wake),
                queue: MLN_HANDLE_NULL,
            },
            release_abandoned_user_data: None,
        };
        let mut q = MLN_HANDLE_NULL;
        // SAFETY: local arguments.
        assert_eq!(unsafe { mln_delivery_queue_create(&raw const opts, &raw mut q, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        (q, wake)
    }

    fn region(kind: u32, id: &str, x: u32, width: u32, height: u32) -> mln_dynamic_image_region {
        mln_dynamic_image_region { kind, id: view(id), x, y: 0, width, height }
    }

    fn publish_frame(map: mln_map, frame: &mln_gpu_image_frame, regions: &[mln_dynamic_image_region]) -> mln_status {
        let published = Waiter::new();
        // SAFETY: local arguments; caller keeps native handles alive for the call.
        let status = unsafe {
            mln_map_update_dynamic_images(
                map,
                frame,
                regions.as_ptr(),
                regions.len(),
                &raw const published.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        if status != MLN_STATUS_OK {
            published.unused();
            return status;
        }
        published.status()
    }

    fn map_with_images_and_source(runtime: crate::generated::types::mln_runtime, side: u32) -> mln_map {
        let map = create_map(runtime, &options(1.0));
        let styled = Waiter::new();
        let style = style_text(
            r#"{
                "version": 8,
                "sources": {
                    "overlay": {
                        "type": "image",
                        "coordinates": [[-180, 85], [180, 85], [180, -85], [-180, -85]]
                    }
                },
                "layers": [
                    {"id": "overlay", "type": "raster", "source": "overlay", "paint": {"raster-fade-duration": 0}}
                ]
            }"#,
        );
        // SAFETY: local arguments.
        unsafe { mln_map_set_style(map, &raw const style, &raw const styled.descriptor, NO_DIAGNOSTIC) };
        assert_eq!(styled.status(), MLN_STATUS_OK);
        for id in ["left", "right"] {
            let registered = Waiter::new();
            // SAFETY: local arguments.
            unsafe {
                mln_map_set_dynamic_style_image(
                    map,
                    view(id),
                    side,
                    side,
                    core::ptr::null(),
                    &raw const registered.descriptor,
                    NO_DIAGNOSTIC,
                )
            };
            assert_eq!(registered.status(), MLN_STATUS_OK);
        }
        map
    }

    fn attach_offscreen(map: mln_map, device: mln_gpu_device, width: u32, height: u32) {
        let target = mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_OFFSCREEN,
            data: mln_render_target_data {
                offscreen: mln_offscreen_target { logical_size: mln_logical_size { width, height } },
            },
            ..sized()
        };
        let attached = Waiter::new();
        let attach = attach_options();
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_attach_target(
                map,
                &raw const target,
                device,
                &raw const attach,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
    }

    #[cfg(backend_metal)]
    fn read_center_pixel(map: mln_map) -> [u8; 4] {
        use parking_lot::{Condvar, Mutex};
        struct Capture {
            pixel: Mutex<Option<[u8; 4]>>,
            done: Condvar,
        }
        unsafe extern "C" fn on_readback(user_data: *mut c_void, result: *const mln_completion_result) {
            // SAFETY: `user_data` points to `Capture`, `result` is valid for this callback.
            let capture = unsafe { &*user_data.cast::<Capture>() };
            let result = unsafe { &*result };
            assert_eq!(result.status, MLN_STATUS_OK);
            assert_eq!(result.value_count, 1);
            let readback = unsafe { &*result.value.cast::<mln_texture_readback_result>() };
            let bytes = unsafe { core::slice::from_raw_parts(readback.data.data.cast::<u8>(), readback.data.size) };
            let cx = readback.info.width as usize / 2;
            let cy = readback.info.height as usize / 2;
            let off = cy * readback.info.stride as usize + cx * 4;
            let mut px = [0u8; 4];
            px.copy_from_slice(&bytes[off..off + 4]);
            *capture.pixel.lock() = Some(px);
            capture.done.notify_all();
        }
        let capture = Capture { pixel: Mutex::new(None), done: Condvar::new() };
        let completion = mln_completion {
            size: size_of::<mln_completion>() as u32,
            callback: Some(on_readback),
            user_data: core::ptr::from_ref(&capture).cast_mut().cast(),
            release_user_data: None,
            queue: MLN_HANDLE_NULL,
        };
        // SAFETY: local completion and capture outlive the wait below.
        assert_eq!(unsafe { mln_map_read_texture(map, &raw const completion, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        let mut guard = capture.pixel.lock();
        while guard.is_none() {
            capture.done.wait(&mut guard);
        }
        guard.unwrap()
    }

    #[cfg(backend_metal)]
    mod metal_images {
        use mln_mtl::objc2::rc::Retained;
        use mln_mtl::objc2::runtime::ProtocolObject;
        use mln_mtl::objc2_metal::{
            MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLRegion, MTLSharedEvent, MTLSize, MTLTexture,
        };

        use super::*;

        const SIDE: u32 = 2;

        type Event = Retained<ProtocolObject<dyn MTLSharedEvent>>;

        struct Sheet {
            _image: mln_mtl::MetalImage,
            frame: mln_gpu_image_frame,
            released: Event,
        }

        fn sheet(device: &ProtocolObject<dyn MTLDevice>, on_release: mln_gpu_image_release) -> Sheet {
            let image = mln_mtl::MetalImage::allocate(device, mln_gfx::Size::new(2 * SIDE, SIDE)).unwrap();
            let released = device.newSharedEvent().expect("a shared event");
            let frame = mln_gpu_image_frame {
                size: size_of::<mln_gpu_image_frame>() as u32,
                kind: MLN_GPU_IMAGE_FRAME_KIND_METAL,
                data: mln_gpu_image_frame_data {
                    metal: mln_metal_image_frame { texture: core::ptr::from_ref(image.texture()).cast_mut().cast() },
                },
                ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                release_sync: mln_gpu_sync {
                    size: size_of::<mln_gpu_sync>() as u32,
                    kind: MLN_GPU_SYNC_METAL_SHARED_EVENT,
                    handle: Retained::as_ptr(&released) as usize as u64,
                    value: 1,
                },
                on_release,
            };
            Sheet { _image: image, frame, released }
        }

        fn no_release_cb() -> mln_gpu_image_release {
            mln_gpu_image_release {
                callback: None,
                user_data: core::ptr::null_mut(),
                release_user_data: None,
                queue: MLN_HANDLE_NULL,
            }
        }

        fn released(event: &Event) -> bool {
            event.waitUntilSignaledValue_timeoutMS(1, 10_000)
        }

        #[test]
        fn a_texture_is_released_once_each_of_its_images_has_a_newer_frame() {
            let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
            let runtime = create();
            let map = map_with_images_and_source(runtime, SIDE);
            let tracker = ReleaseTracker::new();
            let first = sheet(&device, tracker.registration('1', MLN_HANDLE_NULL));
            let second = sheet(&device, no_release_cb());
            let third = sheet(&device, no_release_cb());

            let left = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", 0, SIDE, SIDE);
            let right = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "right", SIDE, SIDE, SIDE);
            assert_eq!(publish_frame(map, &first.frame, &[left, right]), MLN_STATUS_OK);
            assert_eq!(publish_frame(map, &second.frame, &[left]), MLN_STATUS_OK);
            assert_eq!(first.released.signaledValue(), 0);
            assert_eq!(tracker.snapshot(), "");
            assert_eq!(publish_frame(map, &third.frame, &[right]), MLN_STATUS_OK);
            assert!(released(&first.released));
            tracker.wait_for("1c1r");
            assert_eq!(second.released.signaledValue(), 0);

            release_map(map);
            release(runtime);
            assert!(released(&second.released));
            assert!(released(&third.released));
        }

        #[test]
        fn a_rejected_frame_publishes_none_of_its_regions_and_releases_its_texture() {
            let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
            let runtime = create();
            let map = map_with_images_and_source(runtime, SIDE);
            let tracker = ReleaseTracker::new();

            let first = sheet(&device, tracker.registration('f', MLN_HANDLE_NULL));
            let left = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", 0, SIDE, SIDE);
            let past = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "right", SIDE + 1, SIDE, SIDE);
            let dup = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", SIDE, SIDE, SIDE);
            assert_eq!(publish_frame(map, &first.frame, &[]), MLN_STATUS_INVALID_ARGUMENT);
            assert_eq!(publish_frame(map, &first.frame, &[left, past]), MLN_STATUS_INVALID_ARGUMENT);
            assert_eq!(publish_frame(map, &first.frame, &[left, dup]), MLN_STATUS_INVALID_ARGUMENT);
            assert_eq!(publish_frame(MLN_HANDLE_NULL, &first.frame, &[left]), MLN_STATUS_INVALID_ARGUMENT);
            assert_eq!(first.released.signaledValue(), 0);
            assert_eq!(tracker.snapshot(), "");

            assert_eq!(publish_frame(map, &first.frame, &[left]), MLN_STATUS_OK);
            let next = sheet(&device, tracker.registration('n', MLN_HANDLE_NULL));
            let missing = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "missing", SIDE, SIDE, SIDE);
            assert_eq!(publish_frame(map, &next.frame, &[left, missing]), MLN_STATUS_NOT_FOUND);
            assert!(released(&next.released));
            tracker.wait_for("ncnr");
            assert_eq!(tracker.take(), "ncnr");
            assert_eq!(first.released.signaledValue(), 0);

            release_map(map);
            release(runtime);
            assert!(released(&first.released));
            tracker.wait_for("fcfr");
        }

        #[test]
        fn gpu_texture_create_and_publish_to_style_image_and_image_source() {
            let mut dev_opts = sized::<mln_gpu_device_options>();
            dev_opts.fields = MLN_GPU_DEVICE_OPTION_BACKEND;
            dev_opts.backend = MLN_RENDER_BACKEND_METAL;
            let mut device: mln_gpu_device = MLN_HANDLE_NULL;
            // SAFETY: local arguments.
            assert_eq!(
                unsafe { mln_gpu_device_create(&raw const dev_opts, &raw mut device, NO_DIAGNOSTIC) },
                MLN_STATUS_OK
            );

            // Native Metal texture.
            let mut tex: mln_gpu_texture = MLN_HANDLE_NULL;
            // SAFETY: local arguments.
            assert_eq!(
                unsafe {
                    mln_gpu_texture_create(device, 2 * SIDE, SIDE, core::ptr::null(), &raw mut tex, NO_DIAGNOSTIC)
                },
                MLN_STATUS_OK
            );
            let mut handle = sized::<mln_acquired_frame_texture>();
            // SAFETY: local output.
            assert_eq!(
                unsafe {
                    mln_gpu_texture_get_handle(
                        tex,
                        MLN_ACQUIRED_FRAME_TEXTURE_KIND_METAL,
                        &raw mut handle,
                        NO_DIAGNOSTIC,
                    )
                },
                MLN_STATUS_OK
            );
            // SAFETY: `kind == METAL`.
            assert!(!unsafe { handle.data.metal.texture }.is_null());
            // Native texture has no IOSurface export.
            assert_eq!(
                unsafe {
                    mln_gpu_texture_get_handle(
                        tex,
                        MLN_ACQUIRED_FRAME_TEXTURE_KIND_IO_SURFACE,
                        &raw mut handle,
                        NO_DIAGNOSTIC,
                    )
                },
                MLN_STATUS_UNSUPPORTED
            );

            // IOSurface-backed texture.
            let io_opts = mln_gpu_texture_options {
                fields: MLN_GPU_TEXTURE_OPTION_EXPORT_KIND,
                export_kind: MLN_GPU_EXPORT_KIND_IO_SURFACE,
                ..sized()
            };
            let mut io_tex: mln_gpu_texture = MLN_HANDLE_NULL;
            // SAFETY: local arguments.
            assert_eq!(
                unsafe {
                    mln_gpu_texture_create(device, 2 * SIDE, SIDE, &raw const io_opts, &raw mut io_tex, NO_DIAGNOSTIC)
                },
                MLN_STATUS_OK
            );
            // SAFETY: local output.
            assert_eq!(
                unsafe {
                    mln_gpu_texture_get_handle(
                        io_tex,
                        MLN_ACQUIRED_FRAME_TEXTURE_KIND_IO_SURFACE,
                        &raw mut handle,
                        NO_DIAGNOSTIC,
                    )
                },
                MLN_STATUS_OK
            );
            // SAFETY: `kind == IO_SURFACE`.
            assert!(!unsafe { handle.data.io_surface.surface }.is_null());

            // Publish the engine-allocated texture to BOTH a style image and an image source in one call,
            // then dispose of the texture handle while the map still holds it.
            let runtime = create();
            let map = map_with_images_and_source(runtime, SIDE);
            let tracker = ReleaseTracker::new();
            let frame = mln_gpu_image_frame {
                size: size_of::<mln_gpu_image_frame>() as u32,
                kind: MLN_GPU_IMAGE_FRAME_KIND_TEXTURE,
                data: mln_gpu_image_frame_data { texture: mln_gpu_texture_image_frame { texture: tex } },
                ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                release_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                on_release: tracker.registration('t', MLN_HANDLE_NULL),
            };
            let regions = [
                region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", 0, SIDE, SIDE),
                region(MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE, "overlay", SIDE, SIDE, SIDE),
            ];
            assert_eq!(publish_frame(map, &frame, &regions), MLN_STATUS_OK);
            crate::base::tests::dispose(tex);
            crate::base::tests::dispose(io_tex);
            crate::base::tests::dispose(device);
            assert_eq!(tracker.snapshot(), "");

            release_map(map);
            release(runtime);
            tracker.wait_for("tctr");
        }

        #[test]
        fn io_surface_dynamic_image_source_renders_and_releases() {
            let mut dev_opts = sized::<mln_gpu_device_options>();
            dev_opts.fields = MLN_GPU_DEVICE_OPTION_BACKEND;
            dev_opts.backend = MLN_RENDER_BACKEND_METAL;
            let mut device: mln_gpu_device = MLN_HANDLE_NULL;
            // SAFETY: local arguments.
            assert_eq!(
                unsafe { mln_gpu_device_create(&raw const dev_opts, &raw mut device, NO_DIAGNOSTIC) },
                MLN_STATUS_OK
            );

            let make_filled = |rgba: [u8; 4]| -> (mln_gpu_texture, *mut c_void) {
                let io_opts = mln_gpu_texture_options {
                    fields: MLN_GPU_TEXTURE_OPTION_EXPORT_KIND,
                    export_kind: MLN_GPU_EXPORT_KIND_IO_SURFACE,
                    ..sized()
                };
                let mut tex: mln_gpu_texture = MLN_HANDLE_NULL;
                // SAFETY: local arguments.
                assert_eq!(
                    unsafe { mln_gpu_texture_create(device, 4, 4, &raw const io_opts, &raw mut tex, NO_DIAGNOSTIC) },
                    MLN_STATUS_OK
                );
                let mut mtl_h = sized::<mln_acquired_frame_texture>();
                let mut io_h = sized::<mln_acquired_frame_texture>();
                // SAFETY: local outputs.
                unsafe {
                    assert_eq!(
                        mln_gpu_texture_get_handle(
                            tex,
                            MLN_ACQUIRED_FRAME_TEXTURE_KIND_METAL,
                            &raw mut mtl_h,
                            NO_DIAGNOSTIC,
                        ),
                        MLN_STATUS_OK
                    );
                    assert_eq!(
                        mln_gpu_texture_get_handle(
                            tex,
                            MLN_ACQUIRED_FRAME_TEXTURE_KIND_IO_SURFACE,
                            &raw mut io_h,
                            NO_DIAGNOSTIC,
                        ),
                        MLN_STATUS_OK
                    );
                    let mtl_tex = &*mtl_h.data.metal.texture.cast::<ProtocolObject<dyn MTLTexture>>();
                    let pixels: Vec<u8> = rgba.iter().copied().cycle().take(4 * 4 * 4).collect();
                    let reg = MTLRegion {
                        origin: MTLOrigin { x: 0, y: 0, z: 0 },
                        size: MTLSize { width: 4, height: 4, depth: 1 },
                    };
                    mtl_tex.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                        reg,
                        0,
                        core::ptr::NonNull::new_unchecked(pixels.as_ptr().cast_mut().cast()),
                        4 * 4,
                    );
                    (tex, io_h.data.io_surface.surface)
                }
            };

            let (green_tex, green_surface) = make_filled([0, 255, 0, 255]);
            let (blue_tex, blue_surface) = make_filled([0, 0, 255, 255]);
            let mtl_dev = MTLCreateSystemDefaultDevice().expect("a Metal device");
            let green_released = mtl_dev.newSharedEvent().expect("a shared event");

            let runtime = create();
            let map = map_with_images_and_source(runtime, SIDE);
            attach_offscreen(map, device, 32, 32);

            let green_frame = mln_gpu_image_frame {
                size: size_of::<mln_gpu_image_frame>() as u32,
                kind: MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE,
                data: mln_gpu_image_frame_data { io_surface: mln_io_surface_image_frame { surface: green_surface } },
                ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                release_sync: mln_gpu_sync {
                    size: size_of::<mln_gpu_sync>() as u32,
                    kind: MLN_GPU_SYNC_METAL_SHARED_EVENT,
                    handle: Retained::as_ptr(&green_released) as usize as u64,
                    value: 1,
                },
                on_release: no_release_cb(),
            };
            let reg = region(MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE, "overlay", 0, 4, 4);
            assert_eq!(publish_frame(map, &green_frame, &[reg]), MLN_STATUS_OK);
            assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
            assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
            assert_eq!(read_center_pixel(map), [0, 255, 0, 255]);

            let blue_frame = mln_gpu_image_frame {
                size: size_of::<mln_gpu_image_frame>() as u32,
                kind: MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE,
                data: mln_gpu_image_frame_data { io_surface: mln_io_surface_image_frame { surface: blue_surface } },
                ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                release_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                on_release: no_release_cb(),
            };
            assert_eq!(publish_frame(map, &blue_frame, &[reg]), MLN_STATUS_OK);
            assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 2), MLN_STATUS_OK);
            assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
            assert_eq!(read_center_pixel(map), [0, 0, 255, 255]);
            assert!(released(&green_released), "superseded IOSurface image source frame signals release");

            detach_target(map);
            release_map(map);
            crate::base::tests::dispose(green_tex);
            crate::base::tests::dispose(blue_tex);
            crate::base::tests::dispose(device);
            release(runtime);
        }

        #[test]
        fn target_detach_and_abandon_release_gpu_frames_and_allow_reattach() {
            let mtl_dev = MTLCreateSystemDefaultDevice().expect("a Metal device");
            let runtime = create();
            let map = map_with_images_and_source(runtime, SIDE);
            let (q, wake) = waking_queue();
            let tracker = ReleaseTracker::new();

            // 1. Detach clears published GPU frames while the map stays alive.
            attach_offscreen(map, MLN_HANDLE_NULL, 16, 16);
            let first = sheet(&mtl_dev, tracker.registration('d', q));
            let left = region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", 0, SIDE, SIDE);
            assert_eq!(publish_frame(map, &first.frame, &[left]), MLN_STATUS_OK);
            assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
            assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
            assert_eq!(first.released.signaledValue(), 0);
            detach_target(map);
            assert!(released(&first.released), "detach must release GPU frames while map lives");
            dispatch_until(q, &wake, &tracker, "dcdr");
            assert_eq!(tracker.take(), "dcdr");

            // 2. Reattach, publish again, and abandon: also releases GPU frames cleanly.
            attach_offscreen(map, MLN_HANDLE_NULL, 16, 16);
            let second = sheet(&mtl_dev, tracker.registration('a', q));
            assert_eq!(publish_frame(map, &second.frame, &[left]), MLN_STATUS_OK);
            assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 2), MLN_STATUS_OK);
            assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
            let mut abandoned = sized::<mln_render_abandon_result>();
            // SAFETY: local output.
            assert_eq!(unsafe { mln_map_abandon_target(map, false, &raw mut abandoned, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
            assert!(released(&second.released), "abandon must release GPU frames while map lives");
            dispatch_until(q, &wake, &tracker, "acar");
            assert_eq!(tracker.take(), "acar");

            // 3. Reattaching after abandon still accepts fresh GPU frames.
            attach_offscreen(map, MLN_HANDLE_NULL, 16, 16);
            let third = sheet(&mtl_dev, no_release_cb());
            assert_eq!(publish_frame(map, &third.frame, &[left]), MLN_STATUS_OK);
            assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 3), MLN_STATUS_OK);
            assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);

            detach_target(map);
            assert!(released(&third.released));
            crate::base::tests::dispose(q);
            release_map(map);
            release(runtime);
        }
    }

    #[cfg(backend_vulkan)]
    #[test]
    fn vulkan_gpu_texture_create_and_publish() {
        let mut dev_opts = sized::<mln_gpu_device_options>();
        dev_opts.fields = MLN_GPU_DEVICE_OPTION_BACKEND;
        dev_opts.backend = MLN_RENDER_BACKEND_VULKAN;
        let mut device: mln_gpu_device = MLN_HANDLE_NULL;
        // SAFETY: local arguments.
        if unsafe { mln_gpu_device_create(&raw const dev_opts, &raw mut device, NO_DIAGNOSTIC) } != MLN_STATUS_OK {
            return;
        }
        let mut tex: mln_gpu_texture = MLN_HANDLE_NULL;
        // SAFETY: local arguments.
        assert_eq!(
            unsafe { mln_gpu_texture_create(device, 4, 4, core::ptr::null(), &raw mut tex, NO_DIAGNOSTIC) },
            MLN_STATUS_OK
        );
        let mut handle = sized::<mln_acquired_frame_texture>();
        // SAFETY: local output.
        assert_eq!(
            unsafe {
                mln_gpu_texture_get_handle(tex, MLN_ACQUIRED_FRAME_TEXTURE_KIND_VULKAN, &raw mut handle, NO_DIAGNOSTIC)
            },
            MLN_STATUS_OK
        );
        // SAFETY: `kind == VULKAN`.
        let vk = unsafe { handle.data.vulkan };
        assert_ne!(vk.image, 0);
        assert_ne!(vk.image_view, 0);
        assert!(!vk.device.is_null());

        let runtime = create();
        let map = map_with_images_and_source(runtime, 4);
        attach_offscreen(map, device, 16, 16);
        let tracker = ReleaseTracker::new();
        let frame = mln_gpu_image_frame {
            size: size_of::<mln_gpu_image_frame>() as u32,
            kind: MLN_GPU_IMAGE_FRAME_KIND_TEXTURE,
            data: mln_gpu_image_frame_data { texture: mln_gpu_texture_image_frame { texture: tex } },
            ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
            release_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
            on_release: tracker.registration('v', MLN_HANDLE_NULL),
        };
        let regions = [
            region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", 0, 4, 4),
            region(MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE, "overlay", 0, 4, 4),
        ];
        assert_eq!(publish_frame(map, &frame, &regions), MLN_STATUS_OK);
        assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
        detach_target(map);
        tracker.wait_for("vcvr");
        release_map(map);
        crate::base::tests::dispose(tex);
        crate::base::tests::dispose(device);
        release(runtime);
    }

    #[cfg(backend_gl)]
    #[test]
    fn open_gl_gpu_texture_create_and_publish() {
        let mut dev_opts = sized::<mln_gpu_device_options>();
        dev_opts.fields = MLN_GPU_DEVICE_OPTION_BACKEND;
        dev_opts.backend = MLN_RENDER_BACKEND_OPEN_GL;
        let mut device: mln_gpu_device = MLN_HANDLE_NULL;
        // SAFETY: local arguments.
        if unsafe { mln_gpu_device_create(&raw const dev_opts, &raw mut device, NO_DIAGNOSTIC) } != MLN_STATUS_OK {
            return;
        }
        let mut tex: mln_gpu_texture = MLN_HANDLE_NULL;
        // SAFETY: local arguments.
        assert_eq!(
            unsafe { mln_gpu_texture_create(device, 4, 4, core::ptr::null(), &raw mut tex, NO_DIAGNOSTIC) },
            MLN_STATUS_OK
        );
        let mut handle = sized::<mln_acquired_frame_texture>();
        // SAFETY: local output.
        assert_eq!(
            unsafe {
                mln_gpu_texture_get_handle(tex, MLN_ACQUIRED_FRAME_TEXTURE_KIND_OPEN_GL, &raw mut handle, NO_DIAGNOSTIC)
            },
            MLN_STATUS_OK
        );
        // SAFETY: `kind == OPEN_GL`.
        assert_ne!(unsafe { handle.data.open_gl.texture }, 0);

        let runtime = create();
        let map = map_with_images_and_source(runtime, 4);
        attach_offscreen(map, device, 16, 16);
        let tracker = ReleaseTracker::new();
        let frame = mln_gpu_image_frame {
            size: size_of::<mln_gpu_image_frame>() as u32,
            kind: MLN_GPU_IMAGE_FRAME_KIND_TEXTURE,
            data: mln_gpu_image_frame_data { texture: mln_gpu_texture_image_frame { texture: tex } },
            ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
            release_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
            on_release: tracker.registration('g', MLN_HANDLE_NULL),
        };
        let regions = [
            region(MLN_DYNAMIC_IMAGE_TARGET_STYLE_IMAGE, "left", 0, 4, 4),
            region(MLN_DYNAMIC_IMAGE_TARGET_IMAGE_SOURCE, "overlay", 0, 4, 4),
        ];
        assert_eq!(publish_frame(map, &frame, &regions), MLN_STATUS_OK);
        assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
        detach_target(map);
        tracker.wait_for("gcgr");
        release_map(map);
        crate::base::tests::dispose(tex);
        crate::base::tests::dispose(device);
        release(runtime);
    }
}
