//! A font sprite uses the map's shaper, including its font downloads, batch
//! rasterization and glyph cache. Only the image atlas copy is sprite-specific.

use mln_plugin::{SpriteBitmap, SpriteGlyph};

use super::typed::Sprites;
use crate::text::glyph::{
    Glyph, GlyphBitmap, GlyphDependencies, GlyphFont, GlyphID, GlyphPaint, TextOrientation, linear_to_srgb,
    srgb_to_linear, to_u8,
};
use crate::text::glyph_store::{GlyphRanges, GlyphStore, GlyphUse, GlyphWait, ResolvedGlyphs};
use crate::text::tagged_string::font_stack_hash;
use crate::tile_store::layer_resources::LoadCx;

#[derive(Default)]
pub(super) struct Batch {
    dependencies: GlyphDependencies,
    requests: Vec<Request>,
}

struct Request {
    id: String,
    scale: u8,
    stack: Vec<String>,
    face: Option<GlyphFont>,
    text: Vec<char>,
}

impl Batch {
    pub(super) fn add(&mut self, id: &str, mapping: &SpriteGlyph, scale: u8, store: &GlyphStore) {
        let stack = vec![mapping.font.clone()];
        let text: Vec<_> = mapping.text.chars().collect();
        let face = text.first().and_then(|&first| store.named_face(&mapping.font, first));
        if let Some(font) = face {
            // Glyph zero requests the file. Only shaping determines the actual
            // glyph ID, which may stand for a whole ligature.
            self.dependencies.record_glyphs(font_stack_hash(&stack), &stack, None, 0, [GlyphID::with_type(0, font)]);
            let shapes = self.dependencies.shapes.entry(stack.clone()).or_default();
            let texts = shapes.entry((font, TextOrientation::Horizontal, None)).or_default();
            *texts.entry(text.clone()).or_default() |= scale;
        }
        self.requests.push(Request { id: id.to_owned(), scale, stack, face, text });
    }

    pub(super) fn resolve(
        self,
        store: &mut GlyphStore,
        wait: &mut GlyphWait,
        cx: &LoadCx<'_>,
        sprites: &mut Sprites,
    ) -> Option<GlyphRanges> {
        if self.requests.is_empty() {
            return Some(GlyphRanges::default());
        }
        let resolved = store.resolve(&self.dependencies, wait, cx.file_source, cx.inbox, GlyphUse::Sprite)?;
        let mut pending = false;
        for request in self.requests {
            // A failed font download is retried by the glyph store. It says
            // nothing about whether the text can shape to a single glyph.
            let bitmap = request.glyph(&resolved).and_then(bitmap);
            if bitmap.is_none() && resolved.failed.iter().any(|(stack, _)| stack == &request.stack) {
                continue;
            }
            sprites.supply_glyph(request.id, request.scale, bitmap, cx.inbox);
            pending = true;
        }
        (!pending).then_some(resolved.failed)
    }
}

impl Request {
    fn glyph<'a>(&self, resolved: &'a ResolvedGlyphs) -> Option<&'a Glyph> {
        let key = (self.face?, TextOrientation::Horizontal, None);
        let shaped = resolved.shaping.get(&self.stack)?.get(&key)?.get(&self.text)?;
        let [glyph] = shaped.glyphs.as_slice() else { return None };
        if glyph.id.code == 0 {
            return None;
        }
        let hash = font_stack_hash(&self.stack);
        if let Some(glyph) = resolved.color_glyphs.get(&hash).and_then(|map| map.get(&(glyph.id, self.scale))) {
            return Some(glyph);
        }
        resolved.glyphs.get(&hash)?.get(&glyph.id)?.as_deref()
    }
}

fn bitmap(glyph: &Glyph) -> Option<SpriteBitmap> {
    let size = glyph.bitmap.size();
    let pixel_ratio = glyph.metrics.texture_scale()[0];
    let paint = glyph.metrics.paint;
    if size.is_empty() || !glyph.bitmap.valid() {
        return None;
    }
    let (height, pixels) = match &glyph.bitmap {
        GlyphBitmap::Alpha(image) => (size.height, image.data.iter().flat_map(|&a| [a; 4]).collect()),
        GlyphBitmap::Color(image) if paint == GlyphPaint::FIXED => (size.height, image.data.clone()),
        GlyphBitmap::Color(image) => {
            // Planes share a strip with two transparent rows between them.
            let stride = size.width as usize * 4;
            let rows = size.height.checked_add(2)? / u32::from(paint.plane_count());
            let height = rows.checked_sub(2)?;
            let mut pixels = vec![0; stride * height as usize];
            for (i, dst) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *dst = compose(&image.data[i * 4..], rows as usize * stride, paint.planes())?;
            }
            (height, pixels)
        }
    };
    Some(SpriteBitmap { width: size.width, height, pixel_ratio, pixels, sdf: !paint.is_color() })
}

/// Icons have no text paint. The default for foreground and all palette
/// slots is opaque black, so only their combined coverage contributes.
/// Combine the two parts of a mixed gradient before source-over.
fn compose(data: &[u8], step: usize, mut planes: u32) -> Option<[u8; 4]> {
    let mut color = [0.0; 3];
    let mut alpha = 0.0;
    let mut gradient = ([0.0; 3], 0.0);
    let mut offset = 0;
    while planes != 0 {
        let pixel = data.get(offset..offset + 4)?;
        let mut a = f32::from(pixel[3]) / 255.0;
        let mut rgb = [0.0; 3];
        let kind = planes & 3;
        if kind != 2 && a > 0.0 {
            rgb = std::array::from_fn(|i| srgb_to_linear(f32::from(pixel[i]) / 255.0 / a) * a);
        }
        if kind == 3 {
            gradient = (rgb, a);
        } else {
            a = (a + gradient.1).min(1.0);
            color = std::array::from_fn(|i| rgb[i] + gradient.0[i] + color[i] * (1.0 - a));
            alpha = a + alpha * (1.0 - a);
            gradient = ([0.0; 3], 0.0);
        }
        planes >>= 2;
        offset += step;
    }
    let [r, g, b] = color.map(|c| to_u8(linear_to_srgb(c / alpha.max(f32::EPSILON)) * alpha));
    Some([r, g, b, to_u8(alpha)])
}
