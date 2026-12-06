//! The expansions of `#[derive(PropertySet)]` that compile, and the errors of
//! those that don't: `TRYBUILD=overwrite` writes the errors anew.

#[test]
fn each_set_in_pass_compiles_and_each_in_fail_gives_its_error() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/property_set_derive/pass/*.rs");
    cases.compile_fail("tests/property_set_derive/fail/*.rs");
}
