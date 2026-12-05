//! `GObject`'s names for the model's neutral snake-case names: types in the
//! `MapLibre` namespace (`MapLibreLatLng`), functions under the `maplibre`
//! symbol prefix (`maplibre_lat_lng_get_type`), constants and enum values
//! under `MAPLIBRE` (`MAPLIBRE_LOG_SEVERITY_INFO`), and properties and
//! signals in kebab case (`cache-path`).

use mln_ffi_model::naming::upper;

/// The introspection namespace, and its C identifier prefix.
pub(crate) const NAMESPACE: &str = "MapLibre";
/// The namespace's version.
pub(crate) const VERSION: &str = "0";
/// The prefix of the C symbols.
pub(crate) const SYMBOL_PREFIX: &str = "maplibre";
/// The prefix of the C constants and enum values.
pub(crate) const CONSTANT_PREFIX: &str = "MAPLIBRE";

/// C's keywords, and the identifiers that a parameter can't take beside
/// `GLib`'s own: the receiver and the `GError` and `GAsyncReadyCallback`
/// parameters.
const RESERVED: &[&str] = &[
    "auto",
    "bool",
    "break",
    "callback",
    "cancellable",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "error",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "register",
    "restrict",
    "result",
    "return",
    "self",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "unsigned",
    "user_data",
    "void",
    "volatile",
    "while",
];

/// `id` in Pascal case: `lat_lng` is `LatLng`.
pub(crate) fn pascal(id: &str) -> String {
    id.split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        })
        .collect()
}

/// The C type of type `id`: `MapLibreLatLng`.
pub(crate) fn type_name(id: &str) -> String {
    format!("{NAMESPACE}{}", pascal(id))
}

/// The prefix of the C functions of type `id`: `maplibre_lat_lng`.
pub(crate) fn symbol(id: &str) -> String {
    format!("{SYMBOL_PREFIX}_{id}")
}

/// The `GType` macro of type `id`: `MAPLIBRE_TYPE_LAT_LNG`.
pub(crate) fn type_macro(id: &str) -> String {
    format!("{CONSTANT_PREFIX}_TYPE_{}", upper(id))
}

/// The C constant of `member` of type `id`, such as an enum's value:
/// `MAPLIBRE_LOG_SEVERITY_INFO`.
pub(crate) fn constant(id: &str, member: &str) -> String {
    format!("{CONSTANT_PREFIX}_{}_{}", upper(id), upper(member))
}

/// A parameter's C name: its own, with a trailing `_` when C or the
/// conventions take it.
pub(crate) fn param(name: &str) -> String {
    if RESERVED.contains(&name) { format!("{name}_") } else { name.to_owned() }
}

/// A property's or signal's name: `cache_path` is `cache-path`.
pub(crate) fn kebab(name: &str) -> String {
    name.replace('_', "-")
}

/// A Rust identifier for `name`, escaped when it's one of Rust's keywords.
pub(crate) fn rust_ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "box", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false",
        "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
        "self", "static", "struct", "super", "trait", "true", "try", "type", "unsafe", "use", "where", "while",
        "yield",
    ];
    if KEYWORDS.contains(&name) { format!("r#{name}") } else { name.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_become_gobject_names() {
        assert_eq!(type_name("lat_lng"), "MapLibreLatLng");
        assert_eq!(symbol("lat_lng"), "maplibre_lat_lng");
        assert_eq!(type_macro("lat_lng"), "MAPLIBRE_TYPE_LAT_LNG");
        assert_eq!(constant("log_severity", "info"), "MAPLIBRE_LOG_SEVERITY_INFO");
        assert_eq!(constant("debug_overlays", "TILE_BORDERS"), "MAPLIBRE_DEBUG_OVERLAYS_TILE_BORDERS");
        assert_eq!(param("default"), "default_");
        assert_eq!(param("zoom"), "zoom");
        assert_eq!(kebab("cache_path"), "cache-path");
        assert_eq!(rust_ident("type"), "r#type");
    }
}
