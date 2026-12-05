//! Links the native module against the process that loads it: Apple's
//! linker leaves Node-API's symbols for the process to provide, and
//! OpenHarmony's are in its `ace_napi.z` library.

fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if matches!(os.as_str(), "macos" | "ios" | "tvos" | "visionos") {
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }
    if env == "ohos" {
        println!("cargo:rustc-link-lib=dylib=ace_napi.z");
    }
}
