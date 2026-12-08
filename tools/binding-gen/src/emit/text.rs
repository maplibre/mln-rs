//! What every emitter writes alike: reflowed paragraphs, the words of an
//! id, lists and platform names, which each language wraps in its own
//! comment syntax, and the languages' own error types of each category of
//! error.

use mln_ffi_model::schema::{ErrorCategory, Platform};

/// The words that Go and Swift write in one case: `URL`, `ID`, `JSON`.
const INITIALISMS: &[&str] = &[
    "acl", "api", "ascii", "cpu", "css", "d3d12", "dma", "dns", "dxgi", "egl", "eof", "gl", "gpu", "guid", "html",
    "http", "https", "id", "io", "ip", "json", "rgba", "rgba8", "rpc", "sql", "ssh", "tcp", "tls", "ttl", "udp", "ui",
    "uid", "uri", "url", "utf8", "uuid", "xml",
];

/// Whether `word`, a lowercase word of a `snake_case` id, is an initialism,
/// which Go and Swift write in one case. A word that starts with one but
/// goes on, as `idle`, isn't one.
pub(crate) fn is_initialism(word: &str) -> bool {
    INITIALISMS.contains(&word)
}

/// Splits `text` into paragraphs, and reflows each to lines of at most
/// `width` characters. A list item (`- `) starts a line, and continues
/// under its text; a fenced code block keeps its lines, and a code span
/// stays on one line.
pub(crate) fn reflow(text: &str, width: usize) -> Vec<Vec<String>> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut item = false;
    let mut fence = false;
    let flush = |current: &mut Vec<String>, words: &mut Vec<String>, item: bool| {
        if words.is_empty() {
            return;
        }
        let (first, rest) = if item { ("- ", "  ") } else { ("", "") };
        let mut line = first.to_owned();
        let mut empty = true;
        for word in words.drain(..) {
            if !empty && line.len() + 1 + word.len() > width {
                current.push(line);
                line = rest.to_owned();
                empty = true;
            }
            if !empty {
                line.push(' ');
            }
            line.push_str(&word);
            empty = false;
        }
        current.push(line);
    };
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            flush(&mut current, &mut words, item);
            fence = !fence;
            current.push(line.to_owned());
            continue;
        }
        if fence {
            current.push(line.to_owned());
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut current, &mut words, item);
            if !current.is_empty() {
                paragraphs.push(core::mem::take(&mut current));
            }
            item = false;
            continue;
        }
        let rest = if let Some(rest) = line.trim_start().strip_prefix("- ") {
            flush(&mut current, &mut words, item);
            item = true;
            rest
        } else {
            line
        };
        for word in rest.split_whitespace() {
            // A word inside a code span joins the span's first word.
            match words.last_mut() {
                Some(last) if last.matches('`').count() % 2 == 1 => {
                    last.push(' ');
                    last.push_str(word);
                }
                _ => words.push(word.to_owned()),
            }
        }
    }
    flush(&mut current, &mut words, item);
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

/// Text that names type `id`: `log_handler` is `log handler`.
pub(crate) fn words(id: &str) -> String {
    id.replace('_', " ")
}

/// The names that prose spells as one word, by the words of an id.
const COMPOUNDS: &[(&[&str], &str)] = &[
    (&["open", "gl"], "OpenGL"),
    (&["io", "surface"], "IOSurface"),
    (&["geo", "json"], "GeoJSON"),
    (&["web", "gl"], "WebGL"),
    (&["web", "gpu"], "WebGPU"),
    (&["dma", "buf"], "DMA-BUF"),
    (&["lat", "lng"], "LatLng"),
    (&["android"], "Android"),
    (&["metal"], "Metal"),
    (&["ohos"], "OpenHarmony"),
    (&["vulkan"], "Vulkan"),
    (&["wayland"], "Wayland"),
    (&["win32"], "Win32"),
    (&["xlib"], "Xlib"),
    (&["crs"], "CRS"),
    (&["fd"], "FD"),
    (&["wgl"], "WGL"),
];

/// Prose that names type `id`, with its initialisms and names spelled as
/// prose spells them: `gpu_device` is `GPU device`, and
/// `open_gl_texture_frame` is `OpenGL texture frame`.
pub(crate) fn noun(id: &str) -> String {
    let words: Vec<&str> = id.split('_').filter(|word| !word.is_empty()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut index = 0;
    while index < words.len() {
        if let Some((parts, name)) = COMPOUNDS.iter().find(|(parts, _)| words[index..].starts_with(parts)) {
            out.push((*name).to_owned());
            index += parts.len();
            continue;
        }
        let word = words[index];
        out.push(if is_initialism(word) { word.to_ascii_uppercase() } else { word.to_owned() });
        index += 1;
    }
    out.join(" ")
}

/// [`noun`] after its indefinite article: `an EGL context descriptor`, `a
/// URL`.
pub(crate) fn a_noun(id: &str) -> String {
    let noun = noun(id);
    format!("{} {noun}", article(&noun))
}

/// The indefinite article of `noun`, by the sound it starts with: an
/// initialism by its first letter's name.
pub(crate) fn article(noun: &str) -> &'static str {
    let word = noun.split(' ').next().unwrap_or_default();
    let initialism = word.len() > 1 && word.chars().take(2).all(|letter| letter.is_ascii_uppercase());
    let vowel = if initialism {
        word.starts_with(['A', 'E', 'F', 'H', 'I', 'L', 'M', 'N', 'O', 'R', 'S', 'X'])
    } else {
        let lower = word.to_ascii_lowercase();
        lower.starts_with(['a', 'e', 'i', 'o'])
            || (lower.starts_with('u') && !["uni", "use", "usa", "uti"].iter().any(|start| lower.starts_with(start)))
    };
    if vowel { "an" } else { "a" }
}

/// `items` as prose: `a`, `a and b`, `a, b and c`.
pub(crate) fn join_and(items: &[impl AsRef<str>]) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => items.concat(),
    }
}

/// The name of `platform` in prose.
pub(crate) fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Android => "Android",
        Platform::Freebsd => "FreeBSD",
        Platform::Ios => "iOS",
        Platform::Linux => "Linux",
        Platform::Macos => "macOS",
        Platform::Ohos => "OpenHarmony",
        Platform::Tvos => "tvOS",
        Platform::Visionos => "visionOS",
        Platform::Web => "the web",
        Platform::Windows => "Windows",
    }
}

/// `platforms` as prose: `iOS, macOS and tvOS`.
pub(crate) fn platform_list(platforms: &[Platform]) -> String {
    join_and(&platforms.iter().map(|platform| platform_name(*platform)).collect::<Vec<_>>())
}

/// The error types of a language's standard library that a binding's
/// errors of a category are also, so that a host catches them as it catches
/// its language's own: none where the language has no type that means the
/// category, or one that means more, such as Python's asyncio
/// `CancelledError`, which cancels the task that catches it.
///
/// Python's exception of a kind derives from both the binding's base and
/// the builtin. Java's, Kotlin's and .NET's classes have one base class, so
/// an exception of a category with a type extends that type, and the
/// binding's common type of its errors is an interface there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ErrorBases {
    pub(crate) python: Option<&'static str>,
    /// Java's, by its package's name.
    pub(crate) jvm: Option<&'static str>,
    /// Kotlin's, as its common standard library names it: Java's but for a
    /// cancellation, as a coroutine takes a `CancellationException` that
    /// reaches it for its own cancellation, which it swallows.
    pub(crate) kotlin: Option<&'static str>,
    /// .NET's, by its namespace's name.
    pub(crate) dotnet: Option<&'static str>,
}

/// The languages' error types of `category`.
pub(crate) fn error_bases(category: ErrorCategory) -> ErrorBases {
    let (python, jvm, dotnet) = match category {
        ErrorCategory::Argument => {
            (Some("ValueError"), Some("java.lang.IllegalArgumentException"), Some("System.ArgumentException"))
        }
        ErrorCategory::State => {
            (Some("RuntimeError"), Some("java.lang.IllegalStateException"), Some("System.InvalidOperationException"))
        }
        ErrorCategory::Lookup => (
            Some("LookupError"),
            Some("java.util.NoSuchElementException"),
            Some("System.Collections.Generic.KeyNotFoundException"),
        ),
        ErrorCategory::Unsupported => {
            (None, Some("java.lang.UnsupportedOperationException"), Some("System.NotSupportedException"))
        }
        ErrorCategory::Cancelled => {
            (None, Some("java.util.concurrent.CancellationException"), Some("System.OperationCanceledException"))
        }
        ErrorCategory::Failure => (None, None, None),
    };
    let kotlin = match category {
        ErrorCategory::Argument => Some("IllegalArgumentException"),
        ErrorCategory::State => Some("IllegalStateException"),
        ErrorCategory::Lookup => Some("NoSuchElementException"),
        ErrorCategory::Unsupported => Some("UnsupportedOperationException"),
        ErrorCategory::Cancelled | ErrorCategory::Failure => None,
    };
    ErrorBases { python, jvm, kotlin, dotnet }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_reflows_into_paragraphs_lists_and_code() {
        let text = "One two three four five six.\nSeven eight.\n\n- An item that wraps here\n- Another\n\n```c\nint  x;\n```\n\nA `code span` in `one\npiece`.";
        assert_eq!(
            reflow(text, 16),
            [
                vec!["One two three", "four five six.", "Seven eight."],
                vec!["- An item that", "  wraps here", "- Another"],
                vec!["```c", "int  x;", "```"],
                vec!["A `code span` in", "`one piece`."],
            ]
        );
    }

    #[test]
    fn nouns_spell_initialisms_and_take_their_article() {
        let cases = [
            ("acquired_frame", "an acquired frame"),
            ("gpu_device", "a GPU device"),
            ("egl_context_descriptor", "an EGL context descriptor"),
            ("open_gl_texture_frame", "an OpenGL texture frame"),
            ("io_surface_frame", "an IOSurface frame"),
            ("wgl_context", "a WGL context"),
            ("url_rewriter", "a URL rewriter"),
            ("http_header", "an HTTP header"),
            ("unit_bezier", "a unit bezier"),
            ("runtime", "a runtime"),
        ];
        for (id, expected) in cases {
            assert_eq!(a_noun(id), expected, "{id}");
        }
    }

    #[test]
    fn prose_joins_words_and_platforms() {
        assert_eq!(words("log_handler"), "log handler");
        assert_eq!(join_and(&["a"]), "a");
        assert_eq!(join_and(&["a", "b"]), "a and b");
        assert_eq!(
            platform_list(&[Platform::Linux, Platform::Freebsd, Platform::Windows]),
            "Linux, FreeBSD and Windows"
        );
    }

    #[test]
    fn each_category_has_the_languages_error_types() {
        use mln_ffi_model::schema::ErrorKind;
        let bases = |name: &str| error_bases(ErrorKind::from_rust(name).unwrap().category());
        let argument = bases("InvalidArgument");
        assert_eq!(argument.python, Some("ValueError"));
        assert_eq!(argument.jvm, Some("java.lang.IllegalArgumentException"));
        assert_eq!(argument.kotlin, Some("IllegalArgumentException"));
        assert_eq!(argument.dotnet, Some("System.ArgumentException"));
        assert_eq!(bases("AlreadyExists"), argument);
        assert_eq!(bases("Busy"), bases("InvalidState"));
        assert_eq!(bases("NotFound").python, Some("LookupError"));
        assert_eq!(bases("Cancelled").python, None);
        assert_eq!(bases("Cancelled").jvm, Some("java.util.concurrent.CancellationException"));
        assert_eq!(bases("Cancelled").kotlin, None);
        assert_eq!(bases("Cancelled").dotnet, Some("System.OperationCanceledException"));
        assert_eq!(bases("Failed"), ErrorBases { python: None, jvm: None, kotlin: None, dotnet: None });
    }
}
