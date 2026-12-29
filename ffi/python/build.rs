#[cfg(feature = "extension")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pyo3_build_config::add_extension_module_link_args();
    mln_bindgen::write_compatibility_id()
}

#[cfg(not(feature = "extension"))]
fn main() {}
