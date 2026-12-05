//! The formatting of the generated Rust: the nightly rustfmt that dprint
//! runs (.config/dprint.jsonc), with the repository's rustfmt.toml, so that
//! a generated file reads as a handwritten one and `mise run check` keeps
//! it so.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::Output;

/// The mise config that pins the nightly, `MLN_NIGHTLY`, relative to the
/// repository.
const MISE_CONFIG: &str = ".config/mise/config.toml";

/// The unstable import options that dprint passes, which only a nightly
/// rustfmt has.
const IMPORTS: &str = "imports_granularity=Module,group_imports=StdExternalCrate";

/// Why the outputs weren't formatted.
#[derive(Debug)]
pub enum Error {
    /// The pinned rustfmt isn't installed.
    Missing(String),
    /// rustfmt rejected a file.
    Failed(String),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Missing(message) | Self::Failed(message) => f.write_str(message),
        }
    }
}

/// The toolchain of the pinned nightly, from `MLN_NIGHTLY` as mise sets
/// it, or else as the mise config pins it.
fn nightly(repo: &Path) -> Result<String, Error> {
    if let Some(nightly) = std::env::var("MLN_NIGHTLY").ok().filter(|nightly| !nightly.is_empty()) {
        return Ok(nightly);
    }
    let config = std::fs::read_to_string(repo.join(MISE_CONFIG))
        .map_err(|error| Error::Missing(format!("{MISE_CONFIG}: {error}")))?;
    config
        .lines()
        .find_map(|line| {
            let value = line.trim().strip_prefix("MLN_NIGHTLY")?.trim_start().strip_prefix('=')?;
            Some(value.trim().trim_matches('"').to_owned())
        })
        .ok_or_else(|| Error::Missing(format!("{MISE_CONFIG} pins no MLN_NIGHTLY")))
}

/// Formats each Rust file of `outputs` in place, with the pinned nightly
/// rustfmt and the rustfmt.toml of the repository at `repo`.
///
/// # Errors
///
/// [`Error::Missing`] when the pinned rustfmt isn't installed, and
/// [`Error::Failed`] when it rejects a file.
pub fn format(repo: &Path, outputs: &mut [Output]) -> Result<(), Error> {
    let nightly = nightly(repo)?;
    installed(&nightly)?;
    let config = repo.join("rustfmt.toml");
    std::thread::scope(|scope| {
        let runs: Vec<_> = outputs
            .iter_mut()
            .filter(|output| output.path.extension().is_some_and(|extension| extension == "rs"))
            .map(|output| {
                let (nightly, config) = (&nightly, &config);
                scope.spawn(move || {
                    output.contents = format_text(nightly, config, &output.contents)
                        .map_err(|error| Error::Failed(format!("{}: {error}", output.path.display())))?;
                    Ok(())
                })
            })
            .collect();
        runs.into_iter()
            .try_for_each(|run| run.join().unwrap_or_else(|_| Err(Error::Failed("rustfmt panicked".into()))))
    })
}

/// rustfmt `+nightly`, which rustup runs without installing a toolchain
/// that's missing.
fn rustfmt(nightly: &str) -> Command {
    let mut command = Command::new("rustfmt");
    command.arg(format!("+{nightly}")).env("RUSTUP_AUTO_INSTALL", "0");
    command
}

/// Fails with [`Error::Missing`] unless rustfmt `+nightly` runs.
fn installed(nightly: &str) -> Result<(), Error> {
    let output = rustfmt(nightly).arg("--version").output();
    let detail = match output {
        Ok(output) if output.status.success() => return Ok(()),
        Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        Err(error) => error.to_string(),
    };
    Err(Error::Missing(format!(
        "the generated Rust is formatted with rustfmt +{nightly}, which doesn't run ({detail}); install it with \
         `mise run install-nightly`"
    )))
}

/// `text` as rustfmt `+nightly` formats it with `config`.
fn format_text(nightly: &str, config: &Path, text: &str) -> Result<String, String> {
    let mut child = rustfmt(nightly)
        .args(["--edition", "2024", "--emit", "stdout", "--config", IMPORTS, "--config-path"])
        .arg(config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let written = child.stdin.take().map(|mut stdin| stdin.write_all(text.as_bytes()));
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if let Some(Err(error)) = written {
        return Err(error.to_string());
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

/// `text` as prettyplease prints it after syn parses it, which compares
/// Rust files without the formatter that wrote them, and without their
/// comments; or `None` when it doesn't parse. What rustfmt changes in the
/// syntax is undone too: each import is on its own, sorted; a macro whose
/// arguments are expressions is a call, and a closure's body or a match
/// arm's that is a block of one expression is that expression.
#[must_use]
pub fn normalized(text: &str) -> Option<String> {
    let mut file = syn::parse_file(text).ok()?;
    syn::visit_mut::VisitMut::visit_file_mut(&mut Unformat, &mut file);
    let mut imports = Vec::new();
    file.items.retain(|item| {
        let syn::Item::Use(item) = item else { return true };
        let attrs = &item.attrs;
        let vis = &item.vis;
        let prefix = quote::quote!(#(#attrs)* #vis use).to_string();
        flatten(&item.tree, &format!("{prefix} "), &mut imports);
        false
    });
    imports.sort();
    imports.dedup();
    let mut out = String::new();
    for import in imports {
        out.push_str(&import);
        out.push_str(";\n");
    }
    out.push_str(&prettyplease::unparse(&file));
    Some(out)
}

/// The paths that `tree` imports, after `prefix`, each on its own.
fn flatten(tree: &syn::UseTree, prefix: &str, imports: &mut Vec<String>) {
    match tree {
        syn::UseTree::Path(path) => flatten(&path.tree, &format!("{prefix}{}::", path.ident), imports),
        syn::UseTree::Name(name) if name.ident == "self" => {
            imports.push(prefix.trim_end_matches("::").to_owned());
        }
        syn::UseTree::Name(name) => imports.push(format!("{prefix}{}", name.ident)),
        syn::UseTree::Rename(rename) => imports.push(format!("{prefix}{} as {}", rename.ident, rename.rename)),
        syn::UseTree::Glob(_) => imports.push(format!("{prefix}*")),
        syn::UseTree::Group(group) => group.items.iter().for_each(|tree| flatten(tree, prefix, imports)),
    }
}

/// Undoes what rustfmt changes in the syntax, for [`normalized`].
struct Unformat;

impl Unformat {
    /// The call that a macro whose arguments are expressions stands for.
    fn call(mac: &syn::Macro) -> Option<syn::Expr> {
        let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        let args = mac.parse_body_with(parser).ok()?;
        let func = syn::Expr::Path(syn::ExprPath { attrs: Vec::new(), qself: None, path: mac.path.clone() });
        Some(syn::Expr::Call(syn::ExprCall {
            attrs: Vec::new(),
            func: Box::new(func),
            paren_token: syn::token::Paren::default(),
            args: args.into_iter().collect(),
        }))
    }

    /// The expression that `expr` holds when it's a block of only that.
    fn unblock(expr: &mut syn::Expr) {
        if let syn::Expr::Block(block) = expr
            && block.attrs.is_empty()
            && block.label.is_none()
            && let [syn::Stmt::Expr(inner, None)] = block.block.stmts.as_slice()
        {
            *expr = inner.clone();
        }
    }
}

impl syn::visit_mut::VisitMut for Unformat {
    fn visit_expr_mut(&mut self, expr: &mut syn::Expr) {
        if let syn::Expr::Macro(mac) = expr
            && let Some(call) = Self::call(&mac.mac)
        {
            *expr = call;
        }
        syn::visit_mut::visit_expr_mut(self, expr);
    }

    fn visit_stmt_mut(&mut self, stmt: &mut syn::Stmt) {
        if let syn::Stmt::Macro(mac) = stmt
            && let Some(call) = Self::call(&mac.mac)
        {
            *stmt = syn::Stmt::Expr(call, mac.semi_token);
        }
        syn::visit_mut::visit_stmt_mut(self, stmt);
    }

    fn visit_expr_closure_mut(&mut self, closure: &mut syn::ExprClosure) {
        syn::visit_mut::visit_expr_closure_mut(self, closure);
        Self::unblock(&mut closure.body);
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        syn::visit_mut::visit_arm_mut(self, arm);
        Self::unblock(&mut arm.body);
    }
}
