//! `binding-gen extract` writes ffi/runtime/api.json from the binding
//! surface; `binding-gen generate` writes every committed generated file
//! and removes the ones it no longer writes (`mise run generate:bindings`);
//! `binding-gen emit c --headers <dir>` writes the C headers under
//! `<dir>/maplibre_native_c` from api.json;
//! `binding-gen emit python --out <dir>` writes the Python package's modules
//! and stubs under `<dir>/mln`; and
//! `binding-gen emit zig --out <dir>` writes the Zig binding's generated
//! source and API dump to `<dir>`, from api.json or from the model that
//! `--model <path>` names.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding_gen::{API_JSON, Output};
use mln_ffi_model::schema::Api;

const USAGE: &str = "usage: binding-gen extract | generate | emit c --headers <dir> | emit python --out <dir> | emit zig \
                     --out <dir> [--model <api.json>]";

#[expect(clippy::print_stderr, reason = "a command-line tool reports to stderr")]
fn main() -> ExitCode {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (outputs, root) = match args.as_slice() {
        ["extract"] => (
            binding_gen::extract(&repo)
                .map(|api| vec![Output { path: API_JSON.into(), contents: binding_gen::api_json(&api) }])
                .map_err(|errors| errors.to_string()),
            repo,
        ),
        ["generate"] => {
            let outputs = binding_gen::generate(&repo).map_err(|errors| errors.to_string());
            if let Ok(outputs) = &outputs {
                for orphan in binding_gen::orphans(&repo, outputs) {
                    if let Err(error) = std::fs::remove_file(repo.join(&orphan)) {
                        eprintln!("{}: {error}", orphan.display());
                        return ExitCode::FAILURE;
                    }
                }
            }
            (outputs, repo)
        }
        ["emit", "c", "--headers", dir] => {
            (read_api(&repo.join(API_JSON)).and_then(|api| binding_gen::emit::c::headers(&api)), PathBuf::from(dir))
        }
        ["emit", "zig", "--out", dir] => {
            (read_api(&repo.join(API_JSON)).and_then(|api| binding_gen::emit::zig::emit(&api)), PathBuf::from(dir))
        }
        ["emit", "zig", "--out", dir, "--model", model] => {
            (read_api(Path::new(model)).and_then(|api| binding_gen::emit::zig::emit(&api)), PathBuf::from(dir))
        }
        ["emit", "python", "--out", dir] => {
            (read_api(&repo.join(API_JSON)).and_then(|api| binding_gen::emit::python::emit(&api)), PathBuf::from(dir))
        }
        _ => {
            eprintln!("{USAGE}");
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
        let path = root.join(&output.path);
        let written =
            path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, output.contents));
        if let Err(error) = written {
            eprintln!("{}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// The model at `path`, such as the committed api.json, which emitters read.
fn read_api(path: &Path) -> Result<Api, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}
