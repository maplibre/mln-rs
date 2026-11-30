//! The counts' matchers, and a check that the checkout's counts match
//! `baseline.toml`, as `mise run ratchet` does.

use std::path::Path;

use super::{RULES, Source, is_test_file, read_baseline, scan, test_attribute_end};

/// The counts of `text` at `path`, in `RULES`' order, as the scan counts a
/// file that is all test code when `test_file` is set.
fn counts(path: &str, text: &str, test_file: bool) -> [usize; RULES.len()] {
    let mut source = Source::new(path, text);
    if test_file {
        source.tests.fill(true);
    }
    source.counts()
}

#[test]
fn counts_wall_clock_reads_and_waits_in_tests() {
    let cases = [
        ("let start = Instant::now();", 1),
        ("assert_eq!(\"start.elapsed()\", name); /* thread::sleep(delay) */", 0),
        ("return/* now */Instant::now();", 1),
        ("let now = std::time::SystemTime::now();", 1),
        ("let since = SystemTime::UNIX_EPOCH.elapsed();", 1),
        ("assert!(start.elapsed() < LIMIT); let waited = sent.elapsed().as_secs_f64();", 2),
        ("std::thread::sleep(Duration::from_millis(5));", 1),
        ("thread::sleep(delay); thread::park_timeout(delay);", 2),
        ("let value = receiver.recv_timeout(delay).unwrap();", 1),
        ("let (guard, _) = condvar.wait_timeout_while(guard, delay, |done| !*done).unwrap();", 1),
        ("let status = child.wait_timeout(delay).unwrap();", 1),
        ("condvar.wait_for(&mut guard, delay); condvar.wait_until(&mut guard, deadline);", 2),
        ("condvar.wait_while_for(&mut guard, |busy| *busy, delay);", 1),
        ("let guard = mutex.try_lock_for(delay);", 1),
        ("tokio::time::sleep(delay).await; tokio::time::timeout(delay, done).await;", 2),
        ("async_std::task::sleep(delay).await;", 1),
        ("smol::Timer::after(delay).await; async_io::Timer::interval(delay);", 2),
        ("futures_timer::Delay::new(delay).await;", 1),
        ("unsafe { libc::usleep(5) }; unsafe { libc::clock_gettime(CLOCK, &mut now) };", 2),
        ("unsafe { windows::Win32::System::Threading::Sleep(5) };", 1),
        ("let now = js_sys::Date::now();", 1),
        ("window.set_timeout_with_callback_and_timeout_and_arguments_0(&callback, 5);", 1),
        ("let now = clock.now(); clock.advance(delay); clock.sleep(delay);", 0),
        ("let waited = transition.elapsed(clock.now()); let spent = elapsed(now, since);", 0),
        ("log.wait_for(|event| event.loaded); held.wait_until(|frame| frame.done);", 0),
        ("assert_eq!(operations[0], Operation::Sleep(delay));", 0),
        ("let value = receiver.recv().unwrap(); // not recv_timeout, not Instant::now()", 0),
    ];
    for (code, clock) in cases {
        let text = format!("#[cfg(test)]\nmod tests {{\n    fn case() {{\n        {code}\n    }}\n}}\n");
        assert_eq!(counts("crates/a/src/lib.rs", &text, false)[2], clock, "{code}");
    }
}

/// A file's `use` declarations, which count none, give the clocks the names
/// that its calls count by.
#[test]
fn counts_a_clock_by_the_name_its_import_gives_it() {
    let cases = [
        ("use std::thread::{self, sleep};", "sleep(DELAY);", 1),
        ("use std::thread::sleep as nap;", "nap(DELAY); sleep(DELAY);", 1),
        ("use std::thread::*;", "sleep(DELAY); park_timeout(DELAY);", 2),
        ("use std::thread as t;", "t::sleep(DELAY);", 1),
        ("use std::{\n    thread::sleep,\n    time::Duration,\n};", "sleep(DELAY);", 1),
        ("use std::time::Instant as WallClock;", "let start = WallClock::now();", 1),
        ("use std::time;", "let start = time::Instant::now();", 1),
        ("use tokio::time::{sleep, timeout};", "sleep(DELAY).await; timeout(DELAY, done).await;", 2),
        ("use async_std::task;", "task::sleep(DELAY).await;", 1),
        ("use smol::Timer;", "Timer::after(DELAY).await;", 1),
        ("use futures_timer::Delay;", "Delay::new(DELAY).await;", 1),
        ("use libc::nanosleep;", "unsafe { nanosleep(&span, null_mut()) };", 1),
        ("use windows::Win32::System::Threading::Sleep;", "unsafe { Sleep(5) };", 1),
        // Names that the imports don't bind to a clock.
        ("use std::thread::sleep;", "clock.sleep(DELAY); sleep_for(&clock); held::sleep(DELAY);", 0),
        ("use std::thread::sleep;", "fn sleep(clock: &Clock) {}", 0),
        ("use crate::support::sleep;", "sleep(DELAY);", 0),
        ("", "sleep(DELAY); nap(DELAY); Timer::after(DELAY);", 0),
    ];
    for (imports, calls, clock) in cases {
        let text = format!("{imports}\n\nfn wait() {{\n    {calls}\n}}\n");
        assert_eq!(counts("crates/a/tests/wait.rs", &text, true)[2], clock, "{imports} {calls}");
    }
}

/// A `#[cfg(test)]` item ends at its own closing brace, whatever braces and
/// semicolons its comments and literals hold: the test code inside it counts
/// as tests, and the library code after it as the library's.
#[test]
fn a_test_item_ends_at_its_brace_outside_comments_and_literals() {
    let cases = [
        r#""};\n""#,
        r#""{""#,
        r#""\"}""#,
        r#"b"};""#,
        "\"first\n}\n;last\"",
        r##"r#"}"; {"#"##,
        r#"r"\" == "}""#,
        "'}'",
        "'{'",
        r"'\''.to_string() + &'}'.to_string()",
        "PhantomData::<&'static str> as '{'",
        "/* }; */ 0",
        "/* /* } */ }; */ 0",
        "/* {\n} */ 0",
    ];
    for literal in cases {
        let text = format!(
            "#[cfg(test)]\nmod tests {{\n    fn literal() {{\n        let text = {literal};\n    }}\n\n    \
             fn after() {{\n        let start = Instant::now();\n    }}\n}}\n\nfn library() {{\n    \
             let value = parse().unwrap();\n}}\n"
        );
        assert_eq!(counts("crates/a/src/lib.rs", &text, false)[..3], [1, 0, 1], "{literal}");
    }
}

#[test]
fn counts_each_line_that_traces_a_test_to_the_cpp_suite() {
    let cases = [
        ("// gtest: TileCover.Antimeridian, from tile_cover.test.cpp", 1),
        ("// Port-only: checks what C++ checks", 1),
        ("// stub_file_source.hpp's mock", 1),
        ("// as mbgl does", 1),
        ("fn gtest_tile_cover() {}", 1),
        ("// gtests-data: the test/tile gtests", 1),
        ("// the tile covers the antimeridian", 0),
        ("let cpp = \"c++\"; let gtester = 1;", 0),
    ];
    for (line, port) in cases {
        let text = format!("#[cfg(test)]\nmod tests {{\n    {line}\n}}\n");
        assert_eq!(counts("crates/a/src/lib.rs", &text, false)[3], port, "{line}");
    }
}

#[test]
fn counts_a_test_file_named_for_gtest_once() {
    let text = "#[test]\nfn draws() {}\n";
    for (path, port) in [
        ("crates/a/src/tests/gtest_sky.rs", 1),
        ("crates/a/src/tests/util_gtest/color.rs", 1),
        ("crates/a/src/tests/sky.rs", 0),
        ("crates/a/src/tests/gtester.rs", 0),
    ] {
        assert_eq!(counts(path, text, true)[3], port, "{path}");
    }
    assert_eq!(counts("crates/a/src/gtest_sky.rs", text, false)[3], 0, "a library file isn't a test file");
}

/// The clock counts in test code, and the port in all code but the
/// libraries of `vendor/`, which credit the code they keep.
#[test]
fn counts_the_clock_in_tests_and_port_traces_everywhere() {
    let text = "// Ported from the C++ core's gtest suite.\nfn wait() {\n    let start = Instant::now();\n    \
                std::thread::sleep(DELAY);\n}\n";
    for (path, test_file, counts_of) in [
        ("crates/a/src/lib.rs", false, [0, 1]),
        ("examples/a/src/main.rs", false, [0, 1]),
        ("tools/a/build.rs", false, [0, 1]),
        ("vendor/a/src/lib.rs", false, [0, 0]),
        ("vendor/a/tests/wait.rs", true, [2, 1]),
        ("crates/a/tests/wait.rs", true, [2, 1]),
        ("patches/a/src/lib.rs", true, [0, 0]),
        ("tools/ratchet/src/tests.rs", true, [0, 0]),
    ] {
        assert_eq!(counts(path, text, test_file)[2..], counts_of, "{path}");
    }
}

#[test]
fn test_files_are_under_tests_or_in_cfg_test_modules() {
    let modules = Source::new("crates/a/src/map.rs", "#[cfg(test)]\nmod tests;\n").test_modules();
    for (path, test) in [
        ("crates/a/tests/api.rs", true),
        ("examples/desktop/tests/style.rs", true),
        ("crates/a/src/map/tests.rs", true),
        ("crates/a/src/map/tests/camera.rs", true),
        ("crates/a/src/tests/camera.rs", false),
        ("src/layer/tests/x.rs", false),
        ("crates/a/src/map.rs", false),
    ] {
        assert_eq!(is_test_file(path, &modules), test, "{path}");
    }
}

#[test]
#[cfg_attr(
    any(target_os = "android", target_env = "ohos"),
    ignore = "scans the checkout, which the device's copy of this package lacks"
)]
fn the_baseline_is_up_to_date() {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR").unwrap();
    let manifest_dir = Path::new(&manifest_dir);
    let baseline = read_baseline(&manifest_dir.join("baseline.toml")).unwrap();
    let current = scan(&manifest_dir.join("../..")).unwrap();
    assert!(current == baseline, "the counts differ from tools/ratchet/baseline.toml: run `mise run ratchet`");
}

/// A `cfg` gates test code when every build it allows is a test build,
/// whatever order its predicates come in.
#[test]
fn a_cfg_gates_tests_when_it_needs_test() {
    let cases = [
        ("#[cfg(test)]", true),
        ("#[cfg(test)] mod tests {", true),
        ("#[cfg(all(test, unix))]", true),
        ("#[cfg(all(unix, test))]", true),
        ("#[cfg(all(not(target_family = \"wasm\"), test))]", true),
        ("#[cfg(any(test, feature = \"bench\"))]", false),
        ("#[cfg(all(any(test, feature = \"bench\"), unix))]", false),
        ("#[cfg(not(test))]", false),
        ("#[cfg(all(unix, not(test)))]", false),
        ("#[cfg(tests)]", false),
        ("#[cfg(test /* only */)]", true),
        ("#[cfg(all(flavor = \"a, test, b\", unix))]", false),
    ];
    for (line, test_only) in cases {
        assert_eq!(test_only, test_attribute_end(line).is_some(), "{line}");
    }
    assert_eq!(Some("#[cfg(test)] ".len()), test_attribute_end("#[cfg(test)] mod tests {"));
}
