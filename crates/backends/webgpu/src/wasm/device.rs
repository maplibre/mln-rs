//! Browser WebGPU device, limits, canvas format, and renderer backend.

use std::cell::UnsafeCell;
use std::sync::Arc;

use mln_gfx::gpu::TextureFormat;
use mln_gfx::{Error, ErrorKind, renderer_backend};
use wasm_bindgen::JsCast as _;
use wasm_bindgen_futures::JsFuture;

use super::gpu::WebGpu;
use super::js;
use crate::log_target;

/// Single-threaded write-once cell for `wasm32`, avoiding `std::sync::OnceLock`
/// synchronization machinery.
struct WasmOnceCell<T>(UnsafeCell<Option<T>>);

#[cfg(not(target_feature = "atomics"))]
// SAFETY: wasm32-unknown-unknown without atomics runs on a single thread.
#[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell without OnceLock overhead")]
unsafe impl<T> Send for WasmOnceCell<T> {}
#[cfg(not(target_feature = "atomics"))]
// SAFETY: wasm32-unknown-unknown without atomics runs on a single thread.
#[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell without OnceLock overhead")]
unsafe impl<T> Sync for WasmOnceCell<T> {}

impl<T> std::fmt::Debug for WasmOnceCell<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WasmOnceCell")
    }
}

impl<T> WasmOnceCell<T> {
    const fn new() -> Self {
        Self(UnsafeCell::new(None))
    }

    #[expect(
        unsafe_code,
        reason = "single-threaded wasm32 write-once cell; value is never mutated after initialization"
    )]
    fn get_or_init_with(&self, init: impl FnOnce() -> Option<T>) -> Option<&T> {
        // SAFETY: single-threaded wasm32; no concurrent access, and once `Some`
        // is stored it is never overwritten or moved until `Drop`.
        unsafe {
            if (*self.0.get()).is_none()
                && let Some(val) = init()
            {
                *self.0.get() = Some(val);
            }
            (*self.0.get()).as_ref()
        }
    }
}

/// Which adapter the browser prefers when several GPUs are available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PowerPreference {
    /// Leave the choice to the browser.
    #[default]
    None,
    /// Prefer an integrated / low-power GPU.
    LowPower,
    /// Prefer a discrete / high-performance GPU.
    HighPerformance,
}

/// How to request the browser's WebGPU device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DeviceOptions {
    pub power_preference: PowerPreference,
}

/// A `GPUTextureFormat` that a WebGPU canvas context takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceFormat {
    Bgra8Unorm,
    Rgba8Unorm,
    Rgba16Float,
}

impl SurfaceFormat {
    pub(crate) fn to_texture_format(self) -> TextureFormat {
        match self {
            Self::Bgra8Unorm => TextureFormat::Bgra8Unorm,
            Self::Rgba8Unorm => TextureFormat::Rgba8Unorm,
            Self::Rgba16Float => TextureFormat::Rgba16Float,
        }
    }

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Rgba8Unorm => 3,
            Self::Bgra8Unorm => 5,
            Self::Rgba16Float => 8,
        }
    }

    pub(crate) fn from_code(code: u8) -> Self {
        match code {
            5 => Self::Bgra8Unorm,
            8 => Self::Rgba16Float,
            _ => Self::Rgba8Unorm,
        }
    }
}

/// Device capabilities and limits reported by the browser WebGPU device.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DeviceLimits {
    pub(crate) min_uniform_buffer_offset_alignment: u32,
    pub(crate) min_storage_buffer_offset_alignment: u32,
    pub(crate) max_texture_dimension_2d: u32,
    pub(crate) max_storage_buffers_per_shader_stage: u32,
    pub(crate) max_storage_textures_per_shader_stage: u32,
    pub(crate) max_compute_workgroup_size_x: u32,
    pub(crate) max_compute_workgroup_size_y: u32,
    pub(crate) max_compute_invocations_per_workgroup: u32,
    pub(crate) has_depth32float_stencil8: bool,
    pub(crate) is_fallback_adapter: bool,
}

impl DeviceLimits {
    pub(crate) fn supports_compute_mipmaps(&self) -> bool {
        let wg = crate::mipmaps::WORKGROUP;
        self.max_storage_textures_per_shader_stage >= 1
            && self.max_compute_workgroup_size_x >= wg
            && self.max_compute_workgroup_size_y >= wg
            && self.max_compute_invocations_per_workgroup >= wg * wg
    }
}

#[derive(Debug)]
struct DeviceInner {
    device: u32,
    queue: u32,
    state: u32,
    limits: DeviceLimits,
    lost: WasmOnceCell<String>,
}

impl Drop for DeviceInner {
    fn drop(&mut self) {
        js::free(self.state);
        js::free(self.queue);
        js::free(self.device);
    }
}

/// A browser WebGPU device that renderers share. Clones share the underlying
/// device handles.
#[derive(Clone, Debug)]
pub struct Device {
    inner: Arc<DeviceInner>,
}

impl Device {
    /// Requests a WebGPU device from the browser using the default adapter
    /// preference.
    pub async fn request() -> Result<Device, Error> {
        Self::request_with_options(DeviceOptions::default()).await
    }

    /// Requests a WebGPU device from the browser using `options`.
    pub async fn request_with_options(options: DeviceOptions) -> Result<Device, Error> {
        let pref = match options.power_preference {
            PowerPreference::None => 0,
            PowerPreference::LowPower => 1,
            PowerPreference::HighPerformance => 2,
        };
        let result = JsFuture::from(js::request_device(pref)).await.map_err(|err| {
            let unsupported = err.as_string().is_some_and(|s| s.starts_with("u:"));
            Error::wasm_kind(if unsupported { ErrorKind::Unsupported } else { ErrorKind::Failed })
        })?;
        let arr: js_sys::Uint32Array = result.dyn_into().map_err(|_| Error::wasm_kind(ErrorKind::Failed))?;
        let mut info = [0u32; 13];
        if arr.length() < info.len() as u32 {
            return Err(Error::wasm_kind(ErrorKind::Failed));
        }
        arr.subarray(0, info.len() as u32).copy_to(&mut info);
        let limits = DeviceLimits {
            has_depth32float_stencil8: info[3] != 0,
            min_uniform_buffer_offset_alignment: info[4].max(4),
            min_storage_buffer_offset_alignment: info[5].max(4),
            max_texture_dimension_2d: info[6],
            max_storage_buffers_per_shader_stage: info[7],
            max_storage_textures_per_shader_stage: info[8],
            max_compute_workgroup_size_x: info[9],
            max_compute_workgroup_size_y: info[10],
            max_compute_invocations_per_workgroup: info[11],
            is_fallback_adapter: info[12] != 0,
        };
        Ok(Device {
            inner: Arc::new(DeviceInner {
                device: info[0],
                queue: info[1],
                state: info[2],
                limits,
                lost: WasmOnceCell::new(),
            }),
        })
    }

    /// Why the device was lost, once it is.
    #[must_use]
    pub fn lost(&self) -> Option<&str> {
        self.inner.lost.get_or_init_with(|| js::device_lost(self.inner.state)).map(String::as_str)
    }

    /// Takes the first uncaptured error or async submit error recorded on the
    /// device since the last drain.
    pub(crate) fn take_error(&self) -> Option<String> {
        let error = js::take_device_error(self.inner.state)?;
        mln_gfx::log::emit_wasm(mln_gfx::log::LEVEL_ERROR, log_target::RENDER, &error);
        Some(error)
    }

    pub(crate) fn id(&self) -> u32 {
        self.inner.device
    }

    pub(crate) fn queue_id(&self) -> u32 {
        self.inner.queue
    }

    pub(crate) fn state_id(&self) -> u32 {
        self.inner.state
    }

    pub(crate) fn limits(&self) -> &DeviceLimits {
        &self.inner.limits
    }
}

/// A renderer's backend on a [`Device`]: the [`WebGpu`] that its resources
/// belong to, and that targets built on it import their textures into.
pub struct RendererBackend {
    gpu: WebGpu,
    device: Device,
}

impl RendererBackend {
    /// A backend on `device`.
    #[must_use]
    pub fn new(device: &Device) -> Self {
        RendererBackend { gpu: WebGpu::new(device), device: device.clone() }
    }

    /// The device the backend renders on.
    #[must_use]
    pub fn device(&self) -> &Device {
        &self.device
    }
}

impl renderer_backend::RendererBackend for RendererBackend {
    type Gpu = WebGpu;
    type Scope<'a> = &'a mut WebGpu;

    fn gpu(&mut self) -> &mut WebGpu {
        &mut self.gpu
    }
}
