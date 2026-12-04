use super::*;
use crate::snapshot;

/// What the emitter writes for every kind of item, as the snapshot in
/// tests/fixtures/surface/python has it: the package under `package/` and
/// the adapter under `adapter/`.
#[test]
#[cfg_attr(
    any(target_os = "android", target_env = "ohos"),
    ignore = "reads the fixtures, which the device's copy of this package lacks"
)]
fn fixture_surface_emits_its_snapshot() {
    let api = snapshot::surface();
    let mut outputs: Vec<(PathBuf, String)> = emit(&api)
        .unwrap()
        .into_iter()
        .map(|output| (Path::new("package").join(output.path), output.contents))
        .collect();
    outputs.extend(adapter(&api).unwrap().into_iter().map(|output| {
        let name = output.path.strip_prefix(ADAPTER_DIR).unwrap().to_owned();
        (Path::new("adapter").join(name), output.contents)
    }));
    snapshot::check_dir(&snapshot::fixtures().join("surface/python"), &outputs);
}
