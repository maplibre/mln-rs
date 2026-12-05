//! The C++ names of the model's items: `PascalCase` types, and
//! `snake_case` functions, fields, enumerators, constants and namespaces, as
//! the standard library names its own, each with a trailing `_` where C++
//! reserves it.

/// C++'s keywords and alternative operator names, which a declaration can't
/// take.
const RESERVED: &[&str] = &[
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
    "xor",
    "xor_eq",
];

/// `name` as a C++ identifier: as it is, or with a trailing `_` when C++
/// reserves it.
pub(crate) fn ident(name: &str) -> String {
    if RESERVED.contains(&name) { format!("{name}_") } else { name.to_owned() }
}

/// The type that id `id` names: `log_severity` is `LogSeverity`.
pub(crate) fn ty(id: &str) -> String {
    id.split('_').map(capitalized).collect()
}

fn capitalized(word: &str) -> String {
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
    fn names_take_cpps_case_and_escape_what_cpp_reserves() {
        let cases = [
            (ty("log_severity"), "LogSeverity"),
            (ty("d3d12_borrowed_texture"), "D3d12BorrowedTexture"),
            (ident("run_cache_database_operation"), "run_cache_database_operation"),
            (ident("default"), "default_"),
            (ident("new"), "new_"),
            (ident("error"), "error"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
