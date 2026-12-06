//! Sets the cfgs of the native backends that the build draws with: a
//! backend's feature, on a platform that has the backend. They match the C
//! library's (ffi/c/build.rs), which turns on the same features here.
//!
//! - `backend_metal`: Metal, on Apple platforms.
//! - `backend_vulkan`: Vulkan, everywhere but Apple platforms other than macOS
//!   and the browser.
//! - `backend_d3d12`: D3D12, on Windows.
//! - `backend_gl`: OpenGL through EGL on Linux, FreeBSD, macOS (via ANGLE),
//!   Android and `OpenHarmony`, and through WGL on Windows.

fn main() {
    let feature = |name: &str| std::env::var_os(format!("CARGO_FEATURE_{}", name.to_uppercase())).is_some();
    let cfg = |name: &str| std::env::var(format!("CARGO_CFG_{}", name.to_uppercase())).unwrap_or_default();
    let family = cfg("target_family");
    let families: Vec<&str> = family.split(',').collect();
    let apple = cfg("target_vendor") == "apple";
    let macos = cfg("target_os") == "macos";
    let wasm = families.contains(&"wasm");
    let windows = families.contains(&"windows");
    let unix = families.contains(&"unix");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(backend_metal, backend_vulkan, backend_d3d12, backend_gl)");
    if feature("metal") && apple {
        println!("cargo::rustc-cfg=backend_metal");
    }
    if feature("vulkan") && (!apple || macos) && !wasm {
        println!("cargo::rustc-cfg=backend_vulkan");
    }
    if feature("d3d12") && windows {
        println!("cargo::rustc-cfg=backend_d3d12");
    }
    if feature("gl") && (windows || (unix && (!apple || macos))) {
        println!("cargo::rustc-cfg=backend_gl");
    }
}
