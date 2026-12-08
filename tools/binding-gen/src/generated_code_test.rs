//! Fails when the committed generated files, such as ffi/runtime/api.json,
//! differ from what the generator writes for the binding surface.

use std::path::Path;

#[test]
#[cfg_attr(
    any(target_os = "android", target_env = "ohos"),
    ignore = "reads ffi/runtime, which the device's copy of this package lacks"
)]
fn generated_code_is_up_to_date() {
    let repo = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let stale = binding_gen::stale(&repo).unwrap_or_else(|errors| panic!("{errors}"));
    assert!(
        stale.is_empty(),
        "generated bindings are out of date: {stale:?}\nRegenerate them with `mise run generate:bindings`."
    );
}
