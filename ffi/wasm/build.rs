fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The browser parses recursive styles on the instance stack. Match
    // the size of the native parse threads (mln_engine::exec::thread).
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("wasm") {
        println!("cargo::rustc-link-arg-cdylib=-zstack-size=2097152");
    }
    mln_bindgen::write_compatibility_id()?;
    Ok(())
}
