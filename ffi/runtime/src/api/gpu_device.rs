//! The GPU devices that render sessions render on.

use std::sync::Arc;

use crate::ffi;

/// A GPU, and the backend that render sessions render on it with.
///
/// Render sessions on the device keep using it until they detach, or their
/// release finishes. The library destroys a device of its own once every
/// handle of it is released and no session uses it, so destroy the objects
/// that you created with its context, such as Vulkan images, before then. A
/// device that wraps yours lets go of its queue lock then.
#[ffi::object]
#[derive(Clone)]
pub struct GpuDevice(Arc<mln_runtime::Device>);

impl GpuDevice {
    /// The device of `device`, for adapter code that makes devices outside
    /// the binding surface.
    #[must_use]
    pub fn new(device: mln_runtime::Device) -> Self {
        Self(Arc::new(device))
    }

    /// The wrapped device of mln-rs's Rust API, for adapter code outside the
    /// binding surface.
    #[must_use]
    pub fn inner(&self) -> &mln_runtime::Device {
        &self.0
    }
}

impl std::fmt::Debug for GpuDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("GpuDevice").field(&self.0.backend()).finish()
    }
}
