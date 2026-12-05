//! The extractor: the binding surface's annotated Rust sources, read as
//! text, as the model.
//!
//! It starts at the surface's `mod.rs`, whose `mod x;` items are the
//! model's modules in order, and follows each module's own `mod y;` items
//! to their files as rustc does, `#[path]` included. It reads every file
//! whatever `#[cfg]` says, so one pass covers every platform, but skips
//! `#[cfg(test)]` modules, and a module of the surface has no `#[cfg]`, as
//! it exists on every platform. Each item under an `#[ffi::*]` attribute
//! lowers through `mln_ffi_model`'s front-end, which the attribute macros
//! check the same items with; then `resolve` checks what needs several
//! items and resolves references and intra-doc links to ids, and
//! `mln_ffi_model::c` records the items' C names.

mod resolve;

use std::fmt;
use std::path::{Path, PathBuf};

use mln_ffi_model::c;
use mln_ffi_model::frontend::{self, Lowered};
use mln_ffi_model::index::{Index, Segment};
use mln_ffi_model::schema::{Api, FORMAT, Module};
use syn::spanned::Spanned;
use syn::{Item, UseTree};

/// The errors of an extraction, each as `file:line:column: message`.
#[derive(Debug)]
pub struct Errors(pub Vec<String>);

impl fmt::Display for Errors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for Errors {}

/// Where an item is, for errors about it.
#[derive(Clone, Debug)]
pub(crate) struct Location {
    file: String,
    line: usize,
    column: usize,
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file, self.line, self.column)
    }
}

/// The model of the surface whose `mod.rs` is in `api_dir`. Errors name
/// files relative to `display_root`.
///
/// # Errors
///
/// Every error that the sources have, in source order, with what can't be
/// read.
pub fn extract(api_dir: &Path, display_root: &Path) -> Result<Api, Errors> {
    let mut extractor = Extractor { display_root, errors: Vec::new(), items: Vec::new() };
    let root = api_dir.join("mod.rs");
    let Some(file) = extractor.parse(&root) else { return Err(Errors(extractor.errors)) };
    let epoch = extractor.epoch(&root, &file);
    let mut modules = Vec::new();
    let mut module_locations = Vec::new();
    for item in &file.items {
        match item {
            Item::Mod(module) if is_test(&module.attrs) => {}
            Item::Mod(module) if module.attrs.iter().any(|attr| attr.path().is_ident("cfg")) => {
                extractor.error(
                    &root,
                    module.span(),
                    "a module of the binding surface exists on every platform: no `#[cfg]`",
                );
            }
            Item::Mod(module) if module.content.is_none() => {
                let name = module.ident.to_string();
                let Some(path) = extractor.module_path(&root, api_dir, api_dir, module) else { continue };
                let Some(module_file) = extractor.parse(&path) else { continue };
                let at = Location { file: extractor.display(&path), line: 1, column: 1 };
                match frontend::module_doc(&module_file.attrs, module.span()) {
                    Ok(doc) => {
                        modules.push(Module { name: name.clone(), doc });
                        module_locations.push(at);
                    }
                    Err(error) => extractor.errors.push(format!("{at}: {error}")),
                }
                let dir = submodule_dir(&path, path_attr(&module.attrs).is_some());
                extractor.items(&name, &path, &dir, &module_file.items);
            }
            Item::Mod(module) => {
                extractor.error(&root, module.span(), "a module of the binding surface is a file of its own");
            }
            item => extractor.not_annotated(&root, item, "`mod.rs` declares the modules of the binding surface"),
        }
    }
    let api = Api {
        format: FORMAT,
        epoch: epoch.unwrap_or_default(),
        modules,
        types: Vec::new(),
        functions: Vec::new(),
        constants: Vec::new(),
    };
    let mut errors = extractor.errors;
    let resolve::Resolved { mut api, overrides, locations } =
        resolve::resolve(api, extractor.items, &module_locations, &mut errors);
    if let Err(projection) = c::project(&mut api, &overrides) {
        for error in projection {
            match locations.get(&error.id) {
                Some(at) => errors.push(format!("{at}: {}", error.message)),
                None => errors.push(format!("`{}`: {}", error.id, error.message)),
            }
        }
    }
    // Each link that the resolver rejects stays as it was, which this would
    // report again.
    if errors.is_empty() {
        dangling_links(&api, &mut errors);
    }
    if errors.is_empty() { Ok(api) } else { Err(Errors(errors)) }
}

/// Adds an error for each intra-doc link of `api`'s docs that names no item
/// of the model, which no emitter could render as its own name for it.
fn dangling_links(api: &Api, errors: &mut Vec<String>) {
    let Ok(json) = serde_json::to_string(api) else {
        errors.push("the binding model doesn't serialize".to_owned());
        return;
    };
    let index = Index::new(api);
    for segment in index.segments(&json) {
        if let Segment::Link { id, target: None, .. } = segment {
            errors.push(format!("the intra-doc link `{id}` names no item of the binding model"));
        }
    }
}

/// The file of module `name` of the directory `dir`.
fn module_file(dir: &Path, name: &str) -> PathBuf {
    let file = dir.join(format!("{name}.rs"));
    if file.exists() { file } else { dir.join(name).join("mod.rs") }
}

/// The directory of the submodules of the module in `file`: its own
/// directory for a `mod.rs` or a file that `#[path]` names, and otherwise
/// the directory named for the file.
fn submodule_dir(file: &Path, by_path: bool) -> PathBuf {
    let parent = || file.parent().map(Path::to_path_buf).unwrap_or_default();
    if by_path || file.file_name().is_some_and(|name| name == "mod.rs") { parent() } else { file.with_extension("") }
}

/// The value of a `#[path = ".."]` attribute among `attrs`.
fn path_attr(attrs: &[syn::Attribute]) -> Option<&syn::Attribute> {
    attrs.iter().find(|attr| attr.path().is_ident("path"))
}

/// Whether `attrs` have `#[cfg(test)]`: test code isn't the surface's.
fn is_test(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| attr.path().is_ident("cfg") && attr.parse_args::<syn::Ident>().is_ok_and(|ident| ident == "test"))
}

struct Extractor<'a> {
    display_root: &'a Path,
    errors: Vec<String>,
    /// Each annotated item's model items, with where it is.
    items: Vec<(Location, Lowered)>,
}

impl Extractor<'_> {
    fn parse(&mut self, path: &Path) -> Option<syn::File> {
        let display = self.display(path);
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                self.errors.push(format!("{display}: {error}"));
                return None;
            }
        };
        match syn::parse_file(&text) {
            Ok(file) => Some(file),
            Err(error) => {
                self.syn_errors(path, error);
                None
            }
        }
    }

    /// The surface's epoch, from `pub const EPOCH: u32 = n;` in its
    /// `mod.rs`.
    fn epoch(&mut self, path: &Path, file: &syn::File) -> Option<u32> {
        let epoch = file.items.iter().find_map(|item| match item {
            Item::Const(item) if item.ident == "EPOCH" => Some(item),
            _ => None,
        });
        let value = epoch.and_then(|item| match &*item.expr {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(value), .. }) => value.base10_parse::<u32>().ok(),
            _ => None,
        });
        if value.is_none() {
            let span = epoch.map_or_else(proc_macro2::Span::call_site, Spanned::span);
            self.error(path, span, "the surface's `mod.rs` declares its epoch: `pub const EPOCH: u32 = 0;`");
        }
        value
    }

    /// Collects the annotated items among `items` of module `module`, in
    /// the file `path`, whose submodules are in `dir`.
    fn items(&mut self, module: &str, path: &Path, dir: &Path, items: &[Item]) {
        self.items_in(module, path, dir, None, items);
    }

    /// As [`Self::items`], for the items of an inline module when `inline`
    /// is its directory, where its `#[path]`s are relative to.
    fn items_in(&mut self, module: &str, path: &Path, dir: &Path, inline: Option<&Path>, items: &[Item]) {
        for item in items {
            match item {
                Item::Mod(inner) if is_test(&inner.attrs) => {}
                Item::Mod(inner) => {
                    let inner_dir = dir.join(inner.ident.to_string());
                    if let Some((_, items)) = &inner.content {
                        self.items_in(module, path, &inner_dir, Some(&inner_dir), items);
                        continue;
                    }
                    // A `#[path]` outside an inline module is relative to the
                    // directory of the file that declares it.
                    let path_dir = inline.map_or_else(|| submodule_dir(path, true), Path::to_path_buf);
                    let Some(file) = self.module_path(path, dir, &path_dir, inner) else { continue };
                    if let Some(parsed) = self.parse(&file) {
                        let dir = submodule_dir(&file, path_attr(&inner.attrs).is_some());
                        self.items(module, &file, &dir, &parsed.items);
                    }
                }
                Item::Use(item) => self.forbid_alias(path, &item.tree),
                item => self.item(module, path, item),
            }
        }
    }

    /// The file of `module`, declared in the file `path`: by its
    /// `#[path]`, relative to `path_dir`, or by its name in `dir`.
    fn module_path(&mut self, path: &Path, dir: &Path, path_dir: &Path, module: &syn::ItemMod) -> Option<PathBuf> {
        let Some(attr) = path_attr(&module.attrs) else { return Some(module_file(dir, &module.ident.to_string())) };
        if let syn::Meta::NameValue(syn::MetaNameValue {
            value: syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(file), .. }),
            ..
        }) = &attr.meta
        {
            Some(path_dir.join(file.value()))
        } else {
            self.error(path, attr.span(), "`#[path]` names a file: `#[path = \"file.rs\"]`");
            None
        }
    }

    fn item(&mut self, module: &str, path: &Path, item: &Item) {
        let mut item = item.clone();
        let Some(attrs) = attrs_mut(&mut item) else { return };
        let Some(index) = attrs.iter().position(|attr| frontend::item_attr(attr).is_some()) else { return };
        let attr = attrs.remove(index);
        let kind = match frontend::item_attr(&attr) {
            Some(Ok(kind)) => kind,
            Some(Err(error)) => return self.syn_errors(path, error),
            None => return,
        };
        let at = self.location(path, item_ident_span(&item));
        match frontend::lower(kind, frontend::attr_args(&attr), &item, module) {
            Ok(lowered) => self.items.push((at, lowered)),
            Err(error) => self.syn_errors(path, error),
        }
    }

    fn not_annotated(&mut self, path: &Path, item: &Item, message: &str) {
        let mut item = item.clone();
        if let Some(attrs) = attrs_mut(&mut item)
            && attrs.iter().any(|attr| frontend::item_attr(attr).is_some())
        {
            self.error(path, item.span(), message);
        }
    }

    /// Rejects `use .. as ..`: names resolve by their last segment, so an
    /// alias would hide what a name means.
    fn forbid_alias(&mut self, path: &Path, tree: &UseTree) {
        match tree {
            UseTree::Path(inner) => self.forbid_alias(path, &inner.tree),
            UseTree::Group(group) => group.items.iter().for_each(|tree| self.forbid_alias(path, tree)),
            UseTree::Rename(rename) if rename.rename != "_" => {
                self.error(
                    path,
                    rename.span(),
                    "the binding surface names items by their own names: no `use .. as ..`",
                );
            }
            _ => {}
        }
    }

    fn location(&self, path: &Path, span: proc_macro2::Span) -> Location {
        let start = span.start();
        Location { file: self.display(path), line: start.line, column: start.column + 1 }
    }

    fn error(&mut self, path: &Path, span: proc_macro2::Span, message: &str) {
        let at = self.location(path, span);
        self.errors.push(format!("{at}: {message}"));
    }

    fn syn_errors(&mut self, path: &Path, error: syn::Error) {
        for error in error {
            let at = self.location(path, error.span());
            self.errors.push(format!("{at}: {error}"));
        }
    }

    fn display(&self, path: &Path) -> String {
        let relative = path.strip_prefix(self.display_root).unwrap_or(path);
        relative.to_string_lossy().replace('\\', "/")
    }
}

fn attrs_mut(item: &mut Item) -> Option<&mut Vec<syn::Attribute>> {
    match item {
        Item::Struct(item) => Some(&mut item.attrs),
        Item::Enum(item) => Some(&mut item.attrs),
        Item::Impl(item) => Some(&mut item.attrs),
        Item::Trait(item) => Some(&mut item.attrs),
        Item::Fn(item) => Some(&mut item.attrs),
        Item::Const(item) => Some(&mut item.attrs),
        _ => None,
    }
}

fn item_ident_span(item: &Item) -> proc_macro2::Span {
    match item {
        Item::Struct(item) => item.ident.span(),
        Item::Enum(item) => item.ident.span(),
        Item::Impl(item) => item.self_ty.span(),
        Item::Trait(item) => item.ident.span(),
        Item::Fn(item) => item.sig.ident.span(),
        Item::Const(item) => item.ident.span(),
        item => item.span(),
    }
}

#[cfg(test)]
mod tests;
