//! A module's Rust exports, `ffi/c/src/exports/<module>.rs`.
//!
//! Each export checks its output pointers, resolves its receiver's handle,
//! decodes its C arguments in order, calls the binding surface and encodes
//! what it returns, inside `export!`. A single-phase object's release is a
//! void export under `catch_and_log` that retires its handle.
//!
//! Values decode by type:
//!
//! - text and JSON are read from views through `buffer::text`, and a list
//!   or bytes from its pointer and count through `buffer::items`, which the
//!   export copies unless the surface borrows the parameter; a lent object
//!   or list of other values is passed by reference;
//! - an enumeration is checked through `abi::enumeration`, and flags
//!   through their type's `from_bits`;
//! - an object is resolved from its handle through `handles::resolve`, with
//!   the null handle as none where none is allowed;
//! - a platform object is checked not to be null or 0 through
//!   `abi::native_pointer`, `abi::native_id` and `abi::web_object`, and a
//!   newtype wraps its primitive;
//! - a record decodes field by field in a function of its own, which is
//!   unsafe when the record holds views or arrays;
//! - a union is read through `abi::read_sized` by a `pub(crate)` reader of
//!   its own, `read_<union>`, which decodes the member of its data that its
//!   kind selects;
//! - options are read through `abi::read_sized_uninit`, which leaves each
//!   member with a bit unread until `abi::Fields` shows its bit set, and a
//!   null pointer is the options' defaults;
//! - a registration becomes the surface's registration, whose callback is a
//!   generated struct that calls the host's function through
//!   `callback::Registration`, inside an `export::ForbidReentry` scope when
//!   the callback isn't reentrant, as is its drop, which releases the host's
//!   user data. The reader also returns the `callback::Registration` that
//!   the callback shares, which the export accepts just before the call and
//!   revokes when the call fails, so that the user data of a call that fails
//!   stays the caller's.
//!
//! A returned object gets a new handle in its caller's null out handle,
//! whose slot the export reserves through `handles::reserve` before it
//! accepts any user data and before the call, so that a full handle table
//! fails the call before the library owns anything, and filling it after
//! the call can't fail. A returned record is written with
//! `abi::write_sized`, and returned text to the caller's buffer with
//! `buffer::write_text`. A record encodes in a function of its own,
//! `encode_<record>`, which copies the text, bytes and lists that it holds
//! into a `lend::Memory` that it's given; a method keeps that memory for its
//! result through the lease that `handles::resolve_lending` takes with its
//! receiver before the call, until its next call on the handle or the
//! handle's retirement, so that storing it can't fail once the call has
//! acted. A returned list is a view of the encoded items, and a list as long
//! as a parameter is written to the caller's array. A returned completion is the caller's `mln_completion`,
//! checked through `PendingCompletion` after the parameters (optional for a
//! command), accepted once the call succeeds, and given the result through
//! `completion::forward`, as a `completion::Lending` of the value's encoded
//! items and their memory. `Started` gives its object a handle, and its
//! readiness to the completion.
//!
//! A method that retires its object retires the handle once it succeeds,
//! and keeps it after a failure, so that the host can call again.
//!
//! A two-phase object's release retires the handle once the object's release
//! succeeds, and its table entry lives until the completion runs. Its
//! dispose retires the handle first, so the handle is gone even when the
//! object's dispose fails, and succeeds on a handle retired already. An
//! object with methods that take it after a release instead marks its handle
//! as releasing (`handles::begin_release`) on a release or dispose, and
//! retires it once the teardown ends, so those methods work until then.
//!
//! The exports name the header's types as `super::types` declares them, and
//! each item of the surface by its path, so rustc checks both.
//!
//! The code is printed with prettyplease, which neither keeps comments nor
//! formats a macro's arguments: until [`finish`] restores them, a comment is
//! a `__comment!(n)` statement and `export!(out_diagnostic, { .. })` is a
//! call of `__export`. `crate::rustfmt` then formats the file as dprint
//! formats handwritten Rust.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::naming::upper;
use mln_ffi_model::schema::{
    Doc, Field, Function, Module, Param, Pass, Prim, REGISTRATION_CALLBACK, Role, TypeDef, TypeKind, TypeRef,
};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::{rust_text, text};
use crate::emit::c_abi::{self, CType, ModuleFunction, out, receiver};
use crate::emit::text::{reflow, words};

/// The first line of every generated file.
const BANNER: &str =
    "// Generated by tools/binding-gen from ffi/runtime/api.json (`mise run generate:bindings`). Do not edit.\n";

/// The column that comments end by.
const WIDTH: usize = 100;

/// The `mod.rs` of the exports, which declares each module.
pub(crate) fn mod_rs(modules: &[&str]) -> String {
    let mut out = format!(
        "{BANNER}\n//! The exports of the binding surface's functions (ffi/runtime/src/api), a module for each header.\n"
    );
    out.push('\n');
    // In rustfmt's order.
    let mut modules: Vec<&str> = modules.iter().copied().chain(["types"]).collect();
    modules.sort_unstable();
    for module in modules {
        let _ = writeln!(out, "pub(crate) mod {module};");
    }
    let _ = writeln!(out, "\nmod signatures;\n#[cfg(target_family = \"wasm\")]\npub(crate) mod trampolines;");
    out
}

/// The exports of `module` and the readers of its unions, or `None` when it
/// has neither functions nor unions.
///
/// # Errors
///
/// When an item has no C form, or a form that the emitter doesn't generate
/// yet.
pub(crate) fn module(model: &Model<'_>, module: &Module) -> Result<Option<String>, String> {
    let functions = c_abi::module_functions(model, &module.name);
    let unions: Vec<&str> = model
        .api
        .types
        .iter()
        .filter(|def| def.module == module.name && matches!(def.kind, TypeKind::Union { .. }))
        .map(|def| def.id.as_str())
        .collect();
    if functions.is_empty() && unions.is_empty() {
        return Ok(None);
    }
    let mut generator = Generator::new(model, &module.name);
    // A union's reader is the crate's, for the other modules' exports, but
    // a union that only C's callers receive has no reader.
    for id in unions {
        if !only_received(model, id) {
            generator.request(Helper::Union(id.to_owned()));
        }
    }
    let mut exports = Vec::new();
    for function in functions {
        exports.push(match function {
            ModuleFunction::Function(function) => {
                if unexported(model, function).is_some() {
                    continue;
                }
                generator.export(function)?
            }
            ModuleFunction::Release(owner) => generator.release(owner)?,
        });
    }
    let mut helpers = Vec::new();
    let mut index = 0;
    while let Some(helper) = generator.helpers.get(index).cloned() {
        helpers.push((helper.order(), generator.helper(&helper)?));
        index += 1;
    }
    // Readers before the decoders they call, and encoders last.
    helpers.sort_by_key(|(order, _)| *order);
    let helpers = helpers.into_iter().map(|(_, helper)| helper);
    let mut items: Vec<TokenStream> = generator.known.values().cloned().collect();
    items.extend(helpers);
    items.extend(exports);
    let summary = text(model, &module.doc.summary);
    let mut chars = summary.chars();
    let first: String = chars.next().map(char::to_lowercase).into_iter().flatten().collect();
    let mut doc = format!("`{}.h`: {first}{}", module.name, chars.as_str());
    if !module.doc.body.is_empty() {
        doc.push_str("\n\n");
        doc.push_str(&text(model, &module.doc.body));
    }
    Ok(Some(finish(&doc, &generator.uses, &items, &generator.comments)?))
}

/// Whether values of union `id` only cross to C's callers, in what a function
/// returns or a callback receives, and never come from them.
fn only_received(model: &Model<'_>, id: &str) -> bool {
    fn reaches(model: &Model<'_>, ty: &TypeRef, id: &str, seen: &mut Vec<String>) -> bool {
        match ty {
            TypeRef::Optional(inner)
            | TypeRef::List(inner)
            | TypeRef::Started(inner)
            | TypeRef::Completion(Some(inner)) => reaches(model, inner, id, seen),
            TypeRef::Ref(other) => {
                if other == id {
                    return true;
                }
                if seen.contains(other) {
                    return false;
                }
                seen.push(other.clone());
                match model.ty(other).map(|def| &def.kind) {
                    Ok(
                        TypeKind::Record { fields, .. }
                        | TypeKind::Options { fields, .. }
                        | TypeKind::Registration { fields, .. },
                    ) => fields.iter().any(|field| reaches(model, &field.ty, id, seen)),
                    Ok(TypeKind::Union { variants, .. }) => variants
                        .iter()
                        .filter_map(|variant| variant.payload.as_ref())
                        .any(|payload| reaches(model, payload, id, seen)),
                    _ => false,
                }
            }
            _ => false,
        }
    }
    let reached = |ty: &TypeRef| reaches(model, ty, id, &mut Vec::new());
    let functions = &model.api.functions;
    let given = functions.iter().flat_map(|function| &function.params).any(|param| reached(&param.ty));
    let callbacks = model.api.types.iter().filter_map(|def| match &def.kind {
        TypeKind::Callback { params, .. } => Some(params),
        _ => None,
    });
    let received = functions.iter().filter_map(|function| function.result.as_ref()).any(reached)
        || callbacks.flatten().any(|param| reached(&param.ty));
    received && !given
}

/// Why `function` has no export, which the header then leaves out too: it
/// has no C form, or one that the emitter doesn't generate yet.
pub(crate) fn unexported(model: &Model<'_>, function: &Function) -> Option<String> {
    let mut generator = Generator::new(model, &function.module);
    if let Err(error) = generator.export(function) {
        return Some(error);
    }
    let mut index = 0;
    while let Some(helper) = generator.helpers.get(index).cloned() {
        if let Err(error) = generator.helper(&helper) {
            return Some(error);
        }
        index += 1;
    }
    None
}

/// The paths that a module imports, by the module that each is in.
#[derive(Default)]
struct Uses(BTreeMap<String, BTreeSet<String>>);

impl Uses {
    fn add(&mut self, module: &str, name: &str) {
        self.0.entry(module.to_owned()).or_default().insert(name.to_owned());
    }

    /// The `use` items, in rustfmt's groups: `core`, other crates, then
    /// `crate`.
    fn text(&self) -> String {
        let group = |path: &str| match path.split("::").next() {
            Some("core" | "std") => 0,
            Some("crate") => 2,
            _ => 1,
        };
        let mut groups: BTreeMap<u8, Vec<syn::Item>> = BTreeMap::new();
        for (path, names) in &self.0 {
            let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
            names.sort_by_key(|name| (*name != "self", *name));
            let text = match names.as_slice() {
                ["self"] => format!("use {path};"),
                [name] => format!("use {path}::{name};"),
                names => format!("use {path}::{{{}}};", names.join(", ")),
            };
            if let Ok(item) = syn::parse_str(&text) {
                groups.entry(group(path)).or_default().push(item);
            }
        }
        let groups: Vec<String> = groups
            .into_values()
            .map(|items| prettyplease::unparse(&syn::File { shebang: None, attrs: Vec::new(), items }))
            .collect();
        groups.join("\n")
    }
}

/// An item that the exports call, generated once per module.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Helper {
    /// The reader of a caller's options.
    Options(String),
    /// The decoder of unsized options in a caller's struct.
    NestedOptions(String),
    /// The reader of a caller's union, which the crate's other modules call
    /// too.
    Union(String),
    /// The decoder of a caller's record.
    Decode(String),
    /// The encoder of a record for the caller.
    Encode(String),
    /// The check that a record's lists that C holds inline are within their
    /// capacities.
    Capacity(String),
    /// The reader of a caller's registration, and its callback's struct.
    Registration(String),
}

impl Helper {
    /// Where the helper goes among the others.
    fn order(&self) -> u8 {
        match self {
            Self::Registration(_) => 0,
            Self::Options(_) | Self::NestedOptions(_) => 1,
            Self::Union(_) => 2,
            Self::Decode(_) => 3,
            Self::Encode(_) => 4,
            Self::Capacity(_) => 5,
        }
    }
}

/// Where the C values that a decode reads are.
#[derive(Clone)]
enum Source {
    /// In the function's parameters, by name.
    Params,
    /// In the fields of the struct value `0`.
    Value(syn::Ident),
    /// In the members of the struct that pointer `0` points to, which only
    /// unsafe code reads.
    Pointer(syn::Ident),
    /// In the expression `0`, whatever the member.
    Expr(TokenStream),
}

impl Source {
    /// The expression that reads `member`.
    fn read(&self, member: &str) -> TokenStream {
        if let Self::Expr(expr) = self {
            return expr.clone();
        }
        let member = format_ident!("{member}");
        match self {
            Self::Value(value) => quote!(#value.#member),
            Self::Pointer(pointer) => quote!((*#pointer).#member),
            Self::Params | Self::Expr(_) => quote!(#member),
        }
    }

    fn is_unsafe(&self) -> bool {
        matches!(self, Self::Pointer(_))
    }
}

/// The statements that decode a value, and the expression of the value
/// after them, or `None` when the variable named for it holds it.
struct Binding {
    statements: Vec<TokenStream>,
    value: Option<TokenStream>,
}

impl Binding {
    fn bound(statements: Vec<TokenStream>) -> Self {
        Self { statements, value: None }
    }

    /// The binding with its value in its variable.
    fn into_statements(self, var: &syn::Ident) -> Vec<TokenStream> {
        let mut statements = self.statements;
        // A value that is its variable already needs no statement.
        if let Some(value) = self.value
            && *var != value.to_string()
        {
            statements.push(quote!(let #var = #value;));
        }
        statements
    }

    /// The struct literal field that holds the value.
    fn field(&self, var: &syn::Ident) -> TokenStream {
        if let Some(value) = &self.value { quote!(#var: #value) } else { quote!(#var) }
    }
}

/// How a C value of a type other than a list or an option becomes the
/// surface's value.
enum Decode {
    /// The C value is the value.
    Same,
    /// `path(value, extra..)`, which returns a `Result` when `fallible`,
    /// and is unsafe when it reads the views and arrays of the value.
    Call { path: TokenStream, extra: Vec<TokenStream>, fallible: bool, reads: bool },
    /// Text or JSON in a view, which only unsafe code reads.
    Text { json: bool },
}

impl Decode {
    /// A call that reads nothing that the value points to.
    fn call(path: TokenStream, extra: Vec<TokenStream>, fallible: bool) -> Self {
        Self::Call { path, extra, fallible, reads: false }
    }
}

struct Generator<'a> {
    model: &'a Model<'a>,
    /// The module whose exports this generates.
    module: &'a str,
    uses: Uses,
    /// Whether the options reader being made keeps the user data of the
    /// wakes and registrations it reads.
    reading_held: bool,
    /// Whether the member being bound has a bit that is set.
    bit_set: bool,
    /// The known bits of each options mask that the exports check, by name.
    known: BTreeMap<String, TokenStream>,
    /// The helpers that the exports call, in the order of their first use.
    helpers: Vec<Helper>,
    /// The comments, which `__comment!(n)` statements stand for.
    comments: Vec<String>,
}

impl<'a> Generator<'a> {
    fn new(model: &'a Model<'a>, module: &'a str) -> Self {
        Self {
            model,
            module,
            uses: Uses::default(),
            reading_held: false,
            bit_set: false,
            known: BTreeMap::new(),
            helpers: Vec::new(),
            comments: Vec::new(),
        }
    }

    /// A comment, as a statement that [`finish`] turns into one.
    fn comment(&mut self, text: &str) -> TokenStream {
        let index = proc_macro2::Literal::usize_unsuffixed(self.comments.len());
        self.comments.push(text.to_owned());
        quote!(__comment!(#index);)
    }

    /// A header type, as bindgen names it.
    fn c(&mut self, name: &str) -> TokenStream {
        self.uses.add("crate::generated::types", name);
        let ident = format_ident!("{name}");
        quote!(#ident)
    }

    /// A C type, noting the header types it names.
    fn ctype(&mut self, ty: &CType) -> TokenStream {
        match ty {
            CType::Named(name) => {
                self.uses.add("crate::generated::types", name);
            }
            CType::Pointer { to, .. } => {
                self.ctype(to);
            }
            CType::Void => self.uses.add("core::ffi", "c_void"),
            CType::Scalar("char", _) => self.uses.add("core::ffi", "c_char"),
            CType::Scalar(..) => {}
            CType::Array { of, len } => {
                self.ctype(of);
                self.uses.add("crate::generated::types", len);
            }
        }
        ty.rust()
    }

    /// An item of `core` or `std`, at `module::name`.
    fn std(&mut self, module: &str, name: &str) -> TokenStream {
        self.uses.add(module, name);
        let ident = format_ident!("{name}");
        quote!(#ident)
    }

    /// One of ffi/c's own items, at `module::name`.
    fn krate(&mut self, module: &str, name: &str) -> TokenStream {
        self.uses.add(&format!("crate::{module}"), name);
        let ident = format_ident!("{name}");
        quote!(#ident)
    }

    /// One of ffi/c's modules, to call its functions through.
    fn krate_module(&mut self, module: &str) -> TokenStream {
        self.uses.add(&format!("crate::{module}"), "self");
        let ident = format_ident!("{module}");
        quote!(#ident)
    }

    /// An item of the binding surface, by its path under `api`.
    fn api(&mut self, rust: &str) -> TokenStream {
        let (module, name) = rust.rsplit_once("::").unwrap_or(("", rust));
        self.uses.add(&format!("mln_ffi_runtime::api::{module}"), name);
        let ident = format_ident!("{name}");
        quote!(#ident)
    }

    /// The vocabulary's item `name`.
    fn vocab(&mut self, name: &str) -> TokenStream {
        self.uses.add("mln_ffi_runtime::vocab", name);
        let ident = format_ident!("{name}");
        quote!(#ident)
    }

    /// The module of the surface that holds free function `rust`, to call it
    /// through.
    fn api_function(&mut self, rust: &str) -> TokenStream {
        let (module, name) = rust.rsplit_once("::").unwrap_or(("", rust));
        let (parent, last) = module.rsplit_once("::").map_or(("", module), |(parent, last)| (parent, last));
        let parent = if parent.is_empty() {
            "mln_ffi_runtime::api".to_owned()
        } else {
            format!("mln_ffi_runtime::api::{parent}")
        };
        self.uses.add(&format!("{parent}::{last}"), "self");
        let module = format_ident!("{last}");
        let name = format_ident!("{name}");
        quote!(#module::#name)
    }

    fn error(&mut self) -> TokenStream {
        self.krate("error", "Error")
    }

    /// The reader of union `id`: its module's, which this module imports
    /// when the union is another's.
    fn union_read(&mut self, id: &str) -> Result<syn::Ident, String> {
        let read = format_ident!("read_{id}");
        let home = &self.model.ty(id)?.module;
        if home == self.module {
            self.request(Helper::Union(id.to_owned()));
        } else {
            self.uses.add(&format!("crate::exports::{home}"), &read.to_string());
        }
        Ok(read)
    }

    /// Notes that the exports call `helper`.
    fn request(&mut self, helper: Helper) {
        if !self.helpers.contains(&helper) {
            self.helpers.push(helper);
        }
    }

    fn helper(&mut self, helper: &Helper) -> Result<TokenStream, String> {
        match helper {
            Helper::Options(id) => self.options_reader(id, false),
            Helper::NestedOptions(id) => self.options_reader(id, true),
            Helper::Union(id) => self.union_reader(id),
            Helper::Decode(id) => self.record_decoder(id),
            Helper::Encode(id) => match self.model.ty(id)?.kind {
                TypeKind::Union { .. } => self.union_encoder(id),
                _ => self.record_encoder(id),
            },
            Helper::Capacity(id) => self.capacity_check(id),
            Helper::Registration(id) => self.registration(id),
        }
    }

    fn export(&mut self, function: &Function) -> Result<TokenStream, String> {
        let signature = c_abi::signature(self.model, function)?;
        if let c_abi::Returns::Value(ty) = &signature.returns {
            return Ok(self.direct_export(function, ty));
        }
        let mut params = Vec::new();
        for member in &signature.params {
            let ident = format_ident!("{}", member.name);
            let ty = self.ctype(&member.ty);
            params.push(quote!(#ident: #ty));
        }

        let mut body = self.takes(function)?;
        let (check, write) = self.output(function)?;
        body.extend(check);
        if function.role == Role::Dispose {
            body.extend(self.dispose(function)?);
            return Ok(self.export_fn(function, &signature, &params, &body));
        }
        let receiver = match (&function.owner, function.role) {
            (Some(owner), Role::Method | Role::Release) => {
                let def = self.model.ty(owner)?;
                let ty = self.api(&def.rust);
                let handles = self.krate_module("handles");
                let handle = format_ident!("{}", receiver(def)?);
                // A release retires the handle once the object agrees, so it
                // keeps the handle's name for it.
                let lends = c_abi::lent_result(self.model, function);
                let keeps_handle = function.role == Role::Release || lends || function.retires;
                let receiver = if keeps_handle { format_ident!("object") } else { handle.clone() };
                if function.consumes {
                    body.push(quote!(let #receiver = #handle?;));
                } else if lends {
                    // The lease on the memory that the result lends is checked
                    // with the receiver, before the call takes anything from it.
                    let (thread_bound, after_release) = (function.thread_bound, function.after_release);
                    let access = if thread_bound || after_release {
                        quote!(#handles::Access { thread_bound: #thread_bound, after_release: #after_release })
                    } else {
                        quote!(#handles::Access::default())
                    };
                    let symbol = &function.c;
                    body.push(quote! {
                        let (#receiver, lease) = #handles::resolve_lending::<#ty>(#handle, #access, #symbol)?;
                    });
                } else if function.thread_bound || function.after_release {
                    let (thread_bound, after_release) = (function.thread_bound, function.after_release);
                    body.push(quote! {
                        let access = #handles::Access { thread_bound: #thread_bound, after_release: #after_release };
                        let #receiver = #handles::resolve_as::<#ty>(#handle, access)?;
                    });
                } else {
                    body.push(quote!(let #receiver = #handles::resolve::<#ty>(#handle)?;));
                }
                Some(receiver)
            }
            _ => None,
        };
        let mut arguments = Vec::new();
        let mut registrations = self.registration_params(function)?;
        // The options that hold wakes or registrations, whose user data the
        // call accepts or revokes as it does a registration's.
        let mut held = Vec::new();
        for param in &function.params {
            if let TypeRef::Ref(id) = &param.ty
                && let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind
                && self.holds_user_data(fields)?
            {
                held.push((param.name.clone(), format_ident!("{}_held", param.name)));
            }
        }
        for param in &function.params {
            let var = format_ident!("{}", param.name);
            if let Some((_, param_held)) = held.iter().find(|(name, _)| *name == param.name) {
                let TypeRef::Ref(id) = &param.ty else { return Err(format!("`{}`: options", function.id)) };
                self.request(Helper::Options(id.clone()));
                let read = format_ident!("read_{id}");
                let comment = self.comment("SAFETY: the caller's contract.");
                body.push(quote! { #comment let (#var, #param_held) = unsafe { #read(#var) }?; });
                arguments.push(quote!(#var));
            } else if let Some((_, registration)) = registrations.iter().find(|(name, _)| *name == param.name) {
                let TypeRef::Ref(id) = &param.ty else { return Err(format!("`{}`: a registration", function.id)) };
                self.request(Helper::Registration(id.clone()));
                let read = format_ident!("read_{id}");
                let comment = self.comment("SAFETY: the caller's contract.");
                body.push(quote! { #comment let (#var, #registration) = unsafe { #read(#var) }?; });
                arguments.push(quote!(#var));
            } else {
                let binding = self.param(function, param)?;
                body.extend(binding.into_statements(&var));
                // Lent text and lists of primitives decode to borrows already.
                let borrowed = matches!(&param.ty, TypeRef::String | TypeRef::Bytes)
                    || matches!(&param.ty, TypeRef::List(item) if matches!(**item, TypeRef::Prim(_)));
                match &param.ty {
                    TypeRef::Optional(inner) if param.pass == Pass::Lent => {
                        if matches!(**inner, TypeRef::String) {
                            arguments.push(quote!(#var.as_deref()));
                        } else {
                            arguments.push(quote!(#var.as_ref()));
                        }
                    }
                    _ if param.pass == Pass::Lent && !borrowed => arguments.push(quote!(&#var)),
                    _ => arguments.push(quote!(#var)),
                }
            }
        }
        let completes = matches!(function.result, Some(TypeRef::Completion(_) | TypeRef::Started(_)));
        if completes {
            body.push(self.pending_completion(function));
        }
        registrations.extend(held);
        // A new object's handle has its slot before the library owns the
        // caller's user data or the call acts, so filling it can't fail.
        if let Some(object) = self.returned_object(function)? {
            let handles = self.krate_module("handles");
            body.push(quote!(let reservation = #handles::reserve::<#object>()?;));
        }
        if !registrations.is_empty() {
            let comment = self.comment(
                "The library owns the user data from before the call, which may drop the registration before it \
                 returns.",
            );
            body.push(comment);
            for (_, registration) in &registrations {
                body.push(quote!(#registration.accept();));
            }
        }
        let callee = match (&function.owner, &receiver) {
            (_, Some(receiver)) => {
                let method = format_ident!("{}", function.name);
                quote!(#receiver.#method)
            }
            (Some(owner), None) => {
                let def = self.model.ty(owner)?;
                let ty = self.api(&def.rust);
                let name = format_ident!("{}", function.rust.rsplit("::").next().unwrap_or(&function.name));
                quote!(#ty::#name)
            }
            (None, None) => self.api_function(&function.rust),
        };
        let mut call = quote!(#callee(#(#arguments),*));
        if function.fallible {
            if !registrations.is_empty() {
                let revokes = registrations.iter().map(|(_, registration)| quote!(#registration.revoke();));
                let comment = self.comment("A call that fails leaves the user data with the caller.");
                body.push(quote! {
                    let result = #call;
                    if result.is_err() {
                        #comment
                        #(#revokes)*
                    }
                });
                call = quote!(result);
            }
            call = quote!(#call?);
        }
        match write {
            Some((result, write)) => {
                body.push(quote!(let #result = #call;));
                if let Some(result_type) = &function.result
                    && let Some(check) = self.capacity(result_type, &quote!(#result), false)?
                {
                    body.push(check);
                }
                body.push(write);
            }
            None if completes => {
                let started = format_ident!("{}", if function.role == Role::Release { "released" } else { "started" });
                body.push(quote!(let #started = #call;));
                let ready = if let Some(TypeRef::Started(_)) = &function.result {
                    let word = c_abi::result_word(self.model, function)?;
                    let out = format_ident!("{}", out(word));
                    let comment =
                        self.comment("The completion may run before this call returns, and read the handle there.");
                    body.push(quote! { #comment *#out = reservation.fill(#started.object); });
                    quote!(#started.ready)
                } else {
                    quote!(#started)
                };
                body.extend(self.forward(function, &ready)?);
            }
            None => body.push(quote!(#call;)),
        }
        if function.retires
            && let Some(owner) = &function.owner
        {
            let def = self.model.ty(owner)?;
            let ty = self.api(&def.rust);
            let handles = self.krate_module("handles");
            let handle = format_ident!("{}", c_abi::receiver(def)?);
            let comment = self.comment("The call ended the object, so its handle names nothing from here on.");
            body.push(quote! { #comment drop(#handles::remove::<#ty>(#handle)); });
        }
        Ok(self.export_fn(function, &signature, &params, &body))
    }

    /// The Rust type of the new object that `function` returns, whose handle
    /// its export reserves before the call: a constructor's, a `Started`
    /// result's, or an object result's.
    fn returned_object(&mut self, function: &Function) -> Result<Option<TokenStream>, String> {
        let id = match &function.result {
            Some(TypeRef::Started(inner)) => match &**inner {
                TypeRef::Ref(id) => id,
                _ => return Err(format!("`{}`: `Started` of a value that isn't an object", function.id)),
            },
            Some(TypeRef::Ref(id)) => id,
            Some(TypeRef::Optional(inner)) => match &**inner {
                TypeRef::Ref(id) => id,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let def = self.model.ty(id)?;
        if !matches!(def.kind, TypeKind::Object { .. }) {
            return Ok(None);
        }
        let rust = def.rust.clone();
        Ok(Some(self.api(&rust)))
    }

    /// The export of an infallible free function of no parameters that
    /// returns the scalar of C type `ty` itself, whose panic is logged and
    /// returns zero.
    fn direct_export(&mut self, function: &Function, ty: &CType) -> TokenStream {
        let name = format_ident!("{}", function.c);
        let c_type = self.ctype(ty);
        let catch_and_log = self.krate("export", "catch_and_log");
        let callee = self.api_function(&function.rust);
        let encoded = if let Some(TypeRef::Ref(id)) = &function.result {
            match self.model.ty(id).map(|def| &def.kind) {
                Ok(TypeKind::Enum { .. }) => {
                    self.vocab("Enumeration");
                    quote!(value.value())
                }
                Ok(TypeKind::Flags { .. }) => quote!(value.bits()),
                Ok(TypeKind::Newtype { .. }) => quote!(value.0),
                _ => quote!(value),
            }
        } else {
            quote!(value)
        };
        let doc = doc_attrs(&format!("{}\n\nA panic is logged, and returns zero.", self.doc_text(&function.doc)));
        quote! {
            #doc
            #[unsafe(no_mangle)]
            pub(crate) extern "C" fn #name() -> #c_type {
                let mut result = <#c_type>::default();
                #catch_and_log(|| {
                    let value = #callee();
                    result = #encoded;
                });
                result
            }
        }
    }

    /// The parameters of `function` that are registrations, each with the
    /// variable of the registration of its user data: `registration` for
    /// one, and named for its parameter among several.
    fn registration_params(&self, function: &Function) -> Result<Vec<(String, syn::Ident)>, String> {
        let mut names = Vec::new();
        for param in &function.params {
            if let TypeRef::Ref(id) = &param.ty
                && let TypeKind::Registration { .. } = self.model.ty(id)?.kind
            {
                names.push(param.name.clone());
            }
        }
        let single = names.len() == 1;
        Ok(names
            .into_iter()
            .map(|name| {
                let var = if single { format_ident!("registration") } else { format_ident!("{name}_registration") };
                (name, var)
            })
            .collect())
    }

    /// The `extern "C"` function of `function`, with its C parameters,
    /// `params`, whose `export!` body is `body`.
    fn export_fn(
        &mut self,
        function: &Function,
        signature: &c_abi::Signature,
        params: &[TokenStream],
        body: &[TokenStream],
    ) -> TokenStream {
        let name = format_ident!("{}", function.c);
        // A view carries a pointer too.
        let pointers: Vec<String> = signature
            .params
            .iter()
            .filter(|member| match &member.ty {
                CType::Pointer { .. } => true,
                CType::Named(name) => name == "mln_buffer_view",
                _ => false,
            })
            .map(|member| format!("`{}`", member.name))
            .collect();
        let safety = match pointers.as_slice() {
            [] => String::new(),
            [one] => format!("\n\n# Safety\n\n{one} is null or valid for the header's use of it."),
            [rest @ .., last] => {
                format!(
                    "\n\n# Safety\n\n{} and {last} are null or valid for the header's use of them.",
                    rest.join(", ")
                )
            }
        };
        let doc = doc_attrs(&format!("{}{safety}", self.doc_text(&function.doc)));
        let status = self.c("mln_status");
        quote! {
            #doc
            #[unsafe(no_mangle)]
            pub(crate) unsafe extern "C" fn #name(#(#params),*) -> #status {
                __export({
                    #(#body)*
                    Ok(())
                })
            }
        }
    }

    /// The check of a function's completion, `pending`, which runs after its
    /// parameters' and before the call: a command's is optional.
    fn pending_completion(&mut self, function: &Function) -> TokenStream {
        let pending_type = self.krate("completion", "PendingCompletion");
        let constructor = if c_abi::completion_nullable(function) { quote!(optional) } else { quote!(new) };
        let comment = self.comment("SAFETY: the caller's contract.");
        quote! { #comment let pending = unsafe { #pending_type::#constructor(completion) }?; }
    }

    /// The statements that send the result of the work that `started`
    /// stands for to the caller's completion. A release retires the handle
    /// once it has started, and its table entry lives until the completion
    /// runs.
    fn forward(&mut self, function: &Function, started: &TokenStream) -> Result<Vec<TokenStream>, String> {
        let completion = self.krate_module("completion");
        let error = self.error();
        let sink = if c_abi::completion_nullable(function) {
            let pending_type = self.krate("completion", "PendingCompletion");
            quote!(pending.map(#pending_type::accept))
        } else {
            quote!(Some(pending.accept()))
        };
        // The value's items and the memory they point to, which the result
        // lends until the callback returns (`c_abi::completion_value`).
        let value = match &function.result {
            Some(TypeRef::Completion(Some(value))) => {
                let checked = match self.capacity(value, &quote!(value), false)? {
                    Some(check) => quote!(.and_then(|value| { #check Ok(value) })),
                    None => quote!(),
                };
                let form = c_abi::completion_value(self.model, value)?;
                let (constructor, item) = match (form.count, &**value) {
                    (c_abi::ValueCount::Optional, TypeRef::Optional(item)) => (quote!(optional), &**item),
                    (c_abi::ValueCount::List, TypeRef::List(item)) => (quote!(list), &**item),
                    (c_abi::ValueCount::List, TypeRef::Bytes) => (quote!(list), &TypeRef::Prim(Prim::U8)),
                    (_, item) => (quote!(one), item),
                };
                let encode = self.item_encoder(item, &function.id)?;
                if form.count == c_abi::ValueCount::One && encode.to_string() == quote!(|value, _| value).to_string() {
                    // A value that is its C item lends nothing else.
                    let plain = self.krate("completion", "Plain");
                    quote!(#checked .map(#plain))
                } else {
                    let lending = self.krate("completion", "Lending");
                    quote!(#checked .map(|value| #lending::#constructor(value, #encode)))
                }
            }
            _ => quote!(),
        };
        if function.role != Role::Release {
            return Ok(vec![quote! {
                #completion::forward(#started, #sink, |result| result.map_err(#error::from) #value);
            }]);
        }
        let Some(owner) = &function.owner else { return Err(format!("`{}`: a release has no owner", function.id)) };
        let owner = self.model.ty(owner)?;
        let ty = self.api(&owner.rust);
        let handles = self.krate_module("handles");
        let handle = format_ident!("{}", receiver(owner)?);
        let race = self.comment("A dispose on another thread may have retired the handle since.");
        let lives = self.comment("The entry lives until the completion runs.");
        let taken_after = |method: &&Function| method.owner.as_ref() == Some(&owner.id) && method.after_release;
        if self.model.api.functions.iter().any(|method| taken_after(&method)) {
            let pending = self.comment(
                "The handle names the object for the methods that take it after a release until the release completes.",
            );
            return Ok(vec![quote! {
                #pending
                #handles::begin_release::<#ty>(#handle)?;
                #completion::forward(#started, #sink, move |result| {
                    #race
                    drop(#handles::remove::<#ty>(#handle));
                    result.map_err(#error::from) #value
                });
            }]);
        }
        Ok(vec![quote! {
            #race
            let entry = #handles::remove::<#ty>(#handle).ok();
            #completion::forward(#started, #sink, move |result| {
                #lives
                drop(entry);
                result.map_err(#error::from) #value
            });
        }])
    }

    /// The body of a two-phase object's dispose, which retires the handle
    /// whether or not the object's dispose succeeds, and succeeds on a handle
    /// that was retired already. An object with methods that take it after a
    /// release keeps its handle for them until the teardown that its dispose
    /// returns the completion of ends, and leaves a handle whose release or
    /// dispose is pending to that teardown.
    fn dispose(&mut self, function: &Function) -> Result<Vec<TokenStream>, String> {
        let Some(owner) = &function.owner else { return Err(format!("`{}`: a dispose has no owner", function.id)) };
        let owner = self.model.ty(owner)?;
        let ty = self.api(&owner.rust);
        let handles = self.krate_module("handles");
        let handle = format_ident!("{}", receiver(owner)?);
        let method = format_ident!("{}", function.name);
        if function.result.is_some() {
            let error = self.error();
            let comment = self
                .comment("A handle whose release or dispose is pending, or that one retired, leaves nothing to do.");
            let pending = self.comment(
                "The handle names the object for the methods that take it after a release until the teardown ends.",
            );
            return Ok(vec![quote! {
                #comment
                if let Some(object) = #handles::begin_dispose::<#ty>(#handle)? {
                    #pending
                    match object.#method() {
                        Ok(ended) => ended.on_complete(move |_| drop(#handles::remove::<#ty>(#handle))),
                        Err(error) => {
                            drop(#handles::remove::<#ty>(#handle));
                            return Err(#error::from(error));
                        }
                    }
                }
            }]);
        }
        let comment = self.comment("A handle that a release or dispose retired already leaves nothing to do.");
        Ok(vec![quote! {
            #comment
            if let Some(object) = #handles::retire::<#ty>(#handle)? {
                object.#method()?;
            }
        }])
    }

    /// The checks of a function's output pointers, which run first, and the
    /// variable of its result with the statement that writes it.
    fn output(&mut self, function: &Function) -> Result<Output, String> {
        // A completion is checked with the parameters, as it comes after them.
        let Some(result) = function.result.as_ref().filter(|result| !matches!(result, TypeRef::Completion(_))) else {
            return Ok((Vec::new(), None));
        };
        let (value, optional) = match result {
            TypeRef::Optional(inner) => (&**inner, true),
            result => (result, false),
        };
        let contract = "SAFETY: the caller's contract.";
        if let TypeRef::String | TypeRef::Json = value {
            let json = matches!(value, TypeRef::Json);
            let word = if json { "json" } else { "text" };
            let out = format_ident!("out_{word}");
            let capacity = format_ident!("{word}_capacity");
            let length = format_ident!("out_{word}_length");
            let names = (out.to_string(), length.to_string());
            let (out_name, length_name) = (&names.0, &names.1);
            let buffer = self.krate_module("buffer");
            let result = format_ident!("{word}");
            // None is empty text.
            let text = match (json, optional) {
                (false, false) => quote!(&#result),
                (true, false) => quote!(&#result.0),
                (false, true) => quote!(#result.as_deref().unwrap_or_default()),
                (true, true) => quote!(#result.as_ref().map_or("", |json| json.0.as_str())),
            };
            let comment = self.comment(contract);
            return Ok((
                vec![quote!(#buffer::check_text_output(#out, #capacity, #length, (#out_name, #length_name))?;)],
                Some((
                    result,
                    quote! {
                        #comment
                        unsafe { #buffer::write_text(#text, #out, #capacity, #length, (#out_name, #length_name)) }?;
                    },
                )),
            ));
        }
        let word = c_abi::result_word(self.model, function)?;
        let out = format_ident!("{}", out(word));
        let out_name = out.to_string();
        let result = format_ident!("{word}");
        if let TypeRef::Started(_) = value {
            // The export writes the handle once the work has started.
            let handles = self.krate_module("handles");
            let comment = self.comment(contract);
            return Ok((vec![quote! { #comment let #out = unsafe { #handles::out_handle(#out, #out_name) }?; }], None));
        }
        if let TypeRef::List(item) = value {
            return self.list_output(function, item, (&out, &result));
        }
        if let TypeRef::Ref(id) = value
            && let TypeKind::Object { .. } = self.model.ty(id)?.kind
        {
            let handles = self.krate_module("handles");
            let comment = self.comment(contract);
            // None is the null handle.
            // The export reserved the handle before the call.
            let write = if optional {
                quote!(*#out = match #result { Some(object) => reservation.fill(object), None => #handles::NULL };)
            } else {
                quote!(*#out = reservation.fill(#result);)
            };
            return Ok((
                vec![quote! { #comment let #out = unsafe { #handles::out_handle(#out, #out_name) }?; }],
                Some((result, write)),
            ));
        }
        let sized = matches!(
            value,
            TypeRef::Ref(id) if matches!(
                self.model.ty(id)?.kind,
                TypeKind::Record { sized: true, .. } | TypeKind::Options { sized: true, .. } | TypeKind::Union { sized: true, .. }
            )
        );
        // An optional result's value is `value` inside its `Some`.
        let encoded = if optional { quote!(value) } else { quote!(#result) };
        let encoded = self.encode(value, &encoded, word)?;
        let mut checks = Vec::new();
        // A value that points to memory keeps it in the receiver's handle.
        let (lend, encoded) = if c_abi::lent_result(self.model, function) {
            (self.lent(function, &encoded)?, quote!(encoded))
        } else {
            (quote!(), encoded)
        };
        let write_value = if sized {
            let abi = self.krate_module("abi");
            let check = self.comment(contract);
            checks.push(quote! { #check unsafe { #abi::check_out_size(#out) }?; });
            let write = self.comment(contract);
            quote! { #lend #write unsafe { #abi::write_sized(#out, &#encoded) }?; }
        } else {
            let error = self.error();
            let must = format!("{out_name} must not be null");
            checks.push(quote! {
                if #out.is_null() {
                    return Err(#error::invalid_argument(#must));
                }
            });
            let write = self.comment(contract);
            quote! { #lend #write unsafe { #out.write(#encoded) }; }
        };
        if !optional {
            return Ok((checks, Some((result, write_value))));
        }
        let has = format_ident!("{}", mln_ffi_model::c::has(word));
        let error = self.error();
        let must = format!("{has} must not be null");
        checks.push(quote! {
            if #has.is_null() {
                return Err(#error::invalid_argument(#must));
            }
        });
        // Without a value, an output the caller sized keeps what it held, and
        // any other holds the type's none.
        let write_none = if sized {
            quote!()
        } else {
            let none = self.none(value, word)?;
            let comment = self.comment(contract);
            quote!(else { let none = #none; #comment unsafe { #out.write(none) }; })
        };
        let comment = self.comment(contract);
        Ok((
            checks,
            Some((
                result.clone(),
                quote! {
                    #comment
                    unsafe { #has.write(#result.is_some()) };
                    if let Some(value) = #result {
                        #write_value
                    } #write_none
                },
            )),
        ))
    }

    /// The statements that bind `encoded` to the C value of expression
    /// `encoded`, which copies what it points to into `memory`, and keep that
    /// memory through the receiver's lease in place of what the function's
    /// last result there lent.
    fn lent(&mut self, function: &Function, encoded: &TokenStream) -> Result<TokenStream, String> {
        if function.owner.is_none() {
            return Err(format!("`{}`: a free function has no receiver to lend memory from", function.id));
        }
        let lend = self.krate_module("lend");
        Ok(quote! {
            let (encoded, memory) = #lend::encode(|memory| #encoded);
            lease.lend(memory);
        })
    }

    /// The checks and write of a returned list of `item`: to the caller's
    /// array, as long as the parameter that `result_len` names, or as a view
    /// of items that the receiver lends.
    fn list_output(
        &mut self,
        function: &Function,
        item: &TypeRef,
        (out, result): (&syn::Ident, &syn::Ident),
    ) -> Result<Output, String> {
        let error = self.error();
        let out_name = out.to_string();
        let contract = "SAFETY: the caller's contract.";
        let Some(param) = &function.result_len else {
            let TypeRef::Ref(id) = item else {
                return Err(format!("`{}`: the C emitter doesn't return a list of {item:?} yet", function.id));
            };
            let def = self.model.ty(id)?;
            let view = def.c.list.as_deref().ok_or_else(|| format!("`{id}` has no C list view"))?;
            let view = self.c(view);
            let c_item = self.c(&def.c.name);
            let abi = self.krate_module("abi");
            let items = self.encode_list(item, &quote!(#result), &function.id)?;
            let encoded = quote! {
                {
                    let (items, count) = #items;
                    #view { size: 0, item_size: size_of::<#c_item>() as u32, items, count }
                }
            };
            let lend = self.lent(function, &encoded)?;
            let check = self.comment(contract);
            let write = self.comment(contract);
            return Ok((
                vec![quote! { #check unsafe { #abi::check_out_size(#out) }?; }],
                Some((result.clone(), quote! { #lend #write unsafe { #abi::write_sized(#out, &encoded) }?; })),
            ));
        };
        let count = function
            .params
            .iter()
            .find(|known| known.name == *param)
            .and_then(|param| param.c_count.as_deref())
            .ok_or_else(|| format!("`{}`: `{param}` has no C count", function.id))?;
        let must = format!("{out_name} must not be null when {count} is nonzero");
        let count = format_ident!("{count}");
        let encoded = self.encode_field(item, &quote!(value), &function.id)?;
        let mismatch = format!("{} returned {{}} values for {{}} {param}", function.c);
        let comment = self.comment(&format!("SAFETY: the caller's contract: `{out_name}` holds `{count}` items."));
        Ok((
            // An array of no items may be null, as an input array may.
            vec![quote! {
                if #out.is_null() && #count != 0 {
                    return Err(#error::invalid_argument(#must));
                }
            }],
            Some((
                result.clone(),
                quote! {
                    if #result.len() != #count {
                        return Err(#error::failed(format!(#mismatch, #result.len(), #count)));
                    }
                    for (index, value) in #result.into_iter().enumerate() {
                        #comment
                        unsafe { #out.add(index).write(#encoded) };
                    }
                },
            )),
        ))
    }

    /// The C value of `value`, an expression of the surface's `ty`, for the
    /// caller, named `name` in errors.
    fn encode(&mut self, ty: &TypeRef, value: &TokenStream, name: &str) -> Result<TokenStream, String> {
        match ty {
            TypeRef::Prim(_) => Ok(value.clone()),
            TypeRef::ErrorKind => {
                let status = self.krate_module("error");
                Ok(quote!(#status::status(#value)))
            }
            TypeRef::String => Ok(quote!(memory.text(&#value))),
            TypeRef::Json => Ok(quote!(memory.text(&#value.0))),
            TypeRef::NativePointer => Ok(quote!(#value.as_ptr())),
            TypeRef::NativeId(_) | TypeRef::WebObject => Ok(quote!(#value.get())),
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Enum { .. } => {
                    self.vocab("Enumeration");
                    Ok(quote!(#value.value()))
                }
                TypeKind::Flags { .. } => Ok(quote!(#value.bits())),
                TypeKind::Newtype { inner } => {
                    let inner = inner.clone();
                    self.encode(&inner, &quote!(#value.0), name)
                }
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                    self.request(Helper::Encode(id.clone()));
                    let encode = format_ident!("encode_{id}");
                    if c_abi::holds_memory(self.model, ty) {
                        Ok(quote!(#encode(#value, memory)))
                    } else {
                        Ok(quote!(#encode(#value)))
                    }
                }
                // Inside a value, which lends the handle with the rest of its
                // memory.
                TypeKind::Object { .. } => Ok(quote!(memory.handle(&#value))),
                _ => Err(format!("`{name}`: the C emitter doesn't encode a `{id}` yet")),
            },
            ty => Err(format!("`{name}`: the C emitter doesn't encode a {ty:?} yet")),
        }
    }

    /// The closure that encodes each item of a list of `item` into the
    /// memory it's given, for `Memory::list` and `Lending`, or the encoder
    /// itself when the closure would only call it.
    fn item_encoder(&mut self, item: &TypeRef, name: &str) -> Result<TokenStream, String> {
        let encoded = self.encode_field(item, &quote!(value), name)?;
        if let TypeRef::Ref(id) = item {
            let encode = format_ident!("encode_{id}");
            if encoded.to_string() == quote!(#encode(value, memory)).to_string() {
                return Ok(quote!(#encode));
            }
        }
        let memory = if c_abi::holds_memory(self.model, item) { quote!(memory) } else { quote!(_) };
        Ok(quote!(|value, #memory| #encoded))
    }

    /// The pointer and count of the list `values` of `item`, in `memory`.
    fn encode_list(&mut self, item: &TypeRef, values: &TokenStream, name: &str) -> Result<TokenStream, String> {
        if let TypeRef::Prim(_) = item {
            return Ok(quote!(memory.items(#values)));
        }
        let encode = self.item_encoder(item, name)?;
        Ok(quote!(memory.list(#values, #encode)))
    }

    /// The binding of a C parameter to the surface's value.
    fn param(&mut self, function: &Function, param: &Param) -> Result<Binding, String> {
        let ident = format_ident!("{}", param.name);
        if param.pass == Pass::Consumed {
            // [`Self::takes`] retired the handle already: the object, or the
            // first error.
            return Ok(Binding::bound(vec![quote!(let #ident = #ident?;)]));
        }
        if let TypeRef::Ref(id) = &param.ty {
            let def = self.model.ty(id)?;
            match &def.kind {
                TypeKind::Options { .. } => {
                    self.request(Helper::Options(id.clone()));
                    let read = format_ident!("read_{id}");
                    let comment = self.comment("SAFETY: the caller's contract.");
                    return Ok(Binding::bound(vec![quote! { #comment let #ident = unsafe { #read(#ident) }?; }]));
                }
                TypeKind::Union { .. } => {
                    let read = self.union_read(id)?;
                    let comment = self.comment("SAFETY: the caller's contract.");
                    return Ok(Binding::bound(vec![quote! { #comment let #ident = unsafe { #read(#ident) }?; }]));
                }
                TypeKind::Record { sized: true, .. } => {
                    let abi = self.krate_module("abi");
                    let comment = self.comment("SAFETY: the caller's contract.");
                    let mut statements = vec![quote! { #comment let #ident = unsafe { #abi::read_sized(#ident) }?; }];
                    let member = Member::named(&param.name, None, false);
                    let binding = self
                        .bind(&ident, &param.ty, None, &Source::Params, member, &param.name)
                        .map_err(|error| format!("`{}`: {error}", function.id))?;
                    statements.extend(binding.into_statements(&ident));
                    return Ok(Binding::bound(statements));
                }
                _ => {}
            }
        }
        if let TypeRef::Optional(inner) = &param.ty
            && !c_abi::holds_none(self.model, inner)?
        {
            return self
                .optional_param(&ident, inner, &param.name)
                .map_err(|error| format!("`{}`: {error}", function.id));
        }
        let member = Member::named(&param.name, param.c_count.as_deref(), param.pass == Pass::Lent);
        self.bind(&ident, &param.ty, None, &Source::Params, member, &param.name)
            .map_err(|error| format!("`{}`: {error}", function.id))
    }

    /// The statements that retire the handles that `function` takes, its
    /// receiver's and its consumed parameters', each as the result of its
    /// object. They come first, so that every handle is retired whatever the
    /// call returns, and then each binding unwraps its result
    /// (`Self::param`).
    fn takes(&mut self, function: &Function) -> Result<Vec<TokenStream>, String> {
        let mut takes = Vec::new();
        if function.consumes
            && let Some(owner) = &function.owner
        {
            let def = self.model.ty(owner)?;
            let ty = self.api(&def.rust);
            let handles = self.krate_module("handles");
            let handle = format_ident!("{}", receiver(def)?);
            takes.push(quote!(let #handle = #handles::take::<#ty>(#handle);));
        }
        for param in function.params.iter().filter(|param| param.pass == Pass::Consumed) {
            let var = format_ident!("{}", param.name);
            let (id, optional) = match &param.ty {
                TypeRef::Ref(id) => (id, false),
                TypeRef::Optional(inner) if let TypeRef::Ref(id) = &**inner => (id, true),
                _ => return Err(format!("`{}`: `{var}` is consumed, so it is an object", function.id)),
            };
            let def = self.model.ty(id)?;
            if !matches!(def.kind, TypeKind::Object { .. }) {
                return Err(format!("`{}`: `{var}` is consumed, so it is an object", function.id));
            }
            let ty = self.api(&def.rust);
            let handles = self.krate_module("handles");
            takes.push(if optional {
                quote!(let #var = (#var != #handles::NULL).then(|| #handles::take::<#ty>(#var)).transpose();)
            } else {
                quote!(let #var = #handles::take::<#ty>(#var);)
            });
        }
        if let Some(first) = takes.first_mut() {
            let comment = self.comment(
                "The call takes these handles: each is retired before anything can fail, whatever the call returns.",
            );
            *first = quote!(#comment #first);
        }
        Ok(takes)
    }

    /// The binding of an optional parameter `var` of `inner`, which C
    /// passes as a pointer to its value, null for none.
    fn optional_param(&mut self, var: &syn::Ident, inner: &TypeRef, name: &str) -> Result<Binding, String> {
        let contract = "SAFETY: the caller's contract.";
        let mut statements = Vec::new();
        if let TypeRef::Ref(id) = inner {
            match &self.model.ty(id)?.kind {
                TypeKind::Union { .. } => {
                    let read = self.union_read(id)?;
                    let comment = self.comment(contract);
                    statements.push(quote! { #comment Some(unsafe { #read(#var) }?) });
                }
                TypeKind::Record { sized: true, .. } => {
                    let abi = self.krate_module("abi");
                    let comment = self.comment(contract);
                    statements.push(quote! { #comment let #var = unsafe { #abi::read_sized(#var) }?; });
                }
                _ => {}
            }
        }
        if statements.is_empty() {
            let comment = self.comment("SAFETY: the caller's contract: a pointer that isn't null is readable.");
            statements.push(quote! { #comment let #var = unsafe { #var.read() }; });
        }
        if !matches!(inner, TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Union { .. })) {
            let member = Member::named(name, None, false);
            let binding = self.bind(var, inner, None, &Source::Params, member, name)?;
            statements.extend(binding.into_statements(var));
            statements.push(quote!(Some(#var)));
        }
        Ok(Binding::bound(vec![quote! {
            let #var = if #var.is_null() {
                None
            } else {
                #(#statements)*
            };
        }]))
    }

    /// How a C value of `ty`, which isn't a list or an option, decodes, named
    /// `name` in its errors.
    fn decode(&mut self, ty: &TypeRef, name: &str) -> Result<Decode, String> {
        match ty {
            TypeRef::Prim(_) => Ok(Decode::Same),
            TypeRef::String => Ok(Decode::Text { json: false }),
            TypeRef::Json => Ok(Decode::Text { json: true }),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } => {
                        let abi = self.krate_module("abi");
                        Ok(Decode::call(quote!(#abi::enumeration), vec![quote!(#name)], true))
                    }
                    TypeKind::Flags { .. } => {
                        let ty = self.api(&def.rust);
                        Ok(Decode::call(quote!(#ty::from_bits), vec![quote!(#name)], true))
                    }
                    TypeKind::Record { .. } => {
                        self.request(Helper::Decode(id.clone()));
                        let decode = format_ident!("decode_{id}");
                        let ty = TypeRef::Ref(id.clone());
                        Ok(Decode::Call {
                            path: quote!(#decode),
                            extra: Vec::new(),
                            fallible: self.fallible(&ty)?,
                            reads: self.reads(&ty)?,
                        })
                    }
                    TypeKind::Object { .. } => {
                        let ty = self.api(&def.rust);
                        let handles = self.krate_module("handles");
                        Ok(Decode::call(quote!(#handles::resolve::<#ty>), Vec::new(), true))
                    }
                    // A platform object's newtype checks that it names one.
                    TypeKind::Newtype { .. } if def.kind.is_platform_newtype() => {
                        self.request(Helper::Decode(id.clone()));
                        let decode = format_ident!("decode_{id}");
                        Ok(Decode::call(quote!(#decode), vec![quote!(#name)], true))
                    }
                    TypeKind::Newtype { .. } => {
                        let ty = self.api(&def.rust);
                        Ok(Decode::call(ty, Vec::new(), false))
                    }
                    _ => Err(format!("the C emitter doesn't decode a `{id}` here yet")),
                }
            }
            TypeRef::NativePointer => {
                let abi = self.krate_module("abi");
                Ok(Decode::call(quote!(#abi::native_pointer), vec![quote!(#name)], true))
            }
            TypeRef::NativeId(_) => {
                let abi = self.krate_module("abi");
                Ok(Decode::call(quote!(#abi::native_id), vec![quote!(#name)], true))
            }
            TypeRef::WebObject => {
                let abi = self.krate_module("abi");
                Ok(Decode::call(quote!(#abi::web_object), vec![quote!(#name)], true))
            }
            // The reader of a function's options keeps its wakes, which the
            // function accepts or revokes.
            TypeRef::Wake if self.reading_held => Ok(Decode::call(quote!(held.wake), Vec::new(), true)),
            TypeRef::Wake => Err("the C emitter reads a wake only in a function's options".to_owned()),
            ty => Err(format!("the C emitter doesn't decode a {ty:?} yet")),
        }
    }

    /// Whether decoding a C value of `ty` reads memory that it points to:
    /// the views of text and JSON, and the arrays of lists.
    fn reads(&self, ty: &TypeRef) -> Result<bool, String> {
        Ok(match ty {
            TypeRef::String | TypeRef::Json | TypeRef::List(_) | TypeRef::Bytes => true,
            TypeRef::Optional(inner) => self.reads(inner)?,
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Record { fields, .. } => {
                    let mut reads = false;
                    for field in fields {
                        reads |= self.reads(&field.ty)?;
                    }
                    reads
                }
                _ => false,
            },
            _ => false,
        })
    }

    /// Whether decoding a C value of `ty` can fail.
    fn fallible(&self, ty: &TypeRef) -> Result<bool, String> {
        Ok(match ty {
            TypeRef::Prim(_) => false,
            TypeRef::Optional(inner) => self.fallible(inner)?,
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Record { fields, .. } => {
                    // A mask can have unknown bits.
                    let mut fallible = self.model.ty(id)?.c.fields.is_some();
                    for field in fields {
                        fallible |= self.fallible(&field.ty)?;
                    }
                    fallible
                }
                kind @ TypeKind::Newtype { .. } => kind.is_platform_newtype(),
                _ => true,
            },
            _ => true,
        })
    }

    /// The binding of `var` to the surface's value of `ty`, from the C
    /// member or parameter `member` of `source`, named `name` in errors. An
    /// options struct's member with a bit has the bit's constant, `bit`.
    fn bind(
        &mut self,
        var: &syn::Ident,
        ty: &TypeRef,
        bit: Option<&TokenStream>,
        source: &Source,
        member: Member<'_>,
        name: &str,
    ) -> Result<Binding, String> {
        let Member { name: member, count, lent, stride, capacity } = member;
        let read = source.read(member);
        let unsafe_read = source.is_unsafe();
        let member_comment = if self.bit_set {
            "SAFETY: the caller's contract: a member whose bit is set is initialized."
        } else {
            "SAFETY: the caller's contract: a member without a bit is initialized."
        };
        match ty {
            TypeRef::Bytes => {
                let bytes = TypeRef::List(Box::new(TypeRef::Prim(Prim::U8)));
                self.bind(var, &bytes, bit, source, Member { name: member, count, lent, stride, capacity }, name)
            }
            TypeRef::List(item) => {
                let count_member = count.ok_or_else(|| format!("the list `{name}` has no C count"))?;
                let count = source.read(count_member);
                // `name` is the parameter's, or the struct's and its member's.
                let sibling = |member: &str| match name.rsplit_once('.') {
                    Some((owner, _)) => format!("{owner}.{member}"),
                    None => member.to_owned(),
                };
                let count_name = sibling(count_member);
                let item_var = format_ident!("item");
                if let Some(stride) = stride {
                    // Each item at the caller's stride, up to its own size.
                    let abi = self.krate_module("abi");
                    let stride_name = sibling(stride);
                    let stride = source.read(stride);
                    let comment = self.comment(if unsafe_read && self.bit_set {
                        "SAFETY: the caller's contract: a member whose bit is set is initialized, and its array valid."
                    } else if unsafe_read {
                        "SAFETY: the caller's contract: a member without a bit is initialized, and its array valid."
                    } else {
                        "SAFETY: the caller's array."
                    });
                    let item = self.bind(&item_var, item, None, &Source::Expr(quote!(item)), Member::NONE, name)?;
                    let statements = item.into_statements(&item_var);
                    return Ok(Binding::bound(vec![quote! {
                        let #var = {
                            #comment
                            let items = unsafe { #abi::read_strided(#read, #count, #stride, (#name, #count_name, #stride_name)) }?;
                            let mut list = Vec::with_capacity(items.len());
                            for item in items {
                                #(#statements)*
                                list.push(item);
                            }
                            list
                        };
                    }]));
                }
                let buffer = self.krate_module("buffer");
                let comment = self.comment(if unsafe_read && self.bit_set {
                    "SAFETY: the caller's contract: a member whose bit is set is initialized, and its array valid."
                } else if unsafe_read {
                    "SAFETY: the caller's contract: a member without a bit is initialized, and its array valid."
                } else {
                    "SAFETY: the caller's array."
                });
                let (read, check) = match capacity {
                    // The struct's own array, of which the count says how
                    // many items are set.
                    Some(capacity) => {
                        let Source::Value(_) = source else {
                            return Err(format!("`{name}`: the C emitter decodes an inline list only in a record"));
                        };
                        let constant =
                            self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?;
                        let len = self.c(&constant.c);
                        let error = self.error();
                        let message = format!("{count_name} is {{}}, more than {name}'s capacity, {}", constant.c);
                        (
                            quote!(#read.as_ptr()),
                            quote! {
                                if #count > #len as usize {
                                    return Err(#error::invalid_argument(format!(#message, #count)));
                                }
                            },
                        )
                    }
                    None => (read, quote!()),
                };
                let items = quote!(unsafe { #buffer::items(#read, #count, (#name, #count_name)) }?);
                if let TypeRef::Prim(_) = **item {
                    let items = if lent { items } else { quote!(#items.to_vec()) };
                    return Ok(Binding::bound(vec![quote! { #check #comment let #var = #items; }]));
                }
                let item = self.bind(&item_var, item, None, &Source::Expr(quote!(*item)), Member::NONE, name)?;
                let statements = item.into_statements(&item_var);
                Ok(Binding::bound(vec![quote! {
                    #check
                    let #var = {
                        #comment
                        let items = #items;
                        let mut list = Vec::with_capacity(items.len());
                        for item in items {
                            #(#statements)*
                            list.push(item);
                        }
                        list
                    };
                }]))
            }
            TypeRef::Optional(inner) => {
                // Nested options and lists decode in place, and only when
                // their bit is set.
                let in_place = match &**inner {
                    TypeRef::Ref(id) => matches!(self.model.ty(id)?.kind, TypeKind::Options { sized: false, .. }),
                    TypeRef::List(_) => true,
                    _ => false,
                };
                if let Some(bit) = bit.filter(|_| in_place && matches!(source, Source::Pointer(_))) {
                    let member = Member { name: member, count, lent, stride, capacity };
                    self.bit_set = true;
                    let binding = self.bind(var, inner, None, source, member, name);
                    self.bit_set = false;
                    let statements = binding?.into_statements(var);
                    return Ok(Binding::bound(vec![quote! {
                        let #var = if fields.has(#bit) {
                            #(#statements)*
                            Some(#var)
                        } else {
                            None
                        };
                    }]));
                }
                if let Some(bit) = bit {
                    let member_ident = format_ident!("{member}");
                    let mut statements = match source {
                        Source::Pointer(pointer) => {
                            let comment = self.comment(
                                "SAFETY: the caller's contract: a member with a bit is initialized when the bit is set.",
                            );
                            vec![
                                quote! { #comment let #var = unsafe { fields.read(#bit, &raw const (*#pointer).#member_ident) }; },
                            ]
                        }
                        Source::Value(value) => vec![quote! { let #var = fields.get(#bit, #value.#member_ident); }],
                        Source::Params | Source::Expr(_) => {
                            return Err(format!("`{name}` has a bit outside a struct"));
                        }
                    };
                    let value = match self.optional_decode(inner, name)? {
                        None => None,
                        Some(OptionalDecode::Map(map)) => Some(quote!(#var #map)),
                        Some(OptionalDecode::Union(read_union)) => {
                            let comment = self.comment(
                                "SAFETY: the caller's contract: the kind names the member of the data that is initialized, with views that are valid.",
                            );
                            statements.push(quote! {
                                let #var = match #var {
                                    Some(value) => {
                                        #comment
                                        Some(unsafe { #read_union(&raw const value) }?)
                                    }
                                    None => None,
                                };
                            });
                            None
                        }
                        Some(OptionalDecode::Text { json }) => {
                            let buffer = self.krate_module("buffer");
                            let comment = self.comment("SAFETY: the caller's view.");
                            let text = self.text_value(json, &quote!(unsafe { #buffer::text(view, #name) }?));
                            statements.push(quote! {
                                let #var = match #var {
                                    Some(view) => {
                                        #comment
                                        Some(#text)
                                    }
                                    None => None,
                                };
                            });
                            None
                        }
                    };
                    return Ok(Binding { statements, value });
                }
                // Without a bit, a value that holds none stands for none.
                match &**inner {
                    TypeRef::String | TypeRef::Json => {
                        let buffer = self.krate_module("buffer");
                        let comment = self.comment(if unsafe_read {
                            "SAFETY: the caller's contract: a member without a bit is initialized, and its view valid."
                        } else {
                            "SAFETY: the caller's view."
                        });
                        let text = self.text_value(matches!(**inner, TypeRef::Json), &quote!(#var));
                        Ok(Binding {
                            statements: vec![quote! { #comment let #var = unsafe { #buffer::text(#read, #name) }?; }],
                            value: Some(quote!((!#var.is_empty()).then(|| #text))),
                        })
                    }
                    // A function's options keep a registration's user data,
                    // which the function accepts or revokes.
                    TypeRef::Ref(id)
                        if self.reading_held && matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. }) =>
                    {
                        self.request(Helper::Registration(id.clone()));
                        let read_registration = format_ident!("read_{id}");
                        let mut statements = Vec::new();
                        let raw = self.raw(var, &read, unsafe_read, member_comment, &mut statements);
                        let comment =
                            self.comment("SAFETY: the caller's contract: a registration that isn't null is valid.");
                        statements.push(quote! {
                            let #var = if #raw.is_null() {
                                None
                            } else {
                                #comment
                                let (#var, registration) = unsafe { #read_registration(#raw) }?;
                                held.registration(registration);
                                Some(#var)
                            };
                        });
                        Ok(Binding::bound(statements))
                    }
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                        let def = self.model.ty(id)?;
                        let ty = self.api(&def.rust);
                        let handles = self.krate_module("handles");
                        let mut statements = Vec::new();
                        let raw = self.raw(var, &read, unsafe_read, member_comment, &mut statements);
                        statements.push(quote!(let #var = #handles::resolve_nullable::<#ty>(#raw)?;));
                        Ok(Binding::bound(statements))
                    }
                    // Null or 0 names no platform object.
                    TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject => {
                        let ty = self.vocab(match &**inner {
                            TypeRef::NativePointer => "NativePointer",
                            TypeRef::NativeId(_) => "NativeId",
                            _ => "WebObject",
                        });
                        let mut statements = Vec::new();
                        let raw = self.raw(var, &read, unsafe_read, member_comment, &mut statements);
                        Ok(Binding { statements, value: Some(quote!(#ty::new(#raw))) })
                    }
                    // A newtype of one holds none as the object does.
                    TypeRef::Ref(id) if self.model.ty(id)?.kind.is_platform_newtype() => {
                        let def = self.model.ty(id)?;
                        let TypeKind::Newtype { inner: platform } = &def.kind else {
                            return Err(format!("`{id}` is no newtype"));
                        };
                        let platform = self.vocab(match platform {
                            TypeRef::NativePointer => "NativePointer",
                            TypeRef::NativeId(_) => "NativeId",
                            _ => "WebObject",
                        });
                        let ty = self.api(&def.rust);
                        let mut statements = Vec::new();
                        let raw = self.raw(var, &read, unsafe_read, member_comment, &mut statements);
                        Ok(Binding { statements, value: Some(quote!(#platform::new(#raw).map(#ty))) })
                    }
                    other => Err(format!("`{name}`: an optional {other:?} without a bit has no C form")),
                }
            }
            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { sized: false, .. }) => {
                self.request(Helper::NestedOptions(id.clone()));
                let decode = format_ident!("decode_{id}");
                let pointer = match source {
                    Source::Pointer(pointer) => {
                        let member = format_ident!("{member}");
                        quote!(&raw const (*#pointer).#member)
                    }
                    Source::Value(value) => {
                        let member = format_ident!("{member}");
                        quote!(&raw const #value.#member)
                    }
                    // A union's payload, which its reader copied out.
                    Source::Expr(expr) => quote!(&raw const #expr),
                    Source::Params => return Err(format!("`{name}`: options outside a struct")),
                };
                let comment = self.comment("SAFETY: the caller's contract: the options' members are valid.");
                Ok(Binding::bound(vec![quote! { #comment let #var = unsafe { #decode(#pointer) }?; }]))
            }
            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Union { .. }) => {
                let read = self.union_read(id)?;
                let pointer = match source {
                    Source::Pointer(pointer) => {
                        let member = format_ident!("{member}");
                        quote!(&raw const (*#pointer).#member)
                    }
                    Source::Value(value) => {
                        let member = format_ident!("{member}");
                        quote!(&raw const #value.#member)
                    }
                    Source::Expr(expr) => quote!(&raw const #expr),
                    Source::Params => return Err(format!("`{name}`: a union outside a struct")),
                };
                let comment = self.comment(
                    "SAFETY: the caller's contract: the kind names the member of the data that is initialized, with views that are valid.",
                );
                Ok(Binding::bound(vec![quote! { #comment let #var = unsafe { #read(#pointer) }?; }]))
            }
            ty => match self.decode(ty, name)? {
                Decode::Text { json } => {
                    let buffer = self.krate_module("buffer");
                    let comment = self.comment(if unsafe_read {
                        "SAFETY: the caller's contract: a member without a bit is initialized, and its view valid."
                    } else {
                        "SAFETY: the caller's view."
                    });
                    let text = quote!(unsafe { #buffer::text(#read, #name) }?);
                    // Lent text is the caller's.
                    let text = if lent && !json { text } else { self.text_value(json, &text) };
                    Ok(Binding::bound(vec![quote! { #comment let #var = #text; }]))
                }
                Decode::Same => {
                    if unsafe_read {
                        let comment = self.comment(member_comment);
                        Ok(Binding::bound(vec![quote! { #comment let #var = unsafe { #read }; }]))
                    } else {
                        Ok(Binding { statements: Vec::new(), value: Some(read) })
                    }
                }
                Decode::Call { path, extra, fallible, reads } => {
                    let mut statements = Vec::new();
                    let raw = self.raw(var, &read, unsafe_read, member_comment, &mut statements);
                    let call = quote!(#path(#raw #(, #extra)*));
                    if reads {
                        let comment = self.comment("SAFETY: the caller's contract: its views and arrays are valid.");
                        let question = fallible.then(|| quote!(?));
                        statements.push(quote! { #comment let #var = unsafe { #call }#question; });
                        Ok(Binding::bound(statements))
                    } else if fallible {
                        statements.push(quote!(let #var = #call?;));
                        Ok(Binding::bound(statements))
                    } else {
                        Ok(Binding { statements, value: Some(call) })
                    }
                }
            },
        }
    }

    /// The expression that reads a C value: `read` itself when safe code
    /// reads it, and otherwise `var`, which a statement it adds binds.
    fn raw(
        &mut self,
        var: &syn::Ident,
        read: &TokenStream,
        unsafe_read: bool,
        comment: &str,
        statements: &mut Vec<TokenStream>,
    ) -> TokenStream {
        if unsafe_read {
            let comment = self.comment(comment);
            statements.push(quote! { #comment let #var = unsafe { #read }; });
            quote!(#var)
        } else {
            read.clone()
        }
    }

    /// The owned text or JSON of `text`, an expression of a `&str`.
    fn text_value(&mut self, json: bool, text: &TokenStream) -> TokenStream {
        if json {
            let json = self.vocab("Json");
            quote!(#json(#text.to_owned()))
        } else {
            quote!(#text.to_owned())
        }
    }

    /// How an optional value whose bit is set decodes: not at all, by
    /// mapping the option, or as text.
    fn optional_decode(&mut self, inner: &TypeRef, name: &str) -> Result<Option<OptionalDecode>, String> {
        if let TypeRef::Ref(id) = inner
            && let TypeKind::Union { .. } = self.model.ty(id)?.kind
        {
            return Ok(Some(OptionalDecode::Union(self.union_read(id)?)));
        }
        if let TypeRef::Ref(id) = inner
            && let TypeKind::Object { .. } = self.model.ty(id)?.kind
        {
            let def = self.model.ty(id)?;
            let ty = self.api(&def.rust);
            let handles = self.krate_module("handles");
            return Ok(Some(OptionalDecode::Map(
                quote!(.map(#handles::resolve_nullable::<#ty>).transpose()?.flatten()),
            )));
        }
        match self.decode(inner, name)? {
            Decode::Same => Ok(None),
            Decode::Call { reads: true, .. } => {
                Err(format!("`{name}`: the C emitter doesn't decode an optional value with views or arrays yet"))
            }
            Decode::Call { path, extra, fallible, reads: false } => {
                let map = if extra.is_empty() {
                    quote!(.map(#path))
                } else {
                    quote!(.map(|value| #path(value #(, #extra)*)))
                };
                Ok(Some(OptionalDecode::Map(if fallible { quote!(#map.transpose()?) } else { map })))
            }
            Decode::Text { json } => Ok(Some(OptionalDecode::Text { json })),
        }
    }

    /// The constant of the bits of options `def`'s mask that name a field.
    fn known_fields(&mut self, def: &TypeDef, fields: &[Field]) -> Result<syn::Ident, String> {
        let mask = def.c.fields.as_deref().ok_or_else(|| format!("`{}` has no C mask", def.id))?;
        let known = format_ident!("KNOWN_{}", upper(mask.strip_prefix("mln_").unwrap_or(mask)));
        if !self.known.contains_key(&known.to_string()) {
            let ty = self.c(mask);
            let mut bits = Vec::new();
            for field in fields.iter().filter(|field| field.bit.get().is_some()) {
                bits.push(self.c(field_bit(def, field)?));
            }
            let doc = doc_attrs(&format!("The bits of `{mask}` that name a field."));
            self.known.insert(known.to_string(), quote! { #doc const #known: #ty = #(#bits)|*; });
        }
        Ok(known)
    }

    /// The reader of a caller's options `id`, where null means the defaults,
    /// or for `nested` options, the decoder of the options in a caller's
    /// struct that a pointer points to.
    fn options_reader(&mut self, id: &str, nested: bool) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        let TypeKind::Options { fields, .. } = &def.kind else { return Err(format!("`{id}` is no options type")) };
        let c_name = def.c.name.as_str();
        let c_type = self.c(c_name);
        let rust_type = self.api(&def.rust);
        let error = self.error();
        let abi = self.krate_module("abi");
        let read = if nested { format_ident!("decode_{id}") } else { format_ident!("read_{id}") };
        let param = format_ident!("{}", receiver(def)?);
        let mut statements = Vec::new();
        let has_bits = fields.iter().any(|field| field.bit.get().is_some());
        if has_bits {
            let known = self.known_fields(def, fields)?;
            let fields_type = self.krate("abi", "Fields");
            let mask_name = format!("{c_name}.fields");
            let comment = self.comment("SAFETY: the caller's contract: `fields` is initialized.");
            statements.push(quote! {
                #comment
                let fields = #fields_type::new(unsafe { (*#param).fields }, #known, #mask_name)?;
            });
        }
        let source = Source::Pointer(param.clone());
        let mut values = Vec::new();
        let holds = !nested && self.holds_user_data(fields)?;
        self.reading_held = holds;
        for field in fields {
            let var = format_ident!("{}", field.name);
            let name = format!("{c_name}.{}", field.name);
            let bit = match field.bit.get() {
                Some(_) => Some(self.c(field_bit(def, field)?)),
                None => None,
            };
            let binding = self.bind(&var, &field.ty, bit.as_ref(), &source, Member::of(field), &name);
            let binding = binding.inspect_err(|_| self.reading_held = false)?;
            statements.extend(binding.statements.iter().cloned());
            values.push(binding.field(&var));
        }
        self.reading_held = false;
        if nested {
            let doc = doc_attrs(&format!(
                "Decodes the `{c_name}` in a caller's struct.\n\n# Safety\n\n`{param}` points to a readable `{c_name}`, whose members are valid for the header's use of them."
            ));
            return Ok(quote! {
                #doc
                unsafe fn #read(#param: *const #c_type) -> Result<#rust_type, #error> {
                    #(#statements)*
                    Ok(#rust_type { #(#values),* })
                }
            });
        }
        let doc = doc_attrs(&format!(
            "Reads a caller's `{c_name}`, where null means the defaults.\n\n# Safety\n\n`{param}` is null or points to a readable `{c_name}` of the size it declares, whose members are valid for the header's use of them."
        ));
        let read_comment = self.comment("SAFETY: the caller's contract.");
        let copy = format_ident!("copy");
        if holds {
            let held_type = self.krate("callback", "Held");
            let doc = doc_attrs(&format!(
                "Reads a caller's `{c_name}`, where null means the defaults, and the user data of the wakes and registrations it holds, which stays the caller's until the call that takes them accepts it.\n\n# Safety\n\n`{param}` is null or points to a readable `{c_name}` of the size it declares, whose members are valid for the header's use of them."
            ));
            return Ok(quote! {
                #doc
                unsafe fn #read(#param: *const #c_type) -> Result<(#rust_type, #held_type), #error> {
                    let mut held = #held_type::default();
                    if #param.is_null() {
                        return Ok((#rust_type::default(), held));
                    }
                    #read_comment
                    let #copy = unsafe { #abi::read_sized_uninit(#param) }?;
                    let #param = #copy.as_ptr();
                    #(#statements)*
                    Ok((#rust_type { #(#values),* }, held))
                }
            });
        }
        Ok(quote! {
            #doc
            unsafe fn #read(#param: *const #c_type) -> Result<#rust_type, #error> {
                if #param.is_null() {
                    return Ok(#rust_type::default());
                }
                #read_comment
                let #copy = unsafe { #abi::read_sized_uninit(#param) }?;
                let #param = #copy.as_ptr();
                #(#statements)*
                Ok(#rust_type { #(#values),* })
            }
        })
    }

    /// The decoder of a caller's record `id`, which returns a `Result` when
    /// a field can fail to decode.
    fn record_decoder(&mut self, id: &str) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        if let TypeKind::Newtype { inner } = &def.kind {
            return self.newtype_decoder(def, inner);
        }
        let TypeKind::Record { fields, .. } = &def.kind else { return Err(format!("`{id}` is no record")) };
        let c_name = def.c.name.as_str();
        let c_type = self.c(c_name);
        let rust_type = self.api(&def.rust);
        let decode = format_ident!("decode_{id}");
        let value = format_ident!("value");
        let source = Source::Value(value.clone());
        let mut statements = Vec::new();
        if def.c.fields.is_some() {
            let known = self.known_fields(def, fields)?;
            let fields_type = self.krate("abi", "Fields");
            let mask_name = format!("{c_name}.fields");
            statements.push(quote!(let fields = #fields_type::new(#value.fields, #known, #mask_name)?;));
        }
        let mut values = Vec::new();
        for field in fields {
            let var = format_ident!("{}", field.name);
            let bit = match field.bit.get() {
                Some(_) => Some(self.c(field_bit(def, field)?)),
                None => None,
            };
            let binding = self.bind(
                &var,
                &field.ty,
                bit.as_ref(),
                &source,
                Member::of(field),
                &format!("{c_name}.{}", field.name),
            )?;
            statements.extend(binding.statements.iter().cloned());
            values.push(binding.field(&var));
        }
        let ty = TypeRef::Ref(id.to_owned());
        let (doc, unsafety) = if self.reads(&ty)? {
            let doc = format!(
                "Decodes a caller's `{c_name}`.\n\n# Safety\n\nThe views and arrays of `value` are valid for the header's use of them."
            );
            (doc, quote!(unsafe))
        } else {
            (format!("Decodes a caller's `{c_name}`."), quote!())
        };
        let doc = doc_attrs(&doc);
        if self.fallible(&ty)? {
            let error = self.error();
            Ok(quote! {
                #doc
                #unsafety fn #decode(#value: #c_type) -> Result<#rust_type, #error> {
                    #(#statements)*
                    Ok(#rust_type { #(#values),* })
                }
            })
        } else {
            Ok(quote! {
                #doc
                #unsafety fn #decode(#value: #c_type) -> #rust_type {
                    #rust_type { #(#values),* }
                }
            })
        }
    }

    /// The decoder of a caller's newtype `def` of platform object `inner`,
    /// which checks that the value names an object, as the platform object
    /// itself does.
    fn newtype_decoder(&mut self, def: &TypeDef, inner: &TypeRef) -> Result<TokenStream, String> {
        let check = match inner {
            TypeRef::NativePointer => "native_pointer",
            TypeRef::NativeId(_) => "native_id",
            TypeRef::WebObject => "web_object",
            _ => return Err(format!("`{}` is no newtype of a platform object", def.id)),
        };
        let abi = self.krate_module("abi");
        let check = format_ident!("{check}");
        let c_type = self.c(&def.c.name);
        let rust_type = self.api(&def.rust);
        let error = self.error();
        let decode = format_ident!("decode_{}", def.id);
        let doc = doc_attrs(&format!("Decodes a caller's `{}`, which names an object.", def.c.name));
        Ok(quote! {
            #doc
            fn #decode(value: #c_type, name: &str) -> Result<#rust_type, #error> {
                #abi::#check(value, name).map(#rust_type)
            }
        })
    }

    /// The reader of a caller's union `id`: the variant that its kind names,
    /// from the member of its data that the kind selects.
    fn union_reader(&mut self, id: &str) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        let TypeKind::Union { variants, sized, .. } = &def.kind else { return Err(format!("`{id}` is no union")) };
        let c_name = def.c.name.as_str();
        let c_type = self.c(c_name);
        let rust_type = self.api(&def.rust);
        let error = self.error();
        let abi = self.krate_module("abi");
        let read = format_ident!("read_{id}");
        let param = format_ident!("{}", receiver(def)?);
        let data = format_ident!("data");
        let mut arms = Vec::new();
        for variant in variants {
            let constant = self.c(&variant.c);
            let member = member_ident(&variant.name);
            let rust_variant = format_ident!("{}", camel(&variant.name));
            let Some(payload) = &variant.payload else {
                arms.push(quote!(#constant => Ok(#rust_type::#rust_variant),));
                continue;
            };
            let binding = self.bind(
                &data,
                payload,
                None,
                &Source::Expr(quote!(#data)),
                Member::NONE,
                &format!("{c_name}.data.{}", variant.name),
            )?;
            let statements = binding.statements;
            let value = binding.value.unwrap_or_else(|| quote!(#data));
            let comment = self.comment("SAFETY: `kind` names the member of `data` that the caller initialized.");
            arms.push(quote! {
                #constant => {
                    #comment
                    let #data = unsafe { #param.data.#member };
                    #(#statements)*
                    Ok(#rust_type::#rust_variant(#value))
                }
            });
        }
        let kind_name = format!("{c_name}.kind");
        let doc = doc_attrs(&format!(
            "Reads a caller's `{c_name}`: the variant that its kind names.\n\n# Safety\n\n`{param}` is null or points to a readable `{c_name}` of the size it declares, whose kind names the member of its data that is initialized, with views and arrays that are valid for the header's use of them."
        ));
        let read_comment = self.comment("SAFETY: the caller's contract.");
        let copy = if *sized {
            quote! { #read_comment let #param = unsafe { #abi::read_sized(#param) }?; }
        } else {
            let must = format!("{param} must not be null");
            quote! {
                if #param.is_null() {
                    return Err(#error::invalid_argument(#must));
                }
                #read_comment
                let #param = unsafe { #param.read() };
            }
        };
        Ok(quote! {
            #doc
            pub(crate) unsafe fn #read(#param: *const #c_type) -> Result<#rust_type, #error> {
                #copy
                match #param.kind {
                    #(#arms)*
                    kind => Err(#abi::unknown(kind, #kind_name)),
                }
            }
        })
    }

    /// The encoder of union `id` for the caller: its kind, and the member of
    /// its data that the kind selects, which a variant without a payload
    /// leaves zero.
    fn union_encoder(&mut self, id: &str) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        let TypeKind::Union { sized, variants, .. } = &def.kind else { return Err(format!("`{id}` is no union")) };
        let c_name = def.c.name.as_str();
        let c_type = self.c(c_name);
        let rust_type = self.api(&def.rust);
        let encode = format_ident!("encode_{id}");
        let data_type = def.c.data.as_ref().map(|data| self.c(data));
        let size = if *sized { quote!(size: 0,) } else { quote!() };
        let mut arms = Vec::new();
        for variant in variants {
            let constant = self.c(&variant.c);
            let rust_variant = format_ident!("{}", camel(&variant.name));
            let what = format!("{id}.{}", variant.name);
            let data = match (&variant.payload, &data_type) {
                (Some(payload), Some(data_type)) => {
                    let member = member_ident(&variant.name);
                    let encoded = self.encode_field(payload, &quote!(payload), &what)?;
                    // The bytes past a smaller variant are zeros, not whatever
                    // the stack held.
                    let comment = self.comment("SAFETY: zero is a valid value of a header union.");
                    let zeroed = self.std("core::mem", "zeroed");
                    quote!(data: {
                        #comment
                        let mut data: #data_type = unsafe { #zeroed() };
                        data.#member = #encoded;
                        data
                    },)
                }
                (None, Some(_)) => {
                    let comment = self.comment("SAFETY: zero is a valid value of a header union.");
                    let zeroed = self.std("core::mem", "zeroed");
                    quote!(data: { #comment unsafe { #zeroed() } },)
                }
                (_, None) => quote!(),
            };
            let pattern = if variant.payload.is_some() {
                quote!(#rust_type::#rust_variant(payload))
            } else {
                quote!(#rust_type::#rust_variant)
            };
            arms.push(quote!(#pattern => #c_type { #size kind: #constant, #data },));
        }
        let lends = c_abi::holds_memory(self.model, &TypeRef::Ref(id.to_owned()));
        let mut doc = format!("Encodes a `{c_name}` for the caller");
        doc.push_str(if lends { ", copying what it points to into `memory`." } else { "." });
        if *sized {
            doc.push_str(" Its `size` stays the caller's, as `abi::write_sized` writes it.");
        }
        let doc = doc_attrs(&doc);
        let memory = if lends {
            let memory_type = self.krate("lend", "Memory");
            quote!(, memory: &mut #memory_type)
        } else {
            quote!()
        };
        Ok(quote! {
            #doc
            pub(crate) fn #encode(value: #rust_type #memory) -> #c_type {
                match value {
                    #(#arms)*
                }
            }
        })
    }

    /// The encoder of record or options `id` for the caller, whose mask sets
    /// the bit of each field that holds a value.
    fn record_encoder(&mut self, id: &str) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        let (TypeKind::Record { sized, fields } | TypeKind::Options { sized, fields }) = &def.kind else {
            return Err(format!("`{id}` is neither a record nor options"));
        };
        let c_name = def.c.name.as_str();
        let c_type = self.c(c_name);
        let rust_type = self.api(&def.rust);
        let encode = format_ident!("encode_{id}");
        let lends = c_abi::holds_memory(self.model, &TypeRef::Ref(id.to_owned()));
        // The statements that copy the record's lists into the memory before
        // the struct points to them. An encoder that lends memory takes the
        // record apart first, so that it owns the fields it only borrows.
        let mut statements = Vec::new();
        if lends {
            let names = fields.iter().map(|field| format_ident!("{}", field.name));
            statements.push(quote!(let #rust_type { #(#names),* } = value;));
        }
        let mut values = Vec::new();
        if *sized {
            values.push(quote!(size: 0));
        }
        let mut bits = Vec::new();
        for field in fields {
            let name = format_ident!("{}", field.name);
            let value = if lends { quote!(#name) } else { quote!(value.#name) };
            let what = format!("{}.{}", def.id, field.name);
            let (ty, optional) = match &field.ty {
                TypeRef::Optional(inner) => (&**inner, true),
                ty => (ty, false),
            };
            if optional && field.bit.get().is_some() {
                let bit = self.c(field_bit(def, field)?);
                bits.push(quote!(if #value.is_some() { #bit } else { 0 }));
            }
            let item = match ty {
                TypeRef::List(item) => Some(&**item),
                TypeRef::Bytes => Some(&TypeRef::Prim(Prim::U8)),
                _ => None,
            };
            if let Some(item) = item {
                // None is the empty list.
                let list = if optional { quote!(#value.unwrap_or_default()) } else { value.clone() };
                let count = Member::of(field).count.ok_or_else(|| format!("`{what}` has no C count"))?;
                let count = format_ident!("{count}");
                if let Some(capacity) = &field.capacity {
                    statements.extend(self.fixed_list(item, &list, (&name, &count), capacity, &what)?);
                } else {
                    let encoded = self.encode_list(item, &list, &what)?;
                    statements.push(quote!(let (#name, #count) = #encoded;));
                }
                values.push(quote!(#name));
                values.push(quote!(#count));
                if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    let stride = format_ident!("{stride}");
                    let c_item = c_abi::value(self.model, item, c_abi::Place::Field)?;
                    let c_item = self.ctype(&c_item);
                    values.push(quote!(#stride: size_of::<#c_item>() as u32));
                }
                continue;
            }
            let encoded = match (ty, optional) {
                // None is empty text.
                (TypeRef::String, true) => quote!(memory.optional_text(#value.as_deref())),
                (TypeRef::Json, true) => quote!(memory.optional_text(#value.as_ref().map(|json| json.0.as_str()))),
                (ty, true) => {
                    let item = self.encode_field(ty, &quote!(value), &what)?;
                    let none = self.none(ty, &what)?;
                    // A value that encodes as itself holds none as its
                    // type's default.
                    if item.to_string() == "value" {
                        quote!(#value.unwrap_or_default())
                    } else {
                        let (item, none) = (block(&item), block(&none));
                        quote!(if let Some(value) = #value #item else #none)
                    }
                }
                (ty, false) => self.encode_field(ty, &value, &what)?,
            };
            if encoded.to_string() == field.name {
                values.push(quote!(#name));
            } else {
                values.push(quote!(#name: #encoded));
            }
        }
        if def.c.fields.is_some() {
            let bits = if bits.is_empty() { vec![quote!(0)] } else { bits };
            values.insert(usize::from(*sized), quote!(fields: #(#bits)|*));
        }
        let mut doc = format!("Encodes a `{c_name}` for the caller");
        doc.push_str(if lends { ", copying what it points to into `memory`." } else { "." });
        if *sized {
            doc.push_str(" Its `size` stays the caller's, as `abi::write_sized` writes it.");
        }
        let doc = doc_attrs(&doc);
        let memory = if lends {
            let memory_type = self.krate("lend", "Memory");
            quote!(, memory: &mut #memory_type)
        } else {
            quote!()
        };
        Ok(quote! {
            #doc
            pub(crate) fn #encode(value: #rust_type #memory) -> #c_type {
                #(#statements)*
                #c_type { #(#values),* }
            }
        })
    }

    /// Whether options `fields` hold a wake or a registration, whose user
    /// data the function that takes them accepts or revokes.
    fn holds_user_data(&self, fields: &[Field]) -> Result<bool, String> {
        for field in fields {
            let registration = match &field.ty {
                TypeRef::Optional(inner) => match &**inner {
                    TypeRef::Ref(id) => matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. }),
                    _ => false,
                },
                _ => false,
            };
            if field.ty == TypeRef::Wake || registration {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a value of `ty` holds a list that C holds inline, which
    /// [`Self::capacity`] checks.
    fn holds_capacity(&self, ty: &TypeRef) -> Result<bool, String> {
        Ok(match ty {
            TypeRef::Optional(inner) | TypeRef::List(inner) => self.holds_capacity(inner)?,
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Record { fields, .. } => {
                    let mut holds = false;
                    for field in fields {
                        holds |= field.capacity.is_some() || self.holds_capacity(&field.ty)?;
                    }
                    holds
                }
                _ => false,
            },
            _ => false,
        })
    }

    /// The statement that fails when `value` of `ty` holds a list longer than
    /// the capacity that C holds it in, if it holds one: the surface keeps
    /// such lists within their capacities, and a C caller gets
    /// `ErrorKind::Failed` rather than a list cut short when it doesn't.
    /// `value` is a reference to the value when `lent` is set.
    fn capacity(&mut self, ty: &TypeRef, value: &TokenStream, lent: bool) -> Result<Option<TokenStream>, String> {
        if !self.holds_capacity(ty)? {
            return Ok(None);
        }
        let borrowed = if lent { value.clone() } else { quote!(&#value) };
        Ok(Some(match ty {
            TypeRef::Optional(inner) => {
                let check = self.capacity(inner, &quote!(value), true)?;
                quote!(if let Some(value) = #borrowed { #check })
            }
            TypeRef::List(item) => {
                let check = self.capacity(item, &quote!(value), true)?;
                quote!(for value in #borrowed { #check })
            }
            TypeRef::Ref(id) => {
                self.request(Helper::Capacity(id.clone()));
                let check = format_ident!("check_{id}");
                quote!(#check(#borrowed)?;)
            }
            _ => return Ok(None),
        }))
    }

    /// The check of record `id`'s lists that C holds inline, and those of
    /// the values it holds.
    fn capacity_check(&mut self, id: &str) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        let TypeKind::Record { fields, .. } = &def.kind else { return Err(format!("`{id}` is no record")) };
        let rust_type = self.api(&def.rust);
        let error = self.error();
        let check = format_ident!("check_{id}");
        let mut statements = Vec::new();
        for field in fields {
            let name = format_ident!("{}", field.name);
            if let Some(capacity) = &field.capacity {
                let constant = self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?;
                let len = self.c(&constant.c);
                let message =
                    format!("{}.{} holds {{}} items, more than its capacity, {}", def.c.name, field.name, constant.c);
                statements.push(quote! {
                    if value.#name.len() > #len as usize {
                        return Err(#error::failed(format!(#message, value.#name.len())));
                    }
                });
            }
            if let Some(nested) = self.capacity(&field.ty, &quote!(value.#name), false)? {
                statements.push(nested);
            }
        }
        let doc = doc_attrs(&format!(
            "Fails when a list of a `{}` that C holds inline is longer than its capacity, which the surface keeps it \
             within.",
            def.c.name
        ));
        Ok(quote! {
            #doc
            fn #check(value: &#rust_type) -> Result<(), #error> {
                #(#statements)*
                Ok(())
            }
        })
    }

    /// The statements that copy list `values` of `item` into the array
    /// `name` of `capacity` items, and set its count: the surface keeps the
    /// list within the capacity, which the exports check as they return it
    /// ([`Self::capacity`]), and a callback's argument that isn't passes as
    /// much of it as fits.
    fn fixed_list(
        &mut self,
        item: &TypeRef,
        values: &TokenStream,
        (name, count): (&syn::Ident, &syn::Ident),
        capacity: &str,
        what: &str,
    ) -> Result<Vec<TokenStream>, String> {
        let len = self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?.c.clone();
        let len = self.c(&len);
        let empty = self.none(item, what)?;
        let encoded = self.encode_field(item, &quote!(value), what)?;
        // A block, as the list it reads can have the array's name.
        Ok(vec![quote! {
            let (#name, #count) = {
                let mut items = [#empty; #len as usize];
                let mut count = 0;
                for (slot, value) in items.iter_mut().zip(#values) {
                    *slot = #encoded;
                    count += 1;
                }
                (items, count)
            };
        }])
    }

    /// The C value of a record's field `value` of `ty`. A sized record,
    /// options or union in a field declares its whole size.
    fn encode_field(&mut self, ty: &TypeRef, value: &TokenStream, name: &str) -> Result<TokenStream, String> {
        if let TypeRef::Ref(id) = ty
            && let TypeKind::Record { sized: true, .. }
            | TypeKind::Options { sized: true, .. }
            | TypeKind::Union { sized: true, .. } = self.model.ty(id)?.kind
        {
            let encoded = self.encode(ty, value, name)?;
            let c_type = self.c(&self.model.ty(id)?.c.name);
            return Ok(quote! {
                {
                    let mut encoded = #encoded;
                    encoded.size = size_of::<#c_type>() as u32;
                    encoded
                }
            });
        }
        self.encode(ty, value, name)
    }

    /// The C value of a field of `ty` that holds none, which its bit leaves
    /// out or its value says.
    fn none(&mut self, ty: &TypeRef, name: &str) -> Result<TokenStream, String> {
        match ty {
            TypeRef::Prim(Prim::Bool) => Ok(quote!(false)),
            TypeRef::Prim(Prim::F32 | Prim::F64) => Ok(quote!(0.0)),
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::WebObject => Ok(quote!(0)),
            TypeRef::NativePointer => {
                let null_mut = self.std("core::ptr", "null_mut");
                Ok(quote!(#null_mut()))
            }
            TypeRef::ErrorKind => Ok(self.c("MLN_STATUS_OK")),
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Enum { .. } | TypeKind::Flags { .. } => Ok(quote!(0)),
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                    let comment = self.comment("SAFETY: zero is a valid value of a header struct.");
                    let zeroed = self.std("core::mem", "zeroed");
                    Ok(quote!({ #comment unsafe { #zeroed() } }))
                }
                TypeKind::Object { .. } => {
                    let handles = self.krate_module("handles");
                    Ok(quote!(#handles::NULL))
                }
                TypeKind::Newtype { inner } => {
                    let inner = inner.clone();
                    self.none(&inner, name)
                }
                _ => Err(format!("`{name}`: the C emitter doesn't encode an optional `{id}` yet")),
            },
            ty => Err(format!("`{name}`: the C emitter doesn't encode an optional {ty:?} yet")),
        }
    }

    /// The release of single-phase object `owner`, which retires its handle.
    fn release(&mut self, def: &TypeDef) -> Result<TokenStream, String> {
        let ty = self.api(&def.rust);
        let signature = c_abi::single_phase_release(def)?;
        let mut params = Vec::new();
        for member in &signature.params {
            let ident = format_ident!("{}", member.name);
            let ty = self.ctype(&member.ty);
            params.push(quote!(#ident: #ty));
        }
        let name = def.c.release.as_deref().ok_or_else(|| format!("`{}` has no C release", def.id))?;
        let name = format_ident!("{name}");
        let handle = format_ident!("{}", receiver(def)?);
        let handles = self.krate_module("handles");
        let catch_and_log = self.krate("export", "catch_and_log");
        let body = def.doc.sections.release.clone().unwrap_or_default();
        let doc = doc_attrs(&self.doc_text(&Doc {
            summary: format!("Releases a `{}`.", def.c.name),
            body,
            ..Doc::default()
        }));
        Ok(quote! {
            #doc
            #[unsafe(no_mangle)]
            pub(crate) extern "C" fn #name(#(#params),*) {
                #catch_and_log(|| drop(#handles::remove::<#ty>(#handle)));
            }
        })
    }

    /// The reader of registration `id`, and the struct that its callback
    /// becomes.
    fn registration(&mut self, id: &str) -> Result<TokenStream, String> {
        let def = self.model.ty(id)?;
        let TypeKind::Registration { callback: callback_id, optional_callback, fields, .. } = &def.kind else {
            return Err(format!("`{id}` is no registration"));
        };
        let callback_def = self.model.ty(callback_id)?;
        let TypeKind::Callback { method, params, reentrant, synchronous, rules, .. } = &callback_def.kind else {
            return Err(format!("`{id}` registers `{callback_id}`, which is no callback"));
        };
        let c_callback = callback_struct(callback_def);
        let host = self.callback(callback_def, method, params, *reentrant)?;
        let push = self.response_function(callback_def)?;

        let c_name = def.c.name.as_str();
        let c_type = self.c(c_name);
        let rust_type = self.api(&def.rust);
        let read = format_ident!("read_{id}");
        let label = words(id);
        let error = self.error();
        let abi = self.krate_module("abi");
        let registration_type = self.krate("callback", "Registration");
        let param = format_ident!("{}", receiver(def)?);
        let callback = format_ident!("{REGISTRATION_CALLBACK}");
        let callback_trait = self.api(&callback_def.rust);
        let source = Source::Value(param.clone());
        let mut checks = Vec::new();
        let mut values = Vec::new();
        for field in fields {
            let var = format_ident!("{}", field.name);
            let binding =
                self.bind(&var, &field.ty, None, &source, Member::of(field), &format!("{c_name}.{}", field.name))?;
            checks.extend(binding.statements.iter().cloned());
            values.push(binding.field(&var));
        }
        let arc = self.std("std::sync", "Arc");
        let shared = quote!(#arc::clone(&registration));
        let registration = if *reentrant { quote!(registration: #shared) } else { quote!(registration: Some(#shared)) };
        let doc = doc_attrs(&format!(
            "Reads a caller's `{c_name}`, and the registration of its user data, which stays the caller's until the call that takes it accepts it.\n\n# Safety\n\n`{param}` is null or points to a readable `{c_name}` of the size it declares."
        ));
        let read_comment = self.comment("SAFETY: the caller's contract.");
        // A synchronous callback runs on the library's thread: its
        // registration has no queue.
        let queue = if *synchronous {
            let handles = self.krate_module("handles");
            quote!(#handles::NULL)
        } else {
            quote!(#param.queue)
        };
        let host_callback = quote!(Box::new(#c_callback { callback, #registration }));
        let (require_callback, take_callback) = if let Some(rules_id) = rules {
            // A host that leaves the callback null gives the rules, which the
            // surface implements the callback for.
            let rules_def = self.model.ty(rules_id)?;
            let rules_type = self.api(&rules_def.rust);
            let mut rule_checks = Vec::new();
            let mut rule_values = Vec::new();
            for field in c_abi::rules_fields(self.model, callback_id)? {
                let var = format_ident!("{}", field.name);
                let binding =
                    self.bind(&var, &field.ty, None, &source, Member::of(&field), &format!("{c_name}.{}", field.name))?;
                rule_checks.extend(binding.statements.iter().cloned());
                rule_values.push(binding.field(&var));
            }
            let carries = format!("{label} without a callback carries no user data");
            let take = quote! {
                let #callback: Box<dyn #callback_trait> = if let Some(callback) = #param.#callback {
                    #host_callback
                } else {
                    if !#param.user_data.is_null() || #param.release_user_data.is_some() {
                        return Err(#error::invalid_argument(#carries));
                    }
                    #(#rule_checks)*
                    Box::new(#rules_type { #(#rule_values),* })
                };
            };
            (TokenStream::new(), take)
        } else if *optional_callback {
            let (carries, queued) = if *synchronous {
                (format!("{label} without a callback carries no user data"), quote!())
            } else {
                let handles = self.krate_module("handles");
                (
                    format!("{label} without a callback carries no user data or queue"),
                    quote!(|| #param.queue != #handles::NULL),
                )
            };
            let take = quote! {
                let #callback: Option<Box<dyn #callback_trait>> = if let Some(callback) = #param.#callback {
                    Some(#host_callback)
                } else {
                    if !#param.user_data.is_null() || #param.release_user_data.is_some() #queued {
                        return Err(#error::invalid_argument(#carries));
                    }
                    None
                };
            };
            (TokenStream::new(), take)
        } else {
            let requires = format!("{label} requires a callback");
            let require = quote! {
                let Some(callback) = #param.#callback else {
                    return Err(#error::invalid_argument(#requires));
                };
            };
            (require, quote!(let #callback = #host_callback;))
        };
        Ok(quote! {
            #host

            #push

            #doc
            unsafe fn #read(#param: *const #c_type) -> Result<(#rust_type, #arc<#registration_type>), #error> {
                #read_comment
                let #param = unsafe { #abi::read_sized(#param) }?;
                #require_callback
                #(#checks)*
                let registration = #arc::new(#registration_type::new(#param.user_data, #param.release_user_data, #queue)?);
                #take_callback
                let #param = #rust_type {
                    #callback,
                    #(#values),*
                };
                Ok((#param, registration))
            }
        })
    }

    /// The function that answers synchronous callback `def` through its
    /// `out_response`, when it has one: nothing otherwise.
    fn response_function(&mut self, def: &TypeDef) -> Result<TokenStream, String> {
        if c_abi::callback_out(self.model, def)?.is_none_or(|out| out.name != "out_response") {
            return Ok(TokenStream::new());
        }
        let TypeKind::Callback { returns: Some(returns), .. } = &def.kind else {
            return Ok(TokenStream::new());
        };
        let TypeRef::List(item) = returns else { return self.response_set(def, returns) };
        let (name, signature, _) = c_abi::response_function(self.model, def)?;
        let TypeRef::Ref(item_id) = &**item else { return Err(format!("`{}` answers with no records", def.id)) };
        let item_def = self.model.ty(item_id)?;
        let TypeKind::Record { sized, .. } = item_def.kind else {
            return Err(format!("`{}` answers with no records", def.id));
        };
        let mut params = Vec::new();
        for member in &signature.params {
            let ident = format_ident!("{}", member.name);
            let ty = self.ctype(&member.ty);
            params.push(quote!(#ident: #ty));
        }
        let error = self.error();
        let item_ident = format_ident!("item");
        let read_comment = self.comment("SAFETY: the caller's contract.");
        let read = if sized {
            let abi = self.krate_module("abi");
            quote! { #read_comment let item = unsafe { #abi::read_sized(item) }?; }
        } else {
            quote! {
                if item.is_null() {
                    return Err(#error::invalid_argument("item must not be null"));
                }
                #read_comment
                let item = unsafe { item.read() };
            }
        };
        let member = Member::named("item", None, false);
        let binding = self.bind(&item_ident, item, None, &Source::Params, member, "item")?;
        let decode = binding.into_statements(&item_ident);
        let answer = self.krate("callback", "Answer");
        let status = self.c("mln_status");
        let ident = format_ident!("{name}");
        let doc = doc_attrs(&format!(
            "Adds a copy of `item` to the answer of the `{}` that received `out_response`.\n\n# Safety\n\n`response`, `item` and `out_diagnostic` are null or valid for the header's use of them.",
            def.c.name
        ));
        Ok(quote! {
            #doc
            #[unsafe(no_mangle)]
            pub(crate) unsafe extern "C" fn #ident(#(#params),*) -> #status {
                __export({
                    if response.is_null() {
                        return Err(#error::invalid_argument("response must not be null"));
                    }
                    #read
                    #(#decode)*
                    #answer::push(response.cast(), item)
                })
            }
        })
    }

    /// The export that sets the answer of synchronous callback `def`, whose
    /// result `returns` holds memory, from a copy of the caller's value.
    fn response_set(&mut self, def: &TypeDef, returns: &TypeRef) -> Result<TokenStream, String> {
        let (name, signature, _) = c_abi::response_function(self.model, def)?;
        let mut params = Vec::new();
        for member in &signature.params {
            let ident = format_ident!("{}", member.name);
            let ty = self.ctype(&member.ty);
            params.push(quote!(#ident: #ty));
        }
        let error = self.error();
        let value = format_ident!("value");
        let binding =
            self.bind(&value, returns, None, &Source::Params, Member::named("value", None, false), "value")?;
        let decode = binding.into_statements(&value);
        let answer = self.krate("callback", "Answer");
        let rust_type = self.rust_type(returns)?;
        let status = self.c("mln_status");
        let ident = format_ident!("{name}");
        let doc = doc_attrs(&format!(
            "Answers the `{}` that received `out_response` with a copy of `value`.\n\n# Safety\n\n`response`, `value` and `out_diagnostic` are null or valid for the header's use of them.",
            def.c.name
        ));
        Ok(quote! {
            #doc
            #[unsafe(no_mangle)]
            pub(crate) unsafe extern "C" fn #ident(#(#params),*) -> #status {
                __export({
                    if response.is_null() {
                        return Err(#error::invalid_argument("response must not be null"));
                    }
                    #(#decode)*
                    #answer::<#rust_type>::set(response.cast(), value)
                })
            }
        })
    }

    /// The struct that holds a host's callback and registration, and
    /// implements the surface's callback trait.
    fn callback(
        &mut self,
        def: &TypeDef,
        method: &str,
        params: &[Param],
        reentrant: bool,
    ) -> Result<TokenStream, String> {
        let c_name = def.c.name.as_str();
        let ident = callback_struct(def);
        let trait_path = self.api(&def.rust);
        let method = format_ident!("{method}");
        let TypeKind::Callback { returns, synchronous, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let mut c_params = c_abi::callback_params(self.model, params)?;
        let out = c_abi::callback_out(self.model, def)?;
        c_params.extend(out.clone());
        let fn_params: Vec<TokenStream> = c_params.iter().map(|param| self.ctype(&param.ty)).collect();
        let registration_type = self.krate("callback", "Registration");
        let mut rust_params = Vec::new();
        let mut converts = Vec::new();
        let mut arguments = Vec::new();
        let arc = self.std("std::sync", "Arc");
        let (result_type, absent) = match returns {
            Some(returns) => {
                let ty = self.rust_type(returns)?;
                let default = self.default_answer(returns)?;
                (quote!(-> #ty), quote!(return #default))
            }
            None => (quote!(), quote!(return)),
        };
        let mut checks = Vec::new();
        for param in params {
            let name = format_ident!("{}", param.name);
            if let Some(check) = self.capacity(&param.ty, &quote!(#name), param.pass == Pass::Lent)? {
                checks.push(check);
            }
        }
        if !checks.is_empty() {
            let error = self.error();
            let fits = self.krate_module("callback");
            converts.push(quote! {
                let checked = (|| -> Result<(), #error> {
                    #(#checks)*
                    Ok(())
                })();
                if !#fits::fits(checked) {
                    #absent;
                }
            });
        }
        for param in params {
            let name = format_ident!("{}", param.name);
            let (ty, convert, argument) = self.callback_param(&def.id, param)?;
            rust_params.push(quote!(#name: #ty));
            converts.extend(convert);
            arguments.push(argument);
        }
        let (registration_field, registration, forbid, drop_impl) = if reentrant {
            (
                quote!(registration: #arc<#registration_type>),
                quote!(let registration = &self.registration;),
                quote!(),
                quote!(),
            )
        } else {
            let forbid_reentry = self.krate("export", "ForbidReentry");
            let reentry = self.krate("export", "REENTRY");
            let comment = self.comment("The release of the host's user data can't call the library either.");
            (
                quote!(registration: Option<#arc<#registration_type>>),
                quote!(let Some(registration) = &self.registration else { #absent };),
                quote!(let _forbid = #forbid_reentry::enter(#reentry);),
                quote! {
                    impl Drop for #ident {
                        fn drop(&mut self) {
                            #comment
                            let _forbid = #forbid_reentry::enter(#reentry);
                            drop(self.registration.take());
                        }
                    }
                },
            )
        };
        let gives = params.iter().any(|param| {
            param.pass == Pass::Owned
                && matches!(&param.ty, TypeRef::Ref(id)
                    if self.model.ty(id).is_ok_and(|def| matches!(def.kind, TypeKind::Object { .. })))
        });
        if *synchronous {
            return self.synchronous_callback(&SynchronousCallback {
                def,
                ident: &ident,
                trait_path: &trait_path,
                method: &method,
                fn_params: &fn_params,
                rust_params: &rust_params,
                result_type: &result_type,
                registration_field: &registration_field,
                registration: &registration,
                forbid: &forbid,
                drop_impl: &drop_impl,
                converts: &converts,
                arguments: &arguments,
                gives,
                out: out.as_ref(),
            });
        }
        let doc = doc_attrs(&format!("A host's `{c_name}`, with its user data and queue."));
        let refused = if gives {
            self.comment(
                "A call that the registration's released queue refuses, or that a released queue drops, never runs, \
                 and drops the objects it would give.",
            )
        } else {
            self.comment("A call that the registration's released queue refuses is dropped.")
        };
        let safety =
            self.comment("SAFETY: the host's callback, with its user data, and arguments that live until it returns.");
        let deliver = quote! {
            registration.deliver(move |user_data| {
                #safety
                unsafe { callback(user_data.get(), #(#arguments),*); }
            })
        };
        let deliver = quote!(let _ = #deliver;);
        Ok(quote! {
            #doc
            struct #ident {
                callback: unsafe extern "C" fn(#(#fn_params),*),
                #registration_field,
            }

            impl #trait_path for #ident {
                fn #method(&self, #(#rust_params),*) {
                    #forbid
                    #registration
                    let callback = self.callback;
                    #(#converts)*
                    #refused
                    #deliver
                }
            }

            #drop_impl
        })
    }

    /// The struct of a host's synchronous callback, which calls the host on
    /// the library's thread and waits for its answer: the default when the
    /// host fails or the call can't run.
    fn synchronous_callback(&mut self, parts: &SynchronousCallback<'_>) -> Result<TokenStream, String> {
        let SynchronousCallback {
            def,
            ident,
            trait_path,
            method,
            fn_params,
            rust_params,
            result_type,
            registration_field,
            registration,
            forbid,
            drop_impl,
            converts,
            arguments,
            gives,
            out,
        } = *parts;
        let TypeKind::Callback { returns, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let status = self.c("mln_status");
        let absent = if let Some(returns) = returns {
            let default = self.default_answer(returns)?;
            quote!(return #default)
        } else {
            quote!(return)
        };
        let mut arguments = arguments.to_vec();
        let (prepare, answer) = match (returns, out) {
            (Some(TypeRef::List(item)), Some(_)) => {
                let item_type = self.rust_type(item)?;
                let answer_type = self.krate("callback", "Answer");
                let response_type = self.c(&c_abi::response(def));
                arguments.push(quote!(response));
                let comment = self.comment("The response is the answer's id, which no host reads through.");
                (
                    quote! {
                        let answer = #answer_type::<#item_type>::start();
                        #comment
                        let response = answer.context().cast::<#response_type>();
                    },
                    quote!(answer.finish()),
                )
            }
            // The answer that the host sets, or the default.
            (Some(returns), Some(out)) if out.name == "out_response" => {
                let answer_type = self.krate("callback", "Answer");
                let rust_type = self.rust_type(returns)?;
                let response_type = self.c(&c_abi::response(def));
                arguments.push(quote!(response));
                let comment = self.comment("The response is the answer's id, which no host reads through.");
                (
                    quote! {
                        let answer = #answer_type::<#rust_type>::start();
                        #comment
                        let response = answer.context().cast::<#response_type>();
                    },
                    quote!(answer.finish().pop().unwrap_or_default()),
                )
            }
            (Some(returns), Some(_)) => {
                let result = format_ident!("result");
                let none = self.none(returns, &def.id)?;
                arguments.push(quote!(&raw mut result));
                let member = Member::named("result", None, false);
                let fallible = self.fallible(returns)?;
                let binding = self.bind(&result, returns, None, &Source::Params, member, "out_result")?;
                let statements = binding.into_statements(&result);
                let answer = if fallible {
                    let error = self.error();
                    let ty = self.rust_type(returns)?;
                    let comment = self.comment("A result that doesn't decode is the default answer.");
                    quote! {
                        #comment
                        let decode = || -> Result<#ty, #error> {
                            #(#statements)*
                            Ok(#result)
                        };
                        decode().unwrap_or_default()
                    }
                } else {
                    quote! { #(#statements)* #result }
                };
                (quote!(let mut result = #none;), answer)
            }
            _ => (quote!(), quote!()),
        };
        let returns_status = c_abi::callback_returns_status(def);
        let check = if returns.is_some() {
            let ok = self.c("MLN_STATUS_OK");
            let comment = self.comment(if gives {
                "A call that fails, or that doesn't run once the process is exiting, has the default answer, and one \
                 that doesn't run drops the objects it would give."
            } else {
                "A call that fails, or that doesn't run once the process is exiting, has the default answer."
            });
            quote! {
                #comment
                if status != Some(#ok) {
                    #absent;
                }
            }
        } else {
            // A call that doesn't run once the process is exiting does
            // nothing.
            quote!(let _ = status;)
        };
        let returned = if returns_status { quote!(-> #status) } else { quote!() };
        let safety =
            self.comment("SAFETY: the host's callback, with its user data, and arguments that live until it returns.");
        let doc = doc_attrs(&format!("A host's `{}`, with its user data.", def.c.name));
        Ok(quote! {
            #doc
            struct #ident {
                callback: unsafe extern "C" fn(#(#fn_params),*) #returned,
                #registration_field,
            }

            impl #trait_path for #ident {
                fn #method(&self, #(#rust_params),*) #result_type {
                    #forbid
                    #registration
                    let callback = self.callback;
                    #(#converts)*
                    #prepare
                    let status = registration.call(|user_data| {
                        #safety
                        unsafe { callback(user_data.get(), #(#arguments),*) }
                    });
                    #check
                    #answer
                }
            }

            #drop_impl
        })
    }

    /// The answer that a synchronous callback's result of `ty` defaults to.
    fn default_answer(&mut self, ty: &TypeRef) -> Result<TokenStream, String> {
        Ok(match ty {
            TypeRef::Prim(Prim::Bool) => quote!(false),
            TypeRef::Prim(Prim::F32 | Prim::F64) => quote!(0.0),
            TypeRef::Prim(_) => quote!(0),
            TypeRef::List(_) => quote!(Vec::new()),
            ty => {
                let ty = self.rust_type(ty)?;
                quote!(<#ty>::default())
            }
        })
    }

    /// The surface's Rust type of a value of `ty` that a callback returns.
    fn rust_type(&mut self, ty: &TypeRef) -> Result<TokenStream, String> {
        match ty {
            TypeRef::Prim(prim) => Ok(c_abi::scalar(*prim).rust()),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                Ok(self.api(&def.rust))
            }
            TypeRef::List(item) => {
                let item = self.rust_type(item)?;
                Ok(quote!(Vec<#item>))
            }
            TypeRef::Optional(inner) => {
                let inner = self.rust_type(inner)?;
                Ok(quote!(Option<#inner>))
            }
            TypeRef::String => Ok(quote!(String)),
            TypeRef::Json => Ok(self.vocab("Json")),
            TypeRef::Bytes => Ok(quote!(Vec<u8>)),
            ty => Err(format!("the C emitter doesn't return a {ty:?} from a callback yet")),
        }
    }

    /// A callback parameter's Rust type, the statement that converts it to
    /// its C value, and the argument that passes that value.
    fn callback_param(
        &mut self,
        callback: &str,
        param: &Param,
    ) -> Result<(TokenStream, Option<TokenStream>, TokenStream), String> {
        let name = format_ident!("{}", param.name);
        match &param.ty {
            TypeRef::Prim(prim) => {
                let ty = c_abi::scalar(*prim).rust();
                Ok((ty, None, quote!(#name)))
            }
            TypeRef::String => {
                let lent = self.krate("buffer", "LentText");
                Ok((quote!(&str), Some(quote!(let #name = #lent::new(#name);)), quote!(#name.view())))
            }
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let ty = self.api(&def.rust);
                match &def.kind {
                    TypeKind::Enum { .. } => {
                        self.vocab("Enumeration");
                        Ok((ty, Some(quote!(let #name = #name.value();)), quote!(#name)))
                    }
                    TypeKind::Flags { .. } => Ok((ty, Some(quote!(let #name = #name.bits();)), quote!(#name))),
                    TypeKind::Object { .. } => {
                        let handles = self.krate_module("handles");
                        if param.pass == Pass::Lent {
                            // The host's own handle, or one that lives until
                            // the call returns.
                            Ok((quote!(&#ty), Some(quote!(let #name = #handles::lend(#name);)), quote!(#name.get())))
                        } else {
                            // The host's own handle once the call runs, which
                            // a call that never runs retires as it drops.
                            let comment = self.comment("A call without a handle for the host drops the object.");
                            Ok((
                                ty,
                                Some(quote! { #comment let Ok(#name) = #handles::Given::new(#name) else { return }; }),
                                quote!(#name.give()),
                            ))
                        }
                    }
                    // The C value, in memory that the closure that calls the
                    // host holds, with what it points to: a pointer to it
                    // when it's sized, and else a copy.
                    TypeKind::Record { sized, .. } | TypeKind::Union { sized, .. } => {
                        let lent = self.krate("lend", "LentList");
                        let encode = self.item_encoder(&param.ty, callback)?;
                        let argument = if *sized { quote!(#name.items()) } else { quote!(#name.items().read()) };
                        Ok((ty, Some(quote!(let #name = #lent::new(vec![#name], #encode);)), argument))
                    }
                    _ => Err(format!("`{callback}`: the C emitter doesn't pass a `{id}` to a callback yet")),
                }
            }
            // The items, in memory that the closure that calls the host
            // holds, and their count, or a list view of them that lives until
            // the host returns.
            TypeRef::List(item) => {
                let item_type = self.rust_type(item)?;
                let lent = self.krate("lend", "LentList");
                let encode = self.item_encoder(item, callback)?;
                let convert = quote!(let #name = #lent::new(#name.to_vec(), #encode););
                let view = match &**item {
                    TypeRef::Ref(id) => {
                        let def = self.model.ty(id)?;
                        def.c.list.as_deref().map(|view| (view, def.c.name.as_str()))
                    }
                    _ => None,
                };
                let argument = if let Some((view, c_item)) = view {
                    let view = self.c(view);
                    let c_item = self.c(c_item);
                    let from_ref = self.std("core::ptr", "from_ref");
                    quote! {
                        #from_ref(&#view {
                            size: size_of::<#view>() as u32,
                            item_size: size_of::<#c_item>() as u32,
                            items: #name.items(),
                            count: #name.count(),
                        })
                    }
                } else {
                    quote!(#name.items(), #name.count())
                };
                Ok((quote!(&[#item_type]), Some(convert), argument))
            }
            // Text's none is empty text, and another value's a null pointer
            // to it, which the closure that calls the host holds.
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String => {
                    let lent = self.krate("buffer", "LentText");
                    Ok((
                        quote!(Option<&str>),
                        Some(quote!(let #name = #lent::new(#name.unwrap_or_default());)),
                        quote!(#name.view()),
                    ))
                }
                inner => {
                    let (ty, convert) = match inner {
                        TypeRef::Prim(prim) => (c_abi::scalar(*prim).rust(), None),
                        TypeRef::Ref(id) => {
                            let def = self.model.ty(id)?;
                            let ty = self.api(&def.rust);
                            match &def.kind {
                                TypeKind::Enum { .. } => {
                                    self.vocab("Enumeration");
                                    (ty, Some(quote!(let #name = #name.map(|value| value.value());)))
                                }
                                TypeKind::Flags { .. } => {
                                    (ty, Some(quote!(let #name = #name.map(|value| value.bits());)))
                                }
                                _ => {
                                    return Err(format!(
                                        "`{callback}`: the C emitter doesn't pass an optional `{id}` to a callback yet"
                                    ));
                                }
                            }
                        }
                        ty => {
                            return Err(format!(
                                "`{callback}`: the C emitter doesn't pass an optional {ty:?} to a callback yet"
                            ));
                        }
                    };
                    let null = self.std("core::ptr", "null");
                    let from_ref = self.std("core::ptr", "from_ref");
                    Ok((quote!(Option<#ty>), convert, quote!(#name.as_ref().map_or(#null(), #from_ref))))
                }
            },
            ty => Err(format!("`{callback}`: the C emitter doesn't pass a {ty:?} to a callback yet")),
        }
    }

    /// An item's doc as the exports' Rust docs show it.
    fn doc_text(&self, doc: &Doc) -> String {
        let mut out = rust_text(self.model, &doc.summary);
        if !doc.body.is_empty() {
            out.push_str("\n\n");
            out.push_str(&rust_text(self.model, &doc.body));
        }
        out
    }
}

/// The parts of a synchronous callback's struct that
/// [`Generator::callback`] makes for [`Generator::synchronous_callback`].
struct SynchronousCallback<'a> {
    def: &'a TypeDef,
    ident: &'a TokenStream,
    trait_path: &'a TokenStream,
    method: &'a syn::Ident,
    fn_params: &'a [TokenStream],
    rust_params: &'a [TokenStream],
    result_type: &'a TokenStream,
    registration_field: &'a TokenStream,
    registration: &'a TokenStream,
    forbid: &'a TokenStream,
    drop_impl: &'a TokenStream,
    converts: &'a [TokenStream],
    arguments: &'a [TokenStream],
    /// Whether a call gives the host objects, which one that never runs
    /// drops.
    gives: bool,
    out: Option<&'a c_abi::Member>,
}

/// A C member or parameter that a value decodes from: its name, its list's
/// count, and whether the surface borrows the value, so that its text and
/// lists of primitives decode to borrows of the caller's memory.
#[derive(Clone, Copy)]
struct Member<'a> {
    name: &'a str,
    count: Option<&'a str>,
    lent: bool,
    /// The member that holds the stride of a list of sized records.
    stride: Option<&'a str>,
    /// The constant of the capacity of a list that the struct holds inline.
    capacity: Option<&'a str>,
}

impl<'a> Member<'a> {
    /// The value that its source holds whole.
    const NONE: Self = Self::named("", None, false);

    /// The member `name`, with the count of its list.
    const fn named(name: &'a str, count: Option<&'a str>, lent: bool) -> Self {
        Self { name, count, lent, stride: None, capacity: None }
    }

    /// The member of `field`.
    fn of(field: &'a Field) -> Self {
        Self {
            name: &field.name,
            count: field.c.as_ref().and_then(|c| c.count.as_deref()),
            lent: false,
            stride: field.c.as_ref().and_then(|c| c.stride.as_deref()),
            capacity: field.capacity.as_deref(),
        }
    }
}

/// The C constant of `field`'s bit in options `def`'s mask.
fn field_bit<'a>(def: &TypeDef, field: &'a Field) -> Result<&'a str, String> {
    field.c.as_ref().and_then(|c| c.bit.as_deref()).ok_or_else(|| format!("`{}.{}` has no C bit", def.id, field.name))
}

/// The checks of a function's output pointers, and the variable of its
/// result with the statement that writes it.
type Output = (Vec<TokenStream>, Option<(syn::Ident, TokenStream)>);

/// How an optional value whose bit is set decodes.
enum OptionalDecode {
    /// By the method calls that follow the option.
    Map(TokenStream),
    /// As text or JSON in a view.
    Text { json: bool },
    /// As a union, by its reader.
    Union(syn::Ident),
}

/// The name of the struct that holds a host's callback of type `def`:
/// `LogCallback` is `CLogCallback`.
fn callback_struct(def: &TypeDef) -> TokenStream {
    let name = def.rust.rsplit("::").next().unwrap_or(&def.rust);
    let ident = format_ident!("C{name}");
    quote!(#ident)
}

/// The Rust name of the C member `name`, as bindgen gives it too: a Rust
/// keyword, such as a union's `box`, gains a trailing underscore.
pub(crate) fn member_ident(name: &str) -> syn::Ident {
    if syn::parse_str::<syn::Ident>(name).is_ok() { format_ident!("{name}") } else { format_ident!("{name}_") }
}

/// A variant's Rust name from its snake case name: `web_canvas` is
/// `WebCanvas`.
fn camel(name: &str) -> String {
    name.split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
        })
        .collect()
}

/// `expr` as a block: a block expression as it is, rather than inside
/// another block, and any other expression in braces.
fn block(expr: &TokenStream) -> TokenStream {
    match syn::parse2::<syn::Expr>(expr.clone()) {
        Ok(syn::Expr::Block(block)) if block.attrs.is_empty() && block.label.is_none() => expr.clone(),
        _ => quote!({ #expr }),
    }
}

/// `#[doc]` attributes of `text`, reflowed.
fn doc_attrs(text: &str) -> TokenStream {
    let mut lines = Vec::new();
    for (index, paragraph) in reflow(text, WIDTH - 4).into_iter().enumerate() {
        if index > 0 {
            lines.push(String::new());
        }
        lines.extend(paragraph);
    }
    let lines = lines.into_iter().map(|line| if line.is_empty() { line } else { format!(" {line}") });
    quote!(#(#[doc = #lines])*)
}

/// A generated file's beginning: the banner and the module's doc.
pub(crate) fn head(doc: &str) -> String {
    let mut out = format!("{BANNER}\n");
    for (index, paragraph) in reflow(doc, WIDTH - 4).into_iter().enumerate() {
        if index > 0 {
            out.push_str("//!\n");
        }
        for line in paragraph {
            let _ = writeln!(out, "//! {line}");
        }
    }
    out.push('\n');
    out
}

/// `items`, printed one after another with a blank line between them.
pub(crate) fn items(file: syn::File) -> String {
    file.items
        .into_iter()
        .map(|item| prettyplease::unparse(&syn::File { shebang: None, attrs: Vec::new(), items: vec![item] }))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The file: the banner, the module's doc, its imports, and its items,
/// formatted, with their comments and `export!` bodies.
fn finish(doc: &str, uses: &Uses, items: &[TokenStream], comments: &[String]) -> Result<String, String> {
    let mut out = head(doc);
    out.push_str(&uses.text());
    let file: syn::File =
        syn::parse2(quote!(#(#items)*)).map_err(|error| format!("generated Rust doesn't parse: {error}"))?;
    for item in file.items {
        out.push('\n');
        let item = syn::File { shebang: None, attrs: Vec::new(), items: vec![item] };
        for line in prettyplease::unparse(&item).lines() {
            let trimmed = line.trim_start();
            let indent = &line[..line.len() - trimmed.len()];
            let comment = trimmed
                .strip_prefix("__comment!(")
                .and_then(|rest| rest.strip_suffix(");"))
                .and_then(|index| comments.get(index.parse::<usize>().ok()?));
            if let Some(comment) = comment {
                for paragraph in reflow(comment, WIDTH - indent.len() - 3) {
                    for line in paragraph {
                        let _ = writeln!(out, "{indent}// {line}");
                    }
                }
            } else if trimmed == "__export({" {
                let _ = writeln!(out, "{indent}export!(out_diagnostic, {{");
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    Ok(out)
}
