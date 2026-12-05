//! TypeScript's names for the model's neutral snake-case names: `PascalCase`
//! types in one flat namespace, lowerCamelCase members and functions,
//! kebab-case enum values, as `WebIDL`'s and WebGPU's are, and upper snake case
//! constants and flag bits, as `GPUBufferUsage`'s are.

use mln_ffi_model::naming::upper;
use mln_ffi_model::schema::ErrorKind;

/// The surface's modules whose namespace objects take another name: the
/// module of the log's functions is `log`, as in `log.messages()`.
const MODULES: &[(&str, &str)] = &[("logging", "log")];

/// The names that the package exports itself, beside the surface's types,
/// and the globals that a generated module uses, which no type may take.
const TAKEN: &[&str] = &[
    "Abortable",
    "Array",
    "Error",
    "ErrorKind",
    "MapLibreError",
    "Object",
    "Promise",
    "Signal",
    "Stream",
    "Symbol",
    "Uint8Array",
];

/// JavaScript's reserved words, and strict mode's, which a parameter can't
/// take.
const RESERVED: &[&str] = &[
    "arguments",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// A type's name, from its id: `lat_lng` is `LatLng`, `d3d12_texture` is
/// `D3d12Texture`.
pub(crate) fn pascal(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for word in id.split('_') {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// A member's, method's or function's name: `cache_path` is `cachePath`.
pub(crate) fn camel(name: &str) -> String {
    let pascal = pascal(name);
    let mut chars = pascal.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

/// A parameter's name, with a trailing `_` when it is a reserved word:
/// `default` is `default_`.
pub(crate) fn param(name: &str) -> String {
    let mut name = camel(name);
    if RESERVED.contains(&name.as_str()) {
        name.push('_');
    }
    name
}

/// An enum value's or a union variant's kind: `io_surface` is
/// `io-surface`.
pub(crate) fn kebab(name: &str) -> String {
    name.replace('_', "-")
}

/// A constant's or a flag bit's name: `io_surface` is `IO_SURFACE`.
pub(crate) fn constant(name: &str) -> String {
    upper(name)
}

/// The namespace object of the surface's module `name`'s functions:
/// `logging` is `log`, `render_target` is `renderTarget`.
pub(crate) fn module(name: &str) -> String {
    MODULES.iter().find(|(surface, _)| *surface == name).map_or_else(|| camel(name), |(_, ts)| (*ts).to_owned())
}

/// The file of the surface's module `name`, without its extension.
pub(crate) fn file(name: &str) -> String {
    name.to_owned()
}

/// Fails when the type `id` would take a name that the package or a
/// generated module needs.
pub(crate) fn check_type(id: &str) -> Result<(), String> {
    let name = pascal(id);
    if TAKEN.contains(&name.as_str()) {
        return Err(format!(
            "type `{id}` would take TypeScript's or the package's `{name}`: give it a name of its own in \
             typescript/names.rs"
        ));
    }
    Ok(())
}

/// The kind of [`ErrorKind`] in `MapLibreError`'s `kind`:
/// `invalid-argument`.
pub(crate) fn error_kind(kind: ErrorKind) -> String {
    kebab(&mln_ffi_model::naming::snake(error_rust(kind)))
}

fn error_rust(kind: ErrorKind) -> &'static str {
    ErrorKind::ALL.iter().find(|(_, known)| *known == kind).map_or("Failed", |(rust, _)| rust)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_take_typescript_case() {
        let cases = [
            (pascal("lat_lng"), "LatLng"),
            (pascal("d3d12_borrowed_texture"), "D3d12BorrowedTexture"),
            (camel("cache_path"), "cachePath"),
            (camel("d3d12_texture"), "d3d12Texture"),
            (param("default"), "default_"),
            (param("for_map"), "forMap"),
            (kebab("drop_oldest"), "drop-oldest"),
            (constant("io_surface"), "IO_SURFACE"),
            (module("logging"), "log"),
            (module("render_target"), "renderTarget"),
            (error_kind(ErrorKind::InvalidArgument), "invalid-argument"),
            (error_kind(ErrorKind::Failed), "failed"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }

    #[test]
    fn types_take_no_name_of_the_packages() {
        assert!(check_type("runtime").is_ok());
        assert!(check_type("map").is_ok());
        for id in ["stream", "signal", "error_kind", "promise"] {
            assert!(check_type(id).unwrap_err().contains("would take"), "{id}");
        }
    }
}
