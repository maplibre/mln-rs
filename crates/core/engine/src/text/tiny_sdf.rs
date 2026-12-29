use std::cell::Cell;

pub use mln_sdf::SdfScratch;
use mln_style::bitmap::AlphaImage;

use crate::text::glyph::{Glyph, GlyphBitmap};

/// Convert coverage into a signed distance field, preserving RGBA glyphs.
#[must_use]
pub fn to_sdf_with(mut glyph: Glyph, scratch: &mut SdfScratch) -> Glyph {
    if let GlyphBitmap::Alpha(alpha) = &glyph.bitmap {
        let radius = 8.0 * f64::from(glyph.metrics.texture_scale()[0]);
        glyph.bitmap = GlyphBitmap::Alpha(transform_raster_to_sdf_with(alpha, radius, 0.25, scratch));
    }
    glyph
}

thread_local! {
    static SDF_SCRATCH: Cell<SdfScratch> = const {
        Cell::new(SdfScratch::new())
    };
}

/// Turns an alpha raster into a signed distance field of the same size,
/// reusing thread-local scratch buffers.
#[must_use]
pub fn transform_raster_to_sdf(raster_input: &AlphaImage, radius: f64, cutoff: f64) -> AlphaImage {
    SDF_SCRATCH.with(|cell| {
        let mut scratch = cell.take();
        let sdf = transform_raster_to_sdf_with(raster_input, radius, cutoff, &mut scratch);
        cell.set(scratch);
        sdf
    })
}

/// Turns an alpha raster into a signed distance field of the same size using
/// caller-provided `scratch` buffers.
#[must_use]
pub fn transform_raster_to_sdf_with(
    raster_input: &AlphaImage,
    radius: f64,
    cutoff: f64,
    scratch: &mut SdfScratch,
) -> AlphaImage {
    let data = mln_sdf::transform(&raster_input.data, raster_input.size.width as usize, radius, cutoff, scratch);
    AlphaImage::from_vec(raster_input.size, data)
}

#[cfg(test)]
mod tests {
    use mln_style::size::Size;

    use super::*;

    #[test]
    fn solid_and_empty() {
        let img = AlphaImage::new(Size::new(3, 3));
        let sdf = transform_raster_to_sdf(&img, 8.0, 0.25);
        assert!(sdf.data.iter().all(|&v| v == 0));
        let mut img = AlphaImage::new(Size::new(1, 1));
        img.data[0] = 255;
        let sdf = transform_raster_to_sdf(&img, 8.0, 0.25);
        assert_eq!(sdf.data, vec![255]);
    }

    /// The distance field by definition: each pixel's squared distance is
    /// the least, over every pixel, of the squared distance to it plus its
    /// own value.
    fn brute_force(raster: &AlphaImage, radius: f64, cutoff: f64) -> Vec<u8> {
        let (width, height) = (raster.size.width as usize, raster.size.height as usize);
        let grid = |inside: bool| -> Vec<f64> {
            raster
                .data
                .iter()
                .map(|&alpha| {
                    let a = f64::from(alpha) / 255.0;
                    match (alpha, inside) {
                        (255, false) | (0, true) => 0.0,
                        (0, false) | (255, true) => f64::INFINITY,
                        (_, false) => (0.5 - a).max(0.0).powi(2),
                        (_, true) => (a - 0.5).max(0.0).powi(2),
                    }
                })
                .collect()
        };
        let distance = |grid: &[f64], x: usize, y: usize| {
            let mut least = f64::INFINITY;
            for (i, &value) in grid.iter().enumerate() {
                let (dx, dy) = ((i % width) as f64 - x as f64, (i / width) as f64 - y as f64);
                least = least.min(dx * dx + dy * dy + value);
            }
            least.sqrt()
        };
        let (outer, inner) = (grid(false), grid(true));
        (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let d = distance(&outer, x, y).min(1e10) - distance(&inner, x, y).min(1e10);
                (255.0 - 255.0 * (d / radius + cutoff)).round().clamp(0.0, 255.0) as u8
            })
            .collect()
    }

    #[test]
    fn matches_the_distance_field_by_definition() {
        // A fixed pseudo-random sequence: mostly empty and solid pixels,
        // some partly covered.
        let mut state = 0x2545_f491_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        for (width, height) in [(1, 7), (7, 1), (5, 5), (12, 9), (30, 30)] {
            for _ in 0..20 {
                let mut raster = AlphaImage::new(Size::new(width, height));
                for pixel in &mut raster.data {
                    *pixel = match next() % 8 {
                        0..=3 => 0,
                        4 | 5 => 255,
                        _ => (next() % 256) as u8,
                    };
                }
                for radius in [8.0, 16.0] {
                    assert_eq!(
                        transform_raster_to_sdf(&raster, radius, 0.25).data,
                        brute_force(&raster, radius, 0.25),
                        "{width}x{height}: {:?}",
                        raster.data
                    );
                }
            }
        }
    }
}
