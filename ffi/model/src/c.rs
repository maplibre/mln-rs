//! The C projection of the model: the names of the C API, which are its ABI.
//!
//! [`project`] fills the model's `c` keys from the rules below and the
//! surface's overrides, once, as the extractor builds the model. Emitters
//! read the names from the model rather than derive them, so that every
//! binding that calls the C API directly names it alike, and a diff of
//! api.json shows a change of the ABI's names.
//!
//! - A type is `mln_<id>`, and a value of an enum `MLN_<ENUM>_<VALUE>`.
//! - A flags type of enum `e` is the bit enum `mln_<e>_flag` and the set
//!   `mln_<e>_flags`, whose bits and named sets are `MLN_<E>_FLAG_<NAME>`.
//! - An options type with bits has a presence mask: the bit enum
//!   `mln_<stem>_field` and the set `mln_<stem>_fields`, whose bits are
//!   `MLN_<STEM>_<FIELD>`, where the stem is the id's [`count_stem`]
//!   (`style_expression_options` is `style_expression_option`), or
//!   `#[ffi::options(c_mask = "stem")]`.
//! - A union `u` holds a `mln_<u>_kind`, whose values are
//!   `MLN_<U>_KIND_<VARIANT>`, and a `mln_<u>_data`.
//! - A list's length is `<stem>_count`, from the list's name, and the
//!   length of bytes `<name>_size`, or either is `#[ffi(c_count = "name")]`.
//! - A function of an object is `mln_<owner>_<name>`, a free function
//!   `mln_<module>_<name>`, and either is `mln_<c_name>` with
//!   `#[ffi(c_name = "c_name")]`. A single-phase object gains the release
//!   `mln_<id>_release`.
//! - A value of an object, sized record, options, union or registration,
//!   the types whose values cross by themselves, is named by the last word of
//!   the type's id, its [`receiver`], or by
//!   `#[ffi::object(c_receiver = "word")]`: an object's methods take their
//!   receiver by that name, and a function returns one through
//!   `out_<receiver>`.
//! - A constant `NAME` is `MLN_<NAME>`.

use std::collections::BTreeMap;

use crate::naming::upper;
use crate::schema::{Api, CField, CNames, Field, Function, NameMap, Param, Phases, Role, TypeDef, TypeKind, TypeRef};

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

/// The bit enum of a flags type of enum `of`.
#[must_use]
pub fn flag_type(of: &str) -> String {
    format!("mln_{of}_flag")
}

/// The set of a flags type of enum `of`.
#[must_use]
pub fn flags_type(of: &str) -> String {
    format!("mln_{of}_flags")
}

/// The bit or named set `name` of a flags type of enum `of`.
#[must_use]
pub fn flag_constant(of: &str, name: &str) -> String {
    format!("MLN_{of}_FLAG_{name}").to_uppercase()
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

/// The C names that the surface gives instead of the rules' own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// `#[ffi(c_name)]`: a function's symbol without `mln_`, by the
    /// function's id.
    pub symbols: BTreeMap<String, String>,
    /// `#[ffi::object(c_receiver)]`: an object's receiver, by its id.
    pub receivers: BTreeMap<String, String>,
    /// `#[ffi::options(c_mask)]`: the stem of an options type's mask, by its
    /// id.
    pub masks: BTreeMap<String, String>,
    /// `#[ffi(c_count)]`: a list's count, by the id of the type or function
    /// whose field or parameter it is, and the field's or parameter's name.
    pub counts: BTreeMap<(String, String), String>,
}

impl Overrides {
    /// Adds `other`'s overrides.
    pub fn extend(&mut self, other: Self) {
        self.symbols.extend(other.symbols);
        self.receivers.extend(other.receivers);
        self.masks.extend(other.masks);
        self.counts.extend(other.counts);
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
    for def in &mut api.types {
        def.c = type_names(def, overrides, &mut errors);
        if let Some(receiver) = &def.c.receiver {
            receivers.insert(def.id.clone(), receiver.clone());
        }
    }
    flag_bits(api);
    for function in &mut api.functions {
        function.c = symbol(function, overrides.symbols.get(&function.id).map(String::as_str));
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
        let kinds = [&c.release, &c.kind, &c.data, &c.flag, &c.field, &c.fields];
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
                names.push((name, id, format!("the bit of `{of}.{value}`")));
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

fn type_names(def: &mut TypeDef, overrides: &Overrides, errors: &mut Vec<Error>) -> CNames {
    let id = def.id.clone();
    let mut names = CNames { name: type_name(&id), ..CNames::default() };
    let override_receiver = overrides.receivers.get(&id).cloned();
    match &mut def.kind {
        TypeKind::Object { phases } => {
            names.receiver = Some(override_receiver.unwrap_or_else(|| receiver(&id).to_owned()));
            if *phases == Phases::One {
                names.release = Some(release(&id));
            }
        }
        // Only a sized record crosses by itself, as a parameter or a result.
        TypeKind::Record { sized, fields } => {
            if *sized {
                names.receiver = Some(receiver(&id).to_owned());
            }
            self::fields(&id, fields, None, overrides, errors);
        }
        TypeKind::Registration { fields, .. } => {
            names.receiver = Some(receiver(&id).to_owned());
            self::fields(&id, fields, None, overrides, errors);
        }
        TypeKind::Options { fields } => {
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
        // Its bits are its enum's values', which `flag_bits` names.
        TypeKind::Flags { of, constants, .. } => {
            names.name = flags_type(of);
            names.flag = Some(flag_type(of));
            for constant in constants {
                constant.c = flag_constant(of, &constant.name);
            }
        }
        TypeKind::Union { variants, .. } => {
            names.receiver = Some(receiver(&id).to_owned());
            names.kind = Some(union_kind(&id));
            names.data = Some(union_data(&id));
            for variant in variants {
                variant.c = union_constant(&id, &variant.name);
            }
        }
        TypeKind::Callback { params, .. } => self::params(&id, params, overrides, errors),
        TypeKind::Newtype { .. } => {}
    }
    names
}

/// Fills the C names of the fields of type `id`, whose mask, if it has one,
/// is of stem `mask`.
fn fields(id: &str, fields: &mut [Field], mask: Option<&str>, overrides: &Overrides, errors: &mut Vec<Error>) {
    for field in fields {
        let bit = mask.filter(|_| field.bit.get().is_some()).map(|stem| mask_bit(stem, &field.name));
        let count = list_count(id, &field.name, &field.ty, overrides, errors);
        field.c = (bit.is_some() || count.is_some()).then_some(CField { bit, count });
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

/// Names the bits of the flags types of `api`, from their enums' values.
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
        if let TypeKind::Flags { of, offset, .. } = &def.kind
            && let Some(values) = enums.get(of)
        {
            let bits = values
                .iter()
                .filter(|(_, value)| value >= offset)
                .map(|(name, _)| (name.clone(), flag_constant(of, name)))
                .collect();
            def.c.bits = Some(NameMap(bits));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
