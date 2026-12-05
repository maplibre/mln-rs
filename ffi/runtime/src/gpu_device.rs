//! The GPU devices that render sessions render on
//! ([`crate::api::gpu_device`]): the backends that this build draws with, and
//! what a device can do.

use mln_runtime::BackendType;

use crate::api::render_target::{OpenGlContextProviders, RenderBackend, RenderBackends};

/// The backends that this build draws with on this platform, in the order in
/// which a device without a backend of its own tries them.
pub const BACKENDS: &[BackendType] = &[
    #[cfg(backend_metal)]
    BackendType::Metal,
    #[cfg(backend_vulkan)]
    BackendType::Vulkan,
    #[cfg(backend_d3d12)]
    BackendType::D3D12,
    // OpenGL comes through EGL, and on Windows through WGL.
    #[cfg(backend_gl)]
    BackendType::OpenGL,
    #[cfg(all(feature = "webgpu", not(target_family = "wasm")))]
    BackendType::WebGPU,
    // A browser build has one of the two.
    #[cfg(all(target_family = "wasm", feature = "webgpu"))]
    BackendType::WebGPU,
    #[cfg(all(target_family = "wasm", feature = "gl", not(feature = "webgpu")))]
    BackendType::OpenGL,
];

impl From<BackendType> for RenderBackend {
    fn from(backend: BackendType) -> Self {
        match backend {
            BackendType::Metal => Self::Metal,
            BackendType::Vulkan => Self::Vulkan,
            BackendType::OpenGL => Self::OpenGl,
            BackendType::WebGPU => Self::WebGpu,
            BackendType::D3D12 => Self::D3d12,
        }
    }
}

impl From<RenderBackend> for BackendType {
    fn from(backend: RenderBackend) -> Self {
        match backend {
            RenderBackend::Metal => Self::Metal,
            RenderBackend::Vulkan => Self::Vulkan,
            RenderBackend::OpenGl => Self::OpenGL,
            RenderBackend::WebGpu => Self::WebGPU,
            RenderBackend::D3d12 => Self::D3D12,
        }
    }
}

/// The backends that this build draws with.
#[must_use]
pub fn supported_backends() -> RenderBackends {
    BACKENDS.iter().map(|&backend| RenderBackend::from(backend)).collect()
}

/// The platform APIs whose OpenGL contexts an OpenGL device wraps: EGL on
/// Linux, FreeBSD, macOS (ANGLE), Android and `OpenHarmony`, WGL on
/// Windows, and WebGL in a browser build that draws with OpenGL.
#[must_use]
pub fn open_gl_context_providers() -> OpenGlContextProviders {
    if cfg!(all(target_family = "wasm", feature = "gl", not(feature = "webgpu"))) {
        OpenGlContextProviders::WEB_GL
    } else if cfg!(all(backend_gl, windows)) {
        OpenGlContextProviders::WGL
    } else if cfg!(all(backend_gl, unix)) {
        OpenGlContextProviders::EGL
    } else {
        OpenGlContextProviders::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_supported_backends_name_each_backend_once() {
        let backends = supported_backends();
        assert_eq!(backends.iter().count(), BACKENDS.len());
        assert_eq!(backends.contains(RenderBackend::Metal), cfg!(backend_metal));
    }

    #[test]
    fn each_platform_has_one_open_gl_context_provider() {
        let expected = if cfg!(all(backend_gl, windows)) {
            OpenGlContextProviders::WGL
        } else if cfg!(all(backend_gl, unix)) {
            OpenGlContextProviders::EGL
        } else {
            OpenGlContextProviders::NONE
        };
        assert_eq!(open_gl_context_providers(), expected);
    }
}
