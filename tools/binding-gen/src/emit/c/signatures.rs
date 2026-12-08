//! `signatures.rs` of the exports: a compile-time check that each export
//! has the signature that its header declares.
//!
//! The header and the export lower a function apart, the header from
//! `c_abi::signature` and the export from its own reading of the model, and
//! C's unmangled symbols would link either way. Each check names the export
//! as a function pointer of the header's type, from the header's
//! declarations (`header::Declaration`), so rustc fails the build when the
//! two disagree.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::header::Declaration;
use super::rust::head;
use super::types::rust;
use crate::emit::c_abi::{CType, Returns};

/// `signatures.rs` of `functions`: each with the module of the header that
/// declares it, whose exports module defines it.
///
/// # Errors
///
/// When a check doesn't parse as Rust, which is the emitter's bug.
pub(crate) fn file(functions: &[(&str, &Declaration)]) -> Result<String, String> {
    let mut named = BTreeSet::new();
    let mut core = BTreeSet::new();
    let mut checks = String::new();
    for (module, function) in functions {
        let mut types = Vec::new();
        for param in &function.params {
            note(&param.ty, &mut named, &mut core);
            types.push(rust(&param.ty));
        }
        let returns = match &function.returns {
            Returns::Status => {
                named.insert("mln_status".to_owned());
                " -> mln_status".to_owned()
            }
            Returns::Void => String::new(),
            Returns::Value(ty) => {
                note(ty, &mut named, &mut core);
                format!(" -> {}", rust(ty))
            }
        };
        let _ = writeln!(
            checks,
            "const _: unsafe extern \"C\" fn({}){returns} = super::{module}::{};",
            types.join(", "),
            function.name
        );
    }
    let mut uses = String::new();
    uses.push_str(&core_uses(&core));
    if !named.is_empty() {
        let named: Vec<String> = named.into_iter().collect();
        let _ = writeln!(uses, "use crate::generated::types::{{{}}};\n", named.join(", "));
    }
    let file = syn::parse_file(&checks).map_err(|error| format!("the signature checks don't parse: {error}"))?;
    Ok(format!(
        "{}{uses}{}",
        head(
            "A check that each export has the signature that its header declares: the two lower a function apart, \
             and C's unmangled symbols would link either way."
        ),
        prettyplease::unparse(&file)
    ))
}

/// Notes the typedefs that `ty` names in `named`, and the types of
/// `core::ffi` in `core`.
pub(crate) fn note(ty: &CType, named: &mut BTreeSet<String>, core: &mut BTreeSet<&'static str>) {
    match ty {
        CType::Scalar(_, "c_char") => {
            core.insert("c_char");
        }
        CType::Scalar(..) => {}
        CType::Named(name) => {
            named.insert(name.clone());
        }
        CType::Pointer { to, .. } | CType::Array { of: to, .. } => note(to, named, core),
        CType::Void => {
            core.insert("c_void");
        }
    }
}

/// The import of the types of `core::ffi` in `core`, if any.
pub(crate) fn core_uses(core: &BTreeSet<&str>) -> String {
    match core.len() {
        0 => String::new(),
        1 => format!("use core::ffi::{};\n\n", core.iter().copied().collect::<String>()),
        _ => format!("use core::ffi::{{{}}};\n\n", core.iter().copied().collect::<Vec<_>>().join(", ")),
    }
}
