//! The formatting of the generated C++: dprint's clang-format plugin with the
//! repository's config (.config/dprint.jsonc), as `mise run check` formats
//! the handwritten C++, so that a generated header reads as a handwritten
//! one. The emitter writes the header near enough to it that the formatter
//! changes only line breaks and indentation, so a header that isn't
//! formatted still compiles and reads, and [`normalized`] compares one with
//! a formatted one. The generated TypeScript is formatted alike, with
//! dprint's oxc plugin ([`format_typescript`]).

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::Output;

/// The dprint config, relative to the repository.
const CONFIG: &str = ".config/dprint.jsonc";

/// Why the outputs weren't formatted.
#[derive(Debug)]
pub enum Error {
    /// dprint doesn't run.
    Missing(String),
    /// dprint rejected a file.
    Failed(String),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Missing(message) | Self::Failed(message) => f.write_str(message),
        }
    }
}

/// Whether `path` is C++ that the formatter formats.
fn cpp(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "hpp")
}

/// Formats each C++ header of `outputs` in place, with dprint and the
/// config of the repository at `repo`.
///
/// # Errors
///
/// [`Error::Missing`] when dprint doesn't run, and [`Error::Failed`] when it
/// rejects a file.
pub fn format(repo: &Path, outputs: &mut [Output]) -> Result<(), Error> {
    format_where(repo, outputs, cpp, "C++")
}

/// Whether `path` is TypeScript that the formatter formats.
fn typescript(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "ts")
}

/// Formats each TypeScript file of `outputs` in place, as [`format()`] does
/// the C++ headers.
///
/// # Errors
///
/// As [`format()`]'s.
pub fn format_typescript(repo: &Path, outputs: &mut [Output]) -> Result<(), Error> {
    format_where(repo, outputs, typescript, "TypeScript")
}

/// Formats each C header (`.h`) of `outputs` in place, as [`format()`] does
/// the C++, for an emitter whose headers dprint checks.
///
/// # Errors
///
/// As [`format()`]'s.
pub fn format_headers(repo: &Path, outputs: &mut [Output]) -> Result<(), Error> {
    format_where(repo, outputs, |path| path.extension().is_some_and(|extension| extension == "h"), "C")
}

/// Formats each file of `outputs` whose path `formats` picks, of the language
/// `what`, as [`format()`] does the C++.
///
/// # Errors
///
/// As [`format()`]'s.
pub fn format_where(repo: &Path, outputs: &mut [Output], formats: fn(&Path) -> bool, what: &str) -> Result<(), Error> {
    if !outputs.iter().any(|output| formats(&output.path)) {
        return Ok(());
    }
    installed(what)?;
    for output in outputs.iter_mut().filter(|output| formats(&output.path)) {
        output.contents = format_text(repo, &output.path, &output.contents)
            .map_err(|error| Error::Failed(format!("{}: {error}", output.path.display())))?;
    }
    Ok(())
}

fn dprint(repo: &Path) -> Command {
    let mut command = Command::new("dprint");
    command.current_dir(repo).arg("--config").arg(repo.join(CONFIG));
    command
}

/// Fails with [`Error::Missing`] unless dprint runs.
fn installed(what: &str) -> Result<(), Error> {
    let output = Command::new("dprint").arg("--version").output();
    let detail = match output {
        Ok(output) if output.status.success() => return Ok(()),
        Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        Err(error) => error.to_string(),
    };
    Err(Error::Missing(format!(
        "the generated {what} is formatted with dprint, which doesn't run ({detail}); install it with `mise install`"
    )))
}

/// `text`, the file at `path`, as dprint formats it.
fn format_text(repo: &Path, path: &Path, text: &str) -> Result<String, String> {
    // dprint picks the plugin by the file's extension.
    let name = path.file_name().unwrap_or(path.as_os_str());
    let mut child = dprint(repo)
        .arg("fmt")
        .arg("--stdin")
        .arg(name)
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

/// `text` without its comments and whitespace, which compares C++ without
/// the formatter that wrote it: the formatter changes only those.
#[must_use]
pub fn normalized(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let code = match line.find("//") {
            // A comment, unless the `//` is in a string literal.
            Some(at) if line[..at].matches('"').count() % 2 == 0 => &line[..at],
            _ => line,
        };
        out.extend(code.chars().filter(|c| !c.is_whitespace()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_text_leaves_out_comments_and_whitespace() {
        let formatted = "/// A doc.\nint f(\n  int a, int b\n);  // A comment.\nconst char* s = \"a // b\";\n";
        let written = "/// A doc\n/// that wraps.\nint f(int a, int b);\nconst char* s = \"a // b\";\n";
        assert_eq!(normalized(formatted), normalized(written));
        assert_ne!(normalized("int f(int a);"), normalized("int f(int b);"));
    }
}
