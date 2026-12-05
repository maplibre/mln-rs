//! The Swift emitter: from the model alone, the Swift binding's generated
//! sources, one file for each of the model's modules and the error kinds,
//! and its public API dump, `api.txt`.
//!
//! The binding calls the C API directly: `CMapLibreNative` is the C
//! library's headers, and the binding's handwritten runtime, in the same
//! Swift module, holds the protocol's mechanics: calls and their
//! diagnostics, the arena that holds a call's C arguments, objects'
//! handles, completions, streams and wakes. Every C name comes from the
//! model's C projection, and every C form from the shared C ABI
//! (`super::c_abi`). A function or type that has no form yet is left out,
//! and `api.txt` lists it with the reason.
//!
//! The binding hides the library's threads: a completion is an `async`
//! function, or a command's `Pending` result, which it sends before it
//! returns; a stream callback's calls are an `EventStream` of its items,
//! which the function that takes its registration returns in its place; a
//! wake feeds a `Signal`; and a synchronous callback is a `@Sendable`
//! closure that runs on the library's thread, or its rules.
//!
//! | Model | Swift |
//! |---|---|
//! | enum | `RawRepresentable` struct of its values, open to values it doesn't name |
//! | flags | `OptionSet`, and its named sets |
//! | record, options | struct of `var`s, whose initializer defaults what the model does |
//! | optional | `T?`, which a field's bit or its value's none carries |
//! | error kind | `MapLibreError.Kind` |
//! | union | enum of its variants, each with its payload |
//! | newtype | `RawRepresentable` struct |
//! | object | final class of its handle, with its methods |
//! | registration of a stream callback | the function's parameters, and its `EventStream` result |
//! | registration of a synchronous callback | struct of its closure, its rules and its settings |
//! | wake | an options field `Signal?` |
//! | text, JSON | `String` |
//! | bytes | `[UInt8]` |
//! | list | `[T]` |
//! | completion | `async throws(MapLibreError)`, or a command's `Pending<T>` |
//! | started object | `Started<T>` |
//! | constant | `public let` |
//!
//! Every value crosses as a copy: a result's text, lists and records are
//! the caller's own.

mod docs;
mod dump;
mod names;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c;
use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    Api, Constant, Doc, ErrorCategory, ErrorDoc, ErrorKind, Execution, Field, FlagBit, FlagConstant, Function, IdWidth,
    Overflow, Param, Pass, Phases, Prim, Role, Stream, TypeDef, TypeKind, TypeRef, Variant,
};

use self::docs::Extra;
use super::c_abi::{self, CType, ModuleFunction, Place};
use super::text::words;
use crate::Output;

/// The committed public API dump, relative to the repository.
pub const API_DUMP: &str = "bindings/swift/api.txt";

/// The handwritten runtime's sources, relative to the repository, whose
/// public declarations the API dump lists first.
pub const RUNTIME: &str = "bindings/swift/Sources/MapLibreNative/Runtime";

/// The generated file of the error kinds.
const ERRORS: &str = "MapLibreError+Kind.swift";

/// The longest line of generated code.
const WIDTH: usize = 100;

/// The names that generated functions declare beside the model's
/// parameters, which no parameter can take.
const LOCALS: &[&str] = &["arena", "out", "has", "pending", "completion", "stream", "sink", "handle", "raw", "result"];

/// The generated sources, by their names in the binding's `Generated`
/// directory: one for each module of the model, and the error kinds.
///
/// # Errors
///
/// When the model holds a name that Swift can't declare where it must, such
/// as a parameter named like a local of the generated code.
pub fn emit(api: &Api) -> Result<Vec<Output>, String> {
    Ok(render(api)?.0)
}

/// The public API dump: the public declarations of the handwritten runtime,
/// `runtime`, its files' texts by name, and of the generated sources,
/// without their bodies, and the items left out.
///
/// # Errors
///
/// As [`emit`].
pub fn api_dump(api: &Api, runtime: &[(String, String)]) -> Result<Output, String> {
    let (sources, skipped) = render(api)?;
    let mut text = String::from(DUMP_HEADER);
    let mut runtime: Vec<&(String, String)> = runtime.iter().collect();
    runtime.sort();
    for (name, source) in runtime {
        let lines = dump::public_api(source);
        if !lines.is_empty() {
            let _ = write!(text, "\n// Runtime/{name}\n\n");
            for line in lines {
                text.push_str(&line);
                text.push('\n');
            }
        }
    }
    for output in &sources {
        let lines = dump::public_api(&output.contents);
        if !lines.is_empty() {
            let _ = write!(text, "\n// Generated/{}\n\n", output.path.display());
            for line in lines {
                text.push_str(&line);
                text.push('\n');
            }
        }
    }
    if !skipped.is_empty() {
        text.push_str("\n// Left out: the model's items that this binding has no form for yet, and why.\n");
        for (id, reason) in skipped {
            let _ = writeln!(text, "// {id}: {reason}");
        }
    }
    Ok(Output { path: PathBuf::from(API_DUMP), contents: text })
}

/// The handwritten runtime's sources of the repository at `repo`, each
/// file's name and text, which [`api_dump`] reads.
///
/// # Errors
///
/// When the runtime's directory or a file of it can't be read.
pub fn runtime_sources(repo: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    let dir = repo.join(RUNTIME);
    let entries = std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut sources = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| format!("{}: {error}", dir.display()))?.path();
        if path.extension().is_some_and(|extension| extension == "swift")
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            sources.push((name.to_owned(), text));
        }
    }
    sources.sort();
    Ok(sources)
}

/// The items that the binding leaves out, each id with why.
type Skipped = Vec<(String, String)>;

fn render(api: &Api) -> Result<(Vec<Output>, Skipped), String> {
    let model = Model::new(api);
    let mut emitter = Emitter::new(&model);
    emitter.plan()?;
    let mut outputs = Vec::new();
    for module in &api.modules {
        let contents = emitter.module(&module.name, &module.doc)?;
        outputs.push(Output { path: PathBuf::from(format!("{}.swift", names::upper_camel(&module.name))), contents });
    }
    outputs.push(Output { path: PathBuf::from(ERRORS), contents: errors() });
    let skipped = emitter
        .skipped_types
        .iter()
        .chain(emitter.skipped_functions.iter())
        .map(|(id, reason)| (id.clone(), reason.clone()))
        .collect();
    Ok((outputs, skipped))
}

/// `MapLibreError+Kind.swift`: `MapLibreError.Kind`, a case for each failing
/// status of the C API (`c::Status`) and the stream overflow of the
/// binding's own, their categories, and the conversions between the kinds
/// and the statuses.
fn errors() -> String {
    let mut out = String::from(FILE_HEADER);
    out.push_str("\ninternal import CMapLibreNative\n\nextension MapLibreError {\n");
    out.push_str(
        "  /// What went wrong: one kind for each failing status of the C API, and\n  /// \
         ``streamOverflow`` for a stream whose consumer fell behind.\n  public enum Kind: Hashable, Sendable {\n",
    );
    let failing = || c::Status::ALL.into_iter().filter(|status| *status != c::Status::Ok);
    let case = |status: c::Status| names::plain(&mln_ffi_model::naming::snake(status.name()));
    for status in failing() {
        let mut doc = status.summary().to_owned();
        if status == c::Status::Error(ErrorKind::Failed) {
            doc.push_str(" A status that this binding doesn't know is this kind too.");
        }
        for paragraph in super::text::reflow(&doc, WIDTH - 4 - 4) {
            for line in paragraph {
                let _ = writeln!(out, "    /// {line}");
            }
        }
        let _ = writeln!(out, "    case {}", case(status));
    }
    out.push_str(
        "    /// A stream that can't drop items held as many as it can, because its\n    /// consumer fell \
         behind, which ended the stream.\n    case streamOverflow\n\n",
    );
    out.push_str(
        "    /// The kind of mistake or failure that the kind is.\n    public var category: Category {\n      \
         switch self {\n",
    );
    let category = |status: c::Status| match status {
        c::Status::Error(kind) => kind.category(),
        _ => ErrorCategory::State,
    };
    for wanted in [
        ErrorCategory::Argument,
        ErrorCategory::State,
        ErrorCategory::Lookup,
        ErrorCategory::Unsupported,
        ErrorCategory::Cancelled,
        ErrorCategory::Failure,
    ] {
        let mut cases: Vec<String> = failing().filter(|status| category(*status) == wanted).map(&case).collect();
        if wanted == ErrorCategory::Failure {
            cases.push("streamOverflow".to_owned());
        }
        if cases.is_empty() {
            continue;
        }
        let list: Vec<String> = cases.iter().map(|case| format!(".{case}")).collect();
        let _ = writeln!(out, "      case {}: .{}", list.join(", "), category_case(wanted));
    }
    out.push_str("      }\n    }\n\n");
    out.push_str(
        "    /// The kind of a failing status, or nil for `MLN_STATUS_OK`: a status that\n    /// this binding \
         doesn't know is ``failed``.\n    init?(status: mln_status) {\n      switch status {\n      case \
         MLN_STATUS_OK: return nil\n",
    );
    for status in failing() {
        let _ = writeln!(out, "      case {}: self = .{}", status.constant(), case(status));
    }
    out.push_str("      default: self = .failed\n      }\n    }\n\n");
    out.push_str("    /// The status of the kind, as a callback returns it.\n    var status: mln_status {\n      switch self {\n");
    for status in failing() {
        let _ = writeln!(out, "      case .{}: {}", case(status), status.constant());
    }
    let failed = c::Status::Error(ErrorKind::Failed).constant();
    let _ = writeln!(out, "      case .streamOverflow: {failed}");
    out.push_str("      }\n    }\n  }\n\n");
    out.push_str(
        "  /// The kinds of mistake or failure that the error kinds are, as other\n  /// languages give them \
         error types of their own.\n  public enum Category: Hashable, Sendable {\n",
    );
    for (category, doc) in [
        (ErrorCategory::Argument, "An argument is wrong."),
        (ErrorCategory::State, "The call doesn't fit the state of what it calls."),
        (ErrorCategory::Lookup, "Nothing has the given ID."),
        (ErrorCategory::Unsupported, "The platform or the build lacks the feature."),
        (ErrorCategory::Cancelled, "The work stopped before it finished."),
        (ErrorCategory::Failure, "The library or the platform failed."),
    ] {
        let _ = writeln!(out, "    /// {doc}\n    case {}", category_case(category));
    }
    out.push_str("  }\n}\n");
    out
}

fn category_case(category: ErrorCategory) -> &'static str {
    match category {
        ErrorCategory::Argument => "argument",
        ErrorCategory::State => "state",
        ErrorCategory::Lookup => "lookup",
        ErrorCategory::Unsupported => "unsupported",
        ErrorCategory::Cancelled => "cancelled",
        ErrorCategory::Failure => "failure",
    }
}

/// The Swift names of the model's items, which docs link.
pub(crate) struct Symbols<'m, 'a> {
    pub(crate) model: &'m Model<'a>,
    /// Each function's `DocC` path, such as `Runtime/release()`, by id.
    pub(crate) functions: BTreeMap<String, String>,
    /// The Swift name of each public type, by id.
    types: BTreeMap<String, String>,
    /// The registration whose struct holds the fields of each synchronous
    /// callback's rules, by the rules' id.
    flattened: BTreeMap<String, String>,
}

impl Symbols<'_, '_> {
    fn type_path(&self, id: &str) -> Option<String> {
        self.types.get(id).cloned().or_else(|| self.flattened.get(id).cloned())
    }

    fn member_path(&self, owner: &str, name: &str) -> Option<String> {
        Some(format!("{}/{}", self.type_path(owner)?, names::plain(name)))
    }
}

/// Where a function goes in Swift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    /// The class's initializer: its object's only constructor.
    Init,
    /// A static method of the class: one of several constructors, or one
    /// that returns its object started.
    Static,
    /// A method of an object.
    Method,
    /// A static method of its module's namespace.
    Free,
}

/// A function whose registration of a stream callback becomes its result.
#[derive(Clone, Copy)]
struct StreamCall<'a> {
    /// The index of the registration among the function's parameters.
    param: usize,
    registration: &'a TypeDef,
    callback: &'a TypeDef,
    stream: &'a Stream,
    fields: &'a [Field],
    optional_callback: bool,
    revoke: Option<&'a Function>,
}

/// A function as Swift declares it.
struct Shape<'a> {
    function: &'a Function,
    placement: Placement,
    /// The Swift name, unescaped: `init` for the initializer.
    name: String,
    stream: Option<StreamCall<'a>>,
}

impl Shape<'_> {
    /// The argument labels, unescaped, `_` for none.
    ///
    /// The first argument has no label where the label would repeat what the
    /// call already says, as the Swift API Design Guidelines have it: where
    /// its name ends the function's base name, or an initializer's type
    /// name (`setStyleURL(_:)`, `StyleExpression(_:)`), or ends the name of
    /// its own type (`resize(_ extent: LogicalExtent)`).
    fn labels(&self) -> Vec<String> {
        let mut params: Vec<(&str, &TypeRef)> = Vec::new();
        for (index, param) in self.function.params.iter().enumerate() {
            match self.stream {
                Some(stream) if stream.param == index => {
                    params.extend(stream.fields.iter().map(|field| (field.name.as_str(), &field.ty)));
                }
                _ => params.push((param.name.as_str(), &param.ty)),
            }
        }
        let base = match self.placement {
            Placement::Init => self.function.owner.as_deref().unwrap_or_default(),
            _ => self.function.stream_name.as_deref().filter(|_| self.stream.is_some()).unwrap_or(&self.function.name),
        };
        params
            .iter()
            .enumerate()
            .map(
                |(index, (name, ty))| {
                    if index == 0 && repeats(base, name, ty) { "_".to_owned() } else { names::plain(name) }
                },
            )
            .collect()
    }
}

/// Whether a first argument `name` of `ty` repeats what a call of `base`
/// says: its name's last word ends `base`, or its name ends its type's id.
fn repeats(base: &str, name: &str, ty: &TypeRef) -> bool {
    let last = name.rsplit('_').next().unwrap_or(name);
    let ends = |id: &str, tail: &str| id == tail || id.ends_with(&format!("_{tail}"));
    let ty = match ty {
        TypeRef::Optional(inner) => inner,
        ty => ty,
    };
    ends(base, last) || matches!(ty, TypeRef::Ref(id) if ends(id, name))
}

struct Emitter<'m, 'a> {
    model: &'m Model<'a>,
    symbols: Symbols<'m, 'a>,
    shapes: BTreeMap<String, Shape<'a>>,
    /// The types that the binding leaves out, with why.
    skipped_types: BTreeMap<String, String>,
    /// The functions that the binding leaves out, by id, with why.
    skipped_functions: BTreeMap<String, String>,
    /// The records, options and unions that cross from C into Swift.
    decoded: BTreeSet<String>,
    /// The objects that the library lends inside a value or a callback's
    /// call, which find the host's own object of their handle.
    lent: BTreeSet<String>,
    /// The registrations of stream callbacks, which functions take apart.
    streamed: BTreeSet<String>,
    /// The namespace of each module's free functions: its Swift name, and
    /// whether a type of that name holds them.
    namespaces: BTreeMap<String, (String, bool)>,
}

impl<'m, 'a> Emitter<'m, 'a> {
    fn new(model: &'m Model<'a>) -> Self {
        Self {
            model,
            symbols: Symbols { model, functions: BTreeMap::new(), types: BTreeMap::new(), flattened: BTreeMap::new() },
            shapes: BTreeMap::new(),
            skipped_types: BTreeMap::new(),
            skipped_functions: BTreeMap::new(),
            decoded: BTreeSet::new(),
            lent: BTreeSet::new(),
            streamed: BTreeSet::new(),
            namespaces: BTreeMap::new(),
        }
    }

    fn api(&self) -> &'a Api {
        self.model.api
    }

    /// Finds the Swift form of the surface: what each function becomes,
    /// what crosses into Swift, and what the binding leaves out.
    fn plan(&mut self) -> Result<(), String> {
        self.check_names()?;
        for def in &self.api().types {
            if let TypeKind::Registration { callback, .. } = &def.kind
                && matches!(self.model.ty(callback)?.kind, TypeKind::Callback { stream: Some(_), .. })
            {
                self.streamed.insert(def.id.clone());
            }
        }
        for function in &self.api().functions {
            if let Some(result) = &function.result {
                self.decode_walk(result, false);
            }
        }
        for def in &self.api().types {
            if let TypeKind::Callback { params, .. } = &def.kind {
                for param in params {
                    self.decode_walk(&param.ty, false);
                    if param.pass == Pass::Lent
                        && let TypeRef::Ref(id) = &param.ty
                        && matches!(self.model.ty(id)?.kind, TypeKind::Object { .. })
                    {
                        self.lent.insert(id.clone());
                    }
                }
            }
        }
        // Each type's Swift name, for docs.
        for def in &self.api().types {
            let public = match &def.kind {
                TypeKind::Callback { .. } => false,
                TypeKind::Registration { .. } => !self.streamed.contains(&def.id),
                TypeKind::Record { .. } => !c_abi::flattened_only(self.model, def) || self.is_stream_item(&def.id),
                _ => true,
            };
            if public {
                self.symbols.types.insert(def.id.clone(), names::upper_camel(&def.id));
            }
            if let TypeKind::Registration { callback, .. } = &def.kind
                && let TypeKind::Callback { rules: Some(rules), .. } = &self.model.ty(callback)?.kind
            {
                self.symbols.flattened.insert(rules.clone(), names::upper_camel(&def.id));
            }
        }
        for module in &self.api().modules {
            let name = names::upper_camel(&module.name);
            let existing = self.symbols.types.values().any(|ty| *ty == name);
            self.namespaces.insert(module.name.clone(), (name, existing));
        }
        for function in &self.api().functions {
            let shape = self.shape(function)?;
            let path = self.path(&shape);
            self.symbols.functions.insert(function.id.clone(), path);
            self.shapes.insert(function.id.clone(), shape);
        }
        loop {
            let mut changed = false;
            for def in &self.api().types {
                if self.skipped_types.contains_key(&def.id) {
                    continue;
                }
                if let Err(error) = self.ty(def) {
                    self.skipped_types.insert(def.id.clone(), error);
                    self.symbols.types.remove(&def.id);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for function in &self.api().functions {
            if let Err(error) = self.function(function, 0) {
                self.skipped_functions.insert(function.id.clone(), error);
                self.symbols.functions.remove(&function.id);
            }
        }
        Ok(())
    }

    /// Whether record `id` is a stream's item, which Swift yields.
    fn is_stream_item(&self, id: &str) -> bool {
        self.api()
            .types
            .iter()
            .any(|def| matches!(&def.kind, TypeKind::Callback { stream: Some(stream), .. } if stream.item == id))
    }

    /// Notes the records, options and unions that a value of `ty` decodes,
    /// and the objects that such a value lends, inside one with `inside`.
    fn decode_walk(&mut self, ty: &TypeRef, inside: bool) {
        match ty {
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Completion(Some(inner)) => {
                self.decode_walk(inner, inside);
            }
            TypeRef::Ref(id) => {
                let Ok(def) = self.model.ty(id) else { return };
                if matches!(def.kind, TypeKind::Object { .. }) {
                    if inside {
                        self.lent.insert(id.clone());
                    }
                    return;
                }
                if !self.decoded.insert(id.clone()) {
                    return;
                }
                match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        for field in fields {
                            self.decode_walk(&field.ty, true);
                        }
                    }
                    TypeKind::Union { variants, .. } => {
                        for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                            self.decode_walk(payload, true);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Fails when a parameter takes a name that the generated code declares
    /// itself.
    fn check_names(&self) -> Result<(), String> {
        for function in &self.api().functions {
            for param in &function.params {
                let name = names::plain(&param.name);
                if LOCALS.contains(&name.as_str()) || name.starts_with("raw") && name.len() > 3 {
                    return Err(format!(
                        "`{}`: the Swift binding declares `{name}` itself, so no parameter can take its name",
                        function.id
                    ));
                }
            }
            if function.owner.is_some()
                && ["handle", "close", "lent"].contains(&names::plain(&function.name).as_str())
                && !matches!(function.role, Role::Release | Role::Dispose)
            {
                return Err(format!("`{}`: the Swift binding declares this method itself", function.id));
            }
        }
        Ok(())
    }

    /// How Swift declares `function`.
    fn shape(&self, function: &'a Function) -> Result<Shape<'a>, String> {
        let mut stream = None;
        for (index, param) in function.params.iter().enumerate() {
            if let TypeRef::Ref(id) = &param.ty
                && self.streamed.contains(id)
            {
                let registration = self.model.ty(id)?;
                let TypeKind::Registration { callback, fields, optional_callback, revoke } = &registration.kind else {
                    continue;
                };
                let callback = self.model.ty(callback)?;
                let TypeKind::Callback { stream: Some(item_stream), .. } = &callback.kind else { continue };
                let revoke = match revoke {
                    Some(revoke) => Some(
                        self.revoke_function(function, revoke)
                            .ok_or_else(|| format!("`{}` names no revoke `{revoke}`", registration.id))?,
                    ),
                    None => None,
                };
                stream = Some(StreamCall {
                    param: index,
                    registration,
                    callback,
                    stream: item_stream,
                    fields,
                    optional_callback: *optional_callback,
                    revoke,
                });
            }
        }
        let constructors = |owner: &str| {
            self.api()
                .functions
                .iter()
                .filter(|other| other.role == Role::Constructor && other.owner.as_deref() == Some(owner))
                .count()
        };
        let started = matches!(function.result, Some(TypeRef::Started(_)));
        let (placement, name) = match (&function.role, &function.owner) {
            (Role::Constructor, Some(owner)) if constructors(owner) == 1 && !started => {
                (Placement::Init, "init".to_owned())
            }
            (Role::Constructor, Some(_)) => (Placement::Static, names::plain(&function.name)),
            // An accessor names what it returns, without `get`.
            (_, Some(_)) => (Placement::Method, names::plain(Self::without_get(&function.name))),
            (_, None) => (Placement::Free, names::plain(Self::without_get(&function.name))),
        };
        let name = match (&stream, &function.stream_name) {
            (Some(_), Some(stream_name)) => names::plain(stream_name),
            _ => name,
        };
        Ok(Shape { function, placement, name, stream })
    }

    /// `name` without a leading `get_`.
    fn without_get(name: &str) -> &str {
        name.strip_prefix("get_").unwrap_or(name)
    }

    /// The function that revoke id `revoke` names: a free function of the
    /// function's module, or a method of its owner.
    fn revoke_function(&self, function: &Function, revoke: &str) -> Option<&'a Function> {
        let (scope, name) = revoke.rsplit_once("::").or_else(|| revoke.rsplit_once('.')).unwrap_or(("", revoke));
        self.api().functions.iter().find(|candidate| {
            candidate.name == name
                && match &candidate.owner {
                    Some(owner) => owner == scope || (scope.is_empty() && function.owner.as_ref() == Some(owner)),
                    None => candidate.module == scope || (scope.is_empty() && candidate.module == function.module),
                }
        })
    }

    /// The `DocC` path of a shaped function.
    fn path(&self, shape: &Shape<'_>) -> String {
        let scope = match &shape.function.owner {
            Some(owner) => names::upper_camel(owner),
            None => self.namespaces.get(&shape.function.module).map(|(name, _)| name.clone()).unwrap_or_default(),
        };
        let mut labels = String::new();
        for label in shape.labels() {
            labels.push_str(&label);
            labels.push(':');
        }
        format!("{scope}/{}({labels})", shape.name)
    }

    /// A module's generated source: its constants, its types, and its free
    /// functions in its namespace.
    fn module(&self, module: &str, doc: &Doc) -> Result<String, String> {
        let mut out = String::from(FILE_HEADER);
        let _ = write!(out, "\ninternal import CMapLibreNative\n");
        for constant in self.api().constants.iter().filter(|constant| constant.module == module) {
            out.push('\n');
            out.push_str(&self.constant(constant));
        }
        for def in self.api().types.iter().filter(|def| def.module == module) {
            if self.skipped_types.contains_key(&def.id) {
                continue;
            }
            let item = self.ty(def)?;
            if !item.is_empty() {
                out.push('\n');
                out.push_str(&item);
            }
        }
        // Methods of an object that another module's impl declares.
        for def in self.api().types.iter().filter(|def| def.module != module) {
            if self.skipped_types.contains_key(&def.id) || !matches!(def.kind, TypeKind::Object { .. }) {
                continue;
            }
            let methods: Vec<&Function> = self
                .api()
                .functions
                .iter()
                .filter(|function| function.module == module && function.owner.as_deref() == Some(def.id.as_str()))
                .filter(|function| !self.skipped_functions.contains_key(&function.id))
                .collect();
            if methods.is_empty() {
                continue;
            }
            let _ = write!(out, "\nextension {} {{\n", names::ty(&def.id));
            for (index, function) in methods.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                out.push_str(&self.function(function, 2)?);
            }
            out.push_str("}\n");
        }
        let free: Vec<&Function> = self
            .api()
            .functions
            .iter()
            .filter(|function| function.module == module && function.owner.is_none())
            .filter(|function| !self.skipped_functions.contains_key(&function.id))
            .collect();
        if !free.is_empty() {
            let (name, existing) = &self.namespaces[module];
            out.push('\n');
            if *existing {
                let _ = writeln!(out, "extension {} {{", names::escape(name));
            } else {
                out.push_str(&docs::comment(&self.symbols, doc, &Extra::default(), 0));
                let _ = writeln!(out, "public enum {} {{", names::escape(name));
            }
            for (index, function) in free.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                out.push_str(&self.function(function, 2)?);
            }
            out.push_str("}\n");
        }
        Ok(out)
    }

    fn constant(&self, constant: &Constant) -> String {
        let mut out = docs::comment(&self.symbols, &constant.doc, &Extra::default(), 0);
        let _ = writeln!(out, "public let {}: {} = {}", names::member(&constant.id), prim(constant.ty), constant.value);
        out
    }

    fn doc(&self, doc: &Doc, indent: usize) -> String {
        docs::comment(&self.symbols, doc, &Extra::default(), indent)
    }

    fn ty(&self, def: &TypeDef) -> Result<String, String> {
        match &def.kind {
            TypeKind::Enum { values, repr } => Ok(self.enumeration(def, values, repr.prim())),
            TypeKind::Flags { of, offset, repr, bits, constants } => {
                self.flags(def, of.as_deref(), *offset, repr.prim(), bits, constants)
            }
            TypeKind::Record { fields, .. } => {
                if c_abi::flattened_only(self.model, def) && !self.is_stream_item(&def.id) {
                    // Its fields are a registration's, or a callback's
                    // parameters.
                    return Ok(String::new());
                }
                self.record(def, fields, false)
            }
            TypeKind::Options { fields, .. } => self.record(def, fields, true),
            TypeKind::Union { variants, .. } => self.union(def, variants),
            TypeKind::Newtype { inner } => self.newtype(def, inner),
            TypeKind::Callback { .. } => Ok(String::new()),
            TypeKind::Registration { callback, fields, optional_callback, .. } => {
                if self.streamed.contains(&def.id) {
                    // Its function takes its fields, and returns its stream.
                    let callback_def = self.model.ty(callback)?;
                    if let TypeKind::Callback { stream: Some(stream), .. } = &callback_def.kind {
                        self.check_item(callback_def, stream)?;
                    }
                    for field in fields {
                        self.swift_type(&field.ty)?;
                    }
                    return Ok(String::new());
                }
                self.registration(def, callback, *optional_callback, fields)
            }
            TypeKind::Object { phases } => self.object(def, *phases),
        }
    }

    fn enumeration(&self, def: &TypeDef, values: &[mln_ffi_model::schema::EnumValue], repr: Prim) -> String {
        let name = names::ty(&def.id);
        let extra = Extra {
            notes: vec!["A newer library can give values that this binding doesn't name.".to_owned()],
            ..Extra::default()
        };
        let mut out = docs::comment(&self.symbols, &def.doc, &extra, 0);
        let raw = prim(repr);
        let _ = writeln!(
            out,
            "public struct {name}: RawRepresentable, Hashable, Sendable {{\n  public var rawValue: {raw}\n\n  public \
             init(rawValue: {raw}) {{\n    self.rawValue = rawValue\n  }}"
        );
        for value in values {
            out.push('\n');
            out.push_str(&self.doc(&value.doc, 2));
            let _ =
                writeln!(out, "  public static let {} = {name}(rawValue: {})", names::member(&value.name), value.value);
        }
        out.push_str("}\n");
        out
    }

    fn flags(
        &self,
        def: &TypeDef,
        of: Option<&str>,
        offset: u32,
        repr: Prim,
        own: &[FlagBit],
        constants: &[FlagConstant],
    ) -> Result<String, String> {
        let name = names::ty(&def.id);
        let raw = prim(repr);
        let width = if repr == Prim::U64 { 64 } else { 32 };
        // Each bit's name and doc, by bit.
        let mut by_bit: BTreeMap<u32, (&str, &Doc)> = BTreeMap::new();
        let names_of: Vec<&str> = if let Some(of) = of {
            let TypeKind::Enum { values, .. } = &self.model.ty(of)?.kind else {
                return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
            };
            for value in values {
                let Some(bit) = value.value.checked_sub(offset) else { continue };
                if bit >= width {
                    return Err(format!("`{}.{}` takes bit {bit}, past a {raw}'s", def.id, value.name));
                }
                by_bit.insert(bit, (&value.name, &value.doc));
            }
            values.iter().map(|value| value.name.as_str()).collect()
        } else {
            for bit in own {
                by_bit.insert(bit.bit, (&bit.name, &bit.doc));
            }
            own.iter().map(|bit| bit.name.as_str()).collect()
        };
        let mut out = self.doc(&def.doc, 0);
        let _ = writeln!(
            out,
            "public struct {name}: OptionSet, Hashable, Sendable {{\n  public let rawValue: {raw}\n\n  public \
             init(rawValue: {raw}) {{\n    self.rawValue = rawValue\n  }}"
        );
        for (bit, (value, doc)) in &by_bit {
            out.push('\n');
            out.push_str(&self.doc(doc, 2));
            let _ = writeln!(out, "  public static let {} = {name}(rawValue: 1 << {bit})", names::member(value));
        }
        for constant in constants {
            if names_of.contains(&constant.name.as_str()) {
                return Err(format!("`{}.{}` names both a bit and a set", def.id, constant.name));
            }
            out.push('\n');
            out.push_str(&self.doc(&constant.doc, 2));
            let set: Vec<String> = constant.values.iter().map(|value| format!(".{}", names::member(value))).collect();
            let _ =
                writeln!(out, "  public static let {}: {name} = [{}]", names::member(&constant.name), set.join(", "));
        }
        out.push_str("}\n");
        Ok(out)
    }

    fn newtype(&self, def: &TypeDef, inner: &TypeRef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let (raw, platform) = match inner {
            TypeRef::Prim(inner) => (prim(*inner).to_owned(), false),
            TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject => ("UInt32".to_owned(), true),
            TypeRef::NativeId(IdWidth::U64) => ("UInt64".to_owned(), true),
            _ => return Err(format!("`{}`: the Swift emitter has no form for a newtype of {inner:?}", def.id)),
        };
        let extra = if platform {
            Extra { notes: vec!["It is never 0: an optional value holds none.".to_owned()], ..Extra::default() }
        } else {
            Extra::default()
        };
        let mut out = docs::comment(&self.symbols, &def.doc, &extra, 0);
        let init = if platform {
            format!(
                "  public init?(rawValue: {raw}) {{\n    guard rawValue != 0 else {{ return nil }}\n    self.rawValue = rawValue\n  }}"
            )
        } else {
            format!("  public init(rawValue: {raw}) {{\n    self.rawValue = rawValue\n  }}")
        };
        let _ = writeln!(
            out,
            "public struct {name}: RawRepresentable, Hashable, Sendable {{\n  public var rawValue: {raw}\n\n{init}\n}}"
        );
        Ok(out)
    }

    /// Fails unless the stream's item is a record whose fields are the
    /// callback's parameters, or for a batch, the items of its one list.
    fn check_item(&self, callback: &TypeDef, stream: &Stream) -> Result<(), String> {
        let item = self.model.ty(&stream.item)?;
        let TypeKind::Record { fields, .. } = &item.kind else {
            return Err(format!("`{}`'s stream item `{}` is no record", callback.id, stream.item));
        };
        let TypeKind::Callback { params, .. } = &callback.kind else { return Ok(()) };
        if stream.batch {
            if !matches!(params.as_slice(), [param] if param.ty == TypeRef::List(Box::new(TypeRef::Ref(item.id.clone()))))
            {
                return Err(format!("`{}` batches no list of `{}`", callback.id, item.id));
            }
        } else if fields.len() != params.len() {
            return Err(format!("`{}`'s fields aren't `{}`'s parameters", item.id, callback.id));
        }
        if let Some(reason) = self.skipped_types.get(&item.id) {
            return Err(format!("`{}` is left out: {reason}", item.id));
        }
        Ok(())
    }

    /// A field's or argument's default: none for an optional or a wake,
    /// empty for a list, bytes or an options' text, and the defaults of
    /// options in options. Any other is required, so it has none.
    fn default(&self, ty: &TypeRef, options: bool) -> Result<Option<&'static str>, String> {
        Ok(match ty {
            TypeRef::Optional(_) | TypeRef::Wake => Some("nil"),
            TypeRef::List(_) | TypeRef::Bytes => Some("[]"),
            TypeRef::String | TypeRef::Json if options => Some("\"\""),
            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                if self.has_defaults(id)? { Some(".init()") } else { None }
            }
            _ => None,
        })
    }

    /// Whether every field of options `id` has a default, so that `.init()`
    /// makes them.
    fn has_defaults(&self, id: &str) -> Result<bool, String> {
        let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind else { return Ok(false) };
        for field in fields {
            if self.default(&field.ty, true)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether Swift can compare and hash values of `ty`: anything but a
    /// closure, which a registration holds.
    fn hashable(&self, ty: &TypeRef) -> bool {
        fn walk(emitter: &Emitter<'_, '_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
            match ty {
                TypeRef::List(inner) | TypeRef::Optional(inner) => walk(emitter, inner, seen),
                TypeRef::Ref(id) => {
                    if seen.contains(id) {
                        return true;
                    }
                    seen.push(id.clone());
                    match emitter.model.ty(id).map(|def| &def.kind) {
                        Ok(TypeKind::Registration { .. } | TypeKind::Callback { .. }) => false,
                        Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                            fields.iter().all(|field| walk(emitter, &field.ty, seen))
                        }
                        Ok(TypeKind::Union { variants, .. }) => variants
                            .iter()
                            .filter_map(|variant| variant.payload.as_ref())
                            .all(|payload| walk(emitter, payload, seen)),
                        _ => true,
                    }
                }
                _ => true,
            }
        }
        walk(self, ty, &mut Vec::new())
    }

    /// A record, or with `options` an options type: a struct, its
    /// initializer, and its conversions.
    fn record(&self, def: &TypeDef, fields: &[Field], options: bool) -> Result<String, String> {
        let name = names::ty(&def.id);
        let stream_item = c_abi::flattened_only(self.model, def);
        if !stream_item {
            // The C form, which fails for what C has no form for yet.
            c_abi::record_members(self.model, def)?;
        }
        let conformance = if self.hashable(&TypeRef::Ref(def.id.clone())) { "Hashable, Sendable" } else { "Sendable" };
        let mut out = self.doc(&def.doc, 0);
        let _ = writeln!(out, "public struct {name}: {conformance} {{");
        let mut params = Vec::new();
        let mut assigns = Vec::new();
        for field in fields {
            out.push_str(&self.doc(&field.doc, 2));
            let ident = names::member(&field.name);
            let ty = self.swift_type(&field.ty)?;
            let _ = writeln!(out, "  public var {ident}: {ty}");
            let default = self.default(&field.ty, options)?;
            params.push(match default {
                Some(default) => format!("{ident}: {ty} = {default}"),
                None => format!("{ident}: {ty}"),
            });
            assigns.push(format!("    self.{ident} = {ident}"));
        }
        out.push('\n');
        let _ = writeln!(out, "  /// The {} of these values.", words(&def.id));
        out.push_str(&declaration("  public init", &params, "", 2));
        out.push_str(" {\n");
        for assign in &assigns {
            out.push_str(assign);
            out.push('\n');
        }
        out.push_str("  }\n}\n");
        if stream_item {
            return Ok(out);
        }
        let c_type = &def.c.name;
        let decoded = self.decoded.contains(&def.id);
        let mut conversions = String::new();
        if decoded {
            if fields.iter().any(|field| matches!(field.ty, TypeRef::Wake) || self.is_registration_field(field)) {
                return Err(format!("the Swift emitter decodes no `{}`, which holds a callback", def.id));
            }
            let mut args = Vec::new();
            let mut throws = false;
            for field in fields {
                let (value, fails) = self.field_from_c(def, field)?;
                throws |= fails;
                args.push(format!("{}: {value}", names::member(&field.name)));
            }
            let _ = writeln!(conversions, "  init(decoding raw: {c_type}) throws(MapLibreError) {{");
            let attempt = if throws { "try " } else { "" };
            conversions.push_str(&call_lines(&format!("{attempt}self.init"), &args, 4));
            conversions.push_str("  }\n");
        }
        if !conversions.is_empty() {
            conversions.push('\n');
        }
        let _ = writeln!(conversions, "  func encode(_ arena: Arena) throws(MapLibreError) -> {c_type} {{");
        let _ = writeln!(conversions, "    var raw = {c_type}()");
        if matches!(def.kind, TypeKind::Record { sized: true, .. } | TypeKind::Options { sized: true, .. }) {
            let _ = writeln!(conversions, "    raw.size = cSize(of: {c_type}.self)");
        }
        for field in fields {
            for line in self.field_to_c(def, field)? {
                let _ = writeln!(conversions, "    {line}");
            }
        }
        conversions.push_str("    return raw\n  }\n");
        let _ = write!(out, "\nextension {name} {{\n{conversions}}}\n");
        Ok(out)
    }

    fn is_registration_field(&self, field: &Field) -> bool {
        match &field.ty {
            TypeRef::Optional(inner) => self.is_registration(inner),
            ty => self.is_registration(ty),
        }
    }

    fn is_registration(&self, ty: &TypeRef) -> bool {
        let TypeRef::Ref(id) = ty else { return false };
        matches!(self.model.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. }))
    }

    fn mask_bit(def: &TypeDef, field: &Field) -> Result<String, String> {
        field
            .c
            .as_ref()
            .and_then(|c| c.bit.clone())
            .ok_or_else(|| format!("`{}.{}` has a bit but no C name for it", def.id, field.name))
    }

    fn count(def: &TypeDef, field: &Field) -> Result<String, String> {
        field
            .c
            .as_ref()
            .and_then(|c| c.count.clone())
            .ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))
    }

    /// The statements of `encode` that set `field`'s members of `raw`.
    fn field_to_c(&self, def: &TypeDef, field: &Field) -> Result<Vec<String>, String> {
        let ident = names::member(&field.name);
        let member = &field.name;
        let local = format!("{}List", names::plain(&field.name));
        if field.bit.get().is_some() {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{}.{}` has a bit but isn't optional", def.id, field.name));
            };
            let bit = Self::mask_bit(def, field)?;
            let mut lines = vec![format!("if let {ident} {{"), format!("  raw.fields |= {bit}.rawValue")];
            if let TypeRef::List(item) = &**inner {
                let count = Self::count(def, field)?;
                lines.push(format!("  let {local} = {}", self.list_to_c(item, &ident)?));
                lines.push(format!("  raw.{member} = {local}.items"));
                lines.push(format!("  raw.{count} = {local}.count"));
            } else {
                let (value, throws) = self.to_c(inner, &ident)?;
                lines.push(format!("  raw.{member} = {}{value}", attempt(throws)));
            }
            lines.push("}".to_owned());
            return Ok(lines);
        }
        Ok(match &field.ty {
            TypeRef::Wake => vec![format!("raw.{member} = arena.wake({ident})")],
            TypeRef::Optional(inner) if self.is_registration(inner) => vec![
                format!("if let {ident} {{"),
                format!("  raw.{member} = UnsafePointer(arena.pointer(try {ident}.encode(arena)))"),
                "}".to_owned(),
            ],
            TypeRef::List(item) if field.capacity.is_some() => {
                let count = Self::count(def, field)?;
                let capacity = self.capacity(field)?;
                let items = if self.same_layout(item)? {
                    ident.clone()
                } else {
                    let (value, throws) = self.to_c(item, "$0")?;
                    format!("{}encodeEach({ident}) {{ {}{value} }}", attempt(throws), attempt(throws))
                };
                vec![
                    format!("try fixedArray({items}, into: &raw.{member}, capacity: {capacity}, name: \"{member}\")"),
                    format!("raw.{count} = {ident}.count"),
                ]
            }
            TypeRef::List(item) => {
                let count = Self::count(def, field)?;
                let mut lines = vec![
                    format!("let {local} = {}", self.list_to_c(item, &ident)?),
                    format!("raw.{member} = {local}.items"),
                    format!("raw.{count} = {local}.count"),
                ];
                if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    let c_item = c_type(&c_abi::value(self.model, item, Place::Field)?);
                    lines.push(format!("raw.{stride} = cSize(of: {c_item}.self)"));
                }
                lines
            }
            TypeRef::Bytes => {
                let count = Self::count(def, field)?;
                vec![
                    format!("let {local} = arena.list({ident})"),
                    format!("raw.{member} = {local}.items"),
                    format!("raw.{count} = {local}.count"),
                ]
            }
            ty => {
                let (value, throws) = self.to_c(ty, &ident)?;
                vec![format!("raw.{member} = {}{value}", attempt(throws))]
            }
        })
    }

    /// The capacity of a list field of a fixed capacity.
    fn capacity(&self, field: &Field) -> Result<i128, String> {
        let capacity = field.capacity.as_deref().unwrap_or_default();
        Ok(self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?.value)
    }

    /// The expression of a list's C items in the arena, `(items, count)`.
    fn list_to_c(&self, item: &TypeRef, value: &str) -> Result<String, String> {
        if self.same_layout(item)? {
            return Ok(format!("arena.list({value})"));
        }
        let (converted, throws) = self.to_c(item, "$0")?;
        Ok(format!("try arena.list({value}) {{ {}{converted} }}", attempt(throws)))
    }

    /// The C value of `value`, a Swift value of `ty` that is one C member,
    /// and whether converting it can throw. The expression has no `try`.
    fn to_c(&self, ty: &TypeRef, value: &str) -> Result<(String, bool), String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => (value.to_owned(), false),
            TypeRef::String | TypeRef::Json => (format!("arena.view({value})"), false),
            TypeRef::NativePointer | TypeRef::WebObject => (format!("{value}.rawValue"), false),
            TypeRef::ErrorKind => (format!("{value}.status"), false),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } => (format!("{}(rawValue: {value}.rawValue)", def.c.name), false),
                    TypeKind::Flags { .. } | TypeKind::Newtype { .. } => (format!("{value}.rawValue"), false),
                    TypeKind::Object { .. } => (format!("{value}.handle.raw"), false),
                    TypeKind::Record { .. }
                    | TypeKind::Options { .. }
                    | TypeKind::Union { .. }
                    | TypeKind::Registration { .. } => {
                        if let Some(reason) = self.skipped_types.get(id) {
                            return Err(format!("`{id}` is left out: {reason}"));
                        }
                        (format!("{value}.encode(arena)"), true)
                    }
                    TypeKind::Callback { .. } => return Err(format!("the Swift emitter converts no `{id}` in place")),
                }
            }
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String | TypeRef::Json => (format!("arena.view({value})"), false),
                TypeRef::ErrorKind => (format!("{value}?.status ?? MLN_STATUS_OK"), false),
                TypeRef::NativePointer => (format!("{value}?.rawValue"), false),
                TypeRef::NativeId(_) => (format!("{value} ?? 0"), false),
                TypeRef::WebObject => (format!("{value}?.rawValue ?? 0"), false),
                TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                    TypeKind::Object { .. } => (format!("{value}?.handle.raw ?? 0"), false),
                    kind if kind.is_platform_newtype() => (format!("{value}?.rawValue ?? 0"), false),
                    _ => return Err(format!("the Swift emitter has no single C member for an optional `{id}`")),
                },
                other => return Err(format!("the Swift emitter has no single C member for an optional {other:?}")),
            },
            other => return Err(format!("the Swift emitter has no single C member for {other:?}")),
        })
    }

    /// The Swift value of `field` of a C record or options `def`, `raw`, and
    /// whether reading it can throw. The expression has no `try`.
    fn field_from_c(&self, def: &TypeDef, field: &Field) -> Result<(String, bool), String> {
        let member = format!("raw.{}", field.name);
        if let (Some(_), TypeRef::Optional(inner)) = (field.bit.get(), &field.ty) {
            let bit = Self::mask_bit(def, field)?;
            let (value, throws) = match &**inner {
                TypeRef::List(item) => {
                    let count = Self::count(def, field)?;
                    self.list_from_c(item, &member, &format!("raw.{count}"), None)?
                }
                inner => self.c_to_swift(inner, &member, Lend::Lent)?,
            };
            return Ok((format!("raw.fields & {bit}.rawValue != 0 ? {value} : nil"), throws));
        }
        match &field.ty {
            TypeRef::List(item) if field.capacity.is_some() => {
                let count = Self::count(def, field)?;
                let capacity = self.capacity(field)?;
                let c_item = c_type(&c_abi::value(self.model, item, Place::Field)?);
                let (value, throws) = self.c_to_swift(item, "$0", Lend::Lent)?;
                Ok((
                    format!(
                        "fixedList({member}, of: {c_item}.self, count: raw.{count}, capacity: {capacity}) {{ \
                         {}{value} }}",
                        attempt(throws)
                    ),
                    true,
                ))
            }
            TypeRef::Bytes => Ok((format!("bytes(from: {member}, count: raw.{})", Self::count(def, field)?), false)),
            TypeRef::List(item) => {
                let count = Self::count(def, field)?;
                let stride =
                    field.c.as_ref().and_then(|c| c.stride.as_deref()).map(|stride| format!("Int(raw.{stride})"));
                self.list_from_c(item, &member, &format!("raw.{count}"), stride.as_deref())
            }
            TypeRef::Wake => Err("the Swift emitter decodes no wake".to_owned()),
            ty => self.c_to_swift(ty, &member, Lend::Lent),
        }
    }

    /// The Swift list of `count` C items of `item` at `items`, `stride`
    /// bytes apart, or their C size apart.
    fn list_from_c(
        &self,
        item: &TypeRef,
        items: &str,
        count: &str,
        stride: Option<&str>,
    ) -> Result<(String, bool), String> {
        let c_item = c_type(&c_abi::value(self.model, item, Place::Field)?);
        let stride = stride.map_or_else(|| format!("MemoryLayout<{c_item}>.stride"), ToOwned::to_owned);
        let (value, throws) = self.c_to_swift(item, "$0", Lend::Lent)?;
        Ok((
            format!(
                "list({c_item}.self, at: {items}, count: {count}, stride: {stride}) {{ {}{value} }}",
                attempt(throws)
            ),
            true,
        ))
    }

    /// The Swift value of `value`, a C member of type `ty`, and whether
    /// reading it can throw. The expression has no `try`. An object is a
    /// handle that the library lends, or gives with `Lend::Owned`.
    fn c_to_swift(&self, ty: &TypeRef, value: &str, lend: Lend) -> Result<(String, bool), String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => (value.to_owned(), false),
            TypeRef::String | TypeRef::Json => (format!("string(from: {value})"), false),
            TypeRef::NativePointer => (format!("platformObject(NativePointer({value}))"), true),
            TypeRef::WebObject => (format!("platformObject(WebObject(rawValue: {value}))"), true),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let name = names::ty(id);
                match &def.kind {
                    TypeKind::Enum { .. } => (format!("{name}(rawValue: {value}.rawValue)"), false),
                    TypeKind::Flags { .. } => (format!("{name}(rawValue: {value})"), false),
                    kind if kind.is_platform_newtype() => (format!("platformObject({name}(rawValue: {value}))"), true),
                    TypeKind::Newtype { .. } => (format!("{name}(rawValue: {value})"), false),
                    TypeKind::Object { .. } => match lend {
                        Lend::Lent => (format!("{name}.lent({value})"), false),
                        Lend::Owned => (format!("{name}(owning: {value})"), false),
                    },
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        if let Some(reason) = self.skipped_types.get(id) {
                            return Err(format!("`{id}` is left out: {reason}"));
                        }
                        (format!("{name}(decoding: {value})"), true)
                    }
                    _ => return Err(format!("the Swift emitter decodes no `{id}`")),
                }
            }
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String | TypeRef::Json => (format!("optionalString(from: {value})"), false),
                TypeRef::ErrorKind => (format!("MapLibreError.Kind(status: {value})"), false),
                TypeRef::NativePointer => (format!("NativePointer({value})"), false),
                TypeRef::NativeId(_) => (format!("{value} == 0 ? nil : {value}"), false),
                TypeRef::WebObject => (format!("WebObject(rawValue: {value})"), false),
                TypeRef::Ref(id) => {
                    let def = self.model.ty(id)?;
                    let name = names::ty(id);
                    match &def.kind {
                        TypeKind::Object { .. } => {
                            let (object, _) = self.c_to_swift(inner, value, lend)?;
                            (format!("{value} == 0 ? nil : {object}"), false)
                        }
                        kind if kind.is_platform_newtype() => (format!("{name}(rawValue: {value})"), false),
                        _ => return Err(format!("the Swift emitter decodes no optional `{id}` without a bit")),
                    }
                }
                other => return Err(format!("the Swift emitter decodes no optional {other:?} without a bit")),
            },
            other => return Err(format!("the Swift emitter decodes no {other:?}")),
        })
    }

    /// The Swift value of a callback's C parameter `value` of `ty`: an
    /// optional value but one that holds none is a pointer, and a sized
    /// record or union comes behind one.
    fn callback_value(&self, param: &Param, value: &str) -> Result<(String, bool), String> {
        let lend = if param.pass == Pass::Lent { Lend::Lent } else { Lend::Owned };
        let ty = &param.ty;
        if let TypeRef::Optional(inner) = ty
            && !c_abi::holds_none(self.model, inner)?
        {
            let (decoded, throws) = self.c_to_swift(inner, "$0", lend)?;
            return Ok((format!("pointee({value}) {{ {}{decoded} }}", attempt(throws)), true));
        }
        if let CType::Pointer { .. } = c_abi::value(self.model, ty, Place::CallbackParam)? {
            let (decoded, _) = self.c_to_swift(ty, &format!("required({value})"), lend)?;
            return Ok((decoded, true));
        }
        self.c_to_swift(ty, value, lend)
    }

    /// Whether a value of `ty` crosses as its C form, so that a list of them
    /// is a copy of the C items.
    fn same_layout(&self, ty: &TypeRef) -> Result<bool, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => true,
            TypeRef::Ref(id) => matches!(self.model.ty(id)?.kind, TypeKind::Flags { .. }),
            _ => false,
        })
    }

    /// The Swift type of a value of `ty`.
    fn swift_type(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim_ty) => prim(*prim_ty).to_owned(),
            TypeRef::String | TypeRef::Json => "String".to_owned(),
            TypeRef::Bytes => "[UInt8]".to_owned(),
            TypeRef::List(item) => format!("[{}]", self.swift_type(item)?),
            TypeRef::Optional(inner) => format!("{}?", self.swift_type(inner)?),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                if let Some(reason) = self.skipped_types.get(id) {
                    return Err(format!("`{id}` is left out: {reason}"));
                }
                match &def.kind {
                    TypeKind::Callback { .. } => {
                        return Err(format!("the Swift emitter passes the callback `{id}` only in its registration"));
                    }
                    TypeKind::Registration { .. } if self.streamed.contains(id) => {
                        return Err(format!("the registration `{id}` of a stream callback is no value"));
                    }
                    _ => {}
                }
                names::ty(id)
            }
            TypeRef::NativePointer => "NativePointer".to_owned(),
            TypeRef::NativeId(IdWidth::U32) => "UInt32".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "UInt64".to_owned(),
            TypeRef::WebObject => "WebObject".to_owned(),
            TypeRef::ErrorKind => "MapLibreError.Kind".to_owned(),
            TypeRef::Wake => "Signal?".to_owned(),
            TypeRef::Completion(_) => return Err("a completion is no value".to_owned()),
            TypeRef::Started(object) => format!("Started<{}>", self.swift_type(object)?),
        })
    }

    fn union(&self, def: &TypeDef, variants: &[Variant]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        c_abi::union_members(self.model, def)?;
        let conformance = if self.hashable(&TypeRef::Ref(def.id.clone())) { "Hashable, Sendable" } else { "Sendable" };
        let mut out = self.doc(&def.doc, 0);
        let _ = writeln!(out, "public enum {name}: {conformance} {{");
        for (index, variant) in variants.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let extra = Extra { platforms: variant.platforms.as_deref(), ..Extra::default() };
            out.push_str(&docs::comment(&self.symbols, &variant.doc, &extra, 2));
            let ident = names::member(&variant.name);
            match &variant.payload {
                Some(payload) => {
                    let _ = writeln!(out, "  case {ident}({})", self.swift_type(payload)?);
                }
                None => {
                    let _ = writeln!(out, "  case {ident}");
                }
            }
        }
        out.push_str("}\n");
        let mut conversions = String::new();
        if self.decoded.contains(&def.id) {
            let _ = writeln!(
                conversions,
                "  init(decoding raw: {c_type}) throws(MapLibreError) {{\n    switch raw.kind {{"
            );
            for variant in variants {
                let ident = names::member(&variant.name);
                match &variant.payload {
                    Some(payload) => {
                        let (value, throws) =
                            self.c_to_swift(payload, &format!("raw.data.{}", variant.name), Lend::Lent)?;
                        let _ = writeln!(
                            conversions,
                            "    case {}: self = .{ident}({}{value})",
                            variant.c,
                            attempt(throws)
                        );
                    }
                    None => {
                        let _ = writeln!(conversions, "    case {}: self = .{ident}", variant.c);
                    }
                }
            }
            let _ = writeln!(
                conversions,
                "    default:\n      throw MapLibreError(\n        .failed,\n        message: \"a {} of a kind that \
                 this binding doesn't know: \\(raw.kind.rawValue)\"\n      )\n    }}\n  }}\n",
                words(&def.id)
            );
        }
        let _ = writeln!(conversions, "  func encode(_ arena: Arena) throws(MapLibreError) -> {c_type} {{");
        let _ = writeln!(conversions, "    var raw = {c_type}()");
        if matches!(def.kind, TypeKind::Union { sized: true, .. }) {
            let _ = writeln!(conversions, "    raw.size = cSize(of: {c_type}.self)");
        }
        conversions.push_str("    switch self {\n");
        for variant in variants {
            let ident = names::member(&variant.name);
            match &variant.payload {
                Some(payload) => {
                    let (value, throws) = self.to_c(payload, "payload")?;
                    let _ = writeln!(
                        conversions,
                        "    case .{ident}(let payload):\n      raw.kind = {}\n      raw.data.{} = {}{value}",
                        variant.c,
                        variant.name,
                        attempt(throws)
                    );
                }
                None => {
                    let _ = writeln!(conversions, "    case .{ident}:\n      raw.kind = {}", variant.c);
                }
            }
        }
        conversions.push_str("    }\n    return raw\n  }\n");
        let _ = write!(out, "\nextension {name} {{\n{conversions}}}\n");
        Ok(out)
    }

    /// The Swift type of a synchronous callback's closure.
    fn closure_type(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Callback { params, returns, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let mut types = Vec::new();
        for param in params {
            types.push(self.swift_type(&param.ty)?);
        }
        let returns = match returns {
            Some(returns) => self.swift_type(returns)?,
            None => "Void".to_owned(),
        };
        Ok(format!("@Sendable ({}) -> {returns}", types.join(", ")))
    }

    /// A registration of a synchronous callback: a struct of its closure, or
    /// the rules that stand in for it, and its settings.
    fn registration(
        &self,
        def: &TypeDef,
        callback: &str,
        optional_callback: bool,
        fields: &[Field],
    ) -> Result<String, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        let callback_def = self.model.ty(callback)?;
        let TypeKind::Callback { synchronous, params, method_doc, .. } = &callback_def.kind else {
            return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
        };
        if !synchronous {
            return Err(format!("the Swift emitter registers no `{callback}` outside a stream"));
        }
        c_abi::registration_members(self.model, callback, true, fields)?;
        let rules = c_abi::rules_fields(self.model, callback)?;
        let closure = self.closure_type(callback_def)?;
        let optional = optional_callback || !rules.is_empty();
        let mut out = self.doc(&def.doc, 0);
        let _ = writeln!(out, "public struct {name}: Sendable {{");
        let mut notes = vec![
            "The library calls it on its own thread, and waits for it: return quickly, and don't call the library \
             from it."
                .to_owned(),
        ];
        let lent: Vec<String> = params
            .iter()
            .filter(|param| param.pass == Pass::Owned && self.is_object(&param.ty))
            .map(|param| format!("`{}`", names::plain(&param.name)))
            .collect();
        if !lent.is_empty() {
            notes.push(format!("The callback owns {}.", super::text::join_and(&lent)));
        }
        if !rules.is_empty() {
            notes.push("Without one, the rules that follow stand in for it.".to_owned());
        } else if optional_callback {
            notes.push("It may be none.".to_owned());
        }
        let callback_doc = Doc { summary: method_doc.summary.clone(), body: method_doc.body.clone(), ..Doc::default() };
        out.push_str(&docs::comment(&self.symbols, &callback_doc, &Extra { notes, ..Extra::default() }, 2));
        let callback_ty = if optional { format!("({closure})?") } else { closure.clone() };
        let _ = writeln!(out, "  public var callback: {callback_ty}");
        let mut params_decl = vec![if optional {
            format!("callback: {callback_ty} = nil")
        } else {
            format!("callback: @escaping {closure}")
        }];
        let mut assigns = vec!["    self.callback = callback".to_owned()];
        for (field, rule) in rules.iter().map(|field| (field, true)).chain(fields.iter().map(|field| (field, false))) {
            out.push_str(&self.doc(&field.doc, 2));
            let ident = names::member(&field.name);
            let ty = self.swift_type(&field.ty)?;
            let _ = writeln!(out, "  public var {ident}: {ty}");
            let default = self.default(&field.ty, rule)?;
            params_decl.push(match default {
                Some(default) => format!("{ident}: {ty} = {default}"),
                None => format!("{ident}: {ty}"),
            });
            assigns.push(format!("    self.{ident} = {ident}"));
        }
        out.push('\n');
        let _ = writeln!(out, "  /// The {} of this callback and these settings.", words(&def.id));
        out.push_str(&declaration("  public init", &params_decl, "", 2));
        out.push_str(" {\n");
        for assign in &assigns {
            out.push_str(assign);
            out.push('\n');
        }
        out.push_str("  }\n}\n");
        // The conversion, whose user data the arena adopts.
        let mut body = vec![format!("var raw = {c_type}()"), format!("raw.size = cSize(of: {c_type}.self)")];
        for field in fields {
            body.extend(self.field_to_c(def, field)?);
        }
        let trampoline = self.trampoline(callback_def, &closure)?;
        let set_callback = |body: &mut Vec<String>, value: &str, pad: &str| {
            for line in trampoline.lines() {
                body.push(format!("{pad}{line}"));
            }
            body.push(format!("{pad}raw.user_data = arena.adopt(CallbackBox({value}))"));
            body.push(format!("{pad}raw.release_user_data = releaseUserData"));
        };
        if optional {
            body.push("if let callback {".to_owned());
            set_callback(&mut body, "callback", "  ");
            if !rules.is_empty() {
                body.push("  return raw".to_owned());
            }
            body.push("}".to_owned());
            for rule in &rules {
                body.extend(self.field_to_c(def, rule)?);
            }
        } else {
            set_callback(&mut body, "callback", "");
        }
        body.push("return raw".to_owned());
        let _ =
            writeln!(out, "\nextension {name} {{\n  func encode(_ arena: Arena) throws(MapLibreError) -> {c_type} {{");
        for line in body {
            if line.is_empty() {
                out.push('\n');
            } else {
                let _ = writeln!(out, "    {line}");
            }
        }
        out.push_str("  }\n}\n");
        Ok(out)
    }

    fn is_object(&self, ty: &TypeRef) -> bool {
        matches!(ty, TypeRef::Ref(id) if matches!(self.model.ty(id).map(|def| &def.kind), Ok(TypeKind::Object { .. })))
    }

    /// The statement that sets a synchronous callback's C function pointer,
    /// `raw.callback`, to a closure that calls the Swift closure of type
    /// `closure` that its user data holds, and answers with its result.
    fn trampoline(&self, def: &TypeDef, closure: &str) -> Result<String, String> {
        let TypeKind::Callback { params, returns, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let mut members = c_abi::callback_params(self.model, params)?;
        let out_member = c_abi::callback_out(self.model, def)?;
        members.extend(out_member.clone());
        let returns_status = c_abi::callback_returns_status(def);
        let closure_params: Vec<String> = members.iter().map(|member| names::member(&member.name)).collect();
        let mut args = Vec::new();
        let mut throws = false;
        let mut index = 1;
        for param in params {
            let (value, fails) = self.callback_arg(param, &members, &mut index)?;
            throws |= fails;
            args.push(value);
        }
        let call = format!("callback({})", args.join(", "));
        let mut body = vec![format!("let callback = CallbackBox<{closure}>.callback(userData)")];
        match (returns, &out_member) {
            (Some(ty), Some(out)) if out.name == "out_response" => {
                let target = names::member(&out.name);
                let (function, _, answering) = c_abi::response_function(self.model, def)?;
                body.push("do throws(MapLibreError) {".to_owned());
                body.push(format!("  let result = {}{call}", attempt(throws)));
                body.push("  let arena = Arena()".to_owned());
                body.push("  defer { arena.end() }".to_owned());
                match answering {
                    c_abi::Answering::Push => {
                        let TypeRef::List(item) = ty else { return Err(format!("`{}` pushes no list", def.id)) };
                        let (value, fails) = self.to_c(item, "item")?;
                        body.push("  for item in result {".to_owned());
                        body.push(format!(
                            "    let status = {function}({target}, arena.pointer({}{value}), nil)",
                            attempt(fails)
                        ));
                        body.push("    if status != MLN_STATUS_OK { return status }".to_owned());
                        body.push("  }".to_owned());
                        body.push("  return MLN_STATUS_OK".to_owned());
                    }
                    c_abi::Answering::Set => {
                        let (value, fails) = self.to_c(ty, "result")?;
                        let by_pointer = matches!(ty, TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Record { sized: true, .. }));
                        let value = if by_pointer {
                            format!("arena.pointer({}{value})", attempt(fails))
                        } else {
                            format!("{}{value}", attempt(fails))
                        };
                        body.push(format!("  return {function}({target}, {value}, nil)"));
                    }
                }
                body.push("} catch {".to_owned());
                body.push("  return error.kind.status".to_owned());
                body.push("}".to_owned());
            }
            (Some(ty), Some(out)) => {
                let target = names::member(&out.name);
                let encode_arena = Self::needs_arena(ty);
                body.push("do throws(MapLibreError) {".to_owned());
                if encode_arena {
                    body.push("  let arena = Arena()".to_owned());
                    body.push("  defer { arena.end() }".to_owned());
                }
                body.push(format!("  let result = {}{call}", attempt(throws)));
                let (value, fails) = self.to_c(ty, "result")?;
                body.push(format!("  {target}?.pointee = {}{value}", attempt(fails)));
                body.push("  return MLN_STATUS_OK".to_owned());
                body.push("} catch {".to_owned());
                body.push("  return error.kind.status".to_owned());
                body.push("}".to_owned());
            }
            _ if throws => {
                body.push("do throws(MapLibreError) {".to_owned());
                body.push(format!("  try {call}"));
                if returns_status {
                    body.push("  return MLN_STATUS_OK".to_owned());
                }
                body.push("} catch {".to_owned());
                body.push(if returns_status { "  return error.kind.status".to_owned() } else { "  return".to_owned() });
                body.push("}".to_owned());
            }
            _ => {
                body.push(call);
                if returns_status {
                    body.push("return MLN_STATUS_OK".to_owned());
                }
            }
        }
        let body = without_needless_catch(body);
        let mut out = format!("raw.callback = {{ {} in\n", closure_params.join(", "));
        for line in body {
            let _ = writeln!(out, "  {line}");
        }
        out.push('}');
        Ok(out)
    }

    /// Whether converting a value of `ty` to C uses an arena.
    fn needs_arena(ty: &TypeRef) -> bool {
        !matches!(ty, TypeRef::Prim(_) | TypeRef::NativeId(_))
    }

    /// The Swift argument of a callback's parameter `param`, from the
    /// closure's C parameters `members` at `index`, which it advances past
    /// the members that it reads, and whether reading it can throw.
    fn callback_arg(
        &self,
        param: &Param,
        members: &[c_abi::Member],
        index: &mut usize,
    ) -> Result<(String, bool), String> {
        let lend = if param.pass == Pass::Lent { Lend::Lent } else { Lend::Owned };
        let member = members.get(*index).ok_or_else(|| format!("`{}` has no C parameter", param.name))?;
        let ident = names::member(&member.name);
        match &param.ty {
            TypeRef::List(item) => {
                let view = match &**item {
                    TypeRef::Ref(id) => self.model.ty(id)?.c.list.is_some(),
                    _ => false,
                };
                let c_item = c_type(&c_abi::value(self.model, item, Place::Field)?);
                let (value, throws) = self.c_to_swift(item, "$0", lend)?;
                let decode = format!("{{ {}{value} }}", attempt(throws));
                if view {
                    *index += 1;
                    Ok((
                        format!(
                            "list({c_item}.self, at: {ident}?.pointee.items, count: {ident}?.pointee.count ?? 0, \
                             stride: Int({ident}?.pointee.item_size ?? 0)) {decode}"
                        ),
                        true,
                    ))
                } else {
                    let count = members.get(*index + 1).ok_or_else(|| format!("`{}` has no C count", param.name))?;
                    *index += 2;
                    Ok((
                        format!(
                            "list({c_item}.self, at: {ident}, count: {}, stride: MemoryLayout<{c_item}>.stride) \
                             {decode}",
                            names::member(&count.name)
                        ),
                        true,
                    ))
                }
            }
            TypeRef::Bytes => {
                let count = members.get(*index + 1).ok_or_else(|| format!("`{}` has no C size", param.name))?;
                *index += 2;
                Ok((format!("bytes(from: {ident}, count: {})", names::member(&count.name)), false))
            }
            _ => {
                *index += 1;
                let _ = lend;
                self.callback_value(param, &ident)
            }
        }
    }

    fn object(&self, def: &TypeDef, phases: Phases) -> Result<String, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        let lent = self.lent.contains(&def.id);
        let mut out = self.doc(&def.doc, 0);
        let _ = writeln!(out, "public final class {name}: Hashable, Sendable {{\n  let handle: Handle\n");
        let _ = writeln!(out, "  /// The object of `raw`, a handle that the caller owns.");
        if lent {
            let _ = writeln!(
                out,
                "  init(owning raw: {c_type}) {{\n    handle = Handle(raw, owned: true)\n    Objects.insert(self, \
                 for: raw)\n  }}\n"
            );
            let _ = writeln!(
                out,
                "  private init(borrowing raw: {c_type}) {{\n    handle = Handle(raw, owned: false)\n  }}\n\n  /// \
                 The host's object of `raw`, a handle that the library lends, or one\n  /// that holds the handle \
                 without owning it.\n  static func lent(_ raw: {c_type}) -> {name} {{\n    Objects.find(raw, as: \
                 {name}.self) ?? {name}(borrowing: raw)\n  }}\n"
            );
        } else {
            let _ = writeln!(out, "  init(owning raw: {c_type}) {{\n    handle = Handle(raw, owned: true)\n  }}\n");
        }
        // What tears the object down when the host drops it.
        let retiring: Vec<&Function> = self
            .api()
            .functions
            .iter()
            .filter(|function| function.retires && function.owner.as_deref() == Some(def.id.as_str()))
            .collect();
        let teardown = match phases {
            Phases::Two => {
                let dispose = self
                    .api()
                    .functions
                    .iter()
                    .find(|function| {
                        function.role == Role::Dispose && function.owner.as_deref() == Some(def.id.as_str())
                    })
                    .ok_or_else(|| format!("`{}` has no dispose", def.id))?;
                Some(format!("callIgnoringFailure {{ {}(raw, $0) }}", dispose.c))
            }
            Phases::One => match (&def.c.release, retiring.as_slice()) {
                (Some(release), _) => Some(format!("{release}(raw)")),
                // Dropping a retired object ends it through the method that
                // retires it without an answer of the host's.
                (None, _) => retiring
                    .iter()
                    .find(|function| function.params.is_empty())
                    .map(|function| format!("callIgnoringFailure {{ {}(raw, $0) }}", function.c)),
            },
        };
        out.push_str("  deinit {\n");
        match teardown {
            Some(teardown) => {
                out.push_str("    guard let raw = handle.takeOwned() else { return }\n");
                if lent {
                    out.push_str("    Objects.remove(raw)\n");
                }
                let _ = writeln!(out, "    {teardown}");
            }
            None => {
                if lent {
                    out.push_str("    if let raw = handle.takeOwned() {\n      Objects.remove(raw)\n    }\n");
                }
            }
        }
        out.push_str("  }\n\n");
        let _ = writeln!(
            out,
            "  public static func == (lhs: {name}, rhs: {name}) -> Bool {{\n    lhs === rhs\n  }}\n\n  public func \
             hash(into hasher: inout Hasher) {{\n    hasher.combine(ObjectIdentifier(self))\n  }}"
        );
        if is_scoped(def)
            && let Some(release) = &def.c.release
        {
            let doc = Doc {
                summary: format!("Ends the {} at once, rather than when it goes away.", words(&def.id)),
                body: def.doc.sections.release.clone().unwrap_or_default(),
                ..Doc::default()
            };
            out.push('\n');
            out.push_str(&self.doc(&doc, 2));
            let _ = writeln!(
                out,
                "  public func close() {{\n    guard let raw = handle.takeOwned() else {{ return }}\n    {release}(raw)\n  }}"
            );
        }
        // The object's own module's functions, then those of impls in other
        // modules, which their modules' files extend it with.
        for entry in c_abi::module_functions(self.model, &def.module) {
            let ModuleFunction::Function(function) = entry else { continue };
            if function.owner.as_deref() != Some(def.id.as_str()) || self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            out.push('\n');
            out.push_str(&self.function(function, 2)?);
        }
        out.push_str("}\n");
        Ok(out)
    }

    /// The declaration of `function`, at `indent` spaces.
    #[expect(clippy::too_many_lines, reason = "one function's every shape")]
    fn function(&self, function: &Function, indent: usize) -> Result<String, String> {
        let shape = self.shapes.get(&function.id).ok_or_else(|| format!("`{}` has no shape", function.id))?;
        let signature = c_abi::signature(self.model, function)?;
        let pad = " ".repeat(indent);
        let body_pad = " ".repeat(indent + 2);
        let owner_name = function.owner.as_deref().map(names::ty);
        let static_kw = match shape.placement {
            Placement::Static | Placement::Free => "static ",
            _ => "",
        };
        let mut renames: Vec<(String, String)> = Vec::new();
        let mut param_docs: Vec<(String, String)> = Vec::new();
        // An infallible free function of no parameters that returns a scalar.
        if let (c_abi::Returns::Value(_), Some(result)) = (&signature.returns, &function.result) {
            let returns = self.swift_type(result)?;
            let (value, throws) = self.c_to_swift(result, &format!("{}()", function.c), Lend::Owned)?;
            if throws {
                return Err(format!("`{}`: the Swift emitter returns no {result:?} directly", function.id));
            }
            let extra = Extra { platforms: function.platforms.as_deref(), ..Extra::default() };
            let mut out = docs::comment(&self.symbols, &function.doc, &extra, indent);
            let _ = writeln!(
                out,
                "{pad}public {static_kw}func {}() -> {returns} {{\n{body_pad}{value}\n{pad}}}",
                names::escape(&shape.name)
            );
            return Ok(out);
        }
        let mut decls: Vec<String> = Vec::new();
        let mut statements: Vec<String> = Vec::new();
        let mut takes: Vec<String> = Vec::new();
        let mut args: Vec<String> = Vec::new();
        let mut arena = false;
        let mut adopts = false;
        let mut throws = function.fallible;
        let mut notes: Vec<String> = Vec::new();
        let mut extra_errors: Vec<ErrorDoc> = Vec::new();
        if let Some(_owner) = &function.owner
            && function.role != Role::Constructor
        {
            if function.consumes {
                takes.push("let rawSelf = try handle.take()".to_owned());
                args.push("rawSelf".to_owned());
                throws = true;
            } else {
                args.push("handle.raw".to_owned());
            }
        }
        for (index, param) in function.params.iter().enumerate() {
            if let Some(stream) = shape.stream
                && stream.param == index
            {
                // The registration's fields are arguments; its callback sends
                // to the stream that the function returns.
                arena = true;
                adopts = true;
                throws = true;
                for field in stream.fields {
                    let ident = names::member(&field.name);
                    let ty = self.swift_type(&field.ty)?;
                    decls.push(match self.default(&field.ty, true)? {
                        Some(default) => format!("{ident}: {ty} = {default}"),
                        None => format!("{ident}: {ty}"),
                    });
                    if !field.doc.summary.is_empty() {
                        param_docs.push((names::plain(&field.name), Self::plain_doc(&field.doc)));
                    }
                }
                statements.extend(self.stream_registration(stream)?);
                args.push("UnsafePointer(arena.pointer(registration))".to_owned());
                continue;
            }
            let ident = names::member(&param.name);
            renames.push((param.name.clone(), names::plain(&param.name)));
            let ty = self.swift_type(&param.ty)?;
            let default = match &param.ty {
                TypeRef::Optional(_) => Some("nil"),
                TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                    self.default(&param.ty, false)?
                }
                _ => None,
            };
            let escaping = if let TypeRef::Ref(id) = &param.ty
                && matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. })
            {
                adopts = true;
                ""
            } else {
                ""
            };
            decls.push(match default {
                Some(default) => format!("{ident}: {escaping}{ty} = {default}"),
                None => format!("{ident}: {escaping}{ty}"),
            });
            let local = format!("{}List", names::plain(&param.name));
            match &param.ty {
                TypeRef::List(item) => {
                    arena = true;
                    let list = self.list_to_c(item, &ident)?;
                    throws |= list.starts_with("try ");
                    statements.push(format!("let {local} = {list}"));
                    args.push(format!("{local}.items"));
                    args.push(format!("{local}.count"));
                }
                TypeRef::Bytes => {
                    arena = true;
                    statements.push(format!("let {local} = arena.list({ident})"));
                    args.push(format!("{local}.items"));
                    args.push(format!("{local}.count"));
                }
                TypeRef::Ref(id) if param.pass == Pass::Consumed => {
                    let _ = id;
                    let raw = format!("raw{}", names::upper_camel(&param.name));
                    takes.push(format!("let {raw} = try {ident}.handle.take()"));
                    args.push(raw);
                    throws = true;
                }
                TypeRef::Optional(inner) if param.pass == Pass::Consumed && self.is_object(inner) => {
                    let raw = format!("raw{}", names::upper_camel(&param.name));
                    takes.push(format!("let {raw} = try {ident}?.handle.take() ?? 0"));
                    args.push(raw);
                    throws = true;
                }
                TypeRef::Optional(inner) if !c_abi::holds_none(self.model, inner)? => {
                    // A pointer to the C value, null for none.
                    arena = true;
                    let (value, fails) = self.to_c(inner, "$0")?;
                    let converted = if value == "$0" {
                        format!("arena.pointer({ident})")
                    } else if fails {
                        throws = true;
                        format!(
                            "try arena.pointer({ident}.map {{ (value) throws(MapLibreError) in try {} }})",
                            value.replace("$0", "value")
                        )
                    } else {
                        format!("arena.pointer({ident}.map {{ {value} }})")
                    };
                    args.push(converted);
                }
                ty => {
                    let (value, fails) = self.to_c(ty, &ident)?;
                    throws |= fails;
                    arena |= value.contains("arena");
                    let pointer = matches!(c_abi::value(self.model, ty, Place::Param)?, CType::Pointer { .. })
                        && !matches!(ty, TypeRef::NativePointer | TypeRef::Optional(_));
                    if pointer {
                        arena = true;
                        args.push(format!("arena.pointer({}{value})", attempt(fails)));
                    } else {
                        args.push(format!("{}{value}", attempt(fails)));
                    }
                }
            }
        }
        // What the function returns, and how.
        let mut returns = String::new();
        let mut is_async = false;
        let mut discardable = false;
        let mut ending: Vec<String> = Vec::new();
        let mut text: Option<bool> = None;
        let mut lending = false;
        let mut started = false;
        let mut merged = false;
        let mut new_object: Option<Phases> = None;
        if let Some(stream) = shape.stream {
            let item = names::ty(&stream.stream.item);
            returns = format!("EventStream<{item}>");
            let command = function.execution == Execution::Command;
            let revoke = match stream.revoke {
                Some(revoke) => Self::revoke_closure(revoke)?,
                None => String::new(),
            };
            match &function.result {
                None => {}
                Some(TypeRef::Completion(None)) if command => {
                    statements.push("let pending = Pending<Void>()".to_owned());
                    args.push("arena.completion(pending, completionNone)".to_owned());
                }
                Some(other) => {
                    return Err(format!("`{}`: the Swift emitter returns no stream beside a {other:?}", function.id));
                }
            }
            let mut result = "stream".to_owned();
            if command && function.result.is_some() {
                result = format!("{result}.registered(by: pending)");
            }
            if !revoke.is_empty() {
                result = format!("{result}.revoked(as: registered) {revoke}");
            }
            ending.push(format!("return {result}"));
            notes.push(stream_note(stream.stream, command && function.result.is_some(), stream.revoke.is_some()));
            if let Some(revoke) = stream.revoke
                && let Some(path) = self.symbols.functions.get(&revoke.id)
            {
                notes.push(format!(
                    "Finishing the stream, or dropping it, calls ``{path}`` unless the library stopped sending \
                     first."
                ));
            }
        } else {
            match &function.result {
                None => {}
                // A dispose's completion stays with C, which retires the
                // handle once the teardown ends.
                Some(TypeRef::Completion(_)) if function.role == Role::Dispose => {}
                Some(TypeRef::Completion(value)) => {
                    arena = true;
                    adopts = true;
                    throws = true;
                    let (value_ty, decode) = match value.as_deref() {
                        Some(value) => (self.swift_type(value)?, self.completion_decode(value)?),
                        None => ("Void".to_owned(), "completionNone".to_owned()),
                    };
                    statements.push(format!("let pending = Pending<{value_ty}>()"));
                    args.push(format!("arena.completion(pending, {decode})"));
                    if function.execution == Execution::Command {
                        discardable = true;
                        returns = format!("Pending<{value_ty}>");
                        ending.push("return pending".to_owned());
                        notes.push(
                            "Sends the command before it returns. Await the result's ``Pending/value`` to learn when \
                             the command finishes, and whether it failed."
                                .to_owned(),
                        );
                    } else {
                        is_async = true;
                        merged = true;
                        returns = if value_ty == "Void" { String::new() } else { value_ty };
                        ending.push(if returns.is_empty() {
                            "try await pending.value".to_owned()
                        } else {
                            "return try await pending.value".to_owned()
                        });
                    }
                }
                Some(TypeRef::Started(object)) => {
                    arena = true;
                    adopts = true;
                    throws = true;
                    started = true;
                    let object_name = self.swift_type(object)?;
                    let c_object = c_type(&c_abi::value(self.model, object, Place::Field)?);
                    returns = format!("Started<{object_name}>");
                    statements.push(format!("var out: {c_object} = 0"));
                    statements.push("let pending = Pending<Void>()".to_owned());
                    args.push("&out".to_owned());
                    args.push("arena.completion(pending, completionNone)".to_owned());
                    ending.push(format!("return Started(object: {object_name}(owning: out), ready: pending)"));
                    notes.push(
                        "Returns the object at once: await the result's ``Started/value`` for it once it's ready."
                            .to_owned(),
                    );
                }
                Some(TypeRef::List(item)) if function.result_len.is_some() => {
                    throws = true;
                    let input = names::member(function.result_len.as_deref().unwrap_or_default());
                    let c_item = c_type(&c_abi::value(self.model, item, Place::Field)?);
                    returns = format!("[{}]", self.swift_type(item)?);
                    statements
                        .push(format!("var out = [{c_item}](repeating: {}, count: {input}.count)", self.c_zero(item)?));
                    args.push("&out".to_owned());
                    if self.same_layout(item)? {
                        ending.push("return out".to_owned());
                    } else {
                        let (value, fails) = self.c_to_swift(item, "$0", Lend::Owned)?;
                        ending.push(format!(
                            "return {}decodeEach(out) {{ {}{value} }}",
                            attempt(fails),
                            attempt(fails)
                        ));
                    }
                }
                Some(TypeRef::List(item)) => {
                    let TypeRef::Ref(id) = &**item else {
                        return Err(format!("the Swift emitter returns no list of {item:?}"));
                    };
                    let def = self.model.ty(id)?;
                    let view = def.c.list.as_deref().ok_or_else(|| format!("`{id}` has no C list view"))?;
                    throws = true;
                    returns = format!("[{}]", self.swift_type(item)?);
                    statements.push(format!("var out = {view}()"));
                    statements.push(format!("out.size = cSize(of: {view}.self)"));
                    args.push("&out".to_owned());
                    let (value, fails) = self.c_to_swift(item, "$0", Lend::Lent)?;
                    ending.push(format!(
                        "return try list({}.self, at: out.items, count: out.count, stride: Int(out.item_size)) {{ \
                         {}{value} }}",
                        def.c.name,
                        attempt(fails)
                    ));
                }
                Some(TypeRef::String | TypeRef::Json) => {
                    throws = true;
                    text = Some(false);
                    returns = "String".to_owned();
                }
                Some(TypeRef::Optional(inner)) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                    throws = true;
                    text = Some(true);
                    returns = "String?".to_owned();
                }
                Some(result @ (TypeRef::Prim(_) | TypeRef::Ref(_) | TypeRef::Optional(_))) => {
                    let (value, optional) = match result {
                        TypeRef::Optional(inner) => (&**inner, true),
                        value => (value, false),
                    };
                    returns = self.swift_type(result)?;
                    let c_name = match value {
                        TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                            self.model.ty(id)?.c.name.clone()
                        }
                        value => c_type(&c_abi::value(self.model, value, Place::Field)?),
                    };
                    let is_object = self.is_object(value);
                    if is_object {
                        if function.role != Role::Constructor {
                            new_object = self.object_phases(value)?;
                            throws = true;
                        }
                        statements.push(format!("var out: {c_name} = 0"));
                    } else {
                        statements.push(format!("var out = {}", self.c_zero(value)?));
                        if let TypeRef::Ref(id) = value
                            && matches!(
                                self.model.ty(id)?.kind,
                                TypeKind::Record { sized: true, .. }
                                    | TypeKind::Options { sized: true, .. }
                                    | TypeKind::Union { sized: true, .. }
                            )
                        {
                            statements.push(format!("out.size = cSize(of: {c_name}.self)"));
                        }
                    }
                    args.push("&out".to_owned());
                    let (decoded, fails) = if function.role == Role::Constructor {
                        (String::new(), false)
                    } else {
                        self.c_to_swift(value, "out", Lend::Owned)?
                    };
                    if fails {
                        throws = true;
                        if self.decode_fails_unknown(value)? {
                            extra_errors.push(ErrorDoc {
                                kind: ErrorKind::Failed,
                                doc: "when the result holds a kind of union that this binding doesn't know, of a \
                                      newer library's."
                                    .to_owned(),
                            });
                        }
                    }
                    lending = c_abi::lent_result(self.model, function);
                    let has = optional && !c_abi::holds_none(self.model, value)?;
                    if function.role == Role::Constructor {
                        ending.push(String::new());
                    } else if has {
                        statements.push("var has = false".to_owned());
                        args.push("&has".to_owned());
                        ending.push("guard has else { return nil }".to_owned());
                        ending.push(format!("return {}{decoded}", attempt(fails)));
                    } else if optional && is_object {
                        let (object, _) = self.c_to_swift(value, "out", Lend::Owned)?;
                        ending.push(format!("return out == 0 ? nil : {object}"));
                    } else {
                        let (decoded, fails) = self.c_to_swift(result, "out", Lend::Owned)?;
                        ending.push(format!("return {}{decoded}", attempt(fails)));
                    }
                }
                Some(other) => return Err(format!("the Swift emitter returns no {other:?}")),
            }
        }
        if !shape.stream.is_some_and(|_| true) && shape.stream.is_none() {
            // Every registration in an options parameter hands user data too.
            for param in &function.params {
                if let TypeRef::Ref(id) = &param.ty
                    && let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind
                    && fields.iter().any(|field| matches!(field.ty, TypeRef::Wake) || self.is_registration_field(field))
                {
                    adopts = true;
                    arena = true;
                }
            }
        }
        // C's own failures that the model's function can't have: a new
        // handle can't be made when the library's table is full, and a
        // decode can fail.
        if new_object.is_some() {
            throws = true;
        }
        let expected = signature.params.len() - 1 - usize::from(text.is_some()) * 3;
        if args.len() != expected {
            return Err(format!(
                "`{}`: the Swift emitter passes {} arguments where C takes {expected}",
                function.id,
                args.len()
            ));
        }
        if args.iter().any(|arg| arg.contains("arena")) || statements.iter().any(|line| line.contains("arena.")) {
            arena = true;
        }
        // The notes of the doc.
        let mut retired: Vec<String> = Vec::new();
        if function.consumes {
            retired.push("the object".to_owned());
        }
        retired.extend(
            function
                .params
                .iter()
                .filter(|param| param.pass == Pass::Consumed)
                .map(|param| format!("`{}`", names::plain(&param.name))),
        );
        if !retired.is_empty() {
            notes.push(format!(
                "The call consumes {} whatever it returns: a later call of a consumed object fails with {}.",
                super::text::join_and(&retired),
                docs::kind_link("invalidState")
            ));
        }
        if function.retires {
            notes.push(format!(
                "The call ends the object once it succeeds, and leaves it to call again after a failure: a later \
                 call fails with {}.",
                docs::kind_link("invalidState")
            ));
        }
        if function.thread_bound {
            notes.push(format!(
                "The object belongs to the first thread that calls one of its thread-bound methods, until it's \
                 released: a call from another thread fails with {}. Swift's tasks can move between threads, so \
                 make these calls from one thread of your own, such as the main thread.",
                docs::kind_link("wrongThread")
            ));
        }
        if function.after_release {
            notes.push(
                "It takes the object while a release or dispose of it is pending, until the teardown that it \
                 started ends."
                    .to_owned(),
            );
        }
        if function.role == Role::Dispose && function.result.is_some() {
            notes.push(
                "The methods that take the object after a release take it until the teardown that this starts \
                 ends. A dispose while a release or dispose is pending leaves the object to that teardown."
                    .to_owned(),
            );
        }
        match new_object {
            Some(Phases::Two) => notes.push(
                "The result is a new object of the caller's, which disposes of itself when it goes away.".to_owned(),
            ),
            Some(Phases::One) => notes.push("The result is a new object of the caller's.".to_owned()),
            None => {}
        }
        let mut errors = function.errors.clone();
        errors.extend(extra_errors);
        let extra = Extra {
            errors,
            completion_errors: &function.completion_errors,
            merged,
            notes,
            platforms: function.platforms.as_deref(),
            params: param_docs,
            renames,
        };
        let mut out = docs::comment(&self.symbols, &function.doc, &extra, indent);
        if discardable {
            let _ = writeln!(out, "{pad}@discardableResult");
        }
        let effects = match (is_async, throws) {
            (true, _) => " async throws(MapLibreError)",
            (false, true) => " throws(MapLibreError)",
            (false, false) => "",
        };
        let arrow = if returns.is_empty() || shape.placement == Placement::Init {
            String::new()
        } else {
            format!(" -> {returns}")
        };
        let head = match shape.placement {
            Placement::Init => format!("{pad}public convenience init"),
            _ => format!("{pad}public {static_kw}func {}", names::escape(&shape.name)),
        };
        let returned = match (shape.placement, &function.result) {
            (Placement::Static, Some(TypeRef::Started(_))) => arrow,
            (Placement::Static, _) => format!(" -> {}", owner_name.clone().unwrap_or_default()),
            _ => arrow,
        };
        if shape.labels().first().is_some_and(|label| label == "_")
            && let Some(first) = decls.first_mut()
        {
            *first = format!("_ {first}");
        }
        out.push_str(&declaration(&head, &decls, &format!("{effects}{returned}"), indent));
        out.push_str(" {\n");
        let mut body: Vec<String> = Vec::new();
        if arena {
            body.push("let arena = Arena()".to_owned());
            body.push("defer { arena.end() }".to_owned());
        }
        body.extend(statements);
        body.extend(takes);
        let c_call = call_text(&function.c, &args, text.is_some());
        let call_statement = if let Some(optional) = text {
            let mut lines = vec!["let text = try readText { text, capacity, length, diagnostic in".to_owned()];
            for line in c_call.lines() {
                lines.push(format!("  {line}"));
            }
            lines.push("}".to_owned());
            lines.push(if optional { "return text.isEmpty ? nil : text".to_owned() } else { "return text".to_owned() });
            lines.join("\n")
        } else if throws {
            if let Some(stream) = shape.stream {
                // A revocable registration notes its key, so that a stream
                // that the library replaced never revokes its replacement.
                let register = match stream.revoke {
                    Some(revoke) => {
                        let receiver = if revoke.owner.is_some() { ", handle.raw" } else { "" };
                        format!(
                            "let registered = try Registrations.register(revocable: .init(\"{}\"{receiver}))",
                            revoke.c
                        )
                    }
                    None => "try Registrations.register".to_owned(),
                };
                format!("{register} {{\n  try call {{\n{}\n  }}\n}}", indent_lines(&c_call, 4))
            } else {
                format!("try call {{\n{}\n}}", indent_lines(&c_call, 2))
            }
        } else {
            format!("callInfallible(\"{}\") {{\n{}\n}}", function.c, indent_lines(&c_call, 2))
        };
        let mut tail = vec![call_statement];
        if adopts {
            tail.push("arena.commit()".to_owned());
        }
        if function.retires {
            tail.push("handle.retire()".to_owned());
        }
        if shape.placement == Placement::Init {
            tail.push("self.init(owning: out)".to_owned());
        } else if shape.placement == Placement::Static && !started {
            tail.push(format!("return {}(owning: out)", owner_name.unwrap_or_default()));
        } else {
            tail.extend(ending.into_iter().filter(|line| !line.is_empty()));
        }
        if lending {
            body.push("return try handle.lending {".to_owned());
            for line in &tail {
                for line in line.lines() {
                    body.push(format!("  {line}"));
                }
            }
            body.push("}".to_owned());
            // The statements that the lending closure needs move into it.
            let split = body.iter().position(|line| line.starts_with("return try handle.lending")).unwrap_or(0);
            let (head_lines, closure_lines) = body.split_at(split);
            let (keep, moved): (Vec<String>, Vec<String>) =
                head_lines.iter().cloned().partition(|line| line.starts_with("let arena") || line.starts_with("defer"));
            let mut rebuilt = keep;
            rebuilt.push(closure_lines[0].clone());
            for line in moved {
                for line in line.lines() {
                    rebuilt.push(format!("  {line}"));
                }
            }
            rebuilt.extend(closure_lines[1..].iter().cloned());
            body = rebuilt;
        } else {
            body.extend(tail);
        }
        for statement in body {
            for line in statement.lines() {
                if line.is_empty() {
                    out.push('\n');
                } else {
                    let _ = writeln!(out, "{body_pad}{line}");
                }
            }
        }
        let _ = writeln!(out, "{pad}}}");
        let _ = is_async;
        Ok(out)
    }

    /// Whether decoding a value of `ty` can fail on a union's kind that the
    /// binding doesn't know.
    fn decode_fails_unknown(&self, ty: &TypeRef) -> Result<bool, String> {
        fn walk(emitter: &Emitter<'_, '_>, ty: &TypeRef, seen: &mut Vec<String>) -> Result<bool, String> {
            Ok(match ty {
                TypeRef::Optional(inner) | TypeRef::List(inner) => walk(emitter, inner, seen)?,
                TypeRef::Ref(id) if !seen.contains(id) => {
                    seen.push(id.clone());
                    match &emitter.model.ty(id)?.kind {
                        TypeKind::Union { .. } => true,
                        TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                            let mut fails = false;
                            for field in fields {
                                fails |= walk(emitter, &field.ty, seen)?;
                            }
                            fails
                        }
                        _ => false,
                    }
                }
                _ => false,
            })
        }
        walk(self, ty, &mut Vec::new())
    }

    /// The phases of `ty`, when it is an object.
    fn object_phases(&self, ty: &TypeRef) -> Result<Option<Phases>, String> {
        let TypeRef::Ref(id) = ty else { return Ok(None) };
        Ok(match self.model.ty(id)?.kind {
            TypeKind::Object { phases } => Some(phases),
            _ => None,
        })
    }

    /// The zero C value of a C member of `ty`, which a call writes.
    fn c_zero(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(Prim::Bool) => "false".to_owned(),
            TypeRef::Prim(prim_ty) => format!("{}(0)", prim(*prim_ty)),
            TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject => "UInt32(0)".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "UInt64(0)".to_owned(),
            TypeRef::NativePointer => "UnsafeMutableRawPointer?.none".to_owned(),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Flags { repr, .. } => format!("{}(0)", prim(repr.prim())),
                    TypeKind::Newtype { inner } => match inner {
                        TypeRef::Prim(inner) => format!("{}(0)", prim(*inner)),
                        other => self.c_zero(other)?,
                    },
                    _ => format!("{}()", def.c.name),
                }
            }
            other => return Err(format!("the Swift emitter has no C zero of {other:?}")),
        })
    }

    /// The closure that decodes a completion's value of `ty`, or the name of
    /// a function that does.
    fn completion_decode(&self, ty: &TypeRef) -> Result<String, String> {
        let value = c_abi::completion_value(self.model, ty)?;
        let (item, helper) = match (ty, value.count) {
            (TypeRef::Bytes, _) => (&TypeRef::Prim(Prim::U8), "completionList"),
            (TypeRef::Optional(inner), c_abi::ValueCount::Optional) => (&**inner, "completionOptional"),
            (TypeRef::List(inner), c_abi::ValueCount::List) => (&**inner, "completionList"),
            (ty, _) => (ty, "completionOne"),
        };
        let c_item = c_type(&value.item);
        let (decoded, throws) = self.c_to_swift(item, "$0", Lend::Owned)?;
        Ok(format!("{{ try {helper}($0, {c_item}.self) {{ {}{decoded} }} }}", attempt(throws)))
    }

    /// The statements that make a stream and the C registration of its
    /// callback, `registration`, from the function's arguments.
    fn stream_registration(&self, stream: StreamCall<'_>) -> Result<Vec<String>, String> {
        let item = names::ty(&stream.stream.item);
        let c_type = &stream.registration.c.name;
        let overflow = match stream.stream.overflow {
            Overflow::DropOldest => ".dropOldest",
            Overflow::DropNewest => ".dropNewest",
            Overflow::Fail => ".fail",
        };
        let mut lines = vec![
            format!("let stream = EventStream<{item}>(capacity: {}, overflow: {overflow})", stream.stream.capacity),
            format!("var registration = {c_type}()"),
            format!("registration.size = cSize(of: {c_type}.self)"),
        ];
        let TypeKind::Callback { params, .. } = &stream.callback.kind else {
            return Err(format!("`{}` is no callback", stream.callback.id));
        };
        let members = c_abi::callback_params(self.model, params)?;
        let closure_params: Vec<String> = members.iter().map(|member| names::member(&member.name)).collect();
        let send = if stream.stream.batch {
            let [param] = params.as_slice() else {
                return Err(format!("`{}` batches no list", stream.callback.id));
            };
            let mut index = 1;
            let (value, _) = self.callback_arg(param, &members, &mut index)?;
            format!("StreamSink<{item}>.sendEach(userData) {{\n    try {value}\n  }}")
        } else {
            let item_def = self.model.ty(&stream.stream.item)?;
            let TypeKind::Record { fields, .. } = &item_def.kind else {
                return Err(format!("`{}` is no record", item_def.id));
            };
            let mut index = 1;
            let mut args = Vec::new();
            let mut owned = String::new();
            let mut throws = false;
            for (param, field) in params.iter().zip(fields) {
                let (value, fails) = self.callback_arg(param, &members, &mut index)?;
                throws |= fails;
                let field_name = names::member(&field.name);
                // An object that the call gives is the stream's before any
                // other argument is read, so that a failure to read one drops
                // the object, whose library gets its default answer.
                let gives_object = param.pass == Pass::Owned
                    && matches!(&param.ty, TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }));
                if gives_object {
                    let local = format!("owned{}", names::ty(&field.name));
                    let _ = writeln!(owned, "    let {local} = {value}");
                    args.push(format!("{field_name}: {local}"));
                } else {
                    args.push(format!("{field_name}: {value}"));
                }
            }
            let head = if owned.is_empty() { String::new() } else { "return ".to_owned() };
            let construct = call_lines(&format!("{head}{}{item}", attempt(throws)), &args, 4);
            format!("StreamSink<{item}>.send(userData) {{\n{owned}{construct}  }}")
        };
        lines.push(format!("registration.callback = {{ {} in", closure_params.join(", ")));
        lines.push(format!("  {send}"));
        lines.push("}".to_owned());
        lines.push("registration.user_data = arena.adopt(StreamSink(stream))".to_owned());
        lines.push("registration.release_user_data = releaseUserData".to_owned());
        for field in stream.fields {
            for line in self.field_to_c(stream.registration, field)? {
                lines.push(line.replace("raw.", "registration."));
            }
        }
        let _ = stream.optional_callback;
        Ok(lines)
    }

    /// The closure that revokes a stream's registration with `revoke`, as
    /// the stream's consumer ends it first.
    fn revoke_closure(revoke: &Function) -> Result<String, String> {
        let mut args = Vec::new();
        if revoke.owner.is_some() {
            args.push("handle.raw".to_owned());
        }
        let completion = match &revoke.result {
            None => None,
            Some(TypeRef::Completion(None)) if c_abi::completion_nullable(revoke) => Some("nil"),
            Some(TypeRef::Completion(None)) => Some("Arena().completion(Pending<Void>(), completionNone)"),
            Some(other) => return Err(format!("`{}` revokes with a {other:?}", revoke.id)),
        };
        args.extend(completion.map(ToOwned::to_owned));
        if !revoke.params.is_empty() {
            return Err(format!("`{}` takes parameters, which no revocation can give", revoke.id));
        }
        args.push("$0".to_owned());
        let open = if revoke.owner.is_some() { "{ [handle] in" } else { "{" };
        Ok(format!("{open}\n  callIgnoringFailure {{ {}({}) }}\n}}", revoke.c, args.join(", ")))
    }

    fn plain_doc(doc: &Doc) -> String {
        doc.summary.clone()
    }
}

/// How a callback's or a result's object crosses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lend {
    /// The library lends its handle.
    Lent,
    /// The library gives a new handle, the caller's to release.
    Owned,
}

/// What a doc says of a stream that a function returns.
fn stream_note(stream: &Stream, command: bool, revocable: bool) -> String {
    let mut note = String::from(
        "Returns an ``EventStream`` of the callback's calls, which ends when the library stops sending them, as when \
         another call takes its place.",
    );
    if command {
        note.push_str(
            " The function sends the command that registers the callback before it returns: when the command fails, \
             the stream throws its error after the items that wait.",
        );
    }
    let _ = revocable;
    let _ = write!(
        note,
        " At most {} items wait: {}",
        stream.capacity,
        match stream.overflow {
            Overflow::DropOldest => "a full stream drops the oldest, and counts it in ``EventStream/dropped``.",
            Overflow::DropNewest => "a full stream drops the newest, and counts it in ``EventStream/dropped``.",
            Overflow::Fail =>
                "a stream that would hold more throws ``MapLibreError/Kind/streamOverflow`` once you have the items \
                 that wait, which ends it.",
        }
    );
    note
}

/// Whether `def` is an object that a scope holds, such as a view that a
/// method begins: a single-phase object whose release ends the scope, which
/// `#[ffi::object(c_release = "..")]` names. Swift closes it with `close()`
/// to end the scope before the object goes away.
fn is_scoped(def: &TypeDef) -> bool {
    matches!(def.kind, TypeKind::Object { phases: Phases::One })
        && def.c.release.as_ref().is_some_and(|release| *release != c::release(&def.id))
}

/// `body` without its `do`-`catch` when nothing in the `do` throws.
fn without_needless_catch(body: Vec<String>) -> Vec<String> {
    let Some(start) = body.iter().position(|line| line == "do throws(MapLibreError) {") else { return body };
    let Some(end) = body.iter().position(|line| line == "} catch {") else { return body };
    if body[start..end].iter().any(|line| line.contains("try ")) {
        return body;
    }
    let mut out: Vec<String> = body[..start].to_vec();
    out.extend(body[start + 1..end].iter().map(|line| line.strip_prefix("  ").unwrap_or(line).to_owned()));
    // The catch's body and its closing brace.
    out.extend(body.iter().skip(end + 3).cloned());
    out
}

/// `try ` when `throws`.
fn attempt(throws: bool) -> &'static str {
    if throws { "try " } else { "" }
}

/// `lines` with `indent` more spaces on each.
fn indent_lines(lines: &str, indent: usize) -> String {
    let pad = " ".repeat(indent);
    lines
        .lines()
        .map(|line| if line.is_empty() { String::new() } else { format!("{pad}{line}") })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A C call of `function` with `args` and the diagnostic, `$0`, or the
/// text buffer's parameters, on one line when it fits.
fn call_text(function: &str, args: &[String], text: bool) -> String {
    let mut all: Vec<String> = args.to_vec();
    if text {
        all.extend(["text", "capacity", "length", "diagnostic"].map(ToOwned::to_owned));
    } else {
        all.push("$0".to_owned());
    }
    let one = format!("{function}({})", all.join(", "));
    if one.len() + 8 <= WIDTH && !one.contains('\n') {
        return one;
    }
    let mut out = format!("{function}(\n");
    for (index, arg) in all.iter().enumerate() {
        let comma = if index + 1 < all.len() { "," } else { "" };
        for (line_index, line) in arg.lines().enumerate() {
            if line_index > 0 {
                out.push('\n');
            }
            out.push_str("  ");
            out.push_str(line);
        }
        out.push_str(comma);
        out.push('\n');
    }
    out.push(')');
    out
}

/// A call of `head` with `args`, at `indent` spaces, on one line when it
/// fits, and otherwise one argument per line.
fn call_lines(head: &str, args: &[String], indent: usize) -> String {
    let pad = " ".repeat(indent);
    let one = format!("{pad}{head}({})\n", args.join(", "));
    if one.len() <= WIDTH + 1 {
        return one;
    }
    let mut out = format!("{pad}{head}(\n");
    for (index, arg) in args.iter().enumerate() {
        let comma = if index + 1 < args.len() { "," } else { "" };
        let _ = writeln!(out, "{pad}  {arg}{comma}");
    }
    let _ = writeln!(out, "{pad})");
    out
}

/// A declaration `head(params)tail`, at `indent` spaces, on one line when
/// it fits with its ` {`, and otherwise one parameter per line.
fn declaration(head: &str, params: &[String], tail: &str, indent: usize) -> String {
    let one = format!("{head}({}){tail}", params.join(", "));
    if one.len() + 2 <= WIDTH || params.is_empty() {
        return one;
    }
    let pad = " ".repeat(indent);
    let mut out = format!("{head}(\n");
    for (index, param) in params.iter().enumerate() {
        let comma = if index + 1 < params.len() { "," } else { "" };
        let _ = writeln!(out, "{pad}  {param}{comma}");
    }
    let _ = write!(out, "{pad}){tail}");
    out
}

/// A primitive's Swift type, which is also its C type's in Swift.
fn prim(prim: Prim) -> &'static str {
    match prim {
        Prim::Bool => "Bool",
        Prim::U8 => "UInt8",
        Prim::U16 => "UInt16",
        Prim::U32 => "UInt32",
        Prim::U64 => "UInt64",
        Prim::I8 => "Int8",
        Prim::I16 => "Int16",
        Prim::I32 => "Int32",
        Prim::I64 => "Int64",
        Prim::F32 => "Float",
        Prim::F64 => "Double",
        Prim::Usize => "Int",
    }
}

/// A C type as Swift imports it.
fn c_type(ty: &CType) -> String {
    match ty {
        CType::Scalar("char", _) => "CChar".to_owned(),
        CType::Scalar("size_t", _) => "Int".to_owned(),
        CType::Scalar(_, rust) => match *rust {
            "bool" => "Bool".to_owned(),
            "u8" => "UInt8".to_owned(),
            "u16" => "UInt16".to_owned(),
            "u32" => "UInt32".to_owned(),
            "u64" => "UInt64".to_owned(),
            "i8" => "Int8".to_owned(),
            "i16" => "Int16".to_owned(),
            "i32" => "Int32".to_owned(),
            "i64" => "Int64".to_owned(),
            "f32" => "Float".to_owned(),
            "f64" => "Double".to_owned(),
            other => other.to_owned(),
        },
        CType::Named(name) => name.clone(),
        CType::Array { of, .. } => c_type(of),
        CType::Void => "Void".to_owned(),
        CType::Pointer { to, mutable } => match (&**to, mutable) {
            (CType::Void, true) => "UnsafeMutableRawPointer?".to_owned(),
            (CType::Void, false) => "UnsafeRawPointer?".to_owned(),
            (to, true) => format!("UnsafeMutablePointer<{}>?", c_type(to)),
            (to, false) => format!("UnsafePointer<{}>?", c_type(to)),
        },
    }
}

const FILE_HEADER: &str = "// MapLibre Native for Swift: the binding of mln-rs's C API.
//
// Generated from mln-rs's binding model by `binding-gen emit swift`; don't
// edit it.
";

const DUMP_HEADER: &str = "// The public API of the Swift binding, from `binding-gen emit swift`: the
// public declarations of its handwritten runtime and of its generated
// sources, without their bodies.
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;

    /// What the emitter writes for every kind of item, as the snapshot in
    /// tests/fixtures/surface/swift has it.
    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the fixtures, which the device's copy of this package lacks"
    )]
    fn the_fixture_surface_emits_its_snapshot() {
        let api = snapshot::surface();
        let mut outputs: Vec<(PathBuf, String)> =
            emit(&api).unwrap().into_iter().map(|output| (output.path, output.contents)).collect();
        let dump = api_dump(&api, &snapshot::swift_runtime()).unwrap();
        outputs.push((PathBuf::from("api.txt"), dump.contents));
        snapshot::check_dir(&snapshot::fixtures().join("surface/swift"), &outputs);
    }

    #[test]
    fn long_declarations_take_a_line_for_each_parameter() {
        let params = vec!["first: Int".to_owned(), "second: String".to_owned()];
        assert_eq!(
            declaration("  public func short", &params, " throws", 2),
            "  public func short(first: Int, second: String) throws"
        );
        let long: Vec<String> = (0..6).map(|index| format!("parameterNumber{index}: SomeLongTypeName")).collect();
        assert_eq!(
            declaration("  public func long", &long[..2], "", 2),
            "  public func long(parameterNumber0: SomeLongTypeName, parameterNumber1: SomeLongTypeName)"
        );
        let broken = declaration("  public func long", &long, " -> Int", 2);
        assert!(broken.starts_with("  public func long(\n    parameterNumber0: SomeLongTypeName,\n"));
        assert!(broken.ends_with("    parameterNumber5: SomeLongTypeName\n  ) -> Int"));
    }

    #[test]
    fn c_types_take_swifts_imported_names() {
        let cases = [
            (CType::Scalar("uint32_t", "u32"), "UInt32"),
            (CType::Scalar("size_t", "usize"), "Int"),
            (CType::named("mln_buffer_view"), "mln_buffer_view"),
            (CType::Pointer { to: Box::new(CType::Void), mutable: true }, "UnsafeMutableRawPointer?"),
            (
                CType::Pointer { to: Box::new(CType::named("mln_completion")), mutable: false },
                "UnsafePointer<mln_completion>?",
            ),
        ];
        for (ty, expected) in cases {
            assert_eq!(c_type(&ty), expected);
        }
    }
}
