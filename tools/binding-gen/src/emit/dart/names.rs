//! The Dart names of the model's items: `PascalCase` types and
//! `lowerCamelCase` members, each escaped with a trailing `_` where Dart
//! reserves it, and a type named like one of `dart:core`'s or
//! `dart:async`'s prefixed with `MapLibre`, so that a program that imports
//! the binding keeps both.

/// Dart's reserved words, which no identifier can be, and the contextual
/// keywords that the generated code's async functions can't name.
const RESERVED: &[&str] = &[
    "assert", "await", "break", "case", "catch", "class", "const", "continue", "default", "do", "else", "enum",
    "extends", "false", "final", "finally", "for", "if", "in", "is", "new", "null", "rethrow", "return", "super",
    "switch", "this", "throw", "true", "try", "var", "void", "while", "with", "yield",
];

/// The members of every Dart object, which a field or method can't take.
const OBJECT_MEMBERS: &[&str] = &["hashCode", "runtimeType", "toString", "noSuchMethod"];

/// The built-in identifiers, which a type can't take.
const BUILT_IN: &[&str] = &[
    "abstract",
    "as",
    "covariant",
    "deferred",
    "dynamic",
    "export",
    "extension",
    "external",
    "factory",
    "Function",
    "get",
    "implements",
    "import",
    "interface",
    "late",
    "library",
    "mixin",
    "operator",
    "part",
    "required",
    "set",
    "static",
    "typedef",
];

/// The types of `dart:core` and `dart:async` that a program names without
/// importing them, which the binding's types leave to them.
const PLATFORM_TYPES: &[&str] = &[
    "BigInt",
    "Comparable",
    "Completer",
    "DateTime",
    "Deprecated",
    "Duration",
    "Enum",
    "Error",
    "Exception",
    "Expando",
    "Finalizer",
    "Function",
    "Future",
    "Invocation",
    "Iterable",
    "Iterator",
    "List",
    "Map",
    "MapEntry",
    "Match",
    "Never",
    "Null",
    "Object",
    "Pattern",
    "Record",
    "RegExp",
    "Runes",
    "Set",
    "Sink",
    "StackTrace",
    "Stopwatch",
    "Stream",
    "String",
    "StringBuffer",
    "Symbol",
    "Timer",
    "Type",
    "Uri",
    "WeakReference",
    "Zone",
];

/// Whether Dart reserves `name`, which an identifier then can't be.
pub(crate) fn reserved(name: &str) -> bool {
    RESERVED.contains(&name)
}

/// A type's name: `log_severity` is `LogSeverity`, and `map` is
/// `MapLibreMap`.
pub(crate) fn ty(id: &str) -> String {
    let name = pascal(id);
    if PLATFORM_TYPES.contains(&name.as_str()) || BUILT_IN.contains(&name.as_str()) {
        format!("MapLibre{name}")
    } else {
        name
    }
}

/// `id` in `PascalCase`, without escaping: `d3d12_texture` is
/// `D3d12Texture`.
pub(crate) fn pascal(id: &str) -> String {
    id.split('_').map(capitalized).collect()
}

/// A member's name: a field, method, parameter, enum value or constant,
/// `get_info` is `getInfo` and `default` is `default_`.
pub(crate) fn member(name: &str) -> String {
    let mut words = name.split('_');
    let mut camel = words.next().unwrap_or_default().to_owned();
    camel.extend(words.map(capitalized));
    if RESERVED.contains(&camel.as_str()) || OBJECT_MEMBERS.contains(&camel.as_str()) {
        camel.push('_');
    }
    camel
}

/// A flags type's named set: a [`member`], but `default`, a keyword, is
/// `defaults`, as a set of flags is plural.
pub(crate) fn flag_set(name: &str) -> String {
    if name == "default" { "defaults".to_owned() } else { member(name) }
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
    fn names_take_darts_case_and_escape_what_dart_reserves() {
        let cases = [
            (ty("log_severity"), "LogSeverity"),
            (ty("d3d12_borrowed_texture"), "D3d12BorrowedTexture"),
            (ty("map"), "MapLibreMap"),
            (ty("future"), "MapLibreFuture"),
            (member("run_cache_database_operation"), "runCacheDatabaseOperation"),
            (member("default"), "default_"),
            (flag_set("default"), "defaults"),
            (flag_set("all"), "all"),
            (member("hash_code"), "hashCode_"),
            (member("info"), "info"),
            (member("set"), "set"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
