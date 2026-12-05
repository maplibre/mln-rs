//! The attribute macros' compile errors, as rustc reports them: each case of
//! `ui/pass` compiles and runs, and each case of `ui/fail` fails to compile
//! with the errors of its `.stderr`. Write those with `TRYBUILD=overwrite`
//! on the toolchain that rust-toolchain.toml pins, whose messages they
//! hold.

#[test]
fn macros_accept_the_surface_and_reject_what_breaks_its_rules() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/ui/pass/*.rs");
    cases.compile_fail("tests/ui/fail/*.rs");
}
