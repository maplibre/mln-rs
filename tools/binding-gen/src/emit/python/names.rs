//! Python's names for the model's neutral snake-case names.

use mln_ffi_model::naming::upper;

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

/// A class's name, from a type's id: `lat_lng` is `LatLng`, `d3d12_texture`
/// is `D3d12Texture`.
pub(crate) fn pascal(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for word in id.split('_') {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    escape(out)
}

/// An enum member's or a constant's name: `io_surface` is `IO_SURFACE`.
pub(crate) fn constant(name: &str) -> String {
    escape(upper(name))
}

/// The words of a type's id, for messages: `style_expression` is
/// `style expression`.
pub(crate) fn words(id: &str) -> String {
    id.replace('_', " ")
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
            (words("style_expression"), "style expression"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
