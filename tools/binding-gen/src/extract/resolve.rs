//! The checks that need several items, and the resolution of intra-doc
//! links to ids.
//!
//! Types and constants share one flat namespace, as most target languages
//! have one: each one's Rust name is unique across the surface, references
//! resolve by the last segment of their paths, and the vocabulary's names
//! are taken. A free function's name is unique within its module, and a
//! link that names one bare resolves in the linking item's module first,
//! and then in the one other module that has it; `module::name` names it in
//! any module.

use std::collections::{BTreeMap, BTreeSet};

use mln_ffi_model::c::Overrides;
use mln_ffi_model::frontend::Lowered;
use mln_ffi_model::naming::snake;
use mln_ffi_model::schema::{
    Api, Bit, Constant, Doc, Execution, Field, Function, Param, Pass, Phases, REGISTRATION_CALLBACK, Role, TypeDef,
    TypeKind, TypeRef,
};

use super::Location;

/// The model, checked and with its links resolved, before its C
/// projection.
pub(super) struct Resolved {
    pub(super) api: Api,
    /// The C names that the items give.
    pub(super) overrides: Overrides,
    /// Where each type, function and constant is, by id.
    pub(super) locations: BTreeMap<String, Location>,
}

/// The names of the vocabulary, which no item of the surface takes.
const VOCABULARY: [&str; 14] = [
    "Json",
    "Wake",
    "Completion",
    "Started",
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
) -> Resolved {
    let mut types: Vec<(Location, TypeDef)> = Vec::new();
    let mut functions: Vec<(Location, Function)> = Vec::new();
    let mut constants: Vec<(Location, Constant)> = Vec::new();
    let mut overrides = Overrides::default();
    for (at, lowered) in items {
        types.extend(lowered.types.into_iter().map(|def| (at.clone(), def)));
        functions.extend(lowered.functions.into_iter().map(|function| (at.clone(), function)));
        constants.extend(lowered.constants.into_iter().map(|constant| (at.clone(), constant)));
        overrides.extend(lowered.overrides);
    }

    // Two Rust names can have one id, as `HttpRequest` and `HTTPRequest` do.
    let mut names = Names::default();
    let mut ids = BTreeSet::new();
    let flat = types
        .iter()
        .map(|(at, def)| (at, rust_ident(&def.rust), &def.id))
        .chain(constants.iter().map(|(at, constant)| (at, rust_ident(&constant.rust), &constant.id)));
    for (at, ident, id) in flat {
        if names.add(at, ident, errors) && !ids.insert(id.clone()) {
            errors.push(format!("{at}: `{id}` names two items of the binding surface"));
        }
    }
    let mut function_ids = BTreeSet::new();
    for (at, function) in &functions {
        if !function_ids.insert(function.id.clone()) {
            match &function.owner {
                Some(owner) => errors.push(format!("{at}: `{owner}` has two functions named `{}`", function.name)),
                None => errors.push(format!(
                    "{at}: `{}` names two functions of module `{}`: a free function's name is unique within its \
                     module",
                    function.name, function.module
                )),
            }
        }
    }

    let kinds: BTreeMap<String, TypeKind> = types.iter().map(|(_, def)| (def.id.clone(), def.kind.clone())).collect();
    let remote: BTreeSet<String> =
        types.iter().filter(|(_, def)| def.remote.is_some()).map(|(_, def)| def.id.clone()).collect();
    let constant_values: BTreeMap<String, i128> =
        constants.iter().map(|(_, constant)| (constant.id.clone(), constant.value)).collect();
    let check = Check { kinds: &kinds, remote: &remote, constants: &constant_values };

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
    // A method that retires its object ends it in place of a release, which
    // a two-phase object has, and returns no value that lends memory, as
    // nothing names the object to lend it from afterward.
    for (at, function) in &functions {
        let Some(owner) = function.owner.as_ref().filter(|_| function.retires) else { continue };
        if two_phase.contains(owner) {
            errors.push(format!(
                "{at}: `{owner}` has a release and a dispose, so no method retires it: `{}` ends it in place of a \
                 release",
                function.id
            ));
        }
        let kind = |id: &str| kinds.get(id);
        if function.result.as_ref().is_some_and(|result| result.holds_memory(&kind)) {
            errors
                .push(format!("{at}: `{}` retires its object, so it returns no value that lends memory", function.id));
        }
    }
    // The dispose of an object with methods that take it after a release
    // returns the completion of the teardown, which the binding keeps the
    // handle for those methods until; any other dispose returns nothing.
    for (at, function) in &functions {
        let Some(owner) = function.owner.as_ref().filter(|_| function.role == Role::Dispose) else { continue };
        let taken_after =
            functions.iter().any(|(_, method)| method.owner.as_ref() == Some(owner) && method.after_release);
        match (taken_after, &function.result) {
            (true, Some(TypeRef::Completion(None))) | (false, None) => {}
            (true, _) => errors.push(format!(
                "{at}: `{owner}` has methods that take it after a release, so its dispose returns \
                 `Result<Completion<()>, Error>`, which resolves once its teardown ends"
            )),
            (false, _) => errors.push(format!(
                "{at}: `{owner}` has no methods that take it after a release, so its dispose returns \
                 `Result<(), Error>`"
            )),
        }
    }
    for (_, def) in &mut types {
        if let TypeKind::Object { phases } = &mut def.kind
            && two_phase.contains(&def.id)
        {
            *phases = Phases::Two;
        }
    }
    // Only a single-phase object that no method retires has a release with
    // no doc of its own, which its `# Release` section is.
    for (at, def) in &types {
        if def.doc.sections.release.is_none() {
            continue;
        }
        let retired =
            functions.iter().any(|(_, function)| function.retires && function.owner.as_ref() == Some(&def.id));
        if two_phase.contains(&def.id) || retired {
            errors.push(format!(
                "{at}: `{}` is ended by methods with docs of their own, so its doc has no `# Release` section",
                def.id
            ));
        }
    }
    // A function of an impl in another module than its object's has the
    // object's path, which the impl extends.
    let paths: BTreeMap<&str, &str> = types.iter().map(|(_, def)| (def.id.as_str(), def.rust.as_str())).collect();
    for (_, function) in &mut functions {
        if let Some(owner) = &function.owner
            && let Some(path) = paths.get(owner.as_str())
            && let Some(name) = function.rust.rsplit("::").next()
        {
            function.rust = format!("{path}::{name}");
        }
    }
    // A function takes the object that it takes by value.
    for (_, function) in &mut functions {
        for param in &mut function.params {
            if param.pass == Pass::Owned && check.object(unoptional(&param.ty)) {
                param.pass = Pass::Consumed;
            }
        }
    }

    for (at, def) in &types {
        check.type_def(at, def, errors);
        wakes_in_type(at, def, errors);
    }
    // A wake is only an options field, which the function that takes the
    // options accepts with its other arguments.
    for (at, function) in &functions {
        let types = function.params.iter().map(|param| &param.ty).chain(&function.result);
        if types.into_iter().any(|ty| holds(ty, &|ty| *ty == TypeRef::Wake)) {
            errors.push(format!("{at}: `{}` takes or returns a `Wake`, which is only an options field", function.id));
        }
    }
    for (at, function) in &functions {
        check.function(at, function, errors);
        check.flattened_names(at, function, errors);
    }
    // A registration's revocation is a function of no parameters, without a
    // value, that a binding can call once its consumer is gone.
    for (at, def) in &types {
        let TypeKind::Registration { revoke: Some(revoke), .. } = &def.kind else { continue };
        let found = functions.iter().find(|(_, function)| &function.id == revoke).map(|(_, function)| function);
        let fits = found.is_some_and(|function| {
            function.params.is_empty()
                && matches!(function.role, Role::Free | Role::Method)
                && !function.consumes
                && matches!(function.result, None | Some(TypeRef::Completion(None)))
        });
        if !fits {
            errors.push(format!(
                "{at}: `{}`'s `revoke` names a function of the surface that takes no parameters and returns no \
                 value, and `{revoke}` isn't one",
                def.id
            ));
        }
    }
    // A registration whose revocation is a command is taken by a command, as
    // a binding sends the revocation after the call that registered it, in
    // order only on the queue that runs both.
    for (at, function) in &functions {
        for param in &function.params {
            let TypeRef::Ref(id) = unoptional(&param.ty) else { continue };
            let Some(TypeKind::Registration { revoke: Some(revoke), .. }) = kinds.get(id) else { continue };
            let revoked_by_command =
                functions.iter().any(|(_, other)| &other.id == revoke && other.execution == Execution::Command);
            if revoked_by_command && function.execution != Execution::Command {
                errors.push(format!(
                    "{at}: `{}` takes `{id}`, whose revocation `{revoke}` is a command, so it is a command too, \
                     which runs in order with the revocation",
                    function.id
                ));
            }
        }
    }
    // A synchronous callback without rules is registered only where a
    // binding that can't run a host's code on a library thread can leave it
    // none: an options type's `Option<..>` field.
    for (at, function) in &functions {
        for param in &function.params {
            let TypeRef::Ref(id) = unoptional(&param.ty) else { continue };
            let Some(TypeKind::Registration { callback, .. }) = kinds.get(id) else { continue };
            if let Some(TypeKind::Callback { synchronous: true, rules: None, .. }) = kinds.get(callback) {
                errors.push(format!(
                    "{at}: `{}` takes `{id}`, whose synchronous callback `{callback}` has no rules for a host that \
                     can't run its code on a library thread to give instead: name `rules = Type`, or register it \
                     by an options type's `Option<{id}>` field, which such a host leaves none",
                    function.id
                ));
            }
        }
    }
    // A stream yields records of the surface: each call's parameters as one,
    // or the items of a batch callback's one list.
    for (at, def) in &types {
        let TypeKind::Callback { stream: Some(stream), params, .. } = &def.kind else { continue };
        let Some(TypeKind::Record { fields, .. }) = kinds.get(&stream.item) else {
            errors.push(format!(
                "{at}: `{}`'s stream item names the `#[ffi::record]` that the stream yields, and `{}` isn't one",
                def.id, stream.item
            ));
            continue;
        };
        if stream.batch {
            let batch = matches!(params.as_slice(), [param]
                if matches!(&param.ty, TypeRef::List(item) if **item == TypeRef::Ref(stream.item.clone())));
            if !batch {
                errors.push(format!(
                    "{at}: `{}` batches its stream's items, so it takes one list of `{}`, which the stream yields \
                     one by one",
                    def.id, stream.item
                ));
            }
        } else {
            let matches = params.len() == fields.len()
                && params.iter().zip(fields).all(|(param, field)| param.name == field.name && param.ty == field.ty);
            if !matches {
                errors.push(format!(
                    "{at}: `{}`'s stream item `{}` has the callback's parameters as its fields, in their order, so \
                     that each call becomes one",
                    def.id, stream.item
                ));
            }
        }
    }
    // A function that takes a stream callback names the stream that the
    // bindings which hide the library's threads return in its place, and
    // name the function by.
    let streams = |ty: &TypeRef| match ty {
        TypeRef::Ref(id) => match kinds.get(id) {
            Some(TypeKind::Registration { callback, .. }) => {
                matches!(kinds.get(callback), Some(TypeKind::Callback { stream: Some(_), .. }))
            }
            _ => false,
        },
        _ => false,
    };
    for (at, function) in &functions {
        let takes_stream = function.params.iter().any(|param| streams(unoptional(&param.ty)));
        match (&function.stream_name, takes_stream) {
            (None, true) => errors.push(format!(
                "{at}: `{}` takes a stream callback's registration, so it names the stream that some bindings \
                 return in its place: `#[ffi(stream = \"..\")]`",
                function.id
            )),
            (Some(_), false) => errors.push(format!(
                "{at}: `{}` takes no stream callback's registration, so it has no stream to name",
                function.id
            )),
            (Some(stream), true) => {
                let taken = functions.iter().any(|(_, other)| {
                    other.id != function.id
                        && other.owner == function.owner
                        && (other.owner.is_some() || other.module == function.module)
                        && (other.name == *stream || other.stream_name.as_ref() == Some(stream))
                });
                if taken {
                    errors.push(format!(
                        "{at}: `{}`'s stream `{stream}` takes the name of another function of its scope, which \
                         some bindings name the function by",
                        function.id
                    ));
                }
            }
            (None, false) => {}
        }
    }

    let resolver = Resolver::new(&types, &functions, &constants);
    for (module, at) in api.modules.iter_mut().zip(module_locations) {
        let name = module.name.clone();
        resolver.doc(&mut module.doc, &name, at, errors);
    }
    for (at, def) in &mut types {
        resolver.type_def(def, at, errors);
    }
    for (at, function) in &mut functions {
        let module = function.module.clone();
        resolver.doc(&mut function.doc, &module, at, errors);
        for error in function.errors.iter_mut().chain(&mut function.completion_errors) {
            error.doc = resolver.text(&error.doc, &module, at, errors);
        }
    }
    for (at, constant) in &mut constants {
        let module = constant.module.clone();
        resolver.doc(&mut constant.doc, &module, at, errors);
    }

    let mut locations = BTreeMap::new();
    for (at, id) in types
        .iter()
        .map(|(at, def)| (at, &def.id))
        .chain(functions.iter().map(|(at, function)| (at, &function.id)))
        .chain(constants.iter().map(|(at, constant)| (at, &constant.id)))
    {
        locations.entry(id.clone()).or_insert_with(|| at.clone());
    }
    api.types = types.into_iter().map(|(_, def)| def).collect();
    api.functions = functions.into_iter().map(|(_, function)| function).collect();
    api.constants = constants.into_iter().map(|(_, constant)| constant).collect();
    Resolved { api, overrides, locations }
}

/// Rejects a wake in `def` anywhere but as an options field of its own,
/// without a bit: a wake is off rather than none.
fn wakes_in_type(at: &Location, def: &TypeDef, errors: &mut Vec<String>) {
    let wake = |ty: &TypeRef| holds(ty, &|ty| *ty == TypeRef::Wake);
    let misplaced = match &def.kind {
        TypeKind::Options { fields, .. } => {
            fields.iter().any(|field| wake(&field.ty) && (field.ty != TypeRef::Wake || field.bit.get().is_some()))
        }
        TypeKind::Record { fields, .. } | TypeKind::Registration { fields, .. } => {
            fields.iter().any(|field| wake(&field.ty))
        }
        TypeKind::Union { variants, .. } => variants.iter().filter_map(|variant| variant.payload.as_ref()).any(wake),
        TypeKind::Newtype { inner } => wake(inner),
        TypeKind::Callback { params, returns, .. } => {
            params.iter().any(|param| wake(&param.ty)) || returns.as_ref().is_some_and(wake)
        }
        TypeKind::Object { .. } | TypeKind::Enum { .. } | TypeKind::Flags { .. } => false,
    };
    if misplaced {
        errors.push(format!(
            "{at}: `{}` holds a `Wake`, which is only an options field of its own, without a bit: a wake is off \
             rather than none",
            def.id
        ));
    }
}

/// Whether `ty`, or a type that it holds, is one that `is` picks.
fn holds(ty: &TypeRef, is: &impl Fn(&TypeRef) -> bool) -> bool {
    is(ty)
        || match ty {
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Started(inner) => holds(inner, is),
            TypeRef::Completion(inner) => inner.as_deref().is_some_and(|inner| holds(inner, is)),
            _ => false,
        }
}

/// The value of an optional type, or the type.
fn unoptional(ty: &TypeRef) -> &TypeRef {
    match ty {
        TypeRef::Optional(inner) => inner,
        ty => ty,
    }
}

/// The last segment of a Rust path.
fn rust_ident(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// The flat namespace of the Rust names of types and constants.
#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    /// Adds a Rust name, and returns whether it is new.
    fn add(&mut self, at: &Location, ident: &str, errors: &mut Vec<String>) -> bool {
        if VOCABULARY.contains(&ident) {
            errors.push(format!("{at}: `{ident}` is a name of the binding vocabulary"));
            false
        } else if !self.0.insert(ident.to_owned()) {
            errors.push(format!(
                "{at}: `{ident}` names two items: types and constants share one namespace across the binding surface"
            ));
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
    /// The constants' values, by id.
    constants: &'a BTreeMap<String, i128>,
}

impl Check<'_> {
    /// Rejects a doc that names a parameter of options or a registration,
    /// which some bindings replace by the fields' own arguments.
    fn flattened_names(&self, at: &Location, function: &Function, errors: &mut Vec<String>) {
        let texts: Vec<&str> = [function.doc.summary.as_str(), function.doc.body.as_str()]
            .into_iter()
            .chain(function.errors.iter().chain(&function.completion_errors).map(|error| error.doc.as_str()))
            .collect();
        for param in &function.params {
            let TypeRef::Ref(id) = &param.ty else { continue };
            if !matches!(self.kinds.get(id), Some(TypeKind::Options { .. } | TypeKind::Registration { .. })) {
                continue;
            }
            let span = format!("`{}`", param.name);
            if texts.iter().any(|text| text.contains(&span)) {
                errors.push(format!(
                    "{at}: `{}`'s doc names {span}, whose fields some bindings take as arguments of their own: link \
                     the field instead, e.g. [`RuntimeOptions::cache_path`]",
                    function.id
                ));
            }
        }
    }

    fn type_def(&self, at: &Location, def: &TypeDef, errors: &mut Vec<String>) {
        match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                self.fields(at, fields, true, errors);
                self.registration_fields(at, def, fields, errors);
            }
            TypeKind::Registration { callback, optional_callback, fields, .. } => {
                match self.kinds.get(callback) {
                    Some(TypeKind::Callback { rules, .. }) => {
                        if *optional_callback && let Some(rules) = rules {
                            errors.push(format!(
                                "{at}: `{}`'s callback is never none, as `{rules}` stands in for it when a host \
                                 gives no callback: take a `Box<dyn ..>`",
                                def.id
                            ));
                        }
                        // C flattens the rules into the registration, after
                        // the members that every registration has.
                        let rules = rules.as_ref().and_then(|rules| match self.kinds.get(rules) {
                            Some(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => Some(fields),
                            _ => None,
                        });
                        let fixed = ["size", REGISTRATION_CALLBACK, "user_data", "release_user_data", "queue"];
                        for rule in rules.into_iter().flatten() {
                            if fixed.contains(&rule.name.as_str()) || fields.iter().any(|field| field.name == rule.name)
                            {
                                errors.push(format!(
                                    "{at}: `{}` holds the fields of `{callback}`'s rules beside its own and those of \
                                     every registration, and `{}` is one of those already",
                                    def.id, rule.name
                                ));
                            }
                        }
                    }
                    _ => errors.push(format!(
                        "{at}: a registration's callback is a `#[ffi::callback]` trait, and `{callback}` isn't"
                    )),
                }
                self.fields(at, fields, false, errors);
                self.registration_fields(at, def, fields, errors);
            }
            TypeKind::Union { variants, .. } => {
                for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                    self.type_ref(at, payload, errors);
                    self.nested(at, &format!("`{}`'s payload", def.id), payload, errors);
                }
            }
            TypeKind::Newtype { inner } => self.type_ref(at, inner, errors),
            TypeKind::Callback { params, returns, rules, .. } => {
                if let Some(rules) = rules
                    && !matches!(self.kinds.get(rules), Some(TypeKind::Record { .. } | TypeKind::Options { .. }))
                {
                    errors.push(format!(
                        "{at}: a callback's `rules` is a record or options type that implements the callback, and \
                         `{rules}` isn't"
                    ));
                }
                for param in params {
                    self.type_ref(at, &param.ty, errors);
                    self.param(at, param, errors);
                }
                if let Some(returns) = returns {
                    self.type_ref(at, returns, errors);
                    self.optional(at, "result", returns, errors);
                }
            }
            TypeKind::Flags { of: Some(of), offset, constants, .. } => self.flags(at, of, *offset, constants, errors),
            // The front-end checks flags of their own bits.
            TypeKind::Flags { of: None, .. } | TypeKind::Object { .. } | TypeKind::Enum { .. } => {}
        }
    }

    fn fields(&self, at: &Location, fields: &[Field], bits: bool, errors: &mut Vec<String>) {
        for field in fields {
            if let Some(capacity) = &field.capacity {
                match self.constants.get(capacity) {
                    Some(value) if (1..=i128::from(u16::MAX)).contains(value) => {}
                    Some(value) => errors.push(format!(
                        "{at}: `{}`'s capacity `{capacity}` is {value}, but a capacity is from 1 to {}, which every \
                         language can hold inline",
                        field.name,
                        u16::MAX
                    )),
                    None => errors.push(format!(
                        "{at}: `{}`'s capacity names a `#[ffi::constant]` of the surface, and `{capacity}` isn't one",
                        field.name
                    )),
                }
            }
            self.type_ref(at, &field.ty, errors);
            self.nested(at, &format!("`{}`", field.name), &field.ty, errors);
            if let (TypeRef::Optional(inner), Bit::None(()) | Bit::Absent) = (&field.ty, field.bit)
                && let TypeRef::Ref(id) = &**inner
                && self
                    .kinds
                    .get(id)
                    .is_some_and(|kind| !matches!(kind, TypeKind::Object { .. } | TypeKind::Registration { .. }))
                && !self.kinds.get(id).is_some_and(TypeKind::is_platform_newtype)
            {
                let fix = if bits {
                    "give it `#[ffi(bit = n)]`"
                } else {
                    "a registration's `Option` holds text, JSON or an object"
                };
                errors.push(format!("{at}: `{}`: a `{id}` can't hold none itself: {fix}", field.name));
            }
        }
    }

    /// Checks where `fields` of a type hold registrations: only an options
    /// type's `Option<..>` field without a bit does, which a binding that
    /// can't register the callback leaves none.
    fn registration_fields(&self, at: &Location, def: &TypeDef, fields: &[Field], errors: &mut Vec<String>) {
        let options = matches!(def.kind, TypeKind::Options { .. });
        for field in fields {
            let fits = match &field.ty {
                TypeRef::Optional(inner) if self.registration(inner).is_some() => {
                    options && matches!(field.bit, Bit::None(()) | Bit::Absent)
                }
                ty => !holds(ty, &|ty| self.registration(ty).is_some()),
            };
            if !fits {
                errors.push(format!(
                    "{at}: `{}.{}` holds a registration, which a function takes, or an options type's `Option<..>` \
                     field without a bit",
                    def.id, field.name
                ));
            }
        }
    }

    /// The id of the registration that `ty` names, if any.
    fn registration<'t>(&self, ty: &'t TypeRef) -> Option<&'t str> {
        match ty {
            TypeRef::Ref(id) if matches!(self.kinds.get(id), Some(TypeKind::Registration { .. })) => Some(id),
            _ => None,
        }
    }

    /// Checks that options in another type's field or payload, `what`, are
    /// `#[ffi::options(unsized)]`, which crosses inside the type's own size.
    fn nested(&self, at: &Location, what: &str, ty: &TypeRef, errors: &mut Vec<String>) {
        if let TypeRef::Ref(id) = unoptional(ty)
            && let Some(TypeKind::Options { sized: true, .. }) = self.kinds.get(id)
        {
            errors.push(format!(
                "{at}: {what} holds options `{id}`, which cross inside the size of what holds them: \
                 `#[ffi::options(unsized)]`"
            ));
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
        for param in &function.params {
            self.param(at, param, errors);
        }
        if let Some(result) = &function.result {
            let value = match result {
                TypeRef::Completion(Some(value)) => value,
                result => result,
            };
            self.optional(at, "result", value, errors);
        }
        let kind = |id: &str| self.kinds.get(id);
        if let Some(TypeRef::Started(object)) = &function.result
            && !self.object(object)
        {
            errors.push(format!("{at}: `{}` returns `Started` of an object, and nothing else", function.id));
        }
        // A list that the caller's array holds can't point to memory of its
        // own, which nothing would keep.
        if function.result_len.is_some()
            && let Some(TypeRef::List(item)) = &function.result
            && item.holds_memory(&kind)
        {
            errors.push(format!(
                "{at}: `{}`'s `result_len` list holds values without text, bytes or lists of their own",
                function.id
            ));
        }
        // The caller's array holds items of the caller's size, which a sized
        // record's newer library may have outgrown.
        if function.result_len.is_some()
            && let Some(TypeRef::List(item)) = &function.result
            && let TypeRef::Ref(id) = &**item
            && let Some(TypeKind::Record { sized: true, .. }) = kind(id)
        {
            errors.push(format!(
                "{at}: `{}`'s `result_len` list holds values of a fixed size, not sized records",
                function.id
            ));
        }
        // A binding that calls the library directly borrows what a method
        // returns from its receiver until the next call; a free function has
        // nothing to lend it from.
        let lends = match &function.result {
            Some(TypeRef::String | TypeRef::Json) | None => false,
            Some(TypeRef::Optional(inner)) if matches!(**inner, TypeRef::String | TypeRef::Json) => false,
            Some(TypeRef::List(_)) if function.result_len.is_some() => false,
            Some(result) => result.holds_memory(&kind),
        };
        if lends && function.owner.is_none() {
            errors.push(format!(
                "{at}: `{}` returns text, bytes, lists or objects inside a value, which a binding borrows from \
                 the receiver of a method: make it a method, or return the text itself",
                function.id
            ));
        }
        if lends && function.consumes {
            errors.push(format!(
                "{at}: `{}` returns text, bytes, lists or objects inside a value, which a binding borrows from \
                 the receiver, but it consumes its receiver: take `&self`, or return the text itself",
                function.id
            ));
        }
        let mut direct = function.params.iter().map(|param| &param.ty).collect::<Vec<_>>();
        direct.extend(&function.result);
        for ty in direct {
            self.type_ref(at, ty, errors);
            if let TypeRef::Ref(id) = unoptional(ty)
                && let Some(TypeKind::Options { sized: false, .. }) = self.kinds.get(id)
            {
                errors.push(format!(
                    "{at}: `{}` takes or returns options `{id}`, which are `#[ffi::options(unsized)]` and so only \
                     a field or a payload: drop `unsized`",
                    function.id
                ));
            }
        }
    }

    /// Whether `ty` is an object.
    fn object(&self, ty: &TypeRef) -> bool {
        matches!(ty, TypeRef::Ref(id) if matches!(self.kinds.get(id), Some(TypeKind::Object { .. })))
    }

    /// Checks a parameter's pass and option: only an object is lent by
    /// reference.
    fn param(&self, at: &Location, param: &Param, errors: &mut Vec<String>) {
        if param.pass == Pass::Lent
            && let TypeRef::Ref(id) = unoptional(&param.ty)
            && let Some(kind) = self.kinds.get(id)
            && !matches!(kind, TypeKind::Object { .. })
        {
            let what =
                if matches!(kind, TypeKind::Record { .. }) { "a record".to_owned() } else { format!("a `{id}`") };
            errors.push(format!("{at}: `{}`: only an object is lent as `&Object`: pass {what} by value", param.name));
        }
        self.optional(at, "parameter", &param.ty, errors);
    }

    /// Checks that an optional parameter or result, `what`, of a type of the
    /// surface holds a value: an object, a record, a union, an enumeration,
    /// flags or a newtype. The front-end checks the vocabulary's types.
    fn optional(&self, at: &Location, what: &str, ty: &TypeRef, errors: &mut Vec<String>) {
        let TypeRef::Optional(inner) = ty else { return };
        let TypeRef::Ref(id) = &**inner else { return };
        let fix = match self.kinds.get(id) {
            None
            | Some(
                TypeKind::Object { .. }
                | TypeKind::Record { .. }
                | TypeKind::Enum { .. }
                | TypeKind::Flags { .. }
                | TypeKind::Union { .. }
                | TypeKind::Newtype { .. },
            ) => return,
            Some(TypeKind::Options { .. }) => "options are their defaults when none is given: take them as they are",
            Some(TypeKind::Callback { .. } | TypeKind::Registration { .. }) => {
                "an `Option` holds an object, text, JSON or a record"
            }
        };
        errors.push(format!("{at}: an `Option<{id}>` {what} has no none of its own: {fix}"));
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
            TypeRef::List(inner)
            | TypeRef::Optional(inner)
            | TypeRef::Completion(Some(inner))
            | TypeRef::Started(inner) => {
                self.type_ref(at, inner, errors);
            }
            TypeRef::Prim(_)
            | TypeRef::String
            | TypeRef::Json
            | TypeRef::Bytes
            | TypeRef::NativePointer
            | TypeRef::NativeId(_)
            | TypeRef::WebObject
            | TypeRef::ErrorKind
            | TypeRef::Wake
            | TypeRef::Completion(None) => {}
        }
    }
}

/// Resolves `[[RustPath]]` links to `[[id]]`.
struct Resolver {
    /// Each type's and constant's Rust name, and its id.
    items: BTreeMap<String, String>,
    /// Each free function's Rust name, and its module and id in each module
    /// that has one so named.
    functions: BTreeMap<String, BTreeMap<String, String>>,
    /// Each type's Rust name, and its members' names: values, constants,
    /// fields and variants, by their model names, and functions by their
    /// Rust names, each with its id.
    members: BTreeMap<String, BTreeMap<String, String>>,
}

impl Resolver {
    fn new(
        types: &[(Location, TypeDef)],
        functions: &[(Location, Function)],
        constants: &[(Location, Constant)],
    ) -> Self {
        let mut items = BTreeMap::new();
        let mut members: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (_, def) in types {
            let ident = rust_ident(&def.rust).to_owned();
            items.insert(ident.clone(), def.id.clone());
            let names: Vec<&str> = match &def.kind {
                TypeKind::Record { fields, .. }
                | TypeKind::Options { fields, .. }
                | TypeKind::Registration { fields, .. } => fields.iter().map(|field| field.name.as_str()).collect(),
                TypeKind::Enum { values, .. } => values.iter().map(|value| value.name.as_str()).collect(),
                TypeKind::Flags { constants, bits, .. } => constants
                    .iter()
                    .map(|constant| constant.name.as_str())
                    .chain(bits.iter().map(|bit| bit.name.as_str()))
                    .collect(),
                TypeKind::Union { variants, .. } => variants.iter().map(|variant| variant.name.as_str()).collect(),
                TypeKind::Object { .. } | TypeKind::Newtype { .. } | TypeKind::Callback { .. } => Vec::new(),
            };
            let entry = members.entry(ident).or_default();
            for name in names {
                entry.insert(name.to_owned(), format!("{}.{name}", def.id));
            }
        }
        for (_, constant) in constants {
            items.insert(rust_ident(&constant.rust).to_owned(), constant.id.clone());
        }
        let mut free: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (_, function) in functions {
            let mut segments = function.rust.rsplit("::");
            let (Some(name), Some(owner)) = (segments.next(), segments.next()) else { continue };
            if function.owner.is_some() {
                members.entry(owner.to_owned()).or_default().insert(name.to_owned(), function.id.clone());
            } else {
                free.entry(name.to_owned()).or_default().insert(function.module.clone(), function.id.clone());
            }
        }
        Self { items, functions: free, members }
    }

    fn type_def(&self, def: &mut TypeDef, at: &Location, errors: &mut Vec<String>) {
        let module = def.module.clone();
        self.doc(&mut def.doc, &module, at, errors);
        match &mut def.kind {
            TypeKind::Record { fields, .. }
            | TypeKind::Options { fields, .. }
            | TypeKind::Registration { fields, .. } => {
                for field in fields {
                    self.doc(&mut field.doc, &module, at, errors);
                }
            }
            TypeKind::Enum { values, .. } => {
                for value in values {
                    self.doc(&mut value.doc, &module, at, errors);
                }
            }
            TypeKind::Flags { constants, bits, .. } => {
                for constant in constants {
                    self.doc(&mut constant.doc, &module, at, errors);
                }
                for bit in bits {
                    self.doc(&mut bit.doc, &module, at, errors);
                }
            }
            TypeKind::Union { variants, .. } => {
                for variant in variants {
                    self.doc(&mut variant.doc, &module, at, errors);
                }
            }
            TypeKind::Callback { method_doc, .. } => self.doc(method_doc, &module, at, errors),
            TypeKind::Object { .. } | TypeKind::Newtype { .. } => {}
        }
    }

    /// Resolves the links of `doc`, an item's of `module`.
    fn doc(&self, doc: &mut Doc, module: &str, at: &Location, errors: &mut Vec<String>) {
        doc.summary = self.text(&doc.summary, module, at, errors);
        doc.body = self.text(&doc.body, module, at, errors);
        if let Some(threads) = &mut doc.sections.threads {
            *threads = self.text(threads, module, at, errors);
        }
        if let Some(web) = &mut doc.sections.web {
            *web = self.text(web, module, at, errors);
        }
        if let Some(release) = &mut doc.sections.release {
            *release = self.text(release, module, at, errors);
        }
    }

    /// `text`, of an item of `module`, with each `[[RustPath]]` as `[[id]]`.
    fn text(&self, text: &str, module: &str, at: &Location, errors: &mut Vec<String>) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("[[") {
            let Some(end) = rest[start..].find("]]").map(|end| start + end) else { break };
            out.push_str(&rest[..start]);
            let link = &rest[start + 2..end];
            let (path, label) = link.split_once('|').map_or((link, None), |(path, label)| (path, Some(label)));
            match self.id(path, module) {
                Ok(id) => {
                    out.push_str("[[");
                    out.push_str(&id);
                    if let Some(label) = label {
                        out.push('|');
                        out.push_str(label);
                    }
                    out.push_str("]]");
                }
                Err(error) => {
                    errors.push(format!("{at}: {error}"));
                    out.push_str(&rest[start..end + 2]);
                }
            }
            rest = &rest[end + 2..];
        }
        out.push_str(rest);
        out
    }

    /// The id that `path` names in a doc of an item of `module`.
    fn id(&self, path: &str, module: &str) -> Result<String, String> {
        let segments: Vec<&str> = path.split("::").collect();
        if let [.., owner, member] = segments.as_slice() {
            if let Some(members) = self.members.get(*owner) {
                return members
                    .get(*member)
                    .or_else(|| members.get(&snake(member)))
                    .cloned()
                    .ok_or_else(|| format!("the intra-doc link `{path}` names no item of the binding surface"));
            }
            if let Some(id) = self.functions.get(*member).and_then(|modules| modules.get(*owner)) {
                return Ok(id.clone());
            }
        }
        let last = segments.last().copied().unwrap_or(path);
        if let Some(id) = self.items.get(last) {
            return Ok(id.clone());
        }
        let Some(modules) = self.functions.get(last) else {
            return Err(format!("the intra-doc link `{path}` names no item of the binding surface"));
        };
        if let Some(id) = modules.get(module) {
            return Ok(id.clone());
        }
        if let [id] = modules.values().collect::<Vec<_>>().as_slice() {
            return Ok((*id).clone());
        }
        let modules: Vec<&str> = modules.keys().map(String::as_str).collect();
        Err(format!(
            "the intra-doc link `{path}` names a function of each of {}: link `{}::{last}`",
            modules.join(" and "),
            modules.first().copied().unwrap_or_default()
        ))
    }
}
