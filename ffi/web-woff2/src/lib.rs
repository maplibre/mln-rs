//! Lazy WOFF 2.0 decompressor for the browser build.
//!
//! Simple monochrome `.woff2` fonts are decoded natively by the browser's
//! `FontFace` API without downloading this module. It is fetched on demand
//! only when a `.woff2` file needs `mln_web_shaper` (HarfRust) or
//! `mln_web_shaper_color` (`COLR`/`sbix`/`CBDT`).

#![cfg(target_arch = "wasm32")]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| error(&info.to_string())));
}

/// Decompresses a WOFF 2.0 font (`wOF2`) into raw SFNT (TrueType/OpenType/TTC)
/// bytes, or returns `undefined` if malformed.
#[wasm_bindgen(js_name = decompressWoff2)]
#[must_use]
pub fn decompress_woff2(data: &[u8]) -> Option<Vec<u8>> {
    wuff::decompress_woff2(data).ok()
}
