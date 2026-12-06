use super::style_path;

/// mln-rs-style-derive depends on none of mln-rs-style, mln-rs-engine and
/// mln-rs, so the path it gets is `::mln_style`, which the compiler then
/// reports as a missing crate.
#[test]
fn a_package_that_depends_on_no_mln_rs_crate_gets_mln_style() {
    let path = style_path().unwrap();

    assert_eq!(path.to_string(), ":: mln_style");
}
