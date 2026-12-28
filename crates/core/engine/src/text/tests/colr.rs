// The synthetic fonts use rectangles at 1000 units per em. Each bitmap
// font maps E to one or more embedded images with no outline.

use std::num::NonZeroU16;

use mln_style::size::Size;
use rstest::rstest;

use crate::text::Shaper;
use crate::text::face::Face;
use crate::text::font_face_engine::FontFaceShaper;
use crate::text::glyph::{FontPalette, GlyphFont, GlyphPaint};

fn shaper(font: &[u8]) -> Shaper {
    Shaper::new(GlyphFont::face(NonZeroU16::MIN), font.to_vec())
}

#[test]
fn a_cycle_in_the_paint_graph_falls_back_to_the_outline() {
    // X references itself through PaintColrGlyph.
    let font = shaper(include_bytes!("../../../tests/fixtures/colr-cycle.ttf"));
    let glyph = font.rasterize_glyph(font.glyph_of('X').unwrap());
    assert_eq!(glyph.metrics.paint, GlyphPaint::OUTLINE);
    assert!(glyph.bitmap.valid());
}

#[test]
fn a_mixed_batch_distinguishes_outlines_from_painted_paths() {
    let font = shaper(include_bytes!("../../../tests/fixtures/colr-mvg.ttf"));
    let ids = ['M', 'V'].map(|c| font.glyph_of(c).unwrap());
    let batch = font.rasterize_sdf_batch(&ids);
    assert_eq!(batch[0].metrics.paint, GlyphPaint::OUTLINE);
    assert_eq!(batch[1].metrics.paint, GlyphPaint::PAINTED);
}

#[test]
fn palette_selection_uses_background_flags_and_falls_back_to_the_first_palette() {
    use FontPalette::{Dark, Index, Light};
    let color = |palette| {
        let data = include_bytes!("../../../tests/fixtures/colr-palettes.ttf");
        Face::with_palette(data.to_vec(), 400.0, false, palette, &[]).resolved_palette()[0]
    };
    assert_eq!(color(Index(0)), [255, 0, 0, 255]);
    assert_eq!(color(Dark), [0, 220, 240, 255]);
    assert_eq!(color(Light), [250, 200, 0, 255]);
    assert_eq!(color(Index(2)), color(Light));
    assert_eq!(color(Index(3)), color(Index(0)));
}

#[rstest]
#[case::square(include_bytes!("../../../tests/fixtures/colr-scale.ttf"), 'S')]
#[case::wide(include_bytes!("../../../tests/fixtures/colr-scale.ttf"), 'W')]
#[case::composite(include_bytes!("../../../tests/fixtures/colr-clip.ttf"), 'K')]
#[case::foreground_gradient(include_bytes!("../../../tests/fixtures/colr-weights.ttf"), 'B')]
fn painted_glyphs_share_one_representation_across_sizes(#[case] bytes: &[u8], #[case] c: char) {
    let font = shaper(bytes);
    let id = font.glyph_of(c).unwrap();
    assert!(font.is_color_glyph(id));
    assert!(!font.needs_strike(id));
    let glyph = font.rasterize_glyph(id);
    assert_eq!(glyph.metrics.paint, GlyphPaint::PAINTED);
    assert!(glyph.bitmap.valid());
    for scale in [1, 2, 4, 8] {
        assert_eq!(glyph, font.rasterize_color_glyph(id, scale));
    }
}

#[rstest]
#[case::closest_sbix(include_bytes!("../../../tests/fixtures/sbix.ttf"), 2, [48, 48], [220, 40, 40, 255])]
#[case::large_sbix(include_bytes!("../../../tests/fixtures/sbix-large.ttf"), 1, [24, 24], [40, 220, 40, 255])]
#[case::anisotropic_cbdt(include_bytes!("../../../tests/fixtures/cbdt.ttf"), 1, [48, 24], [30, 120, 240, 255])]
#[case::large_cbdt(include_bytes!("../../../tests/fixtures/cbdt-large.ttf"), 1, [24, 24], [30, 120, 240, 255])]
#[case::skip_grayscale_cbdt(include_bytes!("../../../tests/fixtures/cbdt-mixed.ttf"), 1, [48, 48], [10, 220, 90, 255])]
fn embedded_images_keep_their_logical_size(
    #[case] data: &[u8],
    #[case] scale: u8,
    #[case] pixels: [u32; 2],
    #[case] color: [u8; 4],
) {
    let font = shaper(data);
    let id = font.glyph_of('E').unwrap();
    assert!(font.is_color_glyph(id));
    let glyph = font.rasterize_color_glyph(id, scale);
    let image = glyph.bitmap.as_color().unwrap();
    assert_eq!(image.size, Size::new(pixels[0], pixels[1]));
    assert_eq!(&image.data[..4], color);
    assert_eq!(glyph.metrics.texture_scale, pixels.map(|v| v as f32 / 24.0));
    assert_eq!((glyph.metrics.width, glyph.metrics.height), (24, 24));
}
