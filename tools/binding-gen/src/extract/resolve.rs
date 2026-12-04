//! The checks that need several items, and the resolution of intra-doc
//! links to ids.
//!
//! Names are flat across the surface: each annotated item's Rust name is
//! unique, references resolve by the last segment of their paths, and the
//! vocabulary's names are taken.

use std::collections::{BTreeMap, BTreeSet};

use mln_ffi_model::frontend::Lowered;
use mln_ffi_model::naming::snake;
use mln_ffi_model::schema::{Api, Bit, Doc, Field, Function, Phases, Role, TypeDef, TypeKind, TypeRef};

use super::Location;

/// The names of the vocabulary, which no item of the surface takes.
const VOCABULARY: [&str; 12] = [
    "Json",
    "Completion",
    "NativePointer",
    "NativeId",
    "WebObject",
    "Error",
    "String",
    "Option",
    "Vec",
    "Result",
    "Box",
    "Self",
];

/// `api` with the lowered items, checked and with their links resolved.
pub(super) fn resolve(
    mut api: Api,
    items: Vec<(Location, Lowered)>,
    module_locations: &[Location],
    errors: &mut Vec<String>,
) -> Api {
    let mut types: Vec<(Location, TypeDef)> = Vec::new();
    let mut functions: Vec<(Location, Function)> = Vec::new();
    for (at, lowered) in items {
        types.extend(lowered.types.into_iter().map(|def| (at.clone(), def)));
        functions.extend(lowered.functions.into_iter().map(|function| (at.clone(), function)));
    }

    // Two Rust names can have one id, as `HttpRequest` and `HTTPRequest` do,
    // and a function's name can override its Rust name.
    let mut names = Names::default();
    let mut ids = BTreeSet::new();
    let items = types.iter().map(|(at, def)| (at, Some(rust_ident(&def.rust)), &def.id)).chain(
        functions
            .iter()
            .map(|(at, function)| (at, function.owner.is_none().then(|| rust_ident(&function.rust)), &function.id)),
    );
    for (at, ident, id) in items {
        if ident.is_some_and(|ident| !names.add(at, ident, errors)) {
            continue;
        }
        if !ids.insert(id.clone()) {
            errors.push(format!("{at}: `{id}` names two items of the binding surface"));
        }
    }

    let kinds: BTreeMap<String, TypeKind> = types.iter().map(|(_, def)| (def.id.clone(), def.kind.clone())).collect();
    let remote: BTreeSet<String> =
        types.iter().filter(|(_, def)| def.remote.is_some()).map(|(_, def)| def.id.clone()).collect();
    let check = Check { kinds: &kinds, remote: &remote };

    // Owners, and the objects that release and dispose make two-phase.
    let mut two_phase = BTreeSet::new();
    for (at, function) in &functions {
        let Some(owner) = &function.owner else { continue };
        match kinds.get(owner) {
            Some(TypeKind::Object { .. }) => {}
            Some(_) => errors
                .push(format!("{at}: only an object's functions are exported in an impl, and `{owner}` is no object")),
            None => errors.push(format!("{at}: `{owner}` isn't a type of the binding surface")),
        }
        if function.role == Role::Release {
            two_phase.insert(owner.clone());
        }
    }
    for (_, def) in &mut types {
        if let TypeKind::Object { phases } = &mut def.kind
            && two_phase.contains(&def.id)
        {
            *phases = Phases::Two;
        }
    }

    for (at, def) in &types {
        check.type_def(at, def, errors);
    }
    for (at, function) in &functions {
        check.function(at, function, errors);
    }

    let resolver = Resolver::new(&types, &functions);
    for (module, at) in api.modules.iter_mut().zip(module_locations) {
        resolver.doc(&mut module.doc, at, errors);
    }
    for (at, def) in &mut types {
        resolver.type_def(def, at, errors);
    }
    for (at, function) in &mut functions {
        resolver.doc(&mut function.doc, at, errors);
        for error in function.errors.iter_mut().chain(&mut function.completion_errors) {
            error.doc = resolver.text(&error.doc, at, errors);
        }
    }

    api.types = types.into_iter().map(|(_, def)| def).collect();
    api.functions = functions.into_iter().map(|(_, function)| function).collect();
    api
}

/// The last segment of a Rust path.
fn rust_ident(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// The flat namespace of Rust names.
#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    /// Adds a Rust name, and returns whether it is new.
    fn add(&mut self, at: &Location, ident: &str, errors: &mut Vec<String>) -> bool {
        if VOCABULARY.contains(&ident) {
            errors.push(format!("{at}: `{ident}` is a name of the binding vocabulary"));
            false
        } else if !self.0.insert(ident.to_owned()) {
            errors.push(format!("{at}: `{ident}` names two items: names are flat across the binding surface"));
            false
        } else {
            true
        }
    }
}

struct Check<'a> {
    kinds: &'a BTreeMap<String, TypeKind>,
    /// The remote mirrors.
    remote: &'a BTreeSet<String>,
}

impl Check<'_> {
    fn type_def(&self, at: &Location, def: &TypeDef, errors: &mut Vec<String>) {
        match &def.kind {
            TypeKind::Record { fields, .. } => self.fields(at, fields, false, errors),
            TypeKind::Options { fields } => self.fields(at, fields, true, errors),
            TypeKind::Registration { callback, fields } => {
                if !matches!(self.kinds.get(callback), Some(TypeKind::Callback { .. })) {
                    errors.push(format!(
                        "{at}: a registration's callback is a `#[ffi::callback]` trait, and `{callback}` isn't"
                    ));
                }
                self.fields(at, fields, false, errors);
            }
            TypeKind::Union { variants, .. } => {
                for variant in variants {
                    self.type_ref(at, &variant.payload, errors);
                }
            }
            TypeKind::Newtype { inner } => self.type_ref(at, inner, errors),
            TypeKind::Callback { params, returns, .. } => {
                for param in params {
                    self.type_ref(at, &param.ty, errors);
                }
                if let Some(returns) = returns {
                    self.type_ref(at, returns, errors);
                }
            }
            TypeKind::Flags { of, offset, constants } => self.flags(at, of, *offset, constants, errors),
            TypeKind::Object { .. } | TypeKind::Enum { .. } => {}
        }
    }

    fn fields(&self, at: &Location, fields: &[Field], options: bool, errors: &mut Vec<String>) {
        for field in fields {
            self.type_ref(at, &field.ty, errors);
            if let (TypeRef::Optional(inner), Bit::None(()) | Bit::Absent) = (&field.ty, field.bit)
                && let TypeRef::Ref(id) = &**inner
                && self.kinds.get(id).is_some_and(|kind| !matches!(kind, TypeKind::Object { .. }))
            {
                let fix = if options {
                    "give it `#[ffi(bit = n)]`"
                } else {
                    "a record's `Option` holds text, JSON, a list or an object"
                };
                errors.push(format!("{at}: `{}`: a `{id}` can't hold none itself: {fix}", field.name));
            }
        }
    }

    fn flags(
        &self,
        at: &Location,
        of: &str,
        offset: u32,
        constants: &[mln_ffi_model::schema::FlagConstant],
        errors: &mut Vec<String>,
    ) {
        let values = match self.kinds.get(of) {
            // A flags type's constants shift the enum's discriminants, which
            // are its ABI values only in a local enum.
            Some(TypeKind::Enum { .. }) if self.remote.contains(of) => {
                errors.push(format!(
                    "{at}: a flags type is a set of a local enumeration's values, and `{of}` is a remote mirror"
                ));
                return;
            }
            Some(TypeKind::Enum { values, .. }) => values,
            _ => {
                errors.push(format!(
                    "{at}: a flags type is a set of an enumeration's values, and `{of}` is no enumeration"
                ));
                return;
            }
        };
        // A value below the offset has no bit; one past the 32 bits is a
        // mistake.
        for value in values {
            if value.value >= offset && value.value - offset >= 32 {
                errors.push(format!("{at}: `{of}.{}` = {} has no bit with offset {offset}", value.name, value.value));
            }
        }
        for constant in constants {
            for name in &constant.values {
                match values.iter().find(|value| value.name == *name) {
                    None => errors
                        .push(format!("{at}: constant `{}` names `{name}`, which `{of}` doesn't have", constant.name)),
                    Some(value) if value.value < offset => errors.push(format!(
                        "{at}: constant `{}` names `{name}`, which has no bit with offset {offset}",
                        constant.name
                    )),
                    Some(_) => {}
                }
            }
        }
    }

    fn function(&self, at: &Location, function: &Function, errors: &mut Vec<String>) {
        let mut direct = function.params.iter().map(|param| &param.ty).collect::<Vec<_>>();
        direct.extend(&function.result);
        for ty in direct {
            self.type_ref(at, ty, errors);
            let ty = match ty {
                TypeRef::Optional(inner) => inner,
                ty => ty,
            };
            if let TypeRef::Ref(id) = ty
                && let Some(TypeKind::Record { sized: false, .. }) = self.kinds.get(id)
            {
                errors.push(format!(
                    "{at}: `{}` takes or returns `{id}` itself, so the record is `#[ffi::record(sized)]`",
                    function.id
                ));
            }
        }
    }

    fn type_ref(&self, at: &Location, ty: &TypeRef, errors: &mut Vec<String>) {
        match ty {
            TypeRef::Ref(id) => match self.kinds.get(id) {
                None => errors.push(format!("{at}: `{id}` isn't a type of the binding surface")),
                Some(TypeKind::Callback { .. }) => {
                    errors
                        .push(format!("{at}: a callback `{id}` is a registration's `Box<dyn {id}>`, and nothing else"));
                }
                Some(_) => {}
            },
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Completion(Some(inner)) => {
                self.type_ref(at, inner, errors);
            }
            TypeRef::Prim(_)
            | TypeRef::String
            | TypeRef::Json
            | TypeRef::NativePointer
            | TypeRef::NativeId(_)
            | TypeRef::WebObject
            | TypeRef::Completion(None) => {}
        }
    }
}

/// Resolves `[[RustPath]]` links to `[[id]]`.
struct Resolver {
    /// Each item's Rust name, and its id.
    items: BTreeMap<String, String>,
    /// Each type's Rust name, and its members' names: values, constants,
    /// fields and variants, by their model names, and functions by their
    /// Rust names, each with its id.
    members: BTreeMap<String, BTreeMap<String, String>>,
}

impl Resolver {
    fn new(types: &[(Location, TypeDef)], functions: &[(Location, Function)]) -> Self {
        let mut items = BTreeMap::new();
        let mut members: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (_, def) in types {
            let ident = rust_ident(&def.rust).to_owned();
            items.insert(ident.clone(), def.id.clone());
            let names: Vec<&str> = match &def.kind {
                TypeKind::Record { fields, .. }
                | TypeKind::Options { fields }
                | TypeKind::Registration { fields, .. } => fields.iter().map(|field| field.name.as_str()).collect(),
                TypeKind::Enum { values, .. } => values.iter().map(|value| value.name.as_str()).collect(),
                TypeKind::Flags { constants, .. } => constants.iter().map(|constant| constant.name.as_str()).collect(),
                TypeKind::Union { variants, .. } => variants.iter().map(|variant| variant.name.as_str()).collect(),
                TypeKind::Object { .. } | TypeKind::Newtype { .. } | TypeKind::Callback { .. } => Vec::new(),
            };
            let entry = members.entry(ident).or_default();
            for name in names {
                entry.insert(name.to_owned(), format!("{}.{name}", def.id));
            }
        }
        for (_, function) in functions {
            let mut segments = function.rust.rsplit("::");
            let (Some(name), Some(owner)) = (segments.next(), segments.next()) else { continue };
            if function.owner.is_some() {
                members.entry(owner.to_owned()).or_default().insert(name.to_owned(), function.id.clone());
            } else {
                items.insert(name.to_owned(), function.id.clone());
            }
        }
        Self { items, members }
    }

    fn type_def(&self, def: &mut TypeDef, at: &Location, errors: &mut Vec<String>) {
        self.doc(&mut def.doc, at, errors);
        match &mut def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields } | TypeKind::Registration { fields, .. } => {
                for field in fields {
                    self.doc(&mut field.doc, at, errors);
                }
            }
            TypeKind::Enum { values, .. } => {
                for value in values {
                    self.doc(&mut value.doc, at, errors);
                }
            }
            TypeKind::Flags { constants, .. } => {
                for constant in constants {
                    self.doc(&mut constant.doc, at, errors);
                }
            }
            TypeKind::Union { variants, .. } => {
                for variant in variants {
                    self.doc(&mut variant.doc, at, errors);
                }
            }
            TypeKind::Object { .. } | TypeKind::Newtype { .. } | TypeKind::Callback { .. } => {}
        }
    }

    fn doc(&self, doc: &mut Doc, at: &Location, errors: &mut Vec<String>) {
        doc.summary = self.text(&doc.summary, at, errors);
        doc.body = self.text(&doc.body, at, errors);
        for section in [&mut doc.sections.threads, &mut doc.sections.lifetimes].into_iter().flatten() {
            *section = self.text(section, at, errors);
        }
    }

    /// `text` with each `[[RustPath]]` as `[[id]]`.
    fn text(&self, text: &str, at: &Location, errors: &mut Vec<String>) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("[[") {
            let Some(end) = rest[start..].find("]]").map(|end| start + end) else { break };
            out.push_str(&rest[..start]);
            let link = &rest[start + 2..end];
            let (path, label) = link.split_once('|').map_or((link, None), |(path, label)| (path, Some(label)));
            if let Some(id) = self.id(path) {
                out.push_str("[[");
                out.push_str(&id);
                if let Some(label) = label {
                    out.push('|');
                    out.push_str(label);
                }
                out.push_str("]]");
            } else {
                errors.push(format!("{at}: the intra-doc link `{path}` names no item of the binding surface"));
                out.push_str(&rest[start..end + 2]);
            }
            rest = &rest[end + 2..];
        }
        out.push_str(rest);
        out
    }

    fn id(&self, path: &str) -> Option<String> {
        let segments: Vec<&str> = path.split("::").collect();
        if let [.., owner, member] = segments.as_slice()
            && let Some(members) = self.members.get(*owner)
        {
            return members.get(*member).or_else(|| members.get(&snake(member))).cloned();
        }
        self.items.get(*segments.last()?).cloned()
    }
}
