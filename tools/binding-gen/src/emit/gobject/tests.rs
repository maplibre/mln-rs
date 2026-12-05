use std::path::Path;

use super::*;
use crate::snapshot;

/// What the emitter writes for every kind of item, as the snapshot in
/// tests/fixtures/surface/gobject has it: the header under `header/`,
/// formatted as dprint formats it, and the adapter under `adapter/`.
#[test]
#[cfg_attr(
    any(target_os = "android", target_env = "ohos"),
    ignore = "reads the fixtures, which the device's copy of this package lacks"
)]
fn fixture_surface_emits_its_snapshot() {
    let api = snapshot::surface();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = snapshot::fixtures().join("surface/gobject");
    let mut header = emit(&api).unwrap();
    match crate::cppfmt::format_headers(&repo, &mut header) {
        Ok(()) => {
            let header: Vec<(PathBuf, String)> =
                header.into_iter().map(|output| (output.path, output.contents)).collect();
            snapshot::check_dir(&dir.join("header"), &header);
        }
        // Without dprint, the header compares as the formatter would leave
        // it.
        Err(crate::cppfmt::Error::Missing(_)) => {
            for output in header {
                let committed = std::fs::read_to_string(dir.join("header").join(&output.path)).unwrap_or_default();
                assert_eq!(crate::cppfmt::normalized(&committed), crate::cppfmt::normalized(&output.contents));
            }
        }
        Err(error) => panic!("{error}"),
    }
    let adapter: Vec<(PathBuf, String)> = adapter(&api)
        .unwrap()
        .into_iter()
        .map(|output| (output.path.strip_prefix(ADAPTER_DIR).unwrap().to_owned(), output.contents))
        .collect();
    snapshot::check_dir(&dir.join("adapter"), &adapter);
}

/// The plan leaves out what it has no form for, with the reason, rather
/// than failing.
#[test]
fn unsupported_items_are_left_out_with_a_reason() {
    let api = snapshot::surface();
    let index = Index::new(&api);
    let plan = plan::Plan::new(&index).unwrap();
    assert!(plan.skipped.iter().all(|(_, reason)| !reason.is_empty()));
    assert!(plan.functions.iter().any(plan::GFunction::is_async));
    assert!(!plan.streams.is_empty());
}
