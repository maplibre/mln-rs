//! Text shaping and glyphs.
//!
//! HarfRust shapes font faces at 24 px/em. The atlas stores monochrome
//! outlines as 32 px/em distance fields and color glyphs as bitmaps at
//! the requested scale. Arabic text drawn with glyph PBFs takes
//! presentation forms (`arabic.rs`).
//!
//! Glyph requests (`glyph_store`), the font-face engine
//! ([`font_face_engine`]) and the device's fonts ([`system_fonts`], with the
//! `system-fonts` feature) are the engine's own.

#[cfg(feature = "text")]
mod arabic;
#[cfg(feature = "text")]
#[rustfmt::skip]
mod arabic_tables;
pub mod atlas;
#[cfg(feature = "text")]
mod bidi;
#[cfg(feature = "text")]
#[rustfmt::skip]
mod bidi_mirroring;
#[cfg(all(feature = "text", target_family = "wasm"))]
pub mod browser_glyph_rasterizer;
#[cfg(feature = "font-face-shaper")]
mod colr;
pub mod constants;
#[cfg(feature = "font-face-shaper")]
mod face;
#[cfg(feature = "text")]
pub mod font_face_engine;
#[cfg(feature = "text")]
pub mod font_face_wire;
#[cfg(all(feature = "text", any(feature = "system-fonts", target_family = "wasm")))]
pub(crate) mod font_name;
pub(crate) mod font_stack;
#[cfg(feature = "text")]
pub mod glyph;
#[cfg(feature = "text")]
pub(crate) mod glyph_cache;
#[cfg(feature = "text")]
pub mod glyph_pbf;
#[cfg(feature = "text")]
pub(crate) mod glyph_store;
#[cfg(feature = "text")]
mod line_breaks;
#[cfg(feature = "text")]
pub mod local_fonts;
#[cfg(not(feature = "text"))]
mod no_text;
#[cfg(feature = "font-face-shaper")]
mod rasterize;
#[cfg(feature = "text")]
mod shaper;
#[cfg(feature = "text")]
pub mod shaping;
#[cfg(test)]
#[cfg(feature = "text")]
mod shaping_test;
#[cfg(feature = "system-fonts")]
pub mod system_fonts;
#[cfg(feature = "text")]
pub mod tagged_string;
#[cfg(feature = "text")]
pub mod tiny_sdf;
#[cfg(feature = "text")]
pub(crate) mod weight;
#[cfg(feature = "font-face-shaper")]
mod woff;

#[cfg(feature = "text")]
pub use arabic::shape_arabic;
#[cfg(feature = "text")]
pub use bidi::{BiDiRun, starts_right_to_left, visual_runs};
#[cfg(all(feature = "system-fonts", not(target_family = "wasm")))]
pub(crate) use face::FontFile;
#[cfg(feature = "text")]
pub use glyph::{
    Bounds, Glyph, GlyphBitmap, GlyphFont, GlyphID, GlyphLayout, GlyphMap, GlyphMetrics, GlyphPosition, GlyphPositions,
    GlyphRange, PositionedContent, PositionedGlyph, PositionedLine, ShapeResults, Shaping, TextOrientation,
};
#[cfg(feature = "text")]
pub use glyph_cache::GlyphCache;
#[cfg(not(feature = "text"))]
pub use no_text::{
    GlyphCache, font_face_engine, glyph,
    glyph::{Glyph, GlyphBitmap, GlyphFont, GlyphID, GlyphMap, GlyphMetrics, GlyphPosition, GlyphPositions, GlyphRange, ShapeResults},
    local_fonts, tagged_string,
};
#[cfg(not(feature = "text"))]
pub(crate) use no_text::glyph_store;
#[cfg(feature = "font-face-shaper")]
pub use shaper::Shaper;
#[cfg(feature = "text")]
pub use shaper::{GlyphAdjust, GlyphFlags, ShapeDirection, ShapedGlyph, ShapedText};
#[cfg(feature = "text")]
pub use shaping::{
    PositionedIcon, ShapingOptions, anchor_alignment, anchor_justification, shape_text, shape_text_into,
};
#[cfg(feature = "text")]
pub use tagged_string::{Section, SectionOptions, TaggedString};

#[cfg(test)]
#[cfg(feature = "font-face-shaper")]
mod tests;
