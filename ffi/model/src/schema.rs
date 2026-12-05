//! The schema of api.json, format 2: the binding surface of ffi/runtime as
//! data that every emitter reads.
//!
//! Items are named by ids in neutral snake case. Types and constants share
//! one flat namespace, as most target languages have one: a type's id is its
//! Rust name in snake case (`LogSeverity` is `log_severity`), and a
//! constant's its lowercase name (`texture_ring_max_depth`). A member's id
//! is its owner's id, a dot and its own name: `log_severity.info`,
//! `style_expression.evaluate`. A free function is scoped by its module:
//! `logging::set_callback`.
//!
//! Names are Rust's: [`Function::name`] is the function's Rust name, which
//! each emitter projects into its language. Only the C projection is part
//! of the model, as the `c` keys, because the C API's names are its ABI,
//! which the language bindings that call it directly need exactly. The
//! extractor computes them (`crate::c`) and emitters only read them;
//! managed emitters ignore them.
//!
//! Doc text is Markdown. An intra-doc link is written `[[id]]`, or
//! `[[id|text]]` when the link has text of its own; `crate::index` resolves
//! an id to the item it names.

use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The format of api.json that this schema describes.
pub const FORMAT: u32 = 2;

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
    /// The constants, by module and then in source order.
    pub constants: Vec<Constant>,
}

/// A named integer of the binding surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Constant {
    pub id: String,
    pub module: String,
    /// The Rust path under `mln_ffi_runtime::api`, such as
    /// `render_target::TEXTURE_RING_MAX_DEPTH`.
    pub rust: String,
    /// An integer primitive.
    #[serde(rename = "type")]
    pub ty: Prim,
    pub value: i128,
    /// The C name: `MLN_<NAME>`.
    pub c: String,
    pub doc: Doc,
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
/// [`Function::errors`] and [`Function::completion_errors`]. How long a
/// value stays valid is no section but a fact of the model, such as
/// [`Param::pass`], which each emitter words itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sections {
    /// `# Threads`: where a callback runs, or which threads may call. Only
    /// the bindings that expose the library's threads render it (C, C++ and
    /// Zig); the others deliver on threads of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<String>,
    /// `# Web`: how the item behaves in a browser. Only the bindings that
    /// run there render it (C, and the browser's own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
    /// `# Release`: what releasing a single-phase object does besides
    /// freeing it, which the docs of each binding's release of it say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
}

impl Sections {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.threads.is_none() && self.web.is_none() && self.release.is_none()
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

    /// What an error of the kind means, as `mln_style::error::ErrorKind`
    /// documents it: the doc of a binding's error type for the kind, such as
    /// an exception class.
    #[must_use]
    pub fn summary(self) -> &'static str {
        match self {
            Self::InvalidArgument => "An argument is invalid, such as malformed JSON or a value out of range.",
            Self::InvalidState => {
                "The call doesn't fit the current state, such as adding a layer to a style that hasn't loaded."
            }
            Self::Unsupported => "The platform, the build or the render target lacks the feature.",
            Self::Failed => {
                "The library or the platform hit an error, such as a malformed tile or a failed graphics driver call."
            }
            Self::Cancelled => "The work stopped before it finished, such as when its owner went away.",
            Self::Busy => "Another call is still using the same object.",
            Self::TargetLost => "The render target can't be drawn to anymore.",
            Self::NotFound => "Nothing has the given ID.",
            Self::AlreadyExists => "Something already has the given ID.",
        }
    }

    /// What kind of mistake or failure the kind is, which a binding maps to
    /// its language's own error types, such as Python's `ValueError`.
    #[must_use]
    pub fn category(self) -> ErrorCategory {
        match self {
            Self::InvalidArgument | Self::AlreadyExists => ErrorCategory::Argument,
            Self::InvalidState | Self::Busy => ErrorCategory::State,
            Self::NotFound => ErrorCategory::Lookup,
            Self::Unsupported => ErrorCategory::Unsupported,
            Self::Cancelled => ErrorCategory::Cancelled,
            Self::Failed | Self::TargetLost => ErrorCategory::Failure,
        }
    }
}

/// The groups of error kinds that languages give error types of their own:
/// a binding's error of a kind is also its language's error of the kind's
/// category, where the language has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorCategory {
    /// The caller passed a value that is wrong whatever the state, or that
    /// names something that exists already.
    Argument,
    /// The call doesn't fit the state of what it acts on now.
    State,
    /// Nothing has the given name or ID.
    Lookup,
    /// The platform or the build lacks the feature.
    Unsupported,
    /// The work stopped before it finished.
    Cancelled,
    /// The library or the platform failed, through no fault of the caller.
    Failure,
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
    /// The type's C names.
    pub c: CNames,
    pub doc: Doc,
    #[serde(flatten)]
    pub kind: TypeKind,
}

/// The C names of a type, and of the declarations that its kind adds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CNames {
    /// The typedef: `mln_<id>`, or a flags type's set, `mln_<of>_flags`.
    pub name: String,
    /// The word that names one value of an object, record, options, union
    /// or registration in C: an object's receiver and the out handle
    /// `out_<receiver>` that returns one, a record's out parameter, and the
    /// parameter of a struct's reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    /// A single-phase object's release, `mln_<id>_release`, which an
    /// object that its methods retire doesn't have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// A union's kind enum, `mln_<id>_kind`, or `mln_<c_kind>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A union's data union, `mln_<id>_data`, when a variant has a payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// The view of a list of the type that a function returns,
    /// `mln_<id>_list`, when one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    /// A flags type's bit enum, `mln_<stem>_flag`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<String>,
    /// A flags type's bits, `MLN_<STEM>_FLAG_<NAME>`, by the name of the
    /// enum's value or of the bit, in bit order. A value below the offset
    /// has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<NameMap>,
    /// The bit enum of an options type's or a record's presence mask,
    /// `mln_<stem>_field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// An options type's or a record's presence mask, `mln_<stem>_fields`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<String>,
}

/// Names by name, in order: a JSON object whose members keep their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameMap(pub Vec<(String, String)>);

impl NameMap {
    /// The name that `key` maps to.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(known, _)| known == key).map(|(_, name)| name.as_str())
    }
}

impl Serialize for NameMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, name) in &self.0 {
            map.serialize_entry(key, name)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for NameMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = NameMap;

            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("an object of names")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<NameMap, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = access.next_entry()? {
                    entries.push(entry);
                }
                Ok(NameMap(entries))
            }
        }
        deserializer.deserialize_map(Entries)
    }
}

/// What a type is, with what its kind has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeKind {
    /// A handle to state that the library owns.
    Object { phases: Phases },
    /// A value with fields. A sized record begins with a size in ABIs that
    /// version structs by their size. A field with a bit is optional, and a
    /// record with bits has a presence mask, as options do.
    Record { sized: bool, fields: Vec<Field> },
    /// The settings of a call, each with its default. Sized options are a
    /// parameter's, and begin with a size in ABIs that version structs by
    /// their size; unsized options are a field of a record or options, or a
    /// union variant's payload, and their bindings default them as a whole.
    Options { sized: bool, fields: Vec<Field> },
    /// A closed set of named values.
    Enum { repr: Repr, values: Vec<EnumValue> },
    /// A set of bits: an enum's values, each `1 << (value - offset)`, where a
    /// value below the offset, such as one that names none, has no bit; or
    /// bits of their own, each named.
    Flags {
        /// The id of the enum whose values are the bits, or `None` when the
        /// flags name their own `bits`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        of: Option<String>,
        #[serde(default, skip_serializing_if = "is_zero")]
        offset: u32,
        /// The integer that holds the set: `u32` or `u64`.
        repr: Repr,
        /// The named bits, when there is no enum: by bit, ascending.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bits: Vec<FlagBit>,
        /// Named sets.
        constants: Vec<FlagConstant>,
    },
    /// One of several kinds of value, each with its payload or none. A
    /// sized union begins with a size in ABIs that version structs by their
    /// size.
    Union { repr: Repr, sized: bool, variants: Vec<Variant> },
    /// A primitive, or a platform object, with a name of its own.
    Newtype { inner: TypeRef },
    /// A host's code that the library calls.
    Callback {
        /// The trait method's name.
        method: String,
        /// The trait method's doc: what a call carries, such as what a
        /// parameter's values mean, and what a synchronous callback returns.
        /// A binding that turns calls into stream items documents an item by
        /// it. Optional, as a member's doc is.
        #[serde(default, skip_serializing_if = "Doc::is_empty")]
        method_doc: Doc,
        params: Vec<Param>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        returns: Option<TypeRef>,
        /// Whether the callback may call the library.
        reentrant: bool,
        /// Whether the library waits for the callback's result.
        synchronous: bool,
        /// How bindings that hide the library's threads queue the calls of
        /// a callback that isn't synchronous.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream: Option<Stream>,
        /// The id of the record or options type that a synchronous callback
        /// names, which the surface implements the callback for: a table of
        /// rules that a host gives in the callback's place when it can't run
        /// its own code synchronously on a library thread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rules: Option<String>,
    },
    /// A callback with its settings, as a host registers it. The callback is
    /// the field [`REGISTRATION_CALLBACK`], which `fields` leaves out.
    Registration {
        /// The id of the callback.
        callback: String,
        /// Whether the callback is `Option<Box<dyn ..>>`, which a host may
        /// leave none, as when the registration's other fields say enough.
        #[serde(default, skip_serializing_if = "core::ops::Not::not")]
        optional_callback: bool,
        fields: Vec<Field>,
        /// The id of the function that revokes the registration: a free
        /// function, or a method of the object whose method takes it, of no
        /// parameters. A binding that hides the library's threads calls it
        /// when its consumer ends the callback's stream.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revoke: Option<String>,
    },
}

/// The name of a registration's callback field, in Rust and in every
/// binding that keeps registrations as values.
pub const REGISTRATION_CALLBACK: &str = "callback";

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

/// An enum's, a union kind's or a flags type's underlying integer. Only
/// flags may be `u64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repr {
    U32,
    U64,
}

impl Repr {
    /// How many bits the integer has.
    #[must_use]
    pub fn bits(self) -> u32 {
        match self {
            Self::U32 => 32,
            Self::U64 => 64,
        }
    }

    /// The integer as a primitive.
    #[must_use]
    pub fn prim(self) -> Prim {
        match self {
            Self::U32 => Prim::U32,
            Self::U64 => Prim::U64,
        }
    }
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if passes a reference")]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// A record's, options' or registration's field, in ABI order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: TypeRef,
    /// For an options field, its bit in the options' mask, or `None` when it
    /// has none. A record's field has a bit only when it is optional by its
    /// bit, and is absent otherwise, as a registration's field is.
    #[serde(default, skip_serializing_if = "Bit::is_absent")]
    pub bit: Bit,
    /// For a list field of a record, the id of the constant that bounds its
    /// length: the record holds its items inline, at most that many, which
    /// the surface checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<String>,
    /// The field's C names, when it has a bit or a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c: Option<CField>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// The C names of a field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CField {
    /// An options' or record's field's bit in the mask,
    /// `MLN_<STEM>_<FIELD>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit: Option<String>,
    /// The member that holds the length of a list, `<stem>_count`, or of
    /// bytes, `<name>_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<String>,
    /// The member that holds the distance between a list's items in bytes,
    /// `<stem>_size`, when they are sized records, which a newer library can
    /// make larger than a binding's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stride: Option<String>,
}

/// An options' or record's field's bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Bit {
    /// A field of a record or registration without a bit.
    #[default]
    #[serde(skip)]
    Absent,
    /// An options field without a bit, serialized as null.
    None(()),
    Set(u32),
}

impl Bit {
    #[must_use]
    // The lint fires only where a `Bit` is no bigger than a pointer.
    #[cfg_attr(
        target_pointer_width = "64",
        expect(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if passes a reference")
    )]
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
    /// The C constant, `MLN_<ENUM>_<VALUE>`.
    pub c: String,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// A named bit of a flags type that has no enum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlagBit {
    pub name: String,
    /// The bit's number: its value is `1 << bit`.
    pub bit: u32,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// A named set of a flags type's values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlagConstant {
    pub name: String,
    /// The names of the enum's values, or of the flags' bits, in the set.
    pub values: Vec<String>,
    /// The C constant, `MLN_<STEM>_FLAG_<NAME>`.
    pub c: String,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// One kind of a union's values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    pub name: String,
    pub value: u32,
    /// The C constant of the variant's kind, `MLN_<UNION>_KIND_<VARIANT>`,
    /// or `MLN_<C_KIND>_<VARIANT>`.
    pub c: String,
    /// What the variant holds, or `None` for a variant of no value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<TypeRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<Platform>>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// How bindings that hide the library's threads queue a callback's calls
/// for a consumer that falls behind: as items of an ordered stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stream {
    /// How many items wait at most.
    pub capacity: u32,
    pub overflow: Overflow,
    /// The id of the record that each item is: a record whose fields are
    /// the callback's parameters, which each call becomes, or the item of
    /// the callback's one list parameter, for a batch.
    pub item: String,
    /// Whether the callback takes one list of items, which the stream
    /// yields one by one, rather than one item a call.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub batch: bool,
}

/// What a full stream does with another item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    /// Drops the oldest waiting item to make room.
    DropOldest,
    /// Drops the new item.
    DropNewest,
    /// Ends the stream with an error once its consumer has the items that
    /// wait: a consumer that misses an item can't make sense of the rest.
    Fail,
}

/// A function of the binding surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Function {
    /// `<owner>.<name>` for a function of an object, and `<module>::<name>`
    /// for a free function.
    pub id: String,
    /// The function's Rust name, unique within its owner or module.
    pub name: String,
    pub module: String,
    /// The id of the object that a method or constructor belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The Rust path under `mln_ffi_runtime::api`.
    pub rust: String,
    /// The C symbol: `mln_<owner>_<name>` for a function of an object,
    /// `mln_<module>_<name>` for a free function, or `mln_<c_name>`.
    pub c: String,
    pub role: Role,
    pub execution: Execution,
    /// Whether the method takes `self` by value, which retires the host's
    /// handle to the receiver whatever the call returns.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub consumes: bool,
    /// The parameters after the receiver.
    pub params: Vec<Param>,
    /// What a successful call returns, or `None` for nothing.
    pub result: Option<TypeRef>,
    /// Whether the function returns `Result<_, Error>`.
    pub fallible: bool,
    /// The name of the list parameter whose length the returned list has,
    /// from `#[ffi(result_len = param)]`: C writes the result to the
    /// caller's array of that length rather than lending it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_len: Option<String>,
    /// The word of the C out parameter that a function writes its result to,
    /// `out_<c_result>`: the receiver of a returned object or record, the
    /// plural of the item's receiver for a list, or
    /// `#[ffi(c_result = "..")]`, which a returned primitive names and any
    /// other value may. `None` when C returns the result otherwise: text into
    /// the caller's buffer, a completion through its callback, or a scalar
    /// that the function returns itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c_result: Option<String>,
    /// The errors that the call returns, from `# Errors`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorDoc>,
    /// The errors that its completion receives, from `# Completion errors`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completion_errors: Vec<ErrorDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<Platform>>,
    /// For a function that takes a registration of a stream callback, the
    /// name of the stream that the bindings which hide the library's threads
    /// return in its place, from `#[ffi(stream = "..")]`, which they name the
    /// function by: `logging::set_callback` is `log.messages()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_name: Option<String>,
    /// Whether the method is `#[ffi(thread_bound)]`: an object belongs to
    /// the first thread that calls one of its thread-bound methods, until
    /// it's released, and a thread-bound call from another thread fails as
    /// the binding's wrong-thread error.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub thread_bound: bool,
    /// Whether the method is `#[ffi(after_release)]`: the object takes it
    /// while its release is pending, until the release completes.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub after_release: bool,
    /// Whether the method is `#[ffi(retires)]`: a call that succeeds ends
    /// the object, and the binding retires the host's handle to it then,
    /// keeping it after a failure so that the host can call again. An object
    /// with such methods has no release of its own.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub retires: bool,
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
    /// Tears a two-phase object down in the background. The dispose of an
    /// object with `after_release` methods returns the completion of its
    /// teardown, which the binding keeps the object for those methods until.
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
    /// How the value crosses: given, lent or consumed.
    #[serde(default, skip_serializing_if = "Pass::is_owned")]
    pub pass: Pass,
    /// The C parameter that holds the length of a list, `<stem>_count`, or of
    /// bytes, `<name>_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c_count: Option<String>,
}

/// How a parameter's value crosses from its caller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pass {
    /// The callee gets a value of its own, which it may keep: a primitive, a
    /// record, or text, a list or bytes that it copies; or, for a callback,
    /// an object that becomes the host's, whose drop gives its default answer.
    #[default]
    Owned,
    /// The caller lends the value until the call returns (`&str`, `&[T]`,
    /// `&Object`): the callee keeps nothing that points into it. A
    /// callback's text, list and bytes parameters are lent, as are its
    /// `&Object` ones.
    Lent,
    /// An object that the call takes: the host's handle to it is retired
    /// whatever the call returns.
    Consumed,
}

impl Pass {
    #[must_use]
    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if passes a reference")]
    pub fn is_owned(&self) -> bool {
        matches!(self, Self::Owned)
    }
}

impl TypeKind {
    /// Whether the type is a newtype of a platform object, which holds none
    /// as its object does: null or 0.
    #[must_use]
    pub const fn is_platform_newtype(&self) -> bool {
        matches!(self, Self::Newtype { inner: TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject })
    }
}

/// A reference to a type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeRef {
    Prim(Prim),
    /// UTF-8 text.
    String,
    /// Text that holds a JSON value. Its none, in an `Option`, is a
    /// binding's null, the value that a decoded JSON `null` is too, so
    /// `Option<Json>` means only where JSON `null` and none mean the same.
    Json,
    /// Bytes, `Vec<u8>` or `&[u8]`.
    Bytes,
    List(Box<TypeRef>),
    /// A value or none. An empty list is a list's none, so a list is never
    /// optional. A field of options or a record is optional by its bit, or as
    /// its value's own none, as text's, JSON's, an object's or an error
    /// kind's.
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
    /// or `None` for none. The host owns the value once the completion
    /// resolves.
    Completion(Option<Box<TypeRef>>),
    /// An object that a constructor or method returns at once, with the
    /// completion of the work that readies it, `Started<T>`: only returned,
    /// of an object.
    Started(Box<TypeRef>),
    /// The kind of an error, `mln_style::error::ErrorKind`, as a value: only
    /// as `Option<ErrorKind>`, a record's field, whose none is no error.
    ErrorKind,
    /// A host's wake, which the library calls when it has work ready for the
    /// host, or off: only an options field. A binding that hides the
    /// library's threads supplies its own.
    Wake,
}

impl TypeRef {
    /// Whether a value of the type holds memory of its own, which a binding
    /// that calls the library directly borrows: text, JSON, bytes or a list,
    /// in itself or in a record, options or union that it holds, or an
    /// object's handle inside one of those, which the value lends with the
    /// rest. `kind` gives the kind of a type by id. A completion or an object
    /// itself holds none: the one's value crosses when it resolves, and the
    /// other is a handle of the caller's own.
    #[must_use]
    pub fn holds_memory<'a>(&self, kind: &impl Fn(&str) -> Option<&'a TypeKind>) -> bool {
        // A value inside a record, options or union, where an object is a
        // lent handle.
        let inside = |ty: &Self| {
            let object = match ty {
                Self::Optional(inner) => &**inner,
                ty => ty,
            };
            matches!(object, Self::Ref(id) if matches!(kind(id), Some(TypeKind::Object { .. })))
                || ty.holds_memory(kind)
        };
        match self {
            Self::String | Self::Json | Self::Bytes | Self::List(_) => true,
            Self::Optional(inner) => inner.holds_memory(kind),
            Self::Ref(id) => match kind(id) {
                Some(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                    fields.iter().any(|field| match (&field.capacity, &field.ty) {
                        // The struct holds a list of fixed capacity itself.
                        (Some(_), Self::List(item)) => inside(item),
                        (_, ty) => inside(ty),
                    })
                }
                Some(TypeKind::Union { variants, .. }) => {
                    variants.iter().filter_map(|variant| variant.payload.as_ref()).any(inside)
                }
                _ => false,
            },
            Self::Prim(_)
            | Self::NativePointer
            | Self::NativeId(_)
            | Self::WebObject
            | Self::Completion(_)
            | Self::Started(_)
            | Self::ErrorKind
            | Self::Wake => false,
        }
    }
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

    /// The least and greatest values of an integer primitive, or `None` for
    /// another. A `usize`'s is what it holds on every target, which is 32 bits
    /// wide on some.
    #[must_use]
    pub fn range(self) -> Option<(i128, i128)> {
        Some(match self {
            Self::U8 => (0, u8::MAX.into()),
            Self::U16 => (0, u16::MAX.into()),
            Self::U32 | Self::Usize => (0, u32::MAX.into()),
            Self::U64 => (0, u64::MAX.into()),
            Self::I8 => (i8::MIN.into(), i8::MAX.into()),
            Self::I16 => (i16::MIN.into(), i16::MAX.into()),
            Self::I32 => (i32::MIN.into(), i32::MAX.into()),
            Self::I64 => (i64::MIN.into(), i64::MAX.into()),
            Self::Bool | Self::F32 | Self::F64 => return None,
        })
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
        let field = |bit, c| Field {
            name: "zoom".to_owned(),
            ty: TypeRef::Prim(Prim::F64),
            bit,
            capacity: None,
            c,
            doc: Doc::default(),
        };
        let named = Some(CField { bit: Some("MLN_CAMERA_OPTION_ZOOM".to_owned()), count: None, stride: None });
        let cases = [
            (Bit::Absent, None, r#"{"name":"zoom","type":{"prim":"f64"}}"#),
            (Bit::None(()), None, r#"{"name":"zoom","type":{"prim":"f64"},"bit":null}"#),
            (
                Bit::Set(3),
                named,
                r#"{"name":"zoom","type":{"prim":"f64"},"bit":3,"c":{"bit":"MLN_CAMERA_OPTION_ZOOM"}}"#,
            ),
        ];
        for (bit, c, json) in cases {
            assert_eq!(serde_json::to_string(&field(bit, c.clone())).unwrap(), json);
            assert_eq!(serde_json::from_str::<Field>(json).unwrap(), field(bit, c));
        }
    }

    #[test]
    fn a_types_kind_and_members_follow_its_common_keys() {
        let ty = TypeDef {
            id: "log_severity".to_owned(),
            module: "logging".to_owned(),
            rust: "logging::LogSeverity".to_owned(),
            remote: None,
            c: CNames { name: "mln_log_severity".to_owned(), ..CNames::default() },
            doc: Doc { summary: "A severity.".to_owned(), ..Doc::default() },
            kind: TypeKind::Enum {
                repr: Repr::U32,
                values: vec![EnumValue {
                    name: "info".to_owned(),
                    value: 1,
                    c: "MLN_LOG_SEVERITY_INFO".to_owned(),
                    doc: Doc::default(),
                }],
            },
        };
        let json = serde_json::to_string(&ty).unwrap();
        assert_eq!(
            json,
            r#"{"id":"log_severity","module":"logging","rust":"logging::LogSeverity","c":{"name":"mln_log_severity"},"doc":{"summary":"A severity."},"kind":"enum","repr":"u32","values":[{"name":"info","value":1,"c":"MLN_LOG_SEVERITY_INFO"}]}"#
        );
        assert_eq!(serde_json::from_str::<TypeDef>(&json).unwrap(), ty);
    }

    #[test]
    fn c_names_keep_their_order_and_skip_what_a_kind_lacks() {
        let names = CNames {
            name: "mln_log_severity_flags".to_owned(),
            flag: Some("mln_log_severity_flag".to_owned()),
            bits: Some(NameMap(vec![
                ("warning".to_owned(), "MLN_LOG_SEVERITY_FLAG_WARNING".to_owned()),
                ("info".to_owned(), "MLN_LOG_SEVERITY_FLAG_INFO".to_owned()),
            ])),
            ..CNames::default()
        };
        let json = serde_json::to_string(&names).unwrap();
        assert_eq!(
            json,
            r#"{"name":"mln_log_severity_flags","flag":"mln_log_severity_flag","bits":{"warning":"MLN_LOG_SEVERITY_FLAG_WARNING","info":"MLN_LOG_SEVERITY_FLAG_INFO"}}"#
        );
        let parsed = serde_json::from_str::<CNames>(&json).unwrap();
        assert_eq!(parsed, names);
        assert_eq!(parsed.bits.as_ref().and_then(|bits| bits.get("info")), Some("MLN_LOG_SEVERITY_FLAG_INFO"));
    }

    #[test]
    fn passes_other_than_owned_and_consuming_receivers_are_written() {
        let param = |pass| Param { name: "data".to_owned(), ty: TypeRef::Bytes, pass, c_count: None };
        let cases = [
            (Pass::Owned, r#"{"name":"data","type":"bytes"}"#),
            (Pass::Lent, r#"{"name":"data","type":"bytes","pass":"lent"}"#),
            (Pass::Consumed, r#"{"name":"data","type":"bytes","pass":"consumed"}"#),
        ];
        for (pass, json) in cases {
            assert_eq!(serde_json::to_string(&param(pass)).unwrap(), json);
            assert_eq!(serde_json::from_str::<Param>(json).unwrap(), param(pass));
        }
    }

    #[test]
    fn functions_params_and_constants_carry_their_c_names() {
        let function = Function {
            id: "logging::set_callback".to_owned(),
            name: "set_callback".to_owned(),
            module: "logging".to_owned(),
            owner: None,
            rust: "logging::set_callback".to_owned(),
            c: "mln_log_set_callback".to_owned(),
            role: Role::Free,
            execution: Execution::Immediate,
            consumes: false,
            params: vec![Param {
                name: "ids".to_owned(),
                ty: TypeRef::List(Box::new(TypeRef::Prim(Prim::U32))),
                pass: Pass::Lent,
                c_count: Some("id_count".to_owned()),
            }],
            result: None,
            fallible: false,
            result_len: None,
            c_result: None,
            errors: Vec::new(),
            completion_errors: Vec::new(),
            platforms: None,
            stream_name: None,
            thread_bound: false,
            after_release: false,
            retires: false,
            doc: Doc { summary: "Sets.".to_owned(), ..Doc::default() },
        };
        let json = serde_json::to_string(&function).unwrap();
        assert_eq!(
            json,
            r#"{"id":"logging::set_callback","name":"set_callback","module":"logging","rust":"logging::set_callback","c":"mln_log_set_callback","role":"free","execution":"immediate","params":[{"name":"ids","type":{"list":{"prim":"u32"}},"pass":"lent","c_count":"id_count"}],"result":null,"fallible":false,"doc":{"summary":"Sets."}}"#
        );
        assert_eq!(serde_json::from_str::<Function>(&json).unwrap(), function);

        let constant = Constant {
            id: "texture_ring_max_depth".to_owned(),
            module: "render_target".to_owned(),
            rust: "render_target::TEXTURE_RING_MAX_DEPTH".to_owned(),
            ty: Prim::U64,
            value: i128::from(u64::MAX),
            c: "MLN_TEXTURE_RING_MAX_DEPTH".to_owned(),
            doc: Doc { summary: "The most.".to_owned(), ..Doc::default() },
        };
        let json = serde_json::to_string(&constant).unwrap();
        assert_eq!(
            json,
            r#"{"id":"texture_ring_max_depth","module":"render_target","rust":"render_target::TEXTURE_RING_MAX_DEPTH","type":"u64","value":18446744073709551615,"c":"MLN_TEXTURE_RING_MAX_DEPTH","doc":{"summary":"The most."}}"#
        );
        assert_eq!(serde_json::from_str::<Constant>(&json).unwrap(), constant);
    }
}
