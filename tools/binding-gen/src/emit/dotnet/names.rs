//! .NET's names for the model's neutral snake-case names: `PascalCase` types,
//! members and namespaces' classes, `camelCase` parameters and locals, each
//! escaped as `@name` where C# reserves it. The C names of the interop
//! layer are the model's C projection as it is.

/// C#'s keywords, which an identifier can't take unless escaped. Its
/// contextual keywords stay identifiers.
const KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

/// `name` in `PascalCase`: `lat_lng` is `LatLng`, `d3d12_texture` is
/// `D3d12Texture`.
pub(crate) fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        })
        .collect()
}

/// `name` in `camelCase`, escaped where C# reserves it: `source_id` is
/// `sourceId`, `event` is `@event`.
pub(crate) fn camel(name: &str) -> String {
    let pascal = pascal(name);
    let mut chars = pascal.chars();
    let camel: String = chars.next().map_or_else(String::new, |first| first.to_lowercase().chain(chars).collect());
    escape(&camel)
}

/// `name`, escaped as `@name` where C# reserves it, such as a C member
/// named `event`.
pub(crate) fn escape(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("@{name}") } else { name.to_owned() }
}

/// The type that `id` names.
pub(crate) fn ty(id: &str) -> String {
    pascal(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_take_their_cases_and_escape_keywords() {
        let cases = [
            ("lat_lng", "LatLng", "latLng"),
            ("d3d12_texture_frame", "D3d12TextureFrame", "d3d12TextureFrame"),
            ("event", "Event", "@event"),
            ("source_id", "SourceId", "sourceId"),
            ("x", "X", "x"),
        ];
        for (name, upper, lower) in cases {
            assert_eq!((pascal(name), camel(name)), (upper.to_owned(), lower.to_owned()), "{name}");
        }
        assert_eq!(escape("fixed"), "@fixed");
        assert_eq!(escape("size"), "size");
    }
}
