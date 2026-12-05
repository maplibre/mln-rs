//! The snapshots in `tests/fixtures` that the extractor's and the emitters'
//! tests compare their outputs with. With `BINDING_GEN_BLESS=1` set, a check
//! rewrites its snapshot instead, so that a change's diff shows what it
//! changes in the outputs.

use std::path::{Path, PathBuf};

/// The fixtures directory, `tests/fixtures`.
pub(crate) fn fixtures() -> PathBuf {
    PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests/fixtures")
}

/// The fixture surface's model, from its `expected.json`.
pub(crate) fn surface() -> mln_ffi_model::schema::Api {
    let json = std::fs::read_to_string(fixtures().join("surface/expected.json")).unwrap();
    serde_json::from_str(&json).unwrap()
}

/// The Swift binding's handwritten runtime, whose declarations its API dump
/// lists.
pub(crate) fn swift_runtime() -> Vec<(String, String)> {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    crate::emit::swift::runtime_sources(&repo).unwrap()
}

/// The Zig binding's handwritten runtime, whose declarations its API dump
/// lists.
pub(crate) fn zig_support() -> String {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    std::fs::read_to_string(repo.join(crate::emit::zig::SUPPORT)).unwrap()
}

/// The C++ binding's handwritten runtime, whose declarations its API dump
/// lists.
pub(crate) fn cpp_support() -> String {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    std::fs::read_to_string(repo.join(crate::emit::cpp::SUPPORT)).unwrap()
}

/// The Go binding's handwritten runtime, whose declarations its API dump
/// lists.
pub(crate) fn go_runtime() -> Vec<(String, String)> {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    crate::go_runtime(&repo).unwrap()
}

/// The Dart binding's handwritten public runtime, whose declarations its
/// API dump lists.
pub(crate) fn dart_runtime() -> String {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    std::fs::read_to_string(repo.join(crate::emit::dart::PUBLIC_RUNTIME)).unwrap()
}

/// The TypeScript binding's handwritten sources, whose entries' declarations
/// its API dump lists.
pub(crate) fn typescript_sources() -> Vec<(String, String)> {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    crate::emit::typescript::read_sources(&repo).unwrap()
}

/// The Kotlin binding's handwritten common runtime, whose declarations its
/// API dump lists.
pub(crate) fn kotlin_runtime() -> Vec<(String, String)> {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    crate::emit::kotlin::read_runtime(&repo).unwrap()
}

fn blessing() -> bool {
    std::env::var_os("BINDING_GEN_BLESS").is_some()
}

/// Checks that file `path` holds `contents`.
pub(crate) fn check_file(path: &Path, contents: &str) {
    if blessing() {
        std::fs::write(path, contents).unwrap();
    }
    let snapshot = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        snapshot == contents,
        "{} differs from what the test writes; rewrite it with BINDING_GEN_BLESS=1 and review the diff:\n{contents}",
        path.display()
    );
}

/// Checks that directory `dir` holds `outputs`, by their paths relative to
/// it, and no other file. Rust files are formatted as the generator formats
/// them, or without the pinned rustfmt compared as
/// [`rustfmt::normalized`](crate::rustfmt::normalized) prints them, and C++
/// headers and TypeScript likewise with dprint, or without it as
/// [`cppfmt::normalized`](crate::cppfmt::normalized) leaves them.
pub(crate) fn check_dir(dir: &Path, outputs: &[(PathBuf, String)]) {
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let mut formatted: Vec<crate::Output> = outputs
        .iter()
        .map(|(path, contents)| crate::Output { path: path.clone(), contents: contents.clone() })
        .collect();
    let exact = match crate::rustfmt::format(&repo, &mut formatted) {
        Ok(()) => true,
        Err(crate::rustfmt::Error::Missing(error)) if !blessing() => {
            eprintln!("comparing the snapshot's Rust without its formatting: {error}");
            false
        }
        Err(error) => panic!("{error}"),
    };
    let exact_cpp = match crate::cppfmt::format(&repo, &mut formatted) {
        Ok(()) => true,
        Err(crate::cppfmt::Error::Missing(error)) if !blessing() => {
            eprintln!("comparing the snapshot's C++ without its formatting: {error}");
            false
        }
        Err(error) => panic!("{error}"),
    };
    let exact_ts = match crate::cppfmt::format_typescript(&repo, &mut formatted) {
        Ok(()) => true,
        Err(crate::cppfmt::Error::Missing(error)) if !blessing() => {
            eprintln!("comparing the snapshot's TypeScript without its formatting: {error}");
            false
        }
        Err(error) => panic!("{error}"),
    };
    let outputs: Vec<(PathBuf, String)> = formatted.into_iter().map(|output| (output.path, output.contents)).collect();
    if blessing() {
        let _ = std::fs::remove_dir_all(dir);
        for (path, contents) in &outputs {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
    }
    let mut expected = files(dir);
    expected.sort();
    let mut written: Vec<PathBuf> = outputs.iter().map(|(path, _)| path.clone()).collect();
    written.sort();
    assert_eq!(
        written,
        expected,
        "{}: the test writes other files than the snapshot has; rewrite it with BINDING_GEN_BLESS=1",
        dir.display()
    );
    for (path, contents) in &outputs {
        if !exact && path.extension().is_some_and(|extension| extension == "rs") {
            let snapshot = std::fs::read_to_string(dir.join(path)).unwrap_or_default();
            let normalized = crate::rustfmt::normalized;
            assert!(
                normalized(&snapshot).is_some() && normalized(&snapshot) == normalized(contents),
                "{} differs from what the test writes; rewrite it with BINDING_GEN_BLESS=1 and review the diff:\n{contents}",
                dir.join(path).display()
            );
        } else if (!exact_cpp && path.extension().is_some_and(|extension| extension == "hpp"))
            || (!exact_ts && path.extension().is_some_and(|extension| extension == "ts"))
        {
            let snapshot = std::fs::read_to_string(dir.join(path)).unwrap_or_default();
            let normalized = crate::cppfmt::normalized;
            assert!(
                normalized(&snapshot) == normalized(contents),
                "{} differs from what the test writes; rewrite it with BINDING_GEN_BLESS=1 and review the diff:\n{contents}",
                dir.join(path).display()
            );
        } else {
            check_file(&dir.join(path), contents);
        }
    }
}

/// The files of `dir` and its subdirectories, relative to it.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files(&path).into_iter().map(|file| Path::new(&entry.file_name()).join(file)));
        } else {
            found.push(PathBuf::from(entry.file_name()));
        }
    }
    found
}
