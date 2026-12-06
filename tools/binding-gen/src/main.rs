//! `binding-gen extract` writes ffi/runtime/api.json from the binding
//! surface; `binding-gen generate` writes every committed generated file
//! and removes the ones it no longer writes (`mise run generate:bindings`);
//! `binding-gen emit python --out <dir>` writes the Python package's modules
//! and stubs under `<dir>/mln`, and removes the ones it no longer writes;
//! `binding-gen emit zig --out <dir>` writes the Zig binding's generated
//! source and API dump to `<dir>`; `binding-gen emit cpp --out <dir>`
//! writes the C++ binding's generated headers and API dump to `<dir>`,
//! formatted with dprint where it runs; `binding-gen emit dotnet --out <dir>`
//! writes the .NET binding's generated C# and API dump to `<dir>`;
//! `binding-gen emit go --out <dir>`, `binding-gen emit swift --out <dir>`,
//! `binding-gen emit dart --out <dir>` and
//! `binding-gen emit typescript --out <dir>` write the Go, Swift, Dart and
//! TypeScript bindings' generated sources to `<dir>`;
//! `binding-gen emit kotlin --out <dir>` writes the Kotlin binding's generated
//! Kotlin, the header that jextract binds, its cinterop definition and its API
//! dump to `<dir>`; and `binding-gen emit gobject --out <dir>` writes the
//! `GObject` binding's header to `<dir>`, formatted with dprint where it runs.
//! The emitters of files that `<dir>` holds alone remove the ones they no
//! longer write. Each reads api.json, or the model that `--model <path>`
//! names.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding_gen::{API_JSON, Output};
use mln_ffi_model::schema::Api;

const USAGE: &str = "usage: binding-gen extract | generate | emit python --out <dir> | emit (zig | cpp | dart | dotnet | go \
                     | gobject | kotlin | swift | typescript) --out <dir> [--model <api.json>]";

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
        ["emit", "zig", "--out", dir] => (emit_zig(&repo, &repo.join(API_JSON)), PathBuf::from(dir)),
        ["emit", "zig", "--out", dir, "--model", model] => (emit_zig(&repo, Path::new(model)), PathBuf::from(dir)),
        ["emit", "cpp", "--out", dir] => (emit_cpp(&repo, &repo.join(API_JSON)), PathBuf::from(dir)),
        ["emit", "cpp", "--out", dir, "--model", model] => (emit_cpp(&repo, Path::new(model)), PathBuf::from(dir)),
        ["emit", "go", "--out", dir] => (emit_go(&repo, &repo.join(API_JSON), Path::new(dir)), PathBuf::from(dir)),
        ["emit", "go", "--out", dir, "--model", model] => {
            (emit_go(&repo, Path::new(model), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "gobject", "--out", dir] => (emit_gobject(&repo, &repo.join(API_JSON)), PathBuf::from(dir)),
        ["emit", "gobject", "--out", dir, "--model", model] => {
            (emit_gobject(&repo, Path::new(model)), PathBuf::from(dir))
        }
        ["emit", "swift", "--out", dir] => (emit_swift(&repo.join(API_JSON), Path::new(dir)), PathBuf::from(dir)),
        ["emit", "swift", "--out", dir, "--model", model] => {
            (emit_swift(Path::new(model), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "dotnet", "--out", dir] => {
            (emit_dotnet(&repo, &repo.join(API_JSON), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "dotnet", "--out", dir, "--model", model] => {
            (emit_dotnet(&repo, Path::new(model), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "dart", "--out", dir] => (emit_dart(&repo.join(API_JSON), Path::new(dir)), PathBuf::from(dir)),
        ["emit", "dart", "--out", dir, "--model", model] => {
            (emit_dart(Path::new(model), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "typescript", "--out", dir] => {
            (emit_typescript(&repo, &repo.join(API_JSON), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "typescript", "--out", dir, "--model", model] => {
            (emit_typescript(&repo, Path::new(model), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "kotlin", "--out", dir] => {
            (emit_kotlin(&repo, &repo.join(API_JSON), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "kotlin", "--out", dir, "--model", model] => {
            (emit_kotlin(&repo, Path::new(model), Path::new(dir)), PathBuf::from(dir))
        }
        ["emit", "python", "--out", dir] => {
            let outputs = read_api(&repo.join(API_JSON)).and_then(|api| binding_gen::emit::python::emit(&api));
            if let Ok(outputs) = &outputs
                && let Err(error) = remove_stale_python(Path::new(dir), outputs)
            {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
            (outputs, PathBuf::from(dir))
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

/// The Zig binding of the model at `model`, with the repository's
/// handwritten runtime in its API dump.
fn emit_zig(repo: &Path, model: &Path) -> Result<Vec<Output>, String> {
    let support = repo.join(binding_gen::emit::zig::SUPPORT);
    let support = std::fs::read_to_string(&support).map_err(|error| format!("{}: {error}", support.display()))?;
    let api = read_api(model)?;
    binding_gen::emit::zig::emit(&api, &support)
}

/// The C++ binding of the model at `model`, with the repository's
/// handwritten runtime in its API dump, its headers formatted with dprint,
/// or as the emitter writes them where dprint doesn't run.
#[expect(clippy::print_stderr, reason = "a command-line tool reports to stderr")]
fn emit_cpp(repo: &Path, model: &Path) -> Result<Vec<Output>, String> {
    let support = repo.join(binding_gen::emit::cpp::SUPPORT);
    let support = std::fs::read_to_string(&support).map_err(|error| format!("{}: {error}", support.display()))?;
    let api = read_api(model)?;
    let mut outputs = binding_gen::emit::cpp::emit(&api, &support)?;
    match binding_gen::cppfmt::format(repo, &mut outputs) {
        Ok(()) => {}
        Err(binding_gen::cppfmt::Error::Missing(error)) => eprintln!("leaving the headers unformatted: {error}"),
        Err(error @ binding_gen::cppfmt::Error::Failed(_)) => return Err(error.to_string()),
    }
    Ok(outputs)
}

/// The `GObject` binding's header of the model at `model`, formatted with
/// dprint, or as the emitter writes it where dprint doesn't run.
#[expect(clippy::print_stderr, reason = "a command-line tool reports to stderr")]
fn emit_gobject(repo: &Path, model: &Path) -> Result<Vec<Output>, String> {
    let api = read_api(model)?;
    let mut outputs = binding_gen::emit::gobject::emit(&api)?;
    match binding_gen::cppfmt::format_headers(repo, &mut outputs) {
        Ok(()) => {}
        Err(binding_gen::cppfmt::Error::Missing(error)) => eprintln!("leaving the header unformatted: {error}"),
        Err(error @ binding_gen::cppfmt::Error::Failed(_)) => return Err(error.to_string()),
    }
    Ok(outputs)
}

/// The Go binding's generated sources of the model at `model`, without its
/// API dump, which `generate` writes, once the generated files of `dir` that
/// they leave out are deleted.
fn emit_go(repo: &Path, model: &Path, dir: &Path) -> Result<Vec<Output>, String> {
    let runtime = binding_gen::go_runtime(repo)?;
    let api = read_api(model)?;
    let outputs: Vec<Output> = binding_gen::emit::go::emit(&api, &runtime)?
        .into_iter()
        .filter(|output| output.path.extension().is_some_and(|extension| extension == "go"))
        .collect();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let generated = path.file_name().is_some_and(|name| name.to_string_lossy().ends_with("_gen.go"));
            if generated && !outputs.iter().any(|output| dir.join(&output.path) == path) {
                std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            }
        }
    }
    Ok(outputs)
}

/// The Swift binding's generated sources of the model at `model`, once the
/// Swift files of `dir` that they leave out are deleted.
fn emit_swift(model: &Path, dir: &Path) -> Result<Vec<Output>, String> {
    let outputs = binding_gen::emit::swift::emit(&read_api(model)?)?;
    remove_stale(dir, &outputs, &["swift"])?;
    Ok(outputs)
}

/// The .NET binding of the model at `model`, with the repository's
/// handwritten runtime in its API dump, once the C# files under `dir` that it
/// no longer writes, such as a renamed module's, are gone.
fn emit_dotnet(repo: &Path, model: &Path, dir: &Path) -> Result<Vec<Output>, String> {
    let runtime = binding_gen::emit::dotnet::read_runtime(repo)?;
    let api = read_api(model)?;
    let outputs = binding_gen::emit::dotnet::emit(&api, &runtime)?;
    remove_stale(dir, &outputs, &["cs"])?;
    Ok(outputs)
}

/// The Dart binding's generated libraries of the model at `model`, once the
/// Dart files of `dir` that they leave out are deleted.
fn emit_dart(model: &Path, dir: &Path) -> Result<Vec<Output>, String> {
    let outputs = binding_gen::emit::dart::emit(&read_api(model)?)?;
    remove_stale(dir, &outputs, &["dart"])?;
    Ok(outputs)
}

/// The TypeScript binding's generated modules of the model at `model`,
/// formatted with dprint where it runs, once the generated files of `dir`
/// that they leave out are deleted.
#[expect(clippy::print_stderr, reason = "a command-line tool reports to stderr")]
fn emit_typescript(repo: &Path, model: &Path, dir: &Path) -> Result<Vec<Output>, String> {
    let mut outputs = binding_gen::emit::typescript::emit(&read_api(model)?)?;
    match binding_gen::cppfmt::format_typescript(repo, &mut outputs) {
        Ok(()) => {}
        Err(binding_gen::cppfmt::Error::Missing(error)) => eprintln!("leaving the modules unformatted: {error}"),
        Err(error @ binding_gen::cppfmt::Error::Failed(_)) => return Err(error.to_string()),
    }
    remove_stale(dir, &outputs, &["ts"])?;
    Ok(outputs)
}

/// The Kotlin binding of the model at `model`, with the repository's
/// handwritten common runtime in its API dump, once the generated files under
/// `dir` that it no longer writes are gone.
fn emit_kotlin(repo: &Path, model: &Path, dir: &Path) -> Result<Vec<Output>, String> {
    let runtime = binding_gen::emit::kotlin::read_runtime(repo)?;
    let outputs = binding_gen::emit::kotlin::emit(&read_api(model)?, &runtime)?;
    remove_stale(dir, &outputs, &["kt", "h", "def"])?;
    Ok(outputs)
}

/// Removes the Python files under `dir` that `outputs` no longer has, such
/// as a module that the model renamed, which the package would still ship.
/// The extension module that maturin builds there stays.
fn remove_stale_python(dir: &Path, outputs: &[Output]) -> Result<(), String> {
    let package = dir.join(binding_gen::emit::python::PACKAGE);
    let Ok(entries) = std::fs::read_dir(&package) else { return Ok(()) };
    for entry in entries.flatten() {
        let path = entry.path();
        let python = path.extension().is_some_and(|extension| extension == "py" || extension == "pyi")
            || path.file_name().is_some_and(|name| name == "py.typed");
        let written = outputs.iter().any(|output| dir.join(&output.path) == path);
        if python && !written {
            std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    Ok(())
}

/// Removes the files under `dir`, at any depth, with one of `extensions`
/// that `outputs` no longer has, such as a module that the model renamed.
fn remove_stale(dir: &Path, outputs: &[Output], extensions: &[&str]) -> Result<(), String> {
    let written: Vec<PathBuf> = outputs.iter().map(|output| dir.join(&output.path)).collect();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let ours = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extensions.contains(&extension));
            if ours && !written.contains(&path) {
                std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            }
        }
    }
    Ok(())
}

/// The model at `path`, such as the committed api.json, which emitters read.
fn read_api(path: &Path) -> Result<Api, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}
