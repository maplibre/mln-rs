//! Writes the declarations of `mln-rs-style`'s properties from the style
//! spec (v8.json): for each layer type, the light and the sky, each
//! property's name, kind, type and default: for a layer type a struct per
//! set that `derive(PropertySet)` writes the code and the table for, with a
//! test of that table against the spec, and for the light and the sky a
//! property table.
//! The output is checked in; the `generated_code_test` fails when it differs
//! from fresh generator output.

mod defaults;
mod emit_properties;
mod emit_root_properties;
mod emit_table;
mod rust;
mod spec;
mod types;

/// One output file, relative to `crates/core/style/src`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedFile {
    pub path: String,
    pub content: String,
}

/// Every generated file: each layer type's properties, the test of their
/// tables, then the light's and the sky's properties.
pub fn generate(spec_text: &str) -> Result<Vec<GeneratedFile>, String> {
    let spec = spec::load(spec_text)?;
    let mut files = Vec::new();
    let layers = spec::layers(&spec)?;
    for layer in &layers {
        let name = layer.kind.replace('-', "_");
        files.push(GeneratedFile {
            path: format!("layers/{name}_layer_properties.rs"),
            content: emit_properties::emit(layer),
        });
    }
    files.push(GeneratedFile {
        path: "layers/spec_table_test.rs".into(),
        content: emit_properties::emit_spec_tables(&layers),
    });
    let light = emit_root_properties::emit("light", &spec::light_properties(&spec)?);
    files.push(GeneratedFile { path: "light_properties.rs".into(), content: light });
    let sky = emit_root_properties::emit("sky", &spec::sky_properties(&spec)?);
    files.push(GeneratedFile { path: "sky_properties.rs".into(), content: sky });
    Ok(files)
}

/// Compares fresh output with the files under `root` (`crates/core/style/src`);
/// returns the paths that differ or are missing.
pub fn check(spec_text: &str, root: &std::path::Path) -> Result<Vec<String>, String> {
    let mut stale = Vec::new();
    for file in generate(spec_text)? {
        match std::fs::read_to_string(root.join(&file.path)) {
            Ok(existing) if existing == file.content => {}
            _ => stale.push(file.path),
        }
    }
    Ok(stale)
}
