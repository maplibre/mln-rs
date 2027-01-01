//! Refresh the reviewable, language-neutral application model.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../api.json");
    let schema = mln_bindgen::compile()?;
    std::fs::write(path, format!("{}\n", serde_json::to_string_pretty(&schema)?))?;
    Ok(())
}
