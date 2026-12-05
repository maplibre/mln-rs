//! Names the shared library as `GObject` introspection's typelib names it,
//! libmaplibre-gobject-0, whatever file Cargo writes it to, so that the
//! file that `mise run gobject:build` installs under that name loads as it.

fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    match os.as_str() {
        "macos" | "ios" => {
            println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libmaplibre-gobject-0.dylib");
        }
        "windows" => {}
        _ => println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libmaplibre-gobject-0.so"),
    }
}
