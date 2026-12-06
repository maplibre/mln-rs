//! The model's items by id, and the targets of its intra-doc links, which
//! each emitter renders in its own language's syntax.

use std::collections::BTreeMap;

use crate::schema::{
    Api, Constant, Doc, EnumValue, Field, FlagBit, FlagConstant, Function, TypeDef, TypeKind, Variant,
};

/// The items of a model, by id.
pub struct Index<'a> {
    pub api: &'a Api,
    types: BTreeMap<&'a str, &'a TypeDef>,
    functions: BTreeMap<&'a str, &'a Function>,
    constants: BTreeMap<&'a str, &'a Constant>,
}

/// What an id names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target<'a> {
    Type(&'a TypeDef),
    Function(&'a Function),
    Constant(&'a Constant),
    /// A field of a record, options or registration.
    Field {
        owner: &'a TypeDef,
        field: &'a Field,
    },
    /// A value of an enum.
    EnumValue {
        owner: &'a TypeDef,
        value: &'a EnumValue,
    },
    /// A named set of a flags type.
    FlagConstant {
        owner: &'a TypeDef,
        constant: &'a FlagConstant,
    },
    /// A bit of a flags type that names its own bits.
    FlagBit {
        owner: &'a TypeDef,
        bit: &'a FlagBit,
    },
    /// A variant of a union.
    Variant {
        owner: &'a TypeDef,
        variant: &'a Variant,
    },
}

/// A bit of a flags type: an enum's value's, or one of the flags' own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlagBitRef<'a> {
    /// The value's or bit's name.
    pub name: &'a str,
    /// The bit's number: its value is `1 << bit`.
    pub bit: u32,
    pub doc: &'a Doc,
    /// The bit's C constant, from the flags' C names.
    pub c: Option<&'a str>,
}

/// A piece of doc text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment<'t, 'a> {
    /// Text as it is.
    Text(&'t str),
    /// An intra-doc link: its id, the item that the id names, or `None`
    /// when it names none, and its own text, if it has some.
    Link { id: &'t str, target: Option<Target<'a>>, label: Option<&'t str> },
}

impl<'a> Index<'a> {
    #[must_use]
    pub fn new(api: &'a Api) -> Self {
        Self {
            api,
            types: api.types.iter().map(|def| (def.id.as_str(), def)).collect(),
            functions: api.functions.iter().map(|function| (function.id.as_str(), function)).collect(),
            constants: api.constants.iter().map(|constant| (constant.id.as_str(), constant)).collect(),
        }
    }

    /// The type `id`.
    ///
    /// # Errors
    ///
    /// When the model has no type `id`.
    pub fn ty(&self, id: &str) -> Result<&'a TypeDef, String> {
        self.types.get(id).copied().ok_or_else(|| format!("`{id}` isn't a type of the model"))
    }

    /// The function `id`.
    #[must_use]
    pub fn function(&self, id: &str) -> Option<&'a Function> {
        self.functions.get(id).copied()
    }

    /// The constant `id`.
    #[must_use]
    pub fn constant(&self, id: &str) -> Option<&'a Constant> {
        self.constants.get(id).copied()
    }

    /// The bits of flags type `def`, ascending: its enum's values at or above
    /// its offset, or its own bits.
    ///
    /// # Errors
    ///
    /// When `def` isn't a flags type, or its enum isn't one of the model.
    pub fn flag_bits(&self, def: &'a TypeDef) -> Result<Vec<FlagBitRef<'a>>, String> {
        let TypeKind::Flags { of, offset, bits, .. } = &def.kind else {
            return Err(format!("`{}` isn't a flags type", def.id));
        };
        let c = |name: &str| {
            let bits = def.c.bits.as_ref()?;
            bits.get(name)
        };
        let mut out: Vec<FlagBitRef<'a>> = match of {
            Some(of) => {
                let TypeKind::Enum { values, .. } = &self.ty(of)?.kind else {
                    return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
                };
                values
                    .iter()
                    .filter_map(|value| {
                        let bit = value.value.checked_sub(*offset)?;
                        Some(FlagBitRef { name: &value.name, bit, doc: &value.doc, c: c(&value.name) })
                    })
                    .collect()
            }
            None => bits
                .iter()
                .map(|bit| FlagBitRef { name: &bit.name, bit: bit.bit, doc: &bit.doc, c: c(&bit.name) })
                .collect(),
        };
        out.sort_by_key(|bit| bit.bit);
        Ok(out)
    }

    /// The item that `id` names: a type, function or constant, or a member
    /// of a type as `type.member`.
    #[must_use]
    pub fn target(&self, id: &str) -> Option<Target<'a>> {
        if let Some(function) = self.function(id) {
            return Some(Target::Function(function));
        }
        if let Some(def) = self.types.get(id) {
            return Some(Target::Type(def));
        }
        if let Some(constant) = self.constant(id) {
            return Some(Target::Constant(constant));
        }
        let (owner, member) = id.rsplit_once('.')?;
        let owner = *self.types.get(owner)?;
        match &owner.kind {
            TypeKind::Record { fields, .. }
            | TypeKind::Options { fields, .. }
            | TypeKind::Registration { fields, .. } => {
                fields.iter().find(|field| field.name == member).map(|field| Target::Field { owner, field })
            }
            TypeKind::Enum { values, .. } => {
                values.iter().find(|value| value.name == member).map(|value| Target::EnumValue { owner, value })
            }
            TypeKind::Flags { constants, bits, .. } => constants
                .iter()
                .find(|constant| constant.name == member)
                .map(|constant| Target::FlagConstant { owner, constant })
                .or_else(|| bits.iter().find(|bit| bit.name == member).map(|bit| Target::FlagBit { owner, bit })),
            TypeKind::Union { variants, .. } => {
                variants.iter().find(|variant| variant.name == member).map(|variant| Target::Variant { owner, variant })
            }
            TypeKind::Object { .. } | TypeKind::Newtype { .. } | TypeKind::Callback { .. } => None,
        }
    }

    /// The pieces of doc text `text`: its text, and its intra-doc links
    /// with what they name.
    pub fn segments<'t>(&self, text: &'t str) -> impl Iterator<Item = Segment<'t, 'a>> {
        let mut rest = text;
        let mut pending: Option<Segment<'t, 'a>> = None;
        core::iter::from_fn(move || {
            if let Some(segment) = pending.take() {
                return Some(segment);
            }
            if rest.is_empty() {
                return None;
            }
            let link = rest.find("[[").and_then(|start| rest[start..].find("]]").map(|end| (start, start + end)));
            let Some((start, end)) = link else {
                let text = rest;
                rest = "";
                return Some(Segment::Text(text));
            };
            let inner = &rest[start + 2..end];
            let (id, label) = inner.split_once('|').map_or((inner, None), |(id, label)| (id, Some(label)));
            let segment = Segment::Link { id, target: self.target(id), label };
            let before = &rest[..start];
            rest = &rest[end + 2..];
            if before.is_empty() {
                Some(segment)
            } else {
                pending = Some(segment);
                Some(Segment::Text(before))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{CNames, FORMAT, Repr};

    fn api() -> Api {
        Api {
            format: FORMAT,
            epoch: 0,
            modules: Vec::new(),
            types: vec![TypeDef {
                id: "log_severity".to_owned(),
                module: "logging".to_owned(),
                rust: "logging::LogSeverity".to_owned(),
                remote: None,
                c: CNames::default(),
                doc: Doc::default(),
                kind: TypeKind::Enum {
                    repr: Repr::U32,
                    values: vec![EnumValue {
                        name: "info".to_owned(),
                        value: 1,
                        c: String::new(),
                        doc: Doc::default(),
                    }],
                },
            }],
            functions: Vec::new(),
            constants: Vec::new(),
        }
    }

    #[test]
    fn doc_text_splits_into_text_and_links_to_their_targets() {
        let api = api();
        let index = Index::new(&api);
        let def = &api.types[0];
        let TypeKind::Enum { values, .. } = &def.kind else { unreachable!() };
        let segments: Vec<Segment<'_, '_>> =
            index.segments("A [[log_severity]] of [[log_severity.info|info]], not [[nothing]].").collect();
        assert_eq!(
            segments,
            [
                Segment::Text("A "),
                Segment::Link { id: "log_severity", target: Some(Target::Type(def)), label: None },
                Segment::Text(" of "),
                Segment::Link {
                    id: "log_severity.info",
                    target: Some(Target::EnumValue { owner: def, value: &values[0] }),
                    label: Some("info"),
                },
                Segment::Text(", not "),
                Segment::Link { id: "nothing", target: None, label: None },
                Segment::Text("."),
            ]
        );
        assert_eq!(index.segments("[[log_severity]]").count(), 1);
        assert_eq!(index.segments("").count(), 0);
    }
}
