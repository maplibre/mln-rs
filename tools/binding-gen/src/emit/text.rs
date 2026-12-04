//! Prose that every emitter writes alike: reflowed paragraphs, the words of
//! an id, lists and platform names. Each language wraps it in its own
//! comment syntax.

use mln_ffi_model::schema::Platform;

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
    fn prose_joins_words_and_platforms() {
        assert_eq!(words("log_handler"), "log handler");
        assert_eq!(join_and(&["a"]), "a");
        assert_eq!(join_and(&["a", "b"]), "a and b");
        assert_eq!(
            platform_list(&[Platform::Linux, Platform::Freebsd, Platform::Windows]),
            "Linux, FreeBSD and Windows"
        );
    }
}
