//! Flatten reachable message definitions for emitters and the JSON export.
use std::collections::{BTreeMap, BTreeSet};

use heck::ToLowerCamelCase;
use mln_rpc::schema::Type as Wire;

use super::{Result, Shape, Type};

#[derive(Default)]
pub(super) struct Types {
    pub docs: BTreeMap<String, &'static str>,
    pub member_platforms: BTreeMap<String, mln_rpc::schema::Platform>,
    pub types: BTreeMap<String, Shape>,
    pub platform: BTreeSet<String>,
    pub flags: BTreeSet<String>,
    pub requests: BTreeSet<&'static str>,
    pub handles: BTreeSet<&'static str>,
    pub owned: BTreeSet<&'static str>,
    definitions: BTreeMap<&'static str, Wire>,
}

impl Types {
    pub(super) fn resolve(&mut self, ty: Wire) -> Result<Type> {
        Ok(match ty {
            Wire::Unit => Type::Unit,
            Wire::Bool => Type::Bool,
            Wire::I32 => Type::I32,
            Wire::I64 => Type::I64,
            Wire::U32 => Type::U32,
            Wire::U64 => Type::U64,
            Wire::F32 => Type::F32,
            Wire::F64 => Type::F64,
            Wire::Json => Type::Json,
            Wire::JsonInput => Type::JsonInput,
            Wire::DefaultText => Type::DefaultText,
            Wire::Flags(kind) | Wire::Platform(kind) => {
                if matches!(ty, Wire::Flags(_)) {
                    self.flags.insert(kind.to_lower_camel_case());
                }
                self.platform.insert(kind.to_lower_camel_case());
                Type::Platform(kind.to_lower_camel_case())
            }
            Wire::DefaultEmpty(item) => Type::DefaultEmpty(Box::new(self.resolve(*item)?)),
            Wire::Request(kind) => {
                self.requests.insert(kind);
                self.owned.insert(kind);
                Type::Owned(kind.into())
            }
            Wire::String => Type::String,
            Wire::Sequence(Wire::U8) => Type::Bytes,
            Wire::U8 | Wire::I16 => return Err(format!("unsupported scalar {ty:?}").into()),
            Wire::Optional(item) => Type::Optional(Box::new(self.resolve(*item)?)),
            Wire::Sequence(item) => Type::Sequence(Box::new(self.resolve(*item)?)),
            Wire::Handle(kind) => {
                self.handles.insert(kind);
                Type::Handle(kind.into())
            }
            Wire::Transfer(kind) => {
                self.handles.insert(kind);
                Type::Transfer(kind.into())
            }
            Wire::Owned(kind) => {
                self.owned.insert(kind);
                Type::Owned(kind.into())
            }
            Wire::Record(name, doc, _) | Wire::Variants(name, doc, _) => {
                if let Some(previous) = self.definitions.insert(name, ty) {
                    if previous != ty {
                        return Err(format!("conflicting definitions for {name}").into());
                    }
                    return Ok(Type::Named(name.into()));
                }
                if !doc.is_empty() {
                    self.docs.insert(name.into(), doc);
                }
                let mut keys = BTreeSet::new();
                let mut key = |this: &mut Self, ident: &str, doc: &'static str, platform| -> Result<String> {
                    let key = ident.to_lower_camel_case();
                    if !keys.insert(key.clone()) {
                        return Err(format!("duplicate member {name}.{key}").into());
                    }
                    if !doc.is_empty() {
                        this.docs.insert(format!("{name}.{key}"), doc);
                    }
                    if let Some(platform) = platform {
                        this.member_platforms.insert(format!("{name}.{key}"), platform);
                    }
                    Ok(key)
                };
                let shape = match ty {
                    Wire::Record(_, _, fields) => {
                        let mut members = Vec::new();
                        for &(id, field, doc, platform) in fields {
                            let field = self.resolve(field)?;
                            if platform.is_some() && !matches!(field, Type::Optional(_)) {
                                return Err(format!("platform-specific field {name}.{id} must be optional").into());
                            }
                            members.push((key(self, id, doc, platform)?, field));
                        }
                        Shape::Fields(members)
                    }
                    Wire::Variants(_, _, variants) => {
                        let mut cases = Vec::new();
                        for &(tag, payload, doc, platform) in variants {
                            let tag = key(self, tag, doc, platform)?;
                            cases.push((tag, payload.map(|ty| self.resolve(ty)).transpose()?));
                        }
                        Shape::Variants(cases)
                    }
                    _ => return Err("expected a record or variant".into()),
                };
                self.types.insert(name.into(), shape);
                Type::Named(name.into())
            }
        })
    }
}
