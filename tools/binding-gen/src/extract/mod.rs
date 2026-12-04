//! The extractor: the binding surface's annotated Rust sources, read as
//! text, as the model.
//!
//! It starts at the surface's `mod.rs`, whose `mod x;` items are the
//! model's modules in order, and follows each module's own `mod y;` items
//! to `y.rs` or `y/mod.rs`. It reads every file whatever `#[cfg]` says, so
//! one pass covers every platform. Each item under an `#[ffi::*]` attribute
//! lowers through `mln_ffi_model`'s front-end, which the attribute macros
//! check the same items with; then `resolve` checks what needs several
//! items and resolves references and intra-doc links to ids.

mod resolve;

use std::fmt;
use std::path::{Path, PathBuf};

use mln_ffi_model::frontend::{self, Lowered};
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
            Item::Mod(module) if module.content.is_none() => {
                let name = module.ident.to_string();
                let path = module_file(api_dir, &name);
                let Some(module_file) = extractor.parse(&path) else { continue };
                let at = Location { file: extractor.display(&path), line: 1, column: 1 };
                match frontend::module_doc(&module_file.attrs, module.span()) {
                    Ok(doc) => {
                        modules.push(Module { name: name.clone(), doc });
                        module_locations.push(at);
                    }
                    Err(error) => extractor.errors.push(format!("{at}: {error}")),
                }
                let dir = path.with_extension("");
                extractor.items(&name, &path, &dir, &module_file.items);
            }
            Item::Mod(module) => {
                extractor.error(&root, module.span(), "a module of the binding surface is a file of its own");
            }
            item => extractor.not_annotated(&root, item, "`mod.rs` declares the modules of the binding surface"),
        }
    }
    let api =
        Api { format: FORMAT, epoch: epoch.unwrap_or_default(), modules, types: Vec::new(), functions: Vec::new() };
    let mut errors = extractor.errors;
    let api = resolve::resolve(api, extractor.items, &module_locations, &mut errors);
    if errors.is_empty() { Ok(api) } else { Err(Errors(errors)) }
}

/// The file of module `name` of the directory `dir`.
fn module_file(dir: &Path, name: &str) -> PathBuf {
    let file = dir.join(format!("{name}.rs"));
    if file.exists() { file } else { dir.join(name).join("mod.rs") }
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
        for item in items {
            match item {
                Item::Mod(inner) => {
                    if let Some((_, items)) = &inner.content {
                        self.items(module, path, &dir.join(inner.ident.to_string()), items);
                    } else {
                        let file = module_file(dir, &inner.ident.to_string());
                        if let Some(parsed) = self.parse(&file) {
                            self.items(module, &file, &file.with_extension(""), &parsed.items);
                        }
                    }
                }
                Item::Use(item) => self.forbid_alias(path, &item.tree),
                item => self.item(module, path, item),
            }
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
        item => item.span(),
    }
}

#[cfg(test)]
mod tests;
