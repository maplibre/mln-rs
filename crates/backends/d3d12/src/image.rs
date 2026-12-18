//! Host-allocated and engine-allocated D3D12 textures published as dynamic
//! style images or image source frames.

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mln_gfx::gpu::GpuImageSource;
use mln_gfx::{Error, ExportKind, ExportedImage, SharedHandle, Size};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAG_SHARED, D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATES, ID3D12Fence, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;

use crate::borrowed_target::share;
use crate::device::Device;
use crate::exported_target::committed_texture;

/// A host or engine-allocated 2D RGBA8 D3D12 texture held through the last
/// submission that copies it.
pub struct D3d12Image {
    pub(crate) resource: ID3D12Resource,
    pub(crate) state: D3D12_RESOURCE_STATES,
    pub(crate) ready: Option<(ID3D12Fence, u64)>,
    release: Option<(ID3D12Fence, u64)>,
    release_armed: AtomicBool,
    owner: Option<Arc<dyn Any + Send + Sync>>,
}

impl GpuImageSource for D3d12Image {}

impl D3d12Image {
    /// Imports a host texture in `D3D12_RESOURCE_STATE_COPY_SOURCE`.
    ///
    /// # Safety
    /// `resource` must be a single-sample 2D `DXGI_FORMAT_R8G8B8A8_UNORM`
    /// texture in `D3D12_RESOURCE_STATE_COPY_SOURCE` (or the state set via
    /// [`Self::with_state`]). Finish producer writes before publishing (or
    /// supply a ready fence via [`Self::wait_for`]) and keep the resource and
    /// its contents intact until dropped or the release fence signals.
    #[must_use]
    pub unsafe fn new(resource: ID3D12Resource) -> Self {
        Self {
            resource,
            state: D3D12_RESOURCE_STATE_COPY_SOURCE,
            ready: None,
            release: None,
            release_armed: AtomicBool::new(false),
            owner: None,
        }
    }

    /// Declares the `D3D12_RESOURCE_STATES` that the host left `resource` in
    /// before publication; the copy transitions it to `COPY_SOURCE` and back
    /// when different.
    #[must_use]
    pub fn with_state(mut self, state: D3D12_RESOURCE_STATES) -> Self {
        self.state = state;
        self
    }

    /// Waits on `fence` reaching `value` on the direct queue before copying.
    pub fn wait_for(&mut self, fence: ID3D12Fence, value: u64) {
        self.ready = Some((fence, value));
    }

    /// Signals `fence` to `value` once no renderer can read this texture again
    /// (after the copy submission finishes, or immediately when skipped,
    /// superseded, rejected, or cleared on device loss).
    pub fn signal_release(&mut self, fence: ID3D12Fence, value: u64) {
        self.release = Some((fence, value));
        self.release_armed.store(true, Ordering::Release);
    }

    /// Cancels a previously armed [`Self::signal_release`].
    pub fn cancel_release(&self) {
        self.release_armed.store(false, Ordering::Release);
    }

    /// Keeps `owner` alive until all GPU copies complete or the frame drops.
    #[must_use]
    pub fn with_owner(mut self, owner: Arc<dyn Any + Send + Sync>) -> Self {
        self.owner = Some(owner);
        self
    }
}

impl Drop for D3d12Image {
    fn drop(&mut self) {
        if self.release_armed.load(Ordering::Acquire)
            && let Some((fence, value)) = &self.release
        {
            // SAFETY: signaling a retained ID3D12Fence from the CPU is thread-safe.
            let _ = unsafe { fence.Signal(*value) };
        }
    }
}

/// An engine-allocated writable RGBA8 2D D3D12 texture (optionally shared via
/// a DXGI NT handle), backing `mln_gpu_texture`.
pub struct AllocatedImage {
    size: Size,
    state: D3D12_RESOURCE_STATES,
    storage: Arc<OwnedD3d12Image>,
}

struct OwnedD3d12Image {
    resource: ID3D12Resource,
    export: Option<ExportedImage>,
    /// Kept inside `OwnedD3d12Image` after `resource` and `export` so the
    /// owning device outlives them.
    device: Device,
}

impl AllocatedImage {
    /// Allocates a renderable `DXGI_FORMAT_R8G8B8A8_UNORM` 2D texture on
    /// `device`. When `export` is `Some(ExportKind::DxgiSharedHandle)`, shares
    /// it via an NT handle.
    pub fn allocate(device: &Device, size: Size, export: Option<ExportKind>) -> Result<Self, Error> {
        if size.is_empty()
            || size.width > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
            || size.height > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        {
            return Err(Error::invalid_argument("invalid D3D12 image dimensions"));
        }
        let shared = match export {
            None => false,
            Some(ExportKind::DxgiSharedHandle) => {
                if !device.export_kinds().contains(ExportKind::DxgiSharedHandle) {
                    return Err(Error::unsupported("the D3D12 device shares no textures"));
                }
                true
            }
            Some(kind) => return Err(Error::unsupported(format!("D3D12 dynamic textures do not export {kind:?}"))),
        };
        let heap_flags = if shared { D3D12_HEAP_FLAG_SHARED } else { D3D12_HEAP_FLAG_NONE };
        let state = D3D12_RESOURCE_STATE_COMMON;
        let resource = committed_texture(
            device.device(),
            size,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            heap_flags,
            state,
        )?;
        let export = if shared {
            let handle = SharedHandle::new(
                share(device.device(), &resource)
                    .map_err(|e| Error::failed(format!("D3D12 can't share a dynamic texture: {e}")))?,
            );
            Some(ExportedImage::DxgiSharedTexture { handle, format: DXGI_FORMAT_R8G8B8A8_UNORM.0 as u32 })
        } else {
            None
        };
        Ok(Self { size, state, storage: Arc::new(OwnedD3d12Image { resource, export, device: device.clone() }) })
    }

    /// Creates a publishable [`D3d12Image`] referencing this allocation.
    #[must_use]
    pub fn as_frame(&self, owner: Option<Arc<dyn Any + Send + Sync>>) -> D3d12Image {
        let storage = Arc::clone(&self.storage);
        let keep: Arc<dyn Any + Send + Sync> = match owner {
            Some(extra) => Arc::new((storage, extra)),
            None => storage,
        };
        // SAFETY: `storage` keeps the RGBA8 resource alive through the last copy.
        unsafe { D3d12Image::new(self.storage.resource.clone()) }.with_state(self.state).with_owner(keep)
    }

    #[must_use]
    pub fn device(&self) -> &Device {
        &self.storage.device
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    #[must_use]
    pub fn resource(&self) -> &ID3D12Resource {
        &self.storage.resource
    }

    #[must_use]
    pub fn state(&self) -> D3D12_RESOURCE_STATES {
        self.state
    }

    #[must_use]
    pub fn export(&self) -> Option<&ExportedImage> {
        self.storage.export.as_ref()
    }
}
