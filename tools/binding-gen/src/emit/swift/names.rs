//! The Swift names of the model's items: `UpperCamelCase` types and
//! modules' namespaces, and `lowerCamelCase` functions, properties,
//! parameters and cases, each escaped with backticks where Swift reserves
//! it. An initialism keeps one case, as the Swift API Design Guidelines
//! have it: uppercase (`styleURL`, `GPUDevice`), or lowercase where it
//! starts a `lowerCamelCase` name (`urlMatchFlags`).

use crate::emit::text::is_initialism;

/// Swift's keywords, which a declaration or a use can't take unescaped.
const RESERVED: &[&str] = &[
    "Any",
    "Protocol",
    "Self",
    "Type",
    "as",
    "associatedtype",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "default",
    "defer",
    "deinit",
    "do",
    "else",
    "enum",
    "extension",
    "fallthrough",
    "false",
    "fileprivate",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "init",
    "inout",
    "internal",
    "is",
    "let",
    "nil",
    "operator",
    "precedencegroup",
    "private",
    "protocol",
    "public",
    "repeat",
    "rethrows",
    "return",
    "self",
    "static",
    "struct",
    "subscript",
    "super",
    "switch",
    "throw",
    "throws",
    "true",
    "try",
    "typealias",
    "var",
    "where",
    "while",
];

/// `name` as a Swift identifier: as it is, or in backticks where Swift
/// reserves it.
pub(crate) fn escape(name: &str) -> String {
    if RESERVED.contains(&name) { format!("`{name}`") } else { name.to_owned() }
}

/// The type that id `id` names: `log_severity` is `LogSeverity`.
pub(crate) fn ty(id: &str) -> String {
    escape(&upper_camel(id))
}

/// A member's name, escaped: `get_info` is `getInfo`.
pub(crate) fn member(name: &str) -> String {
    escape(&lower_camel(name))
}

/// A member's name as it reads in prose and doc links, unescaped.
pub(crate) fn plain(name: &str) -> String {
    lower_camel(name)
}

/// `snake_case` in `UpperCamelCase`.
pub(crate) fn upper_camel(name: &str) -> String {
    name.split('_').map(capitalized).collect()
}

/// `snake_case` in `lowerCamelCase`.
pub(crate) fn lower_camel(name: &str) -> String {
    let mut words = name.split('_');
    let mut camel = words.next().unwrap_or_default().to_owned();
    camel.extend(words.map(capitalized));
    camel
}

fn capitalized(word: &str) -> String {
    if is_initialism(word) {
        return word.to_ascii_uppercase();
    }
    let mut chars = word.chars();
    let mut out = String::with_capacity(word.len());
    if let Some(first) = chars.next() {
        out.push(first.to_ascii_uppercase());
        out.push_str(chars.as_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_take_swifts_case_and_escape_what_swift_reserves() {
        let cases = [
            (ty("log_severity"), "LogSeverity"),
            (ty("d3d12_borrowed_texture"), "D3D12BorrowedTexture"),
            (ty("open_gl_context_providers"), "OpenGLContextProviders"),
            (member("run_cache_database_operation"), "runCacheDatabaseOperation"),
            (member("set_style_url"), "setStyleURL"),
            (member("source_id"), "sourceID"),
            (member("url_match_flags"), "urlMatchFlags"),
            (member("gpu_device"), "gpuDevice"),
            (member("idle"), "idle"),
            (member("default"), "`default`"),
            (member("none"), "none"),
            (member("in"), "`in`"),
            (plain("default"), "default"),
            (ty("type"), "`Type`"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
