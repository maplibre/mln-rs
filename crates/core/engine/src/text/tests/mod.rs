mod collection;
mod colr;
mod font_kinds;
mod fractions;
mod language;
mod marks;
mod weight;
mod woff;

/// Approximate area in sixteenths of a texel. The outline boundary is
/// encoded at 0.75 × 255, with 16 distance steps per texel at 48 px/em.
pub(super) fn ink(glyph: &super::glyph::Glyph) -> u64 {
    glyph.bitmap.data().iter().map(|&d| u64::from(d.saturating_sub(183).min(16))).sum()
}
