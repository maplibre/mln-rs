//! The Zig names of the model's items: `PascalCase` types, `camelCase`
//! functions, and `snake_case` fields, values and namespaces, each escaped
//! as `@"name"` where Zig reserves it.

/// Zig's keywords, and the identifiers that name its primitive types and
/// values, which a declaration can't take unless escaped.
const RESERVED: &[&str] = &[
    "addrspace",
    "align",
    "allowzero",
    "and",
    "anyerror",
    "anyframe",
    "anyopaque",
    "anytype",
    "asm",
    "async",
    "await",
    "bool",
    "break",
    "c_char",
    "c_int",
    "c_long",
    "c_longdouble",
    "c_longlong",
    "c_short",
    "c_uint",
    "c_ulong",
    "c_ulonglong",
    "c_ushort",
    "callconv",
    "catch",
    "comptime",
    "comptime_float",
    "comptime_int",
    "const",
    "continue",
    "defer",
    "else",
    "enum",
    "errdefer",
    "error",
    "export",
    "extern",
    "f128",
    "f16",
    "f32",
    "f64",
    "f80",
    "false",
    "fn",
    "for",
    "if",
    "inline",
    "isize",
    "linksection",
    "noalias",
    "noinline",
    "noreturn",
    "nosuspend",
    "null",
    "opaque",
    "or",
    "orelse",
    "packed",
    "pub",
    "resume",
    "return",
    "struct",
    "suspend",
    "switch",
    "test",
    "threadlocal",
    "true",
    "try",
    "type",
    "undefined",
    "union",
    "unreachable",
    "usize",
    "var",
    "void",
    "volatile",
    "while",
];

/// `name` as a Zig identifier: as it is, or `@"name"` when Zig reserves it,
/// as it does keywords, primitive types such as `u8`, and `_`.
pub(crate) fn ident(name: &str) -> String {
    let integer = name.len() > 1
        && (name.starts_with('u') || name.starts_with('i'))
        && name[1..].bytes().all(|byte| byte.is_ascii_digit());
    if RESERVED.contains(&name) || integer || name == "_" { format!("@\"{name}\"") } else { name.to_owned() }
}

/// The type that id `id` names: `log_severity` is `LogSeverity`.
pub(crate) fn ty(id: &str) -> String {
    id.split('_').map(capitalized).collect()
}

/// A function's name: `get_info` is `getInfo`.
pub(crate) fn function(name: &str) -> String {
    let mut words = name.split('_');
    let mut camel = words.next().unwrap_or_default().to_owned();
    camel.extend(words.map(capitalized));
    ident(&camel)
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
    fn names_take_zigs_case_and_escape_what_zig_reserves() {
        let cases = [
            (ty("log_severity"), "LogSeverity"),
            (ty("d3d12_borrowed_texture"), "D3d12BorrowedTexture"),
            (function("run_cache_database_operation"), "runCacheDatabaseOperation"),
            (function("create"), "create"),
            (function("error"), "@\"error\""),
            (ident("error"), "@\"error\""),
            (ident("u8"), "@\"u8\""),
            (ident("i128"), "@\"i128\""),
            (ident("info"), "info"),
            (ident("ui"), "ui"),
            (ident("u"), "u"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
