//! `ratchet [--update]`: fails when a file has more of a counted pattern than
//! recorded (`mise run ratchet`).
//!
//! Two counts per Rust file, in the libraries' non-test code (`src/`,
//! `crates/*/src`, `vendor/*/src`, minus `#[cfg(test)]` items and the files of
//! `#[cfg(test)] mod name;` modules):
//!
//! - `panic`: `.unwrap()`, `.expect(`, `panic!`, `unreachable!`, `todo!` and
//!   `unimplemented!`. A panic takes down the embedding app: where an input or
//!   a state can fail, return the error.
//! - `borrow`: `.borrow()` and `.borrow_mut()`, each a `RefCell` borrow that
//!   panics when it overlaps a conflicting one. The scan can't see types, so a
//!   file that names the `Borrow` or `BorrowMut` trait and never `RefCell` counts
//!   none: its calls are the trait's.
//!
//! One in the workspace's test code (`#[cfg(test)]` items, the files of their
//! modules, and the files under a package's `tests/`):
//!
//! - `clock`: calls that read the wall clock or wait out a timeout:
//!   `Instant::now`, `SystemTime::now`, `.elapsed()`, `thread::sleep`, `recv_timeout`,
//!   `wait_timeout` and `park_timeout`, and their kin in the crates the
//!   workspace can depend on, such as `tokio::time::sleep`, smol's `Timer`,
//!   libc's `nanosleep` and `parking_lot`'s timed waits, also under the names a
//!   `use` gives them (`use std::thread::sleep as nap;`, then `nap(`). A test
//!   that reads the wall clock or waits out a timeout passes or fails with its
//!   machine's speed; read time from a held clock and wait on events instead.
//!
//! And one in all of the workspace's Rust code but `vendor/`'s libraries,
//! which credit the third-party code they keep:
//!
//! - `port`: lines that trace code to the C++ suite it was ported from, such
//!   as a `// gtest:` marker, a `.cpp` or `.hpp` file, `Port-only`, or a
//!   mention of `C++`, `gtest` or `gtests` (also as part of a name, such as
//!   `gtest_sky`) or `mbgl`, and once more for a test file whose path names
//!   `gtest` or `gtests`. Code answers to mln-rs's contracts, and a test's name
//!   says which.
//!
//! `patches/` and this tool, whose tests name the patterns, count neither
//! `clock` nor `port`.
//!
//! `tools/ratchet/baseline.toml` records the counts. A file absent from it allows
//! none, and a count above its baseline fails. A count below its baseline also
//! fails until `--update` lowers it, so the baseline only shrinks. `--update`
//! never raises a count or adds a file: a change that needs more raises the count
//! by hand, where the review sees it. When a file moves, rename its key by hand.

mod clock;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::LazyLock;

use regex::Regex;

const USAGE: &str = "usage: ratchet [--update]

--update lowers the baseline's counts to the current ones.";

/// A count, and what its error tells a change that raises it.
struct Rule {
    name: &'static str,
    advice: &'static str,
}

/// The rules, in the order of `Counts` and the baseline.
const RULES: [Rule; 4] = [
    Rule { name: "panic", advice: "Return errors instead of panicking in library code." },
    Rule { name: "borrow", advice: "Give state one owner instead of borrowing it from a RefCell." },
    Rule { name: "clock", advice: "Read time from a held clock and wait on events in tests." },
    Rule { name: "port", advice: "Describe code in mln-rs's terms, and name a test for the behavior it checks." },
];

/// Each rule's count per file, for the files whose count isn't zero.
type Counts = [BTreeMap<String, usize>; RULES.len()];

static LIBRARY_SOURCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:src/|(?:crates|vendor)/[^/]+/src/)").unwrap());
static PANIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.unwrap\(\)|\.expect\(|\b(?:panic|unreachable|todo|unimplemented)!\s*[(\[{]").unwrap()
});
static BORROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.borrow(?:_mut)?\(\)").unwrap());
static BORROW_TRAIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bBorrow(?:Mut)?\b").unwrap());
static REF_CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bRefCell\b").unwrap());
static TEST_DIRECTORY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:(?:crates|vendor|examples|tools)/[^/]+/)?tests/").unwrap());
static UNSCANNED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:patches|tools/ratchet)/").unwrap());
static THIRD_PARTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^vendor/").unwrap());
static PORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"C\+\+|(?:\b|_)gtests?(?:\b|_)|\bmbgl\b|\bPort-only\b|\w\.[ch]pp\b").unwrap());
static PORTED_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[/_])gtests?(?:[_./]|$)").unwrap());
static PATH_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^#\[path\s*=\s*"([^"]+)"\]"#).unwrap());
static MOD_DECLARATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;").unwrap());

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let update = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--update"] => true,
        ["-h" | "--help"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match run(update) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("ratchet: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Whether every count matches its baseline.
fn run(update: bool) -> Result<bool, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baseline.toml");
    let current = scan(&root)?;
    let mut baseline = read_baseline(&baseline_path)?;
    let mut errors = Vec::new();
    for ((rule, found), allowed) in RULES.iter().zip(&current).zip(&baseline) {
        for path in allowed.keys().chain(found.keys()).collect::<BTreeSet<_>>() {
            let have = found.get(path).copied().unwrap_or(0);
            let limit = allowed.get(path).copied().unwrap_or(0);
            if have > limit {
                errors.push(format!("{path}: {have} {}, baseline {limit}. {}", rule.name, rule.advice));
            } else if have < limit && !update {
                errors.push(format!("{path}: {have} {}, baseline {limit}; run `mise run ratchet --update`", rule.name));
            }
        }
    }
    if update {
        for (allowed, found) in baseline.iter_mut().zip(&current) {
            allowed.retain(|path, limit| {
                found.get(path).is_some_and(|&have| {
                    *limit = (*limit).min(have);
                    true
                })
            });
        }
        write_baseline(&baseline_path, &baseline)?;
    }
    for error in &errors {
        eprintln!("error: {error}");
    }
    let totals: Vec<String> = RULES
        .iter()
        .zip(&current)
        .map(|(rule, found)| format!("{}: {}", rule.name, found.values().sum::<usize>()))
        .collect();
    println!("{}", totals.join(", "));
    Ok(errors.is_empty())
}

/// The counts of the Rust files that Git tracks or would track.
fn scan(root: &Path) -> Result<Counts, String> {
    let output = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "*.rs"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("git: {error}"))?;
    if !output.status.success() {
        return Err(format!("git ls-files: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let files = String::from_utf8(output.stdout).map_err(|error| format!("git ls-files: {error}"))?;
    let mut texts = Vec::new();
    for path in files.split('\0').filter(|path| !path.is_empty() && !path.contains("/testdata/")) {
        match std::fs::read_to_string(root.join(path)) {
            Ok(text) => texts.push((path, text)),
            // Deleted but still in the index, a submodule, or not UTF-8.
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::IsADirectory | ErrorKind::InvalidData) => {}
            Err(error) => return Err(format!("{path}: {error}")),
        }
    }
    let mut sources: Vec<Source> = texts.iter().map(|(path, text)| Source::new(path, text)).collect();
    let test_prefixes: Vec<String> = sources.iter().flat_map(Source::test_modules).collect();
    for source in &mut sources {
        if is_test_file(source.path, &test_prefixes) {
            source.tests.fill(true);
        }
    }
    let mut result = Counts::default();
    for source in &sources {
        for (found, count) in result.iter_mut().zip(source.counts()) {
            if count > 0 {
                found.insert(source.path.to_owned(), count);
            }
        }
    }
    Ok(result)
}

/// Whether the file at `path` is all test code: under a package's `tests/`, or
/// in one of `test_modules`, the prefixes from [`Source::test_modules`].
fn is_test_file(path: &str, test_modules: &[String]) -> bool {
    TEST_DIRECTORY.is_match(path) || test_modules.iter().any(|prefix| path.starts_with(prefix))
}

/// A Rust file, and which of its lines are test code.
struct Source<'a> {
    path: &'a str,
    lines: Vec<&'a str>,
    tests: Vec<bool>,
}

impl<'a> Source<'a> {
    fn new(path: &'a str, text: &'a str) -> Self {
        let lines: Vec<&str> = text.lines().collect();
        let tests = test_lines(&lines);
        Self { path, lines, tests }
    }

    /// The counts, in `RULES`' order: the library rules' over its code outside
    /// tests, the clock's over its tests, and the port's over all of it.
    fn counts(&self) -> [usize; RULES.len()] {
        let [panic, borrow] = if LIBRARY_SOURCE.is_match(self.path) { self.library_counts() } else { [0, 0] };
        let [clock, port] =
            if UNSCANNED.is_match(self.path) { [0, 0] } else { [self.clock_count(), self.port_count()] };
        [panic, borrow, clock, port]
    }

    fn library_counts(&self) -> [usize; 2] {
        let code: Vec<&str> =
            self.lines.iter().zip(&self.tests).filter(|(_, test)| !**test).map(|(line, _)| code_part(line)).collect();
        let panic = code.iter().map(|line| PANIC.find_iter(line).count()).sum();
        let trait_only =
            code.iter().any(|line| BORROW_TRAIT.is_match(line)) && !code.iter().any(|line| REF_CELL.is_match(line));
        let borrow = if trait_only { 0 } else { code.iter().map(|line| BORROW.find_iter(line).count()).sum() };
        [panic, borrow]
    }

    /// The clock reads in test code, outside its comments and literals.
    fn clock_count(&self) -> usize {
        let mut within = Within::Code;
        let code: Vec<String> = self
            .lines
            .iter()
            .zip(&self.tests)
            .filter_map(|(line, test)| {
                let code = code_outside_literals(line, &mut within);
                test.then_some(code)
            })
            .collect();
        clock::count(&code.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// The lines that trace code to the C++ suite, but in a library that
    /// keeps third-party code, and once more for a test file named for it.
    fn port_count(&self) -> usize {
        let third_party = THIRD_PARTY.is_match(self.path);
        let lines = self.lines.iter().zip(&self.tests).filter(|(_, test)| **test || !third_party);
        let whole_file = !self.tests.contains(&false);
        let ported_name = whole_file && PORTED_PATH.is_match(self.path);
        lines.filter(|(line, _)| PORT.is_match(line)).count() + usize::from(ported_name)
    }

    /// Path prefixes of the files of the `#[cfg(test)] mod name;` modules.
    fn test_modules(&self) -> Vec<String> {
        let Some((parent, name)) = self.path.rsplit_once('/') else {
            return Vec::new();
        };
        let directory = match name {
            "lib.rs" | "main.rs" | "mod.rs" => parent.to_owned(),
            _ => format!("{parent}/{}", name.strip_suffix(".rs").unwrap_or(name)),
        };
        let mut prefixes = Vec::new();
        let mut explicit = None;
        for (line, _) in self.lines.iter().zip(&self.tests).filter(|(_, test)| **test) {
            let line = line.trim();
            if let Some(attribute) = PATH_ATTRIBUTE.captures(line) {
                // Relative to the declaring file's directory.
                explicit = Some(format!("{parent}/{}", &attribute[1]));
            }
            if let Some(declaration) = MOD_DECLARATION.captures(line) {
                let module = &declaration[1];
                match explicit.take() {
                    Some(path) => prefixes.push(path),
                    None => prefixes.extend([format!("{directory}/{module}.rs"), format!("{directory}/{module}/")]),
                }
            }
        }
        prefixes
    }
}

/// The line without its `//` comment, skipping `//` inside string literals.
fn code_part(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if in_string => index += 1,
            b'"' => in_string = !in_string,
            b'/' if !in_string && bytes.get(index + 1) == Some(&b'/') => return &line[..index],
            _ => {}
        }
        index += 1;
    }
    line
}

/// Index past the item at `start`, by counting braces from its first line
/// outside comments and literals.
fn block_end(lines: &[&str], start: usize) -> usize {
    let mut depth = 0;
    let mut opened = false;
    let mut within = Within::Code;
    for (index, line) in lines.iter().enumerate().skip(start) {
        let line = &code_outside_literals(line, &mut within);
        if depth == 0 && line.split_once(';').is_some_and(|(before, _)| !before.contains('{')) {
            return index + 1;
        }
        depth += line.matches('{').count().cast_signed() - line.matches('}').count().cast_signed();
        opened |= line.contains('{');
        if depth <= 0 && opened {
            return index + 1;
        }
    }
    lines.len()
}

/// Where a line of code begins: in code, or inside a string, raw string (with
/// its `#`s) or block comment (at its nesting depth) that an earlier line
/// opened.
#[derive(Clone, Copy)]
enum Within {
    Code,
    String,
    RawString(usize),
    Comment(usize),
}

/// The code of `line`, which begins `within` and leaves it where the next line
/// begins: without its comments and the contents of its string and character
/// literals, whose braces and semicolons don't end an item.
fn code_outside_literals(line: &str, within: &mut Within) -> String {
    let chars: Vec<char> = line.chars().collect();
    let at = |index: usize| chars.get(index).copied();
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut code = String::new();
    let mut index = 0;
    while let Some(c) = at(index) {
        match *within {
            Within::String => match c {
                '\\' => index += 1,
                '"' => *within = Within::Code,
                _ => {}
            },
            Within::RawString(hashes) => {
                if c == '"' && (1..=hashes).all(|offset| at(index + offset) == Some('#')) {
                    index += hashes;
                    *within = Within::Code;
                }
            }
            Within::Comment(depth) => match (c, at(index + 1)) {
                ('*', Some('/')) => {
                    index += 1;
                    *within = if depth == 1 {
                        // A comment parts the tokens on either side of it.
                        code.push(' ');
                        Within::Code
                    } else {
                        Within::Comment(depth - 1)
                    };
                }
                ('/', Some('*')) => {
                    index += 1;
                    *within = Within::Comment(depth + 1);
                }
                _ => {}
            },
            Within::Code => match (c, at(index + 1)) {
                ('/', Some('/')) => break,
                ('/', Some('*')) => {
                    index += 1;
                    *within = Within::Comment(1);
                }
                ('"', _) => *within = Within::String,
                // A raw string, after any `b` or `c` of its prefix.
                ('r', _)
                    if index.checked_sub(1).and_then(at).is_none_or(|before| {
                        !is_ident(before)
                            || matches!(before, 'b' | 'c')
                                && index.checked_sub(2).and_then(at).is_none_or(|c| !is_ident(c))
                    }) =>
                {
                    let hashes = chars[index + 1..].iter().take_while(|&&c| c == '#').count();
                    if at(index + 1 + hashes) == Some('"') {
                        index += 1 + hashes;
                        *within = Within::RawString(hashes);
                    } else {
                        code.push(c);
                    }
                }
                // A character literal, which a lifetime's `'` doesn't close.
                ('\'', Some('\\')) => {
                    index = (index + 3..chars.len()).find(|&end| chars[end] == '\'').unwrap_or(chars.len());
                }
                ('\'', _) if at(index + 2) == Some('\'') => index += 2,
                _ => code.push(c),
            },
        }
        index += 1;
    }
    code
}

/// Where a `#[cfg(...)]` that builds its item only for tests ends on `line`:
/// one of `test`, or of `all(...)` with `test` among its predicates, in any
/// order. `any(..., test)` gates code that other builds have too.
fn test_attribute_end(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("#[cfg(")?;
    let close = rest.find(")]")?;
    let predicate = code_outside_literals(&rest[..close], &mut Within::Code);
    let predicate = predicate.trim();
    let test_only = predicate == "test"
        || predicate.strip_prefix("all(").and_then(|all| all.strip_suffix(')')).is_some_and(|all| {
            let mut depth = 0usize;
            let mut start = 0;
            let mut predicates = Vec::new();
            for (index, byte) in all.bytes().enumerate() {
                match byte {
                    b'(' => depth += 1,
                    b')' => depth = depth.saturating_sub(1),
                    b',' if depth == 0 => {
                        predicates.push(all[start..index].trim());
                        start = index + 1;
                    }
                    _ => {}
                }
            }
            predicates.push(all[start..].trim());
            predicates.contains(&"test")
        });
    let end = "#[cfg(".len() + close + ")]".len();
    test_only.then(|| end + line[end..].len() - line[end..].trim_start().len())
}

/// Whether each line is in a `#[cfg(test)]` item.
fn test_lines(lines: &[&str]) -> Vec<bool> {
    let mut tests = vec![false; lines.len()];
    let mut index = 0;
    while index < lines.len() {
        let stripped = lines[index].trim();
        let Some(attribute_end) = test_attribute_end(stripped) else {
            index += 1;
            continue;
        };
        // The gated item follows the attribute on its line or below any
        // further attributes.
        let mut start = if attribute_end < stripped.len() { index } else { index + 1 };
        while start < lines.len() && lines[start].trim().starts_with("#[") {
            start += 1;
        }
        let end = if start < lines.len() { block_end(lines, start) } else { lines.len() };
        tests[index..end].fill(true);
        index = end;
    }
    tests
}

fn read_baseline(path: &Path) -> Result<Counts, String> {
    let error = |message: String| format!("{}: {message}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| error(e.to_string()))?;
    let document = toml_edit::Document::parse(text).map_err(|e| error(e.to_string()))?;
    let mut baseline = Counts::default();
    for (rule, counts) in RULES.iter().zip(&mut baseline) {
        let rule = rule.name;
        let Some(item) = document.get(rule) else {
            continue;
        };
        let table = item.as_table().ok_or_else(|| error(format!("{rule} isn't a table")))?;
        for (file, count) in table {
            let count = count
                .as_integer()
                .and_then(|count| usize::try_from(count).ok())
                .ok_or_else(|| error(format!("{rule}.{file:?} isn't a count")))?;
            counts.insert(file.to_owned(), count);
        }
    }
    Ok(baseline)
}

fn write_baseline(path: &Path, baseline: &Counts) -> Result<(), String> {
    let mut text = String::from(
        "# Library panic sites and RefCell borrows, tests' wall-clock reads, and\n\
         # traces of the C++ port, per file (tools/ratchet).\n\
         # Counts only fall: `mise run ratchet --update` lowers them. Raise one by hand\n\
         # in the change that needs it.\n",
    );
    for (rule, counts) in RULES.iter().zip(baseline) {
        let _ = write!(text, "\n[{}]\n", rule.name);
        for (file, count) in counts {
            let _ = writeln!(text, "\"{file}\" = {count}");
        }
    }
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}
