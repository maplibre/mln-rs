//! The `clock` count: the calls in test code that read the wall clock or wait
//! out a timeout, by the paths that the workspace's dependencies give them and
//! by the names that a file's `use` declarations give them.

use std::sync::LazyLock;

use regex::Regex;

/// Calls that count by the path they're written with, whatever the file
/// imports: the standard library's clocks, sleeps and timed waits, an
/// `.elapsed()` without arguments, as `Instant`'s and `SystemTime`'s read the
/// clock where a held clock's take its time, the timers of the async runtimes,
/// libc's and Win32's clocks and sleeps, the browser's clock and timers, and
/// `parking_lot`'s timed waits, which take a guard where a wait on an event
/// takes a closure.
static CALLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(?:Instant::now|SystemTime::now|thread::sleep\w*|recv_timeout|wait_timeout\w*",
        r"|park_timeout\w*|tokio::time::(?:sleep\w*|timeout\w*|interval\w*)",
        r"|async_std::(?:task::sleep|future::timeout|io::timeout)|(?:smol|async_io)::Timer::\w+",
        r"|futures_timer::Delay::new|libc::(?:sleep|usleep|nanosleep|clock_gettime|clock_nanosleep|gettimeofday|time)",
        r"|Threading::Sleep(?:Ex)?|GetTickCount(?:64)?|QueryPerformanceCounter|GetSystemTime\w*|Date::now",
        r"|set_(?:timeout|interval)_with_\w+)\b",
        r"|\.elapsed\(\s*\)",
        r"|\.wait_(?:for|until)\(\s*&mut\b|\.wait_while_(?:for|until)\(|\.try_(?:lock|read|write|upgradable_read)\w*_(?:for|until)\(",
    ))
    .unwrap()
});

/// The items whose calls count once a `use` names them, or a module or type
/// on their path, under the name it gives them.
const ITEMS: [&str; 40] = [
    "std::thread::sleep",
    "std::thread::sleep_ms",
    "std::thread::sleep_until",
    "std::thread::park_timeout",
    "std::thread::park_timeout_ms",
    "std::time::Instant::now",
    "std::time::SystemTime::now",
    "web_time::Instant::now",
    "web_time::SystemTime::now",
    "tokio::time::sleep",
    "tokio::time::sleep_until",
    "tokio::time::timeout",
    "tokio::time::timeout_at",
    "tokio::time::interval",
    "tokio::time::interval_at",
    "tokio::time::Instant::now",
    "async_std::task::sleep",
    "async_std::future::timeout",
    "async_std::io::timeout",
    "smol::Timer::after",
    "smol::Timer::at",
    "smol::Timer::interval",
    "smol::Timer::interval_at",
    "async_io::Timer::after",
    "async_io::Timer::at",
    "async_io::Timer::interval",
    "async_io::Timer::interval_at",
    "futures_timer::Delay::new",
    "libc::sleep",
    "libc::usleep",
    "libc::nanosleep",
    "libc::clock_gettime",
    "libc::clock_nanosleep",
    "libc::gettimeofday",
    "libc::time",
    "windows::Win32::System::Threading::Sleep",
    "windows::Win32::System::Threading::SleepEx",
    "windows_sys::Win32::System::Threading::Sleep",
    "windows_sys::Win32::System::Threading::SleepEx",
    "js_sys::Date::now",
];

static USE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:pub(?:\([^)]*\))?\s+)?use\s+").unwrap());

/// The clock calls in `code`, test code without its comments. A `use`
/// declaration names a clock without reading it, so its lines count none.
pub(crate) fn count(code: &[&str]) -> usize {
    let mut imports = Vec::new();
    let mut in_use = vec![false; code.len()];
    let mut index = 0;
    while index < code.len() {
        let line = code[index].trim_start();
        let Some(keyword) = USE.find(line) else {
            index += 1;
            continue;
        };
        // A declaration can span lines, up to its `;`.
        let mut declaration = line[keyword.end()..].to_owned();
        let start = index;
        while !declaration.contains(';') && index + 1 < code.len() {
            index += 1;
            declaration.push(' ');
            declaration.push_str(code[index]);
        }
        in_use[start..=index].fill(true);
        let tree = declaration.split(';').next().unwrap_or_default();
        imports.extend(parse_use(tree));
        index += 1;
    }
    let names: Vec<String> = imports.iter().flat_map(Import::names).collect();
    code.iter().zip(&in_use).filter(|(_, in_use)| !**in_use).map(|(line, _)| calls_in(line, &names)).sum()
}

/// The calls on `line`: those of [`CALLS`], and of `names`, each counted once
/// where the two overlap.
fn calls_in(line: &str, names: &[String]) -> usize {
    let mut found: Vec<(usize, usize)> = CALLS.find_iter(line).map(|call| (call.start(), call.end())).collect();
    for name in names {
        found.extend(
            line.match_indices(name.as_str())
                .map(|(start, _)| (start, start + name.len()))
                .filter(|&(start, end)| is_call(line, start, end)),
        );
    }
    found.sort_unstable();
    let mut count = 0;
    let mut covered = 0;
    for (start, end) in found {
        count += usize::from(start >= covered);
        covered = covered.max(end);
    }
    count
}

/// Whether `line[start..end]` is a name that a call follows, not part of a
/// longer name or path, a method's name, or the name of a function that the
/// line defines.
fn is_call(line: &str, start: usize, end: usize) -> bool {
    let before = &line[..start];
    let joined = before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | ':'));
    let defined = before
        .trim_end()
        .strip_suffix("fn")
        .is_some_and(|rest| !rest.ends_with(|c: char| c == '_' || c.is_alphanumeric()));
    let after = &line[end..];
    let extended = after.starts_with(|c: char| c.is_alphanumeric() || c == '_');
    !joined && !defined && !extended && after.trim_start().starts_with('(')
}

/// What one path of a `use` declaration brings into scope.
struct Import {
    path: Vec<String>,
    /// The name it's in scope under, or `None` for a glob's items.
    name: Option<String>,
}

impl Import {
    /// The names, with their paths from this import, that call [`ITEMS`].
    fn names(&self) -> Vec<String> {
        ITEMS
            .iter()
            .filter_map(|item| {
                let segments: Vec<&str> = item.split("::").collect();
                let rest =
                    segments.strip_prefix(self.path.iter().map(String::as_str).collect::<Vec<_>>().as_slice())?;
                match &self.name {
                    Some(name) => {
                        Some(std::iter::once(name.as_str()).chain(rest.iter().copied()).collect::<Vec<_>>().join("::"))
                    }
                    None => (!rest.is_empty()).then(|| rest.join("::")),
                }
            })
            .collect()
    }
}

/// The imports of a `use` tree, such as `std::thread::{self, sleep as nap}`.
fn parse_use(tree: &str) -> Vec<Import> {
    let tokens = tokenize(tree);
    let mut imports = Vec::new();
    let mut position = 0;
    // A leading `::` names the crate root, as a bare path does.
    if tokens.first().map(String::as_str) == Some("::") {
        position = 1;
    }
    parse_tree(&tokens, &mut position, Vec::new(), &mut imports);
    imports
}

fn tokenize(tree: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = tree.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ':' if chars.peek() == Some(&':') => {
                chars.next();
                tokens.push("::".to_owned());
            }
            '{' | '}' | ',' | '*' => tokens.push(c.to_string()),
            c if c.is_alphanumeric() || c == '_' || c == '#' => {
                let mut word = c.to_string();
                while let Some(&next) = chars.peek().filter(|next| next.is_alphanumeric() || **next == '_') {
                    word.push(next);
                    chars.next();
                }
                tokens.push(word.trim_start_matches("r#").to_owned());
            }
            c if c.is_whitespace() => {}
            // Not a `use` tree this reads, such as a macro's.
            _ => break,
        }
    }
    tokens
}

/// Parses the tree at `tokens[*position..]` under `prefix` into `imports`.
fn parse_tree(tokens: &[String], position: &mut usize, mut prefix: Vec<String>, imports: &mut Vec<Import>) {
    while let Some(token) = tokens.get(*position) {
        *position += 1;
        match token.as_str() {
            "{" => {
                while tokens.get(*position).is_some_and(|token| token != "}") {
                    parse_tree(tokens, position, prefix.clone(), imports);
                    if tokens.get(*position).map(String::as_str) == Some(",") {
                        *position += 1;
                    }
                }
                *position += 1;
                return;
            }
            "*" => {
                imports.push(Import { path: prefix, name: None });
                return;
            }
            "::" | "," | "}" => return,
            segment => {
                if segment != "self" {
                    prefix.push(segment.to_owned());
                }
                match tokens.get(*position).map(String::as_str) {
                    Some("::") => *position += 1,
                    Some("as") => {
                        let name = tokens.get(*position + 1).cloned().unwrap_or_default();
                        *position += 2;
                        imports.push(Import { path: prefix, name: Some(name) });
                        return;
                    }
                    _ => {
                        let name = prefix.last().cloned().unwrap_or_default();
                        imports.push(Import { path: prefix, name: Some(name) });
                        return;
                    }
                }
            }
        }
    }
}
