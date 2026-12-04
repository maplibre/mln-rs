//! Cargo: the workspace's version and directories, the crates that the C
//! library is built from, and the build itself.

use std::collections::BTreeSet;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::layout::Dependency;
use crate::linker;
use crate::target::{MinOs, Target};

/// The C library's package.
pub(crate) const PACKAGE: &str = "mln-rs-c";
/// Its library target, whose files Cargo names after it.
const LIBRARY: &str = "maplibre_native_c";

#[derive(Deserialize)]
pub(crate) struct Metadata {
    packages: Vec<Package>,
    pub(crate) workspace_root: PathBuf,
    pub(crate) target_directory: PathBuf,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    license: Option<String>,
    manifest_path: PathBuf,
    targets: Vec<PackageTarget>,
}

#[derive(Deserialize)]
struct PackageTarget {
    kind: Vec<String>,
}

impl Metadata {
    pub(crate) fn read(target: Target) -> Result<Self, String> {
        let output = command_output(Command::new(cargo()).args([
            "metadata",
            "--format-version=1",
            "--locked",
            "--filter-platform",
            target.triple,
        ]))?;
        serde_json::from_str(&output).map_err(|e| format!("couldn't read cargo metadata: {e}"))
    }

    /// The C library's version: the workspace's.
    pub(crate) fn version(&self) -> Result<&str, String> {
        self.packages
            .iter()
            .find(|package| package.name == PACKAGE)
            .map(|package| package.version.as_str())
            .ok_or_else(|| format!("the workspace has no {PACKAGE}"))
    }

    /// The crates that the C library for `target` is built from, which are
    /// its normal dependencies with the features it builds them with, but not
    /// the procedural macros among them, whose code it doesn't hold. Each with
    /// its license files, but not the workspace's own license, which the
    /// archive holds once.
    pub(crate) fn dependencies(&self, target: Target) -> Result<Vec<Dependency>, String> {
        let tree = command_output(Command::new(cargo()).args([
            "tree",
            "--locked",
            "--package",
            PACKAGE,
            "--target",
            target.triple,
            "--edges=normal",
            "--prefix=none",
            "--format={p}",
        ]))?;
        let used: BTreeSet<(&str, &str)> = tree.lines().filter_map(name_and_version).collect();
        let root_license = canonical(&self.workspace_root.join("LICENSE.md"))?;
        let mut dependencies = Vec::new();
        for package in &self.packages {
            if !used.contains(&(package.name.as_str(), package.version.as_str()))
                || package.targets.iter().any(|t| t.kind.iter().any(|kind| kind == "proc-macro"))
            {
                continue;
            }
            let dir = package.manifest_path.parent().ok_or("a manifest path has no directory")?;
            let mut license_files = Vec::new();
            for path in license_files_in(dir)? {
                if canonical(&path)? != root_license {
                    license_files.push(path);
                }
            }
            dependencies.push(Dependency {
                name: package.name.clone(),
                version: package.version.clone(),
                license: package.license.clone(),
                license_files,
            });
        }
        dependencies.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
        Ok(dependencies)
    }
}

/// The name and version in a line of `cargo tree --format={p}`, such as
/// `serde v1.0.229` or `mln-rs-style v0.0.23 (/path) (*)`.
fn name_and_version(line: &str) -> Option<(&str, &str)> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    let version = words.next()?.strip_prefix('v')?;
    Some((name, version))
}

/// The license and notice files at the top of a package.
fn license_files_in(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("couldn't read {}: {e}", dir.display()))? {
        let path = entry.map_err(|e| format!("couldn't read {}: {e}", dir.display()))?.path();
        let name = path.file_name().map(|name| name.to_string_lossy().to_uppercase()).unwrap_or_default();
        if ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"].iter().any(|p| name.starts_with(p))
            && path.is_file()
        {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize().map_err(|e| format!("couldn't resolve {}: {e}", path.display()))
}

/// The files that a build of the C library wrote.
pub(crate) struct Built {
    pub(crate) shared: PathBuf,
    pub(crate) static_lib: PathBuf,
    pub(crate) import_lib: Option<PathBuf>,
    pub(crate) native_static_libs: Vec<String>,
}

/// Builds the C library for `target` with Cargo's `profile`, with rustc's
/// report of the static library's native dependencies in `work`.
pub(crate) fn build(target: Target, profile: &str, work: &Path) -> Result<Built, String> {
    let native_static_libs = work.join("native-static-libs.txt");
    let mut command = if let Some(MinOs::Glibc { version }) = target.min_os {
        // cargo-zigbuild links with Zig's stubs of the glibc that the
        // target's suffix names.
        let mut command = Command::new("cargo-zigbuild");
        command.args(["rustc", "--target", &format!("{}.{version}", target.triple)]);
        command
    } else {
        let mut command = Command::new(cargo());
        command.args(["rustc", "--target", target.triple]);
        command
    };
    command
        .args(["--locked", "--package", PACKAGE, "--lib", "--crate-type=cdylib,staticlib", "--profile", profile])
        .arg("--message-format=json-render-diagnostics")
        .arg("--")
        .args(target.shared_link_args())
        .arg(format!("--print=native-static-libs={}", native_static_libs.display()));
    if let Some(MinOs::Apple { version, env, .. }) = target.min_os {
        command.env(env, version);
    }
    if target.wraps_linker() {
        let exe = std::env::current_exe().map_err(|e| format!("couldn't find this program: {e}"))?;
        command.arg("-C").arg(format!("linker={}", exe.display())).env(linker::TARGET_ENV, target.triple);
    }

    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't run {}: {e}", command.get_program().display()))?;
    let stdout = child.stdout.take().ok_or("cargo has no output")?;
    let mut files = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let line = line.map_err(|e| format!("couldn't read cargo's output: {e}"))?;
        files.extend(artifact_files(&line));
    }
    let status = child.wait().map_err(|e| format!("couldn't wait for cargo: {e}"))?;
    if !status.success() {
        return Err(format!("the build failed with {status}"));
    }

    let find = |name: &str| {
        files
            .iter()
            .find(|path| path.file_name().is_some_and(|file| file == name))
            .cloned()
            .ok_or_else(|| format!("the build wrote no {name}"))
    };
    let native = std::fs::read_to_string(&native_static_libs)
        .map_err(|e| format!("couldn't read {}: {e}", native_static_libs.display()))?;
    Ok(Built {
        shared: find(target.shared_library())?,
        static_lib: find(target.static_library())?,
        import_lib: target.import_library().map(find).transpose()?,
        native_static_libs: native.split_whitespace().map(str::to_owned).collect(),
    })
}

#[derive(Deserialize)]
struct Message {
    reason: String,
    #[serde(default)]
    target: Option<MessageTarget>,
    #[serde(default)]
    filenames: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct MessageTarget {
    name: String,
}

/// The files of the C library in a line of Cargo's JSON messages.
fn artifact_files(line: &str) -> Vec<PathBuf> {
    match serde_json::from_str::<Message>(line) {
        Ok(message)
            if message.reason == "compiler-artifact"
                && message.target.as_ref().is_some_and(|target| target.name == LIBRARY) =>
        {
            message.filenames
        }
        _ => Vec::new(),
    }
}

/// What `rustc --print <what>` prints, such as `sysroot`.
pub(crate) fn rustc_print(what: &str) -> Result<String, String> {
    Ok(command_output(Command::new("rustc").args(["--print", what]))?.trim().to_owned())
}

/// The Cargo that runs this tool, or the one on `PATH`.
fn cargo() -> PathBuf {
    std::env::var_os("CARGO").map_or_else(|| "cargo".into(), PathBuf::from)
}

fn command_output(command: &mut Command) -> Result<String, String> {
    let output = command
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("couldn't run {}: {e}", command.get_program().display()))?;
    if !output.status.success() {
        return Err(format!("{command:?} failed with {}", output.status));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("{command:?} wrote non-UTF-8 output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_lines_give_name_and_version() {
        for (line, expected) in [
            ("serde v1.0.229", Some(("serde", "1.0.229"))),
            ("mln-rs-style v0.0.23 (/w/crates/core/style) (*)", Some(("mln-rs-style", "0.0.23"))),
            ("", None),
        ] {
            assert_eq!(name_and_version(line), expected, "{line:?}");
        }
    }

    #[test]
    fn artifact_files_are_the_c_library_s() {
        let library = r#"{"reason":"compiler-artifact","target":{"name":"maplibre_native_c"},"filenames":["/t/libmaplibre_native_c.a","/t/libmaplibre_native_c.dylib"]}"#;
        assert_eq!(
            artifact_files(library),
            [PathBuf::from("/t/libmaplibre_native_c.a"), "/t/libmaplibre_native_c.dylib".into()]
        );
        let other = r#"{"reason":"compiler-artifact","target":{"name":"serde"},"filenames":["/t/libserde.rlib"]}"#;
        assert_eq!(artifact_files(other), Vec::<PathBuf>::new());
        assert_eq!(artifact_files(r#"{"reason":"build-finished","success":true}"#), Vec::<PathBuf>::new());
    }
}
