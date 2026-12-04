use super::*;

/// The fixture surface's model, and the directory of its Python snapshot.
fn fixture() -> (Api, PathBuf) {
    let dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests/fixtures/surface");
    let api = serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    (api, dir.join("python"))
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

/// What the emitter writes for every kind of item, as the snapshot in
/// tests/fixtures/surface/python has it: the package under `package/` and
/// the adapter under `adapter/`. `BINDING_GEN_BLESS=1` rewrites the snapshot.
#[test]
#[cfg_attr(
    any(target_os = "android", target_env = "ohos"),
    ignore = "reads the fixtures, which the device's copy of this package lacks"
)]
fn fixture_surface_emits_its_snapshot() {
    let (api, snapshot) = fixture();
    let mut outputs: Vec<(PathBuf, String)> = emit(&api)
        .unwrap()
        .into_iter()
        .map(|output| (Path::new("package").join(output.path), output.contents))
        .collect();
    outputs.extend(adapter(&api).unwrap().into_iter().map(|output| {
        let name = output.path.strip_prefix(ADAPTER_DIR).unwrap().to_owned();
        (Path::new("adapter").join(name), output.contents)
    }));
    if std::env::var_os("BINDING_GEN_BLESS").is_some() {
        let _ = std::fs::remove_dir_all(&snapshot);
        for (path, contents) in &outputs {
            let path = snapshot.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
    }
    let mut expected = files(&snapshot);
    expected.sort();
    let mut written: Vec<PathBuf> = outputs.iter().map(|(path, _)| path.clone()).collect();
    written.sort();
    assert_eq!(
        written, expected,
        "the emitter writes other files than the snapshot has; rewrite it with BINDING_GEN_BLESS=1"
    );
    for (path, contents) in outputs {
        let snapshot = std::fs::read_to_string(snapshot.join(&path)).unwrap();
        assert!(
            snapshot == contents,
            "{} differs from its snapshot; rewrite it with BINDING_GEN_BLESS=1:\n{contents}",
            path.display()
        );
    }
}
