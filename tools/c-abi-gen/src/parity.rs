//! `c-abi-gen parity <dir>`: checks the C headers that tools/binding-gen
//! writes under `<dir>/maplibre_native_c`, with
//! `binding-gen emit c --headers <dir>`, against the handwritten headers in
//! `ffi/c/include`.
//!
//! bindgen reads each generated header, and the handwritten ones, and each
//! item of the generated header is compared with the handwritten item of its
//! name without their docs: a struct's or union's members, with their names,
//! order and types, a constant's type and value, a typedef, and a function's
//! signature with its parameters' names. A difference, or an item that the
//! handwritten headers lack, fails the check. For a header that the model
//! generates whole ([`FULL`]), so does a handwritten item of that header that
//! the generated one lacks. Docs that differ are printed, but pass.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;

use quote::ToTokens;
use syn::{Attribute, ForeignItem, ForeignItemFn, Item};

use crate::{Bindgen, bindgen_items};

/// The headers that the model generates whole.
const FULL: [&str; 2] = ["logging.h", "style_expression.h"];

/// An item as the check compares it: its tokens without docs, and its docs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Compared {
    tokens: String,
    docs: String,
}

/// The items of bindgen's output, by name.
pub(crate) type Items = BTreeMap<String, Compared>;

/// What a comparison found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) failures: Vec<String>,
    pub(crate) advisories: Vec<String>,
}

/// Runs the check of the generated headers under `dir` against the
/// handwritten headers in `include_dir`, which `headers` lists.
pub(crate) fn run(dir: &Path, include_dir: &Path, headers: &[String]) -> Result<(), Box<dyn Error>> {
    let generated_dir = dir.join("maplibre_native_c");
    let mut fragments = Vec::new();
    for entry in fs::read_dir(&generated_dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "h") {
            let name = path.file_name().and_then(|name| name.to_str()).ok_or("a header name is not UTF-8")?;
            fragments.push(name.to_owned());
        }
    }
    fragments.sort();
    let handwritten = items(bindgen_items(&Bindgen::headers(include_dir, headers, ".*"))?);
    // A generated header includes the handwritten headers beside it, such
    // as `base.h`, and the generated ones of other modules.
    let own_dir = include_dir.join("maplibre_native_c");
    let mut report = Report::default();
    for fragment in &fragments {
        let pattern = format!(r"maplibre_native_c[/\\]{}", crate::regex_escape(fragment));
        let header = [format!("maplibre_native_c/{fragment}")];
        let fragment_bindgen = |recursive| Bindgen {
            include_dirs: vec![dir, include_dir, &own_dir],
            allowlist_root: dir,
            headers: &header,
            allowlist: &pattern,
            recursive,
        };
        // The fragment's own items, as bindgen writes them once it has read
        // the types they name: only then can it tell that a union's members
        // are `Copy`, as a union's must be.
        let own = items(bindgen_items(&fragment_bindgen(false))?);
        let mut all = items(bindgen_items(&fragment_bindgen(true))?);
        let generated: Items = own.into_keys().filter_map(|name| all.remove(&name).map(|item| (name, item))).collect();
        let whole = if FULL.contains(&fragment.as_str()) {
            Some(items(bindgen_items(&Bindgen {
                include_dirs: vec![include_dir],
                allowlist_root: include_dir,
                headers,
                allowlist: &pattern,
                recursive: false,
            })?))
        } else {
            None
        };
        let found = compare(fragment, &generated, &handwritten, whole.as_ref());
        report.failures.extend(found.failures);
        report.advisories.extend(found.advisories);
    }
    for advisory in &report.advisories {
        println!("note: {advisory}");
    }
    for failure in &report.failures {
        eprintln!("error: {failure}");
    }
    if report.failures.is_empty() {
        println!("{} generated headers match the handwritten ones", fragments.len());
        Ok(())
    } else {
        Err(format!("{} generated declarations differ from the handwritten headers", report.failures.len()).into())
    }
}

/// Compares the items of generated header `fragment` with the handwritten
/// headers' items, and with the items of its own handwritten header, `whole`,
/// when the model generates it whole.
pub(crate) fn compare(fragment: &str, generated: &Items, handwritten: &Items, whole: Option<&Items>) -> Report {
    let mut report = Report::default();
    for (name, item) in generated {
        match handwritten.get(name) {
            None => report.failures.push(format!("{fragment}: {name} isn't in the handwritten headers")),
            Some(theirs) if theirs.tokens != item.tokens => report.failures.push(format!(
                "{fragment}: {name} differs:\n  generated:   {}\n  handwritten: {}",
                item.tokens, theirs.tokens
            )),
            Some(theirs) if theirs.docs != item.docs => report.advisories.push(format!(
                "{fragment}: {name}'s docs differ:\n  generated:   {}\n  handwritten: {}",
                item.docs, theirs.docs
            )),
            Some(_) => {}
        }
    }
    for name in whole.into_iter().flat_map(Items::keys) {
        if !generated.contains_key(name) {
            report.failures.push(format!("{fragment}: the generated header lacks {name}"));
        }
    }
    report
}

/// bindgen's items by name, each without its docs.
pub(crate) fn items(items: Vec<Item>) -> Items {
    let mut out = Items::new();
    for item in items {
        match item {
            Item::ForeignMod(foreign) => {
                for foreign_item in foreign.items {
                    if let ForeignItem::Fn(function) = foreign_item {
                        out.insert(function.sig.ident.to_string(), compared_fn(function));
                    }
                }
            }
            item => {
                if let Some(name) = item_name(&item) {
                    out.insert(name, compared(item));
                }
            }
        }
    }
    out
}

fn item_name(item: &Item) -> Option<String> {
    match item {
        Item::Struct(item) => Some(item.ident.to_string()),
        Item::Union(item) => Some(item.ident.to_string()),
        Item::Enum(item) => Some(item.ident.to_string()),
        Item::Type(item) => Some(item.ident.to_string()),
        Item::Const(item) => Some(item.ident.to_string()),
        Item::Static(item) => Some(item.ident.to_string()),
        Item::Fn(item) => Some(item.sig.ident.to_string()),
        _ => None,
    }
}

fn compared(mut item: Item) -> Compared {
    let mut docs = Vec::new();
    match &mut item {
        Item::Struct(item) => {
            strip(&mut item.attrs, &mut docs);
            item.fields.iter_mut().for_each(|field| strip(&mut field.attrs, &mut docs));
        }
        Item::Union(item) => {
            strip(&mut item.attrs, &mut docs);
            item.fields.named.iter_mut().for_each(|field| strip(&mut field.attrs, &mut docs));
        }
        Item::Enum(item) => strip(&mut item.attrs, &mut docs),
        Item::Type(item) => strip(&mut item.attrs, &mut docs),
        Item::Const(item) => strip(&mut item.attrs, &mut docs),
        Item::Static(item) => strip(&mut item.attrs, &mut docs),
        Item::Fn(item) => strip(&mut item.attrs, &mut docs),
        _ => {}
    }
    Compared { tokens: item.into_token_stream().to_string(), docs: docs.join(" | ") }
}

fn compared_fn(mut function: ForeignItemFn) -> Compared {
    let mut docs = Vec::new();
    strip(&mut function.attrs, &mut docs);
    Compared { tokens: function.into_token_stream().to_string(), docs: docs.join(" | ") }
}

/// Takes the doc attributes out of `attrs`, and adds their text to `docs`
/// with its whitespace collapsed. Takes out derives too: bindgen derives what
/// it can tell of the types it reads, which a generated header names from
/// other headers.
fn strip(attrs: &mut Vec<Attribute>, docs: &mut Vec<String>) {
    let mut text = Vec::new();
    attrs.retain(|attr| {
        if attr.path().is_ident("derive") {
            return false;
        }
        if !attr.path().is_ident("doc") {
            return true;
        }
        if let syn::Meta::NameValue(value) = &attr.meta
            && let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(doc), .. }) = &value.value
        {
            text.push(doc.value());
        }
        false
    });
    let text = text.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        docs.push(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> Items {
        items(syn::parse_file(source).unwrap().items)
    }

    #[test]
    fn generated_items_match_the_handwritten_ones_but_for_docs() {
        let handwritten = parse(
            r#"
            #[doc = " The severity of a log message."]
            pub type mln_log_severity = u32;
            pub const MLN_LOG_SEVERITY_INFO: mln_log_severity = 1;
            #[repr(C)]
            pub struct mln_log_handler {
                pub size: u32,
                #[doc = " The severities that also go to the platform's log."]
                pub platform_severities: mln_log_severity_flags,
            }
            unsafe extern "C" {
                pub fn mln_log_clear_callback(out_diagnostic: *mut mln_diagnostic) -> mln_status;
            }
            "#,
        );
        // Each case's generated items, and the start of the failure or
        // advisory it reports, if any.
        let cases: [(&str, Option<&str>, Option<&str>); 6] = [
            (
                r#"
                #[doc = " The severity of"]
                #[doc = " a log message."]
                pub type mln_log_severity = u32;
                "#,
                None,
                None,
            ),
            (
                r#"
                #[doc = " A severity."]
                pub type mln_log_severity = u32;
                "#,
                None,
                Some("logging.h: mln_log_severity's docs differ"),
            ),
            (
                "pub const MLN_LOG_SEVERITY_INFO: mln_log_severity = 2;",
                Some("logging.h: MLN_LOG_SEVERITY_INFO differs"),
                None,
            ),
            (
                "#[repr(C)] pub struct mln_log_handler { pub size: u32, pub platform_severities: u64 }",
                Some("logging.h: mln_log_handler differs"),
                None,
            ),
            (
                r#"unsafe extern "C" { pub fn mln_log_clear_callback(diagnostic: *mut mln_diagnostic) -> mln_status; }"#,
                Some("logging.h: mln_log_clear_callback differs"),
                None,
            ),
            ("pub type mln_log_level = u32;", Some("logging.h: mln_log_level isn't in the handwritten headers"), None),
        ];
        for (generated, failure, advisory) in cases {
            let report = compare("logging.h", &parse(generated), &handwritten, None);
            let starts = |found: &[String], expected: Option<&str>| match expected {
                None => found.is_empty(),
                Some(expected) => found.len() == 1 && found[0].starts_with(expected),
            };
            assert!(starts(&report.failures, failure), "{generated}: {report:?}");
            assert!(starts(&report.advisories, advisory), "{generated}: {report:?}");
        }
    }

    #[test]
    fn a_whole_header_has_every_handwritten_item() {
        let handwritten = parse("pub type mln_log_severity = u32; pub type mln_log_event = u32;");
        let generated = parse("pub type mln_log_severity = u32;");
        let report = compare("logging.h", &generated, &handwritten, Some(&handwritten));
        assert_eq!(report.failures, ["logging.h: the generated header lacks mln_log_event"]);
        assert_eq!(compare("logging.h", &generated, &handwritten, None).failures, Vec::<String>::new());
    }
}
