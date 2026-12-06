//! Kotlin's names for the model's neutral snake-case names: `PascalCase`
//! types, `camelCase` functions, properties and parameters, and
//! `SCREAMING_SNAKE_CASE` enum entries and constants, as Kotlin's coding
//! conventions write them. A word that a hard keyword takes, as `object`,
//! is quoted in backticks, which Kotlin makes an identifier of.

/// Kotlin's hard keywords, which an identifier takes only in backticks.
const KEYWORDS: &[&str] = &[
    "as",
    "break",
    "class",
    "continue",
    "do",
    "else",
    "false",
    "for",
    "fun",
    "if",
    "in",
    "interface",
    "is",
    "null",
    "object",
    "package",
    "return",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "typealias",
    "typeof",
    "val",
    "var",
    "when",
    "while",
];

/// The two-letter initialisms that Kotlin's conventions write in upper case
/// inside a name, as `GLContext`: a longer one capitalizes only its first
/// letter, as `UrlRewriter`, and so does `Id`, which is an abbreviation.
const UPPER: &[&str] = &["gl", "io", "ip", "ui"];

/// `id` with each word capitalized: `lat_lng` is `LatLng`.
pub(crate) fn pascal(id: &str) -> String {
    id.split('_').filter(|word| !word.is_empty()).map(capitalized).collect()
}

/// `name` in camel case, quoted where Kotlin reserves it: `cache_path` is
/// `cachePath`, and `object` is `` `object` ``.
pub(crate) fn camel(name: &str) -> String {
    let mut words = name.split('_').filter(|word| !word.is_empty());
    let mut out = words.next().unwrap_or_default().to_ascii_lowercase();
    out.extend(words.map(capitalized));
    quoted(out)
}

/// `name` in upper snake case, as an enum entry or a constant.
pub(crate) fn screaming(name: &str) -> String {
    name.to_ascii_uppercase()
}

/// The types that Kotlin names apart from the model, because their
/// `PascalCase` names would shadow a type that every Kotlin file imports:
/// `kotlin.collections.Map`, and `java.lang.Runtime` on the JVM. A file that
/// star-imports the package takes the package's names over those, so a
/// caller's `Map<String, Int>` would name the map.
const RENAMED: &[(&str, &str)] = &[("map", "MapLibreMap"), ("runtime", "MapLibreRuntime")];

/// A type's name: `lat_lng` is `LatLng`, and `map` is `MapLibreMap`.
pub(crate) fn ty(id: &str) -> String {
    RENAMED.iter().find(|(model, _)| *model == id).map_or_else(|| pascal(id), |(_, name)| (*name).to_owned())
}

/// C name `name` as Kotlin names it, as jextract's accessor of a struct
/// member: in backticks where it's a hard keyword.
pub(crate) fn member(name: &str) -> String {
    quoted(name.to_owned())
}

/// `name` in backticks where it's a hard keyword.
fn quoted(name: String) -> String {
    if KEYWORDS.contains(&name.as_str()) { format!("`{name}`") } else { name }
}

fn capitalized(word: &str) -> String {
    if UPPER.contains(&word) {
        return word.to_ascii_uppercase();
    }
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        let mut out = first.to_ascii_uppercase().to_string();
        out.push_str(chars.as_str());
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_kotlins_conventions() {
        let cases = [
            ("lat_lng", "LatLng", "latLng", "LAT_LNG"),
            ("url_rewriter", "UrlRewriter", "urlRewriter", "URL_REWRITER"),
            ("gl_context", "GLContext", "glContext", "GL_CONTEXT"),
            ("source_id", "SourceId", "sourceId", "SOURCE_ID"),
            ("object", "Object", "`object`", "OBJECT"),
        ];
        for (id, pascal_case, camel_case, upper) in cases {
            assert_eq!((pascal(id), camel(id), screaming(id)), (pascal_case.into(), camel_case.into(), upper.into()));
        }
    }

    #[test]
    fn types_that_would_shadow_a_default_import_take_the_librarys_name() {
        let cases =
            [("map", "MapLibreMap"), ("runtime", "MapLibreRuntime"), ("map_mode", "MapMode"), ("lat_lng", "LatLng")];
        for (id, name) in cases {
            assert_eq!(ty(id), name, "{id}");
        }
    }
}
