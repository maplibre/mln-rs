//! The schema of api.json, format 1: the binding surface of ffi/runtime as
//! data that every emitter reads.
//!
//! Items are named by ids in neutral snake case. A type's id is its Rust
//! name in snake case (`LogSeverity` is `log_severity`). A member's id is its
//! owner's id, a dot and its own name: `log_severity.info`,
//! `style_expression.evaluate`. A free function's id is its name.
//!
//! Doc text is Markdown. An intra-doc link is written `[[id]]`, or
//! `[[id|text]]` when the link has text of its own.

use serde::{Deserialize, Serialize};

/// The format of api.json that this schema describes.
pub const FORMAT: u32 = 1;

/// The binding surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Api {
    /// [`FORMAT`].
    pub format: u32,
    /// The C API's epoch, `MLN_C_VERSION`.
    pub epoch: u32,
    /// The modules, in the order that `api/mod.rs` declares them.
    pub modules: Vec<Module>,
    /// The types, by module and then in source order.
    pub types: Vec<TypeDef>,
    /// The functions, by module and then in source order.
    pub functions: Vec<Function>,
}

/// A module of the binding surface: a C header, a Python module.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Module {
    pub name: String,
    pub doc: Doc,
}

/// An item's rustdoc, split into its parts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doc {
    /// The first paragraph, on one line. Empty only for members, whose doc is
    /// optional.
    pub summary: String,
    /// The paragraphs after the summary and before the first section, as
    /// Markdown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Sections::is_empty")]
    pub sections: Sections,
}

/// The sections of a doc comment that emitters place themselves. A
/// function's `# Errors` and `# Completion errors` are its
/// [`Function::errors`] and [`Function::completion_errors`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sections {
    /// `# Threads`: where a callback runs, or which threads may call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<String>,
    /// `# Lifetimes`: how long pointers stay valid. Only C renders it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifetimes: Option<String>,
}

impl Sections {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.threads.is_none() && self.lifetimes.is_none()
    }
}

/// An error that a function documents: its kind and when it happens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDoc {
    /// The `mln_style::error::ErrorKind` variant, in snake case.
    pub kind: ErrorKind,
    /// The condition, such as "when `expression` isn't valid JSON".
    pub doc: String,
}

/// `mln_style::error::ErrorKind`, the kinds of error that a function
/// documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    InvalidArgument,
    InvalidState,
    Unsupported,
    Failed,
    Cancelled,
    Busy,
    TargetLost,
    NotFound,
    AlreadyExists,
}

impl ErrorKind {
    /// Every kind, with its Rust name.
    pub const ALL: [(&'static str, Self); 9] = [
        ("InvalidArgument", Self::InvalidArgument),
        ("InvalidState", Self::InvalidState),
        ("Unsupported", Self::Unsupported),
        ("Failed", Self::Failed),
        ("Cancelled", Self::Cancelled),
        ("Busy", Self::Busy),
        ("TargetLost", Self::TargetLost),
        ("NotFound", Self::NotFound),
        ("AlreadyExists", Self::AlreadyExists),
    ];

    /// The kind that a Rust variant name names.
    #[must_use]
    pub fn from_rust(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(rust, _)| *rust == name).map(|&(_, kind)| kind)
    }
}

/// A platform that a function or a union variant can be limited to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Android,
    Freebsd,
    Ios,
    Linux,
    Macos,
    Ohos,
    Tvos,
    Visionos,
    Web,
    Windows,
}

impl Platform {
    /// Every platform, with its name.
    pub const ALL: [(&'static str, Self); 10] = [
        ("android", Self::Android),
        ("freebsd", Self::Freebsd),
        ("ios", Self::Ios),
        ("linux", Self::Linux),
        ("macos", Self::Macos),
        ("ohos", Self::Ohos),
        ("tvos", Self::Tvos),
        ("visionos", Self::Visionos),
        ("web", Self::Web),
        ("windows", Self::Windows),
    ];

    /// The platform that `name` names.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(known, _)| *known == name).map(|&(_, platform)| platform)
    }
}

/// A type of the binding surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeDef {
    pub id: String,
    pub module: String,
    /// The Rust path under `mln_ffi_runtime::api`, such as
    /// `logging::LogSeverity`.
    pub rust: String,
    /// For a mirror of a type of another crate, that type's path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub doc: Doc,
    #[serde(flatten)]
    pub kind: TypeKind,
}

/// What a type is, with what its kind has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeKind {
    /// A handle to state that the library owns.
    Object { phases: Phases },
    /// A value with fields. A sized record begins with a size in ABIs that
    /// version structs by their size.
    Record { sized: bool, fields: Vec<Field> },
    /// The settings of a call, each with its default. Always sized.
    Options { fields: Vec<Field> },
    /// A closed set of named values.
    Enum { repr: Repr, values: Vec<EnumValue> },
    /// A set of an enum's values, each a bit: `1 << (value - offset)`. A
    /// value below the offset, such as one that names none, has no bit.
    Flags {
        /// The id of the enum.
        of: String,
        offset: u32,
        /// Named sets.
        constants: Vec<FlagConstant>,
    },
    /// One of several kinds of value, each with its payload.
    Union { repr: Repr, variants: Vec<Variant> },
    /// A primitive with a name of its own.
    Newtype { inner: TypeRef },
    /// A host's code that the library calls.
    Callback {
        /// The trait method's name.
        method: String,
        params: Vec<Param>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        returns: Option<TypeRef>,
        /// Whether the callback may call the library.
        reentrant: bool,
        /// Whether the library waits for the callback's result.
        synchronous: bool,
        /// How bindings that hide the library's threads queue the calls.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream: Option<Stream>,
    },
    /// A callback with its settings, as a host registers it.
    Registration {
        /// The id of the callback.
        callback: String,
        fields: Vec<Field>,
    },
}

/// How an object is torn down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phases {
    /// Releasing the object frees it at once.
    One,
    /// The object has a release that completes once teardown finishes, and a
    /// dispose that finishes teardown in the background.
    Two,
}

/// An enum's or a union kind's underlying integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repr {
    U32,
}

/// A record's, options' or registration's field, in ABI order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: TypeRef,
    /// For an options field, its bit in the options' mask, or `None` when it
    /// has none. Absent from other fields.
    #[serde(default, skip_serializing_if = "Bit::is_absent")]
    pub bit: Bit,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// An options field's bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Bit {
    /// Not an options field.
    #[default]
    #[serde(skip)]
    Absent,
    /// An options field without a bit, serialized as null.
    None(()),
    Set(u32),
}

impl Bit {
    #[must_use]
    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if passes a reference")]
    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    /// The bit's number, if there is one.
    #[must_use]
    pub fn get(self) -> Option<u32> {
        match self {
            Self::Set(bit) => Some(bit),
            Self::Absent | Self::None(()) => None,
        }
    }
}

impl Doc {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.summary.is_empty() && self.body.is_empty() && self.sections.is_empty()
    }
}

/// A named value of an enum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnumValue {
    pub name: String,
    pub value: u32,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// A named set of a flags type's values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlagConstant {
    pub name: String,
    /// The names of the enum's values in the set.
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// One kind of a union's values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    pub name: String,
    pub value: u32,
    pub payload: TypeRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<Platform>>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// How bindings that hide the library's threads queue a callback's calls
/// for a consumer that falls behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stream {
    /// How many calls wait at most.
    pub capacity: u32,
    pub overflow: Overflow,
}

/// What a full stream does with another call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    /// Drops the oldest waiting call to make room.
    DropOldest,
    /// Drops the new call.
    DropNewest,
}

/// A function of the binding surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub id: String,
    /// The function's name: its Rust name, or the name it overrides that
    /// with.
    pub name: String,
    pub module: String,
    /// The id of the object that a method or constructor belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The Rust path under `mln_ffi_runtime::api`.
    pub rust: String,
    pub role: Role,
    pub execution: Execution,
    /// The parameters after the receiver.
    pub params: Vec<Param>,
    /// What a successful call returns, or `None` for nothing.
    pub result: Option<TypeRef>,
    /// Whether the function returns `Result<_, Error>`.
    pub fallible: bool,
    /// The errors that the call returns, from `# Errors`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorDoc>,
    /// The errors that its completion receives, from `# Completion errors`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completion_errors: Vec<ErrorDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<Platform>>,
    pub doc: Doc,
}

/// What a function does for its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Creates an object.
    Constructor,
    /// Starts an orderly teardown of a two-phase object.
    Release,
    /// Tears a two-phase object down in the background.
    Dispose,
    /// Takes an object as its receiver.
    Method,
    /// Has no owner.
    Free,
}

/// How a function runs (ffi/c/README.md's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Execution {
    /// Returns its result synchronously.
    Immediate,
    /// Changes state asynchronously.
    Command,
    /// Reads state asynchronously.
    Query,
    /// Does other asynchronous work.
    Operation,
    /// Copies the current state behind a handle.
    Snapshot,
    /// Retires a handle asynchronously.
    Lifecycle,
}

/// A function's or a callback's parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: TypeRef,
}

/// A reference to a type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeRef {
    Prim(Prim),
    /// UTF-8 text.
    String,
    /// Text that holds a JSON value.
    Json,
    List(Box<TypeRef>),
    Optional(Box<TypeRef>),
    /// A type of the binding surface, by id.
    Ref(String),
    /// A pointer to a platform object that the host owns.
    NativePointer,
    /// An integer that names a platform object.
    NativeId(IdWidth),
    /// A JavaScript object of the browser's.
    WebObject,
    /// The completion of asynchronous work, with the value it completes with,
    /// or `None` for none.
    Completion(Option<Box<TypeRef>>),
}

/// A primitive type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prim {
    Bool,
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    Usize,
}

impl Prim {
    /// Every primitive, with its Rust name.
    pub const ALL: [(&'static str, Self); 12] = [
        ("bool", Self::Bool),
        ("u8", Self::U8),
        ("u16", Self::U16),
        ("u32", Self::U32),
        ("u64", Self::U64),
        ("i8", Self::I8),
        ("i16", Self::I16),
        ("i32", Self::I32),
        ("i64", Self::I64),
        ("f32", Self::F32),
        ("f64", Self::F64),
        ("usize", Self::Usize),
    ];

    /// The primitive that a Rust name names.
    #[must_use]
    pub fn from_rust(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(rust, _)| *rust == name).map(|&(_, prim)| prim)
    }
}

/// The width of a [`TypeRef::NativeId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdWidth {
    U32,
    U64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_fields_carry_a_bit_or_null_and_other_fields_none() {
        let field = |bit| Field { name: "zoom".to_owned(), ty: TypeRef::Prim(Prim::F64), bit, doc: Doc::default() };
        let cases = [
            (Bit::Absent, r#"{"name":"zoom","type":{"prim":"f64"}}"#),
            (Bit::None(()), r#"{"name":"zoom","type":{"prim":"f64"},"bit":null}"#),
            (Bit::Set(3), r#"{"name":"zoom","type":{"prim":"f64"},"bit":3}"#),
        ];
        for (bit, json) in cases {
            assert_eq!(serde_json::to_string(&field(bit)).unwrap(), json);
            assert_eq!(serde_json::from_str::<Field>(json).unwrap(), field(bit));
        }
    }

    #[test]
    fn a_types_kind_and_members_follow_its_common_keys() {
        let ty = TypeDef {
            id: "log_severity".to_owned(),
            module: "logging".to_owned(),
            rust: "logging::LogSeverity".to_owned(),
            remote: None,
            doc: Doc { summary: "A severity.".to_owned(), ..Doc::default() },
            kind: TypeKind::Enum {
                repr: Repr::U32,
                values: vec![EnumValue { name: "info".to_owned(), value: 1, doc: Doc::default() }],
            },
        };
        let json = serde_json::to_string(&ty).unwrap();
        assert_eq!(
            json,
            r#"{"id":"log_severity","module":"logging","rust":"logging::LogSeverity","doc":{"summary":"A severity."},"kind":"enum","repr":"u32","values":[{"name":"info","value":1}]}"#
        );
        assert_eq!(serde_json::from_str::<TypeDef>(&json).unwrap(), ty);
    }
}
