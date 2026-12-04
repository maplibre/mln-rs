//! `binding-gen extract` writes ffi/runtime/api.json from the binding
//! surface; `binding-gen generate` writes every generated file
//! (`mise run generate:bindings`).

use std::path::Path;
use std::process::ExitCode;

use binding_gen::{API_JSON, Output};

#[expect(clippy::print_stderr, reason = "a command-line tool reports to stderr")]
fn main() -> ExitCode {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let command = std::env::args().nth(1).unwrap_or_default();
    let outputs = match command.as_str() {
        "extract" => binding_gen::extract(&repo)
            .map(|api| vec![Output { path: API_JSON.into(), contents: binding_gen::api_json(&api) }]),
        "generate" => binding_gen::generate(&repo),
        _ => {
            eprintln!("usage: binding-gen extract | generate");
            return ExitCode::FAILURE;
        }
    };
    let outputs = match outputs {
        Ok(outputs) => outputs,
        Err(errors) => {
            eprintln!("{errors}");
            return ExitCode::FAILURE;
        }
    };
    for output in outputs {
        let path = repo.join(&output.path);
        if let Err(error) = std::fs::write(&path, output.contents) {
            eprintln!("{}: {error}", output.path.display());
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
