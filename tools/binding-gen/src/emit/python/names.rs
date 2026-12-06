//! Python's names for the model's neutral snake-case names.

use mln_ffi_model::naming::upper;
use mln_ffi_model::schema::ErrorKind;

use crate::emit::text::error_bases;

/// The modules of the surface whose names Python's builtins or standard
/// library take, and the names that the package gives them instead:
/// `from mln import map` would hide the builtin, and `from mln import
/// logging` the standard library's module.
const MODULES: &[(&str, &str)] = &[("logging", "log"), ("map", "maps")];

/// The names of builtins and of the standard library's modules that a
/// module of the package can't take, unless [`MODULES`] renames it.
const TAKEN: &[&str] = &[
    "abc",
    "array",
    "ast",
    "asyncio",
    "base64",
    "bisect",
    "builtins",
    "calendar",
    "cmath",
    "code",
    "collections",
    "copy",
    "csv",
    "ctypes",
    "datetime",
    "decimal",
    "dict",
    "email",
    "enum",
    "errno",
    "filter",
    "format",
    "functools",
    "glob",
    "hash",
    "heapq",
    "html",
    "http",
    "id",
    "input",
    "inspect",
    "io",
    "json",
    "list",
    "locale",
    "logging",
    "map",
    "math",
    "object",
    "operator",
    "os",
    "pathlib",
    "pickle",
    "platform",
    "queue",
    "random",
    "range",
    "re",
    "select",
    "set",
    "signal",
    "socket",
    "ssl",
    "stat",
    "string",
    "struct",
    "sys",
    "test",
    "threading",
    "time",
    "token",
    "trace",
    "type",
    "types",
    "typing",
    "uuid",
    "warnings",
    "weakref",
    "zip",
];

/// Python's keywords and soft keywords that a name can't take, and the
/// builtins that a parameter shouldn't shadow.
const RESERVED: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
    "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal",
    "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// A function's, parameter's, field's or module's name, with a trailing `_`
/// when it is a keyword: `from` is `from_`.
pub(crate) fn snake(name: &str) -> String {
    escape(name.to_owned())
}

/// The package's module of the surface's module `name`.
pub(crate) fn module(name: &str) -> String {
    MODULES.iter().find(|(surface, _)| *surface == name).map_or_else(|| snake(name), |(_, python)| (*python).to_owned())
}

/// Fails when a module of the surface would take a name of Python's own.
pub(crate) fn check_module(name: &str) -> Result<(), String> {
    let python = module(name);
    if TAKEN.contains(&python.as_str()) || python == "errors" || python.starts_with('_') {
        return Err(format!(
            "module `{name}` would hide Python's `{python}` in the package: give it a name of its own in \
             python/names.rs"
        ));
    }
    Ok(())
}

/// The exception class of an error kind in `mln.errors`, and the builtin
/// exception of its category that it also is ([`error_bases`]). A kind whose
/// name asyncio's exceptions take gets a name of its own, as the package is
/// asyncio's.
pub(crate) fn exception(kind: ErrorKind) -> (&'static str, Option<&'static str>) {
    let name = match kind {
        ErrorKind::InvalidArgument => "InvalidArgumentError",
        ErrorKind::InvalidState => "StateError",
        ErrorKind::Unsupported => "UnsupportedError",
        ErrorKind::Failed => "FailedError",
        ErrorKind::Cancelled => "OperationCancelledError",
        ErrorKind::Busy => "BusyError",
        ErrorKind::TargetLost => "TargetLostError",
        ErrorKind::NotFound => "NotFoundError",
        ErrorKind::AlreadyExists => "AlreadyExistsError",
    };
    (name, error_bases(kind.category()).python)
}

/// A class's name, from a type's id: `lat_lng` is `LatLng`, `d3d12_texture`
/// is `D3d12Texture`.
pub(crate) fn pascal(id: &str) -> String {
    escape(rust_pascal(id))
}

/// The surface's Rust name of a variant, which keeps a name that Python
/// reserves: `none` is `None`.
pub(crate) fn rust_pascal(id: &str) -> String {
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

/// An enum member's or a constant's name: `io_surface` is `IO_SURFACE`.
pub(crate) fn constant(name: &str) -> String {
    escape(upper(name))
}

fn escape(mut name: String) -> String {
    if RESERVED.contains(&name.as_str()) {
        name.push('_');
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_take_python_case_and_escape_keywords() {
        let cases = [
            (pascal("lat_lng"), "LatLng"),
            (pascal("d3d12_borrowed_texture"), "D3d12BorrowedTexture"),
            (pascal("open_gl_surface_target"), "OpenGlSurfaceTarget"),
            (constant("io_surface"), "IO_SURFACE"),
            (constant("none"), "NONE"),
            (snake("from"), "from_"),
            (snake("set_callback"), "set_callback"),
            (module("logging"), "log"),
            (module("style_expression"), "style_expression"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }

    #[test]
    fn modules_take_no_name_of_pythons() {
        assert!(check_module("logging").is_ok());
        assert!(check_module("runtime").is_ok());
        // The modules that the C API's headers would make.
        let headers = [
            "base",
            "camera",
            "completion",
            "delivery",
            "gesture",
            "gpu_device",
            "map",
            "plugin_source",
            "projection",
            "query",
            "registry",
            "render_session",
            "render_target",
            "style",
            "style_expression",
            "texture",
            "wake",
            "web",
        ];
        for name in headers {
            assert!(check_module(name).is_ok(), "{name}");
        }
        for name in ["json", "errors", "types"] {
            assert!(check_module(name).unwrap_err().contains("would hide"), "{name}");
        }
    }
}
