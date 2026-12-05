//! The Go names of the model's items: `PascalCase` exported names whose
//! initialisms keep one case, as Go's style has them (`StyleURL`, not
//! `StyleUrl`), `camelCase` parameters, and C members as cgo names them.

/// The words that Go writes in one case: `URL`, `ID`, `JSON`. A word that
/// starts with one but goes on, as `idle`, isn't one.
const INITIALISMS: &[&str] = &[
    "acl", "api", "ascii", "cpu", "css", "dns", "eof", "gl", "gpu", "guid", "html", "http", "https", "id", "io", "ip",
    "json", "rgba", "rgba8", "rpc", "sql", "ssh", "tcp", "tls", "ttl", "udp", "ui", "uid", "uri", "url", "utf8",
    "uuid", "xml",
];

/// Go's keywords, which cgo prefixes with `_` in C member names, and which
/// no parameter can take.
const KEYWORDS: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "type",
    "var",
];

/// The predeclared identifiers and the packages that generated code uses,
/// which a parameter would shadow.
const SHADOWED: &[&str] = &[
    "any", "append", "bool", "byte", "cap", "clear", "close", "complex", "copy", "delete", "error", "false", "float32",
    "float64", "int", "int8", "int16", "int32", "int64", "iota", "len", "make", "max", "min", "new", "nil", "panic",
    "print", "println", "real", "recover", "rune", "string", "true", "uint", "uint8", "uint16", "uint32", "uint64",
    "uintptr", "context", "json", "runtime", "strconv", "sync", "unsafe", "errors", "iter", "io",
];

fn word(word: &str) -> String {
    if INITIALISMS.contains(&word) {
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

/// The exported name of `snake`: `style_url` is `StyleURL`.
pub(crate) fn pascal(snake: &str) -> String {
    snake.split('_').filter(|part| !part.is_empty()).map(word).collect()
}

/// The unexported name of `snake`: `style_url` is `styleURL`, and
/// `url_rules` is `urlRules`.
pub(crate) fn camel(snake: &str) -> String {
    let mut parts = snake.split('_').filter(|part| !part.is_empty());
    let mut out = String::new();
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    out.extend(parts.map(word));
    out
}

/// A parameter's or local's name: `camel`, with `Value` after a name that Go
/// reserves or that generated code uses.
pub(crate) fn param(snake: &str) -> String {
    let name = camel(snake);
    if KEYWORDS.contains(&name.as_str()) || SHADOWED.contains(&name.as_str()) { format!("{name}Value") } else { name }
}

/// A C struct member's name as cgo gives it: a Go keyword takes a `_`
/// first.
pub(crate) fn member(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("_{name}") } else { name.to_owned() }
}

/// The unexported name of `pascal`, a Go type's: `LatLng` is `latLng`, and
/// `URLRules` is `urlRules`.
pub(crate) fn unexported(pascal: &str) -> String {
    let chars: Vec<char> = pascal.chars().collect();
    let upper = chars.iter().take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).count();
    let lower = match upper {
        0 => 0,
        // An initialism followed by a word: `URLRules` lowers `URL`.
        n if n < chars.len() && n > 1 => n - 1,
        n => n,
    };
    let mut out: String = chars[..lower].iter().map(char::to_ascii_lowercase).collect();
    out.extend(&chars[lower..]);
    out
}

/// A receiver's name: the initials of the type's words, lowercased, as
/// `RenderSession` has `rs`.
pub(crate) fn receiver(snake: &str) -> String {
    snake.split('_').filter_map(|part| part.chars().next()).collect::<String>().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_take_gos_case_and_keep_initialisms_whole() {
        let cases = [
            (pascal("log_severity"), "LogSeverity"),
            (pascal("style_url"), "StyleURL"),
            (pascal("offline_region_id"), "OfflineRegionID"),
            (pascal("idle"), "Idle"),
            (pascal("open_gl_context"), "OpenGLContext"),
            (pascal("d3d12_texture"), "D3d12Texture"),
            (camel("url_rules"), "urlRules"),
            (camel("source_id"), "sourceID"),
            (param("type"), "typeValue"),
            (param("len"), "lenValue"),
            (param("handler"), "handler"),
            (member("type"), "_type"),
            (member("kind"), "kind"),
            (unexported("LatLng"), "latLng"),
            (unexported("URLRules"), "urlRules"),
            (unexported("ID"), "id"),
            (receiver("render_session"), "rs"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
