//! The C projection of the model: the names of the C API, which are its ABI.
//!
//! [`project`] fills the model's `c` keys from the rules below and the
//! surface's overrides, once, as the extractor builds the model. Emitters
//! read the names from the model rather than derive them, so that every
//! binding that calls the C API directly names it alike, and a diff of
//! api.json shows a change of the ABI's names.
//!
//! - A type is `mln_<id>`, and a value of an enum `MLN_<ENUM>_<VALUE>`.
//! - A flags type of stem `s` is the bit enum `mln_<s>_flag` and the set
//!   `mln_<s>_flags`, whose bits and named sets are `MLN_<S>_FLAG_<NAME>`.
//!   The stem is the id of the flags' enum, or for flags of their own bits
//!   the id's [`count_stem`], or `#[ffi::flags(c_bit_prefix = "stem")]`.
//! - An options type or record with bits has a presence mask: the bit enum
//!   `mln_<stem>_field` and the set `mln_<stem>_fields`, whose bits are
//!   `MLN_<STEM>_<FIELD>`, where the stem is an options type's
//!   [`count_stem`] (`style_expression_options` is
//!   `style_expression_option`) or a record's id, or
//!   `#[ffi::options(c_mask = "stem")]` and `#[ffi::record(c_mask = "stem")]`.
//! - A union `u` holds a `mln_<u>_kind`, whose values are
//!   `MLN_<U>_KIND_<VARIANT>`, and, when a variant has a payload, a
//!   `mln_<u>_data`. `#[ffi::union(c_kind = "k")]` names its kind enum
//!   `mln_<k>`, whose values are `MLN_<K>_<VARIANT>`.
//! - A list's length is `<stem>_count`, from the list's name, and the
//!   length of bytes `<name>_size`, or either is `#[ffi(c_count = "name")]`.
//!   A record's list of sized records has the distance between its items
//!   too, `<stem>_size`, from its count's stem.
//! - A list of type `t` that a function returns, or of record `t` that a
//!   callback takes, is lent as the view `mln_<t>_list`.
//! - A function of an object is `mln_<owner>_<name>`, a free function
//!   `mln_<module>_<name>`, and either is `mln_<c_name>` with
//!   `#[ffi(c_name = "c_name")]`. A single-phase object gains the release
//!   `mln_<id>_release`, or `mln_<c_release>` by
//!   `#[ffi::object(c_release = "c_release")]`, unless a method of its
//!   retires it, which ends it in place of a release.
//! - A value of an object, record, options, union or registration, the
//!   types whose values cross by themselves, is named by the last word of the
//!   type's id, its [`receiver`], or by `#[ffi::object(c_receiver = "word")]`
//!   and `#[ffi::record(c_receiver = "word")]`: an object's methods take
//!   their receiver by that name, and a function returns one through
//!   `out_<receiver>`.
//! - A function that returns a value through an out parameter names it
//!   `out_<c_result>`: the receiver of an object, record or union, the last
//!   word of another type's id, or `#[ffi(c_result = "word")]`, which a
//!   primitive needs, and a list the plural of its item's word, with an
//!   `s`. An optional value other than an object's or text's
//!   adds `out_has_<c_result>`. An infallible free function of no
//!   parameters returns a primitive, enumeration, flags or newtype itself.
//! - A constant `NAME` is `MLN_<NAME>`.
//! - An error of a kind is its [`Status`], a value of `mln_status`, which
//!   adds `MLN_STATUS_WRONG_THREAD`, a failure of C's alone.

use std::collections::BTreeMap;

use crate::naming::upper;
use crate::schema::{
    Api, CField, CNames, ErrorKind, Field, Function, NameMap, Param, Phases, Role, TypeDef, TypeKind, TypeRef,
};

/// Whether `function` returns its result itself in C rather than through an
/// out parameter: an infallible free function of no parameters that returns
/// a scalar, a primitive or a type of `kinds`' enumerations, flags and
/// newtypes. `kind` gives the kind of a type by id.
#[must_use]
pub fn returns_directly<'a>(function: &Function, kind: impl Fn(&str) -> Option<&'a TypeKind>) -> bool {
    if function.owner.is_some() || !function.params.is_empty() || function.fallible {
        return false;
    }
    match &function.result {
        Some(TypeRef::Prim(_)) => true,
        Some(TypeRef::Ref(id)) => {
            matches!(kind(id), Some(TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. }))
        }
        _ => false,
    }
}

/// The stem of a plural name, which a count or a mask is named for: the
/// name without one trailing `s`. A name that doesn't end in `s`, or ends
/// in `ss`, `us` or `is`, as `status` and `analysis` do, has none. Nor does
/// a plural whose singular a trailing `s` doesn't make, or may not: one in
/// `es` after a sibilant, as `statuses`, `boxes`, `matches`, `meshes` and
/// `sizes` end, or in `ices` or `ies`, as `indices` and `entries` do.
#[must_use]
pub fn count_stem(name: &str) -> Option<&str> {
    let stem = name.strip_suffix('s')?;
    let irregular = ["se", "xe", "che", "she", "ze", "ice", "ie"].iter().any(|ending| stem.ends_with(ending));
    if stem.ends_with(['s', 'u', 'i']) || stem.is_empty() || irregular { None } else { Some(stem) }
}

/// The word that names a value of type `id`: the id's last word, as
/// `style_expression` is `expression`.
#[must_use]
pub fn receiver(id: &str) -> &str {
    id.rsplit('_').next().unwrap_or(id)
}

/// The C name of type `id`.
#[must_use]
pub fn type_name(id: &str) -> String {
    format!("mln_{id}")
}

/// The constant of `value` of the enum `id`.
#[must_use]
pub fn enum_constant(id: &str, value: &str) -> String {
    format!("MLN_{id}_{value}").to_uppercase()
}

/// The bit enum of a flags type of stem `stem`.
#[must_use]
pub fn flag_type(stem: &str) -> String {
    format!("mln_{stem}_flag")
}

/// The set of a flags type of stem `stem`.
#[must_use]
pub fn flags_type(stem: &str) -> String {
    format!("mln_{stem}_flags")
}

/// The bit or named set `name` of a flags type of stem `stem`.
#[must_use]
pub fn flag_constant(stem: &str, name: &str) -> String {
    format!("MLN_{stem}_FLAG_{name}").to_uppercase()
}

/// The bit enum of an options type's presence mask, of stem `stem`.
#[must_use]
pub fn mask_bit_type(stem: &str) -> String {
    format!("mln_{stem}_field")
}

/// The presence mask of an options type, of stem `stem`.
#[must_use]
pub fn mask_type(stem: &str) -> String {
    format!("mln_{stem}_fields")
}

/// The bit of `field` in the presence mask of stem `stem`.
#[must_use]
pub fn mask_bit(stem: &str, field: &str) -> String {
    format!("MLN_{stem}_{field}").to_uppercase()
}

/// The kind enum of union `id`.
#[must_use]
pub fn union_kind(id: &str) -> String {
    format!("mln_{id}_kind")
}

/// The data union of union `id`.
#[must_use]
pub fn union_data(id: &str) -> String {
    format!("mln_{id}_data")
}

/// The constant of `variant` of union `id`'s kind enum.
#[must_use]
pub fn union_constant(id: &str, variant: &str) -> String {
    enum_constant(&format!("{id}_kind"), variant)
}

/// The view of a returned list of type `id`.
#[must_use]
pub fn list_type(id: &str) -> String {
    format!("mln_{id}_list")
}

/// The member that holds the distance between the items of a list whose
/// count is `count`: `<stem>_size` for `<stem>_count`.
#[must_use]
pub fn stride(count: &str) -> String {
    format!("{}_size", count.strip_suffix("_count").unwrap_or(count))
}

/// The out parameter that writes whether an optional result `word` was set.
#[must_use]
pub fn has(word: &str) -> String {
    format!("out_has_{word}")
}

/// The release of single-phase object `id`.
#[must_use]
pub fn release(id: &str) -> String {
    format!("mln_{id}_release")
}

/// The member or parameter that holds the length of a list of stem `stem`.
#[must_use]
pub fn count(stem: &str) -> String {
    format!("{stem}_count")
}

/// The member or parameter that holds the length of bytes `name`.
#[must_use]
pub fn size(name: &str) -> String {
    format!("{name}_size")
}

/// The symbol of `function`: `mln_<c_name>` with a `c_name`, and otherwise
/// by its owner or module.
#[must_use]
pub fn symbol(function: &Function, c_name: Option<&str>) -> String {
    match (c_name, &function.owner) {
        (Some(c_name), _) => format!("mln_{c_name}"),
        (None, Some(owner)) => format!("mln_{owner}_{}", function.name),
        (None, None) => format!("mln_{}_{}", function.module, function.name),
    }
}

/// The C name of the constant `id`.
#[must_use]
pub fn constant(id: &str) -> String {
    format!("MLN_{}", upper(id))
}

/// A value of `mln_status`, the result of every C function that can fail
/// and of every completion: success, an error of the surface's kinds, or a
/// failure that only the C projection has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Ok,
    /// An error of the kind, as the surface raises it.
    Error(ErrorKind),
    /// A call from a thread that can't make it: the C API lets any thread
    /// call, where the bindings that hide its threads make the call on the
    /// right one themselves.
    WrongThread,
}

impl Status {
    /// Every status, in the order of their values, from `MLN_STATUS_OK`
    /// down.
    pub const ALL: [Self; 11] = [
        Self::Ok,
        Self::Error(ErrorKind::InvalidArgument),
        Self::Error(ErrorKind::InvalidState),
        Self::WrongThread,
        Self::Error(ErrorKind::Unsupported),
        Self::Error(ErrorKind::Failed),
        Self::Error(ErrorKind::Cancelled),
        Self::Error(ErrorKind::Busy),
        Self::Error(ErrorKind::TargetLost),
        Self::Error(ErrorKind::NotFound),
        Self::Error(ErrorKind::AlreadyExists),
    ];

    /// The status's constant, such as `MLN_STATUS_INVALID_ARGUMENT`.
    #[must_use]
    pub fn constant(self) -> &'static str {
        match self {
            Self::Ok => "MLN_STATUS_OK",
            Self::Error(ErrorKind::InvalidArgument) => "MLN_STATUS_INVALID_ARGUMENT",
            Self::Error(ErrorKind::InvalidState) => "MLN_STATUS_INVALID_STATE",
            Self::WrongThread => "MLN_STATUS_WRONG_THREAD",
            Self::Error(ErrorKind::Unsupported) => "MLN_STATUS_UNSUPPORTED",
            Self::Error(ErrorKind::Failed) => "MLN_STATUS_NATIVE_ERROR",
            Self::Error(ErrorKind::Cancelled) => "MLN_STATUS_CANCELLED",
            Self::Error(ErrorKind::Busy) => "MLN_STATUS_BUSY",
            Self::Error(ErrorKind::TargetLost) => "MLN_STATUS_TARGET_LOST",
            Self::Error(ErrorKind::NotFound) => "MLN_STATUS_NOT_FOUND",
            Self::Error(ErrorKind::AlreadyExists) => "MLN_STATUS_ALREADY_EXISTS",
        }
    }

    /// The status's value, which is its ABI.
    #[must_use]
    pub fn value(self) -> i32 {
        match self {
            Self::Ok => 0,
            Self::Error(ErrorKind::InvalidArgument) => -1,
            Self::Error(ErrorKind::InvalidState) => -2,
            Self::WrongThread => -3,
            Self::Error(ErrorKind::Unsupported) => -4,
            Self::Error(ErrorKind::Failed) => -5,
            Self::Error(ErrorKind::Cancelled) => -6,
            Self::Error(ErrorKind::Busy) => -7,
            Self::Error(ErrorKind::TargetLost) => -8,
            Self::Error(ErrorKind::NotFound) => -10,
            Self::Error(ErrorKind::AlreadyExists) => -11,
        }
    }

    /// The status's name in Rust's case, which the bindings that call the C
    /// API directly name its error after: an error kind's own name, or
    /// `WrongThread`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Ok => "Ok",
            Self::WrongThread => "WrongThread",
            Self::Error(kind) => ErrorKind::ALL.iter().find(|(_, of)| *of == kind).map_or("Failed", |(name, _)| name),
        }
    }

    /// What the status means, as a binding's doc of its error.
    #[must_use]
    pub fn summary(self) -> &'static str {
        match self {
            Self::Ok => "The call succeeded.",
            Self::WrongThread => "The call came from a thread that can't make it.",
            Self::Error(kind) => kind.summary(),
        }
    }
}

/// The C names that the surface gives instead of the rules' own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// `#[ffi(c_name)]`: a function's symbol without `mln_`, by the
    /// function's id.
    pub symbols: BTreeMap<String, String>,
    /// `#[ffi::object(c_receiver)]` and `#[ffi::record(c_receiver)]`: an
    /// object's or record's receiver, by its id.
    pub receivers: BTreeMap<String, String>,
    /// `#[ffi::object(c_release)]`: a single-phase object's release
    /// without `mln_`, by the object's id.
    pub releases: BTreeMap<String, String>,
    /// `#[ffi::options(c_mask)]` and `#[ffi::record(c_mask)]`: the stem of
    /// an options type's or record's mask, by its id.
    pub masks: BTreeMap<String, String>,
    /// `#[ffi(c_count)]`: a list's count, by the id of the type or function
    /// whose field or parameter it is, and the field's or parameter's name.
    pub counts: BTreeMap<(String, String), String>,
    /// `#[ffi(c_result)]`: the word of a function's out parameter, by the
    /// function's id.
    pub results: BTreeMap<String, String>,
    /// `#[ffi::union(c_kind)]`: a union's kind enum without `mln_`, by the
    /// union's id.
    pub kinds: BTreeMap<String, String>,
    /// `#[ffi::flags(c_bit_prefix)]`: the stem of a flags type's names, by
    /// its id.
    pub flag_prefixes: BTreeMap<String, String>,
}

impl Overrides {
    /// Adds `other`'s overrides.
    pub fn extend(&mut self, other: Self) {
        self.symbols.extend(other.symbols);
        self.receivers.extend(other.receivers);
        self.releases.extend(other.releases);
        self.masks.extend(other.masks);
        self.counts.extend(other.counts);
        self.results.extend(other.results);
        self.kinds.extend(other.kinds);
        self.flag_prefixes.extend(other.flag_prefixes);
    }
}

/// A name that the rules can't derive, or that collides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The id of the type, function or constant that it concerns.
    pub id: String,
    pub message: String,
}

/// Fills the `c` keys of `api`'s items, by the rules and `overrides`.
///
/// # Errors
///
/// Each name that the rules can't derive without an override, and each
/// method parameter named like its receiver, which would collide with it in
/// C; the names stay empty.
pub fn project(api: &mut Api, overrides: &Overrides) -> Result<(), Vec<Error>> {
    let mut errors = Vec::new();
    let mut receivers = BTreeMap::new();
    // An object that a method retires has no release of its own: the host
    // ends it with one of those methods.
    let retired: Vec<String> = api
        .functions
        .iter()
        .filter(|function| function.retires)
        .filter_map(|function| function.owner.clone())
        .collect();
    for def in &mut api.types {
        def.c = type_names(def, overrides, &mut errors);
        if retired.contains(&def.id) {
            if overrides.releases.contains_key(&def.id) {
                errors.push(Error {
                    id: def.id.clone(),
                    message: format!(
                        "`{}` has methods that retire it, which end it in place of a release, so `c_release` names \
                         no release",
                        def.id
                    ),
                });
            }
            def.c.release = None;
        }
        if let Some(receiver) = &def.c.receiver {
            receivers.insert(def.id.clone(), receiver.clone());
        }
    }
    flag_bits(api);
    strides(api);
    lists(api);
    let kinds: BTreeMap<String, TypeKind> = api.types.iter().map(|def| (def.id.clone(), def.kind.clone())).collect();
    for function in &mut api.functions {
        function.c = symbol(function, overrides.symbols.get(&function.id).map(String::as_str));
        function.c_result = result(function, &kinds, &receivers, overrides, &mut errors);
        params(&function.id, &mut function.params, overrides, &mut errors);
        if let Some(owner) = &function.owner
            && function.role != Role::Constructor
            && let Some(receiver) = receivers.get(owner)
            && let Some(param) = function.params.iter().find(|param| param.name == *receiver)
        {
            errors.push(Error {
                id: function.id.clone(),
                message: format!(
                    "`{}` is named like the C receiver of `{owner}`'s functions, `{receiver}`: rename it, or give \
                     the object `#[ffi::object(c_receiver = \"..\")]`",
                    param.name
                ),
            });
        }
    }
    for constant in &mut api.constants {
        constant.c = self::constant(&constant.id);
    }
    collisions(api, &mut errors);
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

/// Reports each C name that two items of `api` take. Two items of one id,
/// which the extractor reports itself, take theirs once.
fn collisions(api: &Api, errors: &mut Vec<Error>) {
    // Each name, with the id of the item that takes it and what it names.
    let mut names: Vec<(&str, &str, String)> = Vec::new();
    for def in &api.types {
        let id = def.id.as_str();
        let c = &def.c;
        let kinds = [&c.release, &c.kind, &c.data, &c.list, &c.flag, &c.field, &c.fields];
        for name in core::iter::once(&c.name).chain(kinds.into_iter().flatten()) {
            names.push((name, id, format!("`{id}`")));
        }
        let members: Vec<(&str, &str)> = match &def.kind {
            TypeKind::Enum { values, .. } => {
                values.iter().map(|value| (value.c.as_str(), value.name.as_str())).collect()
            }
            TypeKind::Flags { constants, .. } => {
                constants.iter().map(|constant| (constant.c.as_str(), constant.name.as_str())).collect()
            }
            TypeKind::Union { variants, .. } => {
                variants.iter().map(|variant| (variant.c.as_str(), variant.name.as_str())).collect()
            }
            _ => Vec::new(),
        };
        for (name, member) in members {
            names.push((name, id, format!("`{id}.{member}`")));
        }
        if let (Some(bits), TypeKind::Flags { of, .. }) = (&c.bits, &def.kind) {
            for (value, name) in &bits.0 {
                let what = match of {
                    Some(of) => format!("the bit of `{of}.{value}`"),
                    None => format!("the bit `{id}.{value}`"),
                };
                names.push((name, id, what));
            }
        }
    }
    for function in &api.functions {
        names.push((&function.c, &function.id, format!("`{}`", function.id)));
    }
    for constant in &api.constants {
        names.push((&constant.c, &constant.id, format!("`{}`", constant.id)));
    }
    let mut seen: BTreeMap<&str, String> = BTreeMap::new();
    for (name, id, what) in names {
        match seen.get(name) {
            Some(other) if *other == what => {}
            Some(other) => errors.push(Error {
                id: id.to_owned(),
                message: format!("{other} and {what} both take the C name `{name}`"),
            }),
            None => {
                seen.insert(name, what);
            }
        }
    }
}

/// The word of `function`'s out parameter for its result, if C writes the
/// result to one.
fn result(
    function: &Function,
    kinds: &BTreeMap<String, TypeKind>,
    receivers: &BTreeMap<String, String>,
    overrides: &Overrides,
    errors: &mut Vec<Error>,
) -> Option<String> {
    let given = overrides.results.get(&function.id);
    let value = match &function.result {
        Some(TypeRef::Optional(inner)) => Some(&**inner),
        result => result.as_ref(),
    };
    let derived = match value {
        _ if returns_directly(function, |id| kinds.get(id)) => None,
        Some(TypeRef::Prim(_)) => {
            if given.is_none() {
                errors.push(Error {
                    id: function.id.clone(),
                    message: "C returns the value through an out parameter, which a primitive can't name: give the \
                              function `#[ffi(c_result = \"..\")]`"
                        .to_owned(),
                });
            }
            given.cloned()
        }
        Some(TypeRef::Ref(id)) => Some(receivers.get(id).cloned().unwrap_or_else(|| receiver(id).to_owned())),
        Some(TypeRef::Started(object)) => match &**object {
            TypeRef::Ref(id) => Some(receivers.get(id).cloned().unwrap_or_else(|| receiver(id).to_owned())),
            _ => None,
        },
        Some(TypeRef::List(item)) => {
            if let TypeRef::Ref(id) = &**item {
                Some(format!("{}s", receivers.get(id).map_or_else(|| receiver(id), String::as_str)))
            } else {
                if given.is_none() {
                    errors.push(Error {
                        id: function.id.clone(),
                        message: "C returns the list through an out parameter, which a list of a type of the \
                              vocabulary can't name: give the function `#[ffi(c_result = \"..\")]`"
                            .to_owned(),
                    });
                }
                given.cloned()
            }
        }
        _ => None,
    };
    match (derived, given) {
        (None, Some(_)) => {
            errors.push(Error {
                id: function.id.clone(),
                message: "only a value that C returns through an out parameter has a `c_result`".to_owned(),
            });
            None
        }
        (Some(_), Some(given)) => Some(given.clone()),
        (derived, None) => derived,
    }
}

fn type_names(def: &mut TypeDef, overrides: &Overrides, errors: &mut Vec<Error>) -> CNames {
    let id = def.id.clone();
    let mut names = CNames { name: type_name(&id), ..CNames::default() };
    let override_receiver = overrides.receivers.get(&id).cloned();
    match &mut def.kind {
        TypeKind::Object { phases } => {
            names.receiver = Some(override_receiver.unwrap_or_else(|| receiver(&id).to_owned()));
            match (*phases, overrides.releases.get(&id)) {
                (Phases::One, None) => names.release = Some(release(&id)),
                (Phases::One, Some(given)) => names.release = Some(format!("mln_{given}")),
                (Phases::Two, None) => {}
                (Phases::Two, Some(_)) => errors.push(Error {
                    id: id.clone(),
                    message: format!(
                        "`{id}` has a release and a dispose of its own, so `c_release` names no release: it names a \
                         single-phase object's"
                    ),
                }),
            }
        }
        TypeKind::Record { fields, .. } => {
            names.receiver = Some(override_receiver.unwrap_or_else(|| receiver(&id).to_owned()));
            let stem = fields
                .iter()
                .any(|field| field.bit.get().is_some())
                .then(|| overrides.masks.get(&id).cloned().unwrap_or_else(|| id.clone()));
            if let Some(stem) = &stem {
                names.field = Some(mask_bit_type(stem));
                names.fields = Some(mask_type(stem));
            }
            self::fields(&id, fields, stem.as_deref(), overrides, errors);
        }
        TypeKind::Registration { fields, .. } => {
            names.receiver = Some(receiver(&id).to_owned());
            self::fields(&id, fields, None, overrides, errors);
        }
        TypeKind::Options { fields, .. } => {
            names.receiver = Some(receiver(&id).to_owned());
            let stem = if fields.iter().any(|field| field.bit.get().is_some()) {
                let stem = overrides.masks.get(&id).cloned().or_else(|| count_stem(&id).map(ToOwned::to_owned));
                if stem.is_none() {
                    errors.push(Error {
                        id: id.clone(),
                        message: format!(
                            "the C mask of `{id}` is named for the stem of its plural name, and `{id}` isn't a plural \
                             that drops its `s` to name one: give it `#[ffi::options(c_mask = \"..\")]`"
                        ),
                    });
                }
                stem
            } else {
                None
            };
            if let Some(stem) = &stem {
                names.field = Some(mask_bit_type(stem));
                names.fields = Some(mask_type(stem));
            }
            self::fields(&id, fields, stem.as_deref(), overrides, errors);
        }
        TypeKind::Enum { values, .. } => {
            for value in values {
                value.c = enum_constant(&id, &value.name);
            }
        }
        // Its bits are named by `flag_bits`, which knows its enum's values.
        TypeKind::Flags { of, constants, .. } => {
            let Some(stem) = flag_stem(&id, of.as_deref(), overrides) else {
                errors.push(Error {
                    id: id.clone(),
                    message: format!(
                        "the C names of `{id}` are named for the stem of its plural name, and `{id}` isn't a plural \
                         that drops its `s` to name one: give it `#[ffi::flags(c_bit_prefix = \"..\")]`"
                    ),
                });
                return names;
            };
            names.name = flags_type(&stem);
            names.flag = Some(flag_type(&stem));
            for constant in constants {
                constant.c = flag_constant(&stem, &constant.name);
            }
        }
        TypeKind::Union { variants, .. } => {
            names.receiver = Some(receiver(&id).to_owned());
            if let Some(kind) = overrides.kinds.get(&id) {
                names.kind = Some(type_name(kind));
                for variant in variants.iter_mut() {
                    variant.c = enum_constant(kind, &variant.name);
                }
            } else {
                names.kind = Some(union_kind(&id));
                for variant in variants.iter_mut() {
                    variant.c = union_constant(&id, &variant.name);
                }
            }
            if variants.iter().any(|variant| variant.payload.is_some()) {
                names.data = Some(union_data(&id));
            }
        }
        TypeKind::Callback { params, .. } => self::params(&id, params, overrides, errors),
        TypeKind::Newtype { .. } => {}
    }
    names
}

/// The stem of the C names of flags `id` of the enum `of`, if any.
fn flag_stem(id: &str, of: Option<&str>, overrides: &Overrides) -> Option<String> {
    overrides
        .flag_prefixes
        .get(id)
        .cloned()
        .or_else(|| of.map(ToOwned::to_owned))
        .or_else(|| count_stem(id).map(ToOwned::to_owned))
}

/// Fills the C names of the fields of type `id`, whose mask, if it has one,
/// is of stem `mask`.
fn fields(id: &str, fields: &mut [Field], mask: Option<&str>, overrides: &Overrides, errors: &mut Vec<Error>) {
    for field in fields {
        let bit = mask.filter(|_| field.bit.get().is_some()).map(|stem| mask_bit(stem, &field.name));
        let count = list_count(id, &field.name, &field.ty, overrides, errors);
        field.c = (bit.is_some() || count.is_some()).then_some(CField { bit, count, stride: None });
    }
}

/// Fills the counts of the list parameters of the function or callback
/// `id`.
fn params(id: &str, params: &mut [Param], overrides: &Overrides, errors: &mut Vec<Error>) {
    for param in params {
        param.c_count = list_count(id, &param.name, &param.ty, overrides, errors);
    }
}

/// The count of the field or parameter `name` of item `id`, when it is a
/// list or bytes.
fn list_count(id: &str, name: &str, ty: &TypeRef, overrides: &Overrides, errors: &mut Vec<Error>) -> Option<String> {
    let ty = match ty {
        TypeRef::Optional(inner) => inner,
        ty => ty,
    };
    if !matches!(ty, TypeRef::List(_) | TypeRef::Bytes) {
        return None;
    }
    if let Some(count) = overrides.counts.get(&(id.to_owned(), name.to_owned())) {
        return Some(count.clone());
    }
    if *ty == TypeRef::Bytes {
        return Some(size(name));
    }
    let stem = count_stem(name);
    if stem.is_none() {
        errors.push(Error {
            id: id.to_owned(),
            message: format!(
                "the C count of the list `{name}` is named for the stem of its plural name, and `{name}` isn't a \
                 plural that drops its `s` to name one: name it so, or give it `#[ffi(c_count = \"..\")]`"
            ),
        });
    }
    stem.map(count)
}

/// Names the strides of the lists of sized records that records, options
/// and registrations hold, from their counts: the library lends them, or
/// the caller gives them, at a stride that a newer side's larger records
/// make greater than the other's size of them.
fn strides(api: &mut Api) {
    let sized: Vec<String> = api
        .types
        .iter()
        .filter(|def| matches!(def.kind, TypeKind::Record { sized: true, .. }))
        .map(|def| def.id.clone())
        .collect();
    for def in &mut api.types {
        let (TypeKind::Record { fields, .. }
        | TypeKind::Options { fields, .. }
        | TypeKind::Registration { fields, .. }) = &mut def.kind
        else {
            continue;
        };
        for field in fields {
            let TypeRef::List(item) = &field.ty else { continue };
            if field.capacity.is_some() || !matches!(&**item, TypeRef::Ref(id) if sized.contains(id)) {
                continue;
            }
            if let Some(c) = &mut field.c
                && let Some(count) = &c.count
            {
                c.stride = Some(stride(count));
            }
        }
    }
}

/// Names the list view of each type that a function returns a list of,
/// which C lends rather than writes to its caller's array, and of each
/// record that a callback takes a list of, whose items a newer library can
/// make larger.
fn lists(api: &mut Api) {
    let records: Vec<&str> =
        api.types.iter().filter(|def| matches!(def.kind, TypeKind::Record { .. })).map(|def| def.id.as_str()).collect();
    let returned = api.functions.iter().filter(|function| function.result_len.is_none()).filter_map(|function| {
        match &function.result {
            Some(TypeRef::List(item)) => match &**item {
                TypeRef::Ref(id) => Some(id.clone()),
                _ => None,
            },
            _ => None,
        }
    });
    let taken = api
        .types
        .iter()
        .filter_map(|def| match &def.kind {
            TypeKind::Callback { params, .. } => Some(params),
            _ => None,
        })
        .flatten()
        .filter_map(|param| match &param.ty {
            TypeRef::List(item) => match &**item {
                TypeRef::Ref(id) if records.contains(&id.as_str()) => Some(id.clone()),
                _ => None,
            },
            _ => None,
        });
    let listed: Vec<String> = returned.chain(taken).collect();
    for def in &mut api.types {
        if listed.contains(&def.id) {
            def.c.list = Some(list_type(&def.id));
        }
    }
}

/// Names the bits of the flags types of `api`, from their enums' values or
/// their own bits, by the stem of their set's name.
fn flag_bits(api: &mut Api) {
    let enums: BTreeMap<String, Vec<(String, u32)>> = api
        .types
        .iter()
        .filter_map(|def| match &def.kind {
            TypeKind::Enum { values, .. } => {
                Some((def.id.clone(), values.iter().map(|value| (value.name.clone(), value.value)).collect()))
            }
            _ => None,
        })
        .collect();
    for def in &mut api.types {
        let TypeKind::Flags { of, offset, bits, .. } = &def.kind else { continue };
        let Some(stem) = def.c.name.strip_prefix("mln_").and_then(|name| name.strip_suffix("_flags")) else { continue };
        let names: Vec<&str> = match of {
            Some(of) => match enums.get(of) {
                Some(values) => {
                    values.iter().filter(|(_, value)| value >= offset).map(|(name, _)| name.as_str()).collect()
                }
                None => continue,
            },
            None => bits.iter().map(|bit| bit.name.as_str()).collect(),
        };
        let bits = names.into_iter().map(|name| (name.to_owned(), flag_constant(stem, name))).collect();
        def.c.bits = Some(NameMap(bits));
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use syn::parse_quote;

    use super::*;
    use crate::frontend::{ItemKind, lower};

    #[test]
    fn every_error_kind_has_one_status_of_its_own() {
        let values: Vec<i32> = Status::ALL.iter().map(|status| status.value()).collect();
        assert!(values.windows(2).all(|pair| pair[0] > pair[1]), "{values:?}");
        assert_eq!(Status::ALL[0], Status::Ok);
        for (name, kind) in ErrorKind::ALL {
            let statuses: Vec<_> = Status::ALL.iter().filter(|status| **status == Status::Error(kind)).collect();
            assert_eq!(statuses.len(), 1, "{name}");
            assert_eq!(Status::Error(kind).name(), name);
        }
        assert_eq!(Status::Error(ErrorKind::Failed).constant(), "MLN_STATUS_NATIVE_ERROR");
        assert_eq!(Status::WrongThread.name(), "WrongThread");
    }

    #[test]
    fn plural_names_have_a_count_stem() {
        let cases = [
            ("available_images", Some("available_image")),
            ("textures", Some("texture")),
            ("dma_buf_formats", Some("dma_buf_format")),
            ("style_expression_options", Some("style_expression_option")),
            ("statuses", None),
            ("boxes", None),
            ("matches", None),
            ("meshes", None),
            ("sizes", None),
            ("indices", None),
            ("entries", None),
            ("status", None),
            ("glass", None),
            ("analysis", None),
            ("camera", None),
            ("s", None),
        ];
        for (name, stem) in cases {
            assert_eq!(count_stem(name), stem, "{name}");
        }
    }

    fn projected(items: Vec<(ItemKind, proc_macro2::TokenStream, syn::Item)>) -> Result<Api, Vec<Error>> {
        let mut api = Api {
            format: crate::schema::FORMAT,
            epoch: 0,
            modules: Vec::new(),
            types: Vec::new(),
            functions: Vec::new(),
            constants: Vec::new(),
        };
        let mut overrides = Overrides::default();
        for (kind, args, item) in items {
            let lowered = lower(kind, args, &item, "m").unwrap_or_else(|error| panic!("{error}"));
            api.types.extend(lowered.types);
            api.functions.extend(lowered.functions);
            overrides.extend(lowered.overrides);
        }
        project(&mut api, &overrides).map(|()| api)
    }

    #[test]
    fn values_take_their_c_names() {
        let api = projected(vec![
            (
                ItemKind::Object,
                quote!(),
                parse_quote! { /// A map.
                pub struct Map(Arc<X>); },
            ),
            (
                ItemKind::Record,
                quote!(c_receiver = "coordinate"),
                parse_quote! { /// A point.
                pub struct LatLng { pub latitude: f64 } },
            ),
            (
                ItemKind::Record,
                quote!(),
                parse_quote! { /// A state.
                pub struct SourceInfo { #[ffi(bit = 0)] pub zoom: Option<f64> } },
            ),
            (
                ItemKind::Flags,
                quote!(bits(TILE_BORDERS = 0, COLLISION = 33, D3D12_STATS = 34)),
                parse_quote! { /// Overlays.
                pub struct DebugOverlays(u64); },
            ),
            (
                ItemKind::Union,
                quote!(c_kind = "open_gl_platform"),
                parse_quote! { /// A platform.
                #[repr(u32)] pub enum Platform { Default = 0 } },
            ),
            (
                ItemKind::Export,
                quote!(),
                parse_quote! { impl Map {
                    /// Reads the center.
                    pub fn get_center(&self) -> LatLng {}
                    /// Reads the zoom.
                    #[ffi(c_result = "zoom")]
                    pub fn get_zoom(&self) -> Option<f64> {}
                    /// Reads the overlays.
                    pub fn get_debug(&self) -> DebugOverlays {}
                } },
            ),
            (
                ItemKind::Export,
                quote!(),
                parse_quote! { /// Reads the version.
                pub fn version() -> u32 {} },
            ),
        ])
        .unwrap();
        let c = |id: &str| &api.types.iter().find(|def| def.id == id).unwrap().c;
        assert_eq!(c("lat_lng").receiver.as_deref(), Some("coordinate"));
        assert_eq!(c("source_info").fields.as_deref(), Some("mln_source_info_fields"));
        assert_eq!(c("debug_overlays").name, "mln_debug_overlay_flags");
        let bits = &c("debug_overlays").bits.as_ref().unwrap().0;
        assert_eq!(bits[1], ("collision".to_owned(), "MLN_DEBUG_OVERLAY_FLAG_COLLISION".to_owned()));
        assert_eq!(bits[2], ("d3d12_stats".to_owned(), "MLN_DEBUG_OVERLAY_FLAG_D3D12_STATS".to_owned()));
        assert_eq!(c("platform").kind.as_deref(), Some("mln_open_gl_platform"));
        assert_eq!(c("platform").data, None);
        let results: Vec<_> = api.functions.iter().map(|function| function.c_result.as_deref()).collect();
        assert_eq!(results, [Some("coordinate"), Some("zoom"), Some("overlays"), None]);
    }

    #[test]
    fn a_scoped_object_names_its_release_and_a_two_phase_one_has_none_to_name() {
        let item: syn::Item = parse_quote! { /// A view.
        pub struct FrameView(Arc<X>); };
        let api = projected(vec![(ItemKind::Object, quote!(c_release = "frame_view_end"), item.clone())]).unwrap();
        assert_eq!(api.types[0].c.release.as_deref(), Some("mln_frame_view_end"));

        let lowered = lower(ItemKind::Object, quote!(c_release = "frame_view_end"), &item, "m").unwrap();
        let mut api = Api {
            format: crate::schema::FORMAT,
            epoch: 0,
            modules: Vec::new(),
            types: lowered.types,
            functions: Vec::new(),
            constants: Vec::new(),
        };
        api.types[0].kind = TypeKind::Object { phases: Phases::Two };
        let errors = project(&mut api, &lowered.overrides).unwrap_err();
        assert!(errors[0].message.contains("names no release"), "{errors:?}");
    }

    #[test]
    fn names_the_rules_cant_derive_are_errors() {
        let errors = projected(vec![(
            ItemKind::Flags,
            quote!(bits(A = 0)),
            parse_quote! { /// Status.
            pub struct Status(u32); },
        )])
        .unwrap_err();
        assert!(errors[0].message.contains("c_bit_prefix"), "{errors:?}");
    }

    #[test]
    fn model_names_become_c_names() {
        let cases = [
            (type_name("log_severity"), "mln_log_severity"),
            (enum_constant("log_event", "http_request"), "MLN_LOG_EVENT_HTTP_REQUEST"),
            (flag_type("log_severity"), "mln_log_severity_flag"),
            (flags_type("log_severity"), "mln_log_severity_flags"),
            (flag_constant("log_severity", "default"), "MLN_LOG_SEVERITY_FLAG_DEFAULT"),
            (mask_bit_type("style_expression_option"), "mln_style_expression_option_field"),
            (mask_type("style_expression_input"), "mln_style_expression_input_fields"),
            (mask_bit("style_expression_option", "registry"), "MLN_STYLE_EXPRESSION_OPTION_REGISTRY"),
            (union_kind("render_target"), "mln_render_target_kind"),
            (union_constant("render_target", "web_canvas"), "MLN_RENDER_TARGET_KIND_WEB_CANVAS"),
            (union_data("render_target"), "mln_render_target_data"),
            (release("registry"), "mln_registry_release"),
            (count("available_image"), "available_image_count"),
            (size("pixels"), "pixels_size"),
            (receiver("style_expression").to_owned(), "expression"),
            (constant("texture_ring_max_depth"), "MLN_TEXTURE_RING_MAX_DEPTH"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
