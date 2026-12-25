// Unit tests for OpenType COLRv0 and COLRv1 color glyph rasterization, built
// around minimal synthetic TrueType fonts (UPEM = 1000) so each paint feature
// is exercised directly without external binary fixtures.

use std::num::NonZeroU16;

use crate::text::font_face_engine::FontFaceShaper;
use crate::text::glyph::{FontPalette, GlyphBitmap, GlyphFont, GlyphID};
use crate::text::{ShapeDirection, ShapedText, Shaper};

const UPEM: u16 = 1000;

/// A simple rectangular glyph outline in font units, or empty (`None`).
struct RectGlyph {
    advance: u16,
    rect: Option<[i16; 4]>, // [x_min, y_min, x_max, y_max]
}

/// Builds a minimal valid TrueType font with `glyphs` (glyph 0 is `.notdef`),
/// mapping each `(codepoint, glyph_id)` in `cmap_entries`, and attaching
/// optional `COLR` and `CPAL` tables.
fn build_font(
    glyphs: &[RectGlyph],
    cmap_entries: &[(u16, u16)],
    colr: Option<Vec<u8>>,
    cpal: Option<Vec<u8>>,
) -> Vec<u8> {
    let num_glyphs = glyphs.len() as u16;

    // `head` (54 bytes, indexToLocFormat = 1 for 32-bit `loca`)
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    head[18..20].copy_from_slice(&UPEM.to_be_bytes());
    head[36..38].copy_from_slice(&(-500i16).to_be_bytes()); // xMin
    head[38..40].copy_from_slice(&(-500i16).to_be_bytes()); // yMin
    head[40..42].copy_from_slice(&1500i16.to_be_bytes()); // xMax
    head[42..44].copy_from_slice(&1500i16.to_be_bytes()); // yMax
    head[50..52].copy_from_slice(&1i16.to_be_bytes()); // indexToLocFormat = long

    // `hhea` (36 bytes)
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&1000i16.to_be_bytes()); // ascender
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes()); // numberOfHMetrics

    // `maxp` v1.0 (32 bytes)
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());
    maxp[6..8].copy_from_slice(&4u16.to_be_bytes()); // maxPoints
    maxp[8..10].copy_from_slice(&1u16.to_be_bytes()); // maxContours

    // `hmtx`
    let mut hmtx = Vec::with_capacity(glyphs.len() * 4);
    for g in glyphs {
        hmtx.extend_from_slice(&g.advance.to_be_bytes());
        let lsb = g.rect.map_or(0, |[x0, ..]| x0);
        hmtx.extend_from_slice(&lsb.to_be_bytes());
    }

    // `glyf` + `loca` (32-bit offsets)
    let mut glyf = Vec::new();
    let mut loca = Vec::with_capacity((glyphs.len() + 1) * 4);
    for g in glyphs {
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
        if let Some([x0, y0, x1, y1]) = g.rect {
            glyf.extend_from_slice(&1i16.to_be_bytes()); // numberOfContours = 1
            glyf.extend_from_slice(&x0.to_be_bytes());
            glyf.extend_from_slice(&y0.to_be_bytes());
            glyf.extend_from_slice(&x1.to_be_bytes());
            glyf.extend_from_slice(&y1.to_be_bytes());
            glyf.extend_from_slice(&3u16.to_be_bytes()); // endPtsOfContours[0] = 3
            glyf.extend_from_slice(&0u16.to_be_bytes()); // instructionLength = 0
            // 4 on-curve points, 16-bit deltas (flags = 0x01)
            glyf.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]);
            // x deltas: (x0, x1, x1, x0) -> deltas (x0, x1-x0, 0, x0-x1)
            for dx in [x0, x1 - x0, 0, x0 - x1] {
                glyf.extend_from_slice(&dx.to_be_bytes());
            }
            // y deltas: (y0, y0, y1, y1) -> deltas (y0, 0, y1-y0, 0)
            for dy in [y0, 0, y1 - y0, 0] {
                glyf.extend_from_slice(&dy.to_be_bytes());
            }
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
        }
    }
    loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());

    // `cmap` format 4 (platform 3, encoding 1) with one segment per entry
    let mut entries = cmap_entries.to_vec();
    entries.sort_by_key(|&(cp, _)| cp);
    let seg_count = (entries.len() + 1) as u16;
    let seg_count_x2 = seg_count * 2;
    let entry_selector = 15 - seg_count.leading_zeros() as u16;
    let search_range = (1u16 << entry_selector) * 2;
    let range_shift = seg_count_x2 - search_range;

    let mut subtable = Vec::new();
    subtable.extend_from_slice(&4u16.to_be_bytes()); // format
    subtable.extend_from_slice(&0u16.to_be_bytes()); // length placeholder
    subtable.extend_from_slice(&0u16.to_be_bytes()); // language
    subtable.extend_from_slice(&seg_count_x2.to_be_bytes());
    subtable.extend_from_slice(&search_range.to_be_bytes());
    subtable.extend_from_slice(&entry_selector.to_be_bytes());
    subtable.extend_from_slice(&range_shift.to_be_bytes());
    for &(cp, _) in &entries {
        subtable.extend_from_slice(&cp.to_be_bytes());
    }
    subtable.extend_from_slice(&0xFFFFu16.to_be_bytes());
    subtable.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    for &(cp, _) in &entries {
        subtable.extend_from_slice(&cp.to_be_bytes());
    }
    subtable.extend_from_slice(&0xFFFFu16.to_be_bytes());
    for &(cp, gid) in &entries {
        let delta = gid.wrapping_sub(cp) as i16;
        subtable.extend_from_slice(&delta.to_be_bytes());
    }
    subtable.extend_from_slice(&1i16.to_be_bytes());
    for _ in 0..seg_count {
        subtable.extend_from_slice(&0u16.to_be_bytes());
    }
    let subtable_len = subtable.len() as u16;
    subtable[2..4].copy_from_slice(&subtable_len.to_be_bytes());

    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
    cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID = Unicode BMP
    cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
    cmap.extend_from_slice(&subtable);

    let mut tables = vec![
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
    ];
    if let Some(colr) = colr {
        tables.push((*b"COLR", colr));
    }
    if let Some(cpal) = cpal {
        tables.push((*b"CPAL", cpal));
    }
    build_sfnt(tables)
}

fn build_sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let entry_selector = if count == 0 { 0 } else { 15 - count.leading_zeros() as u16 };
    let search_range = (1u16 << entry_selector) * 16;
    let header_len = 12 + 16 * tables.len();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 1, 0, 0]);
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&(count * 16).saturating_sub(search_range).to_be_bytes());
    let mut offset = header_len;
    for (tag, data) in &tables {
        let checksum = data.chunks(4).fold(0u32, |sum, chunk| {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum.wrapping_add(u32::from_be_bytes(word))
        });
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// Builds a `CPAL` v0 table with one palette of `[r, g, b, a]` colors.
fn build_cpal(colors: &[[u8; 4]]) -> Vec<u8> {
    let n = colors.len() as u16;
    let mut buf = Vec::new();
    buf.extend_from_slice(&0u16.to_be_bytes()); // version
    buf.extend_from_slice(&n.to_be_bytes()); // numPaletteEntries
    buf.extend_from_slice(&1u16.to_be_bytes()); // numPalettes
    buf.extend_from_slice(&n.to_be_bytes()); // numColorRecords
    buf.extend_from_slice(&14u32.to_be_bytes()); // colorRecordsArrayOffset
    buf.extend_from_slice(&0u16.to_be_bytes()); // colorRecordIndices[0] = 0
    for &[r, g, b, a] in colors {
        // CPAL ColorRecord order is BGRA.
        buf.extend_from_slice(&[b, g, r, a]);
    }
    buf
}

/// Builds a `COLR` v0 table: `base_records` is `(base_gid, first_layer, num_layers)`,
/// `layers` is `(layer_gid, palette_index)`.
fn build_colr_v0(base_records: &[(u16, u16, u16)], layers: &[(u16, u16)]) -> Vec<u8> {
    let base_offset = 14u32;
    let layer_offset = base_offset + (base_records.len() as u32) * 6;
    let mut buf = Vec::new();
    buf.extend_from_slice(&0u16.to_be_bytes()); // version 0
    buf.extend_from_slice(&(base_records.len() as u16).to_be_bytes());
    buf.extend_from_slice(&base_offset.to_be_bytes());
    buf.extend_from_slice(&layer_offset.to_be_bytes());
    buf.extend_from_slice(&(layers.len() as u16).to_be_bytes());
    for &(gid, first, count) in base_records {
        buf.extend_from_slice(&gid.to_be_bytes());
        buf.extend_from_slice(&first.to_be_bytes());
        buf.extend_from_slice(&count.to_be_bytes());
    }
    for &(gid, pal) in layers {
        buf.extend_from_slice(&gid.to_be_bytes());
        buf.extend_from_slice(&pal.to_be_bytes());
    }
    buf
}

/// Encodes a 24-bit big-endian offset.
fn push_u24(buf: &mut Vec<u8>, value: u32) {
    buf.push(((value >> 16) & 0xFF) as u8);
    buf.push(((value >> 8) & 0xFF) as u8);
    buf.push((value & 0xFF) as u8);
}

/// Encodes `f32` as signed `F2Dot14`.
fn f2dot14(v: f32) -> i16 {
    (v * 16384.0).round() as i16
}

/// Encodes `f32` as signed 16.16 Fixed.
fn fixed(v: f32) -> i32 {
    (v * 65536.0).round() as i32
}

/// Builds a `COLR` v1 table for a single base glyph (`base_gid`) with raw
/// `paint_bytes` (starting at offset 0 relative to the paint table), an
/// optional `ClipBox` `[x_min, y_min, x_max, y_max]`, and optional `LayerList`
/// paint offsets (relative to `LayerList` start).
fn build_colr_v1(base_gid: u16, paint_bytes: &[u8], clip_box: Option<[i16; 4]>, layer_paints: &[&[u8]]) -> Vec<u8> {
    // COLR v1 header is 34 bytes.
    let base_list_offset = 34u32;
    // BaseGlyphList: numBaseGlyphPaintRecords (4) + 1 record (gid u16 + offset24 -> 6 bytes) = 10 bytes.
    // Wait: BaseGlyphPaintRecord is glyphID (u16) + paintOffset (Offset32) = 6 bytes!
    let paint_offset_in_base_list = 10u32;
    let mut base_list = Vec::new();
    base_list.extend_from_slice(&1u32.to_be_bytes());
    base_list.extend_from_slice(&base_gid.to_be_bytes());
    base_list.extend_from_slice(&paint_offset_in_base_list.to_be_bytes());
    base_list.extend_from_slice(paint_bytes);

    let mut layer_list_offset = 0u32;
    let mut layer_list = Vec::new();
    if !layer_paints.is_empty() {
        layer_list_offset = base_list_offset + base_list.len() as u32;
        let header_size = 4 + layer_paints.len() * 4;
        layer_list.extend_from_slice(&(layer_paints.len() as u32).to_be_bytes());
        let mut cursor = header_size as u32;
        for lp in layer_paints {
            layer_list.extend_from_slice(&cursor.to_be_bytes());
            cursor += lp.len() as u32;
        }
        for lp in layer_paints {
            layer_list.extend_from_slice(lp);
        }
    }

    let mut clip_list_offset = 0u32;
    let mut clip_list = Vec::new();
    if let Some([x0, y0, x1, y1]) = clip_box {
        clip_list_offset = base_list_offset + base_list.len() as u32 + layer_list.len() as u32;
        // ClipList: format (1) + numClips (4) + 1 Clip record (start u16, end u16, offset24 = 7) = 12 bytes
        clip_list.push(1u8);
        clip_list.extend_from_slice(&1u32.to_be_bytes());
        clip_list.extend_from_slice(&base_gid.to_be_bytes());
        clip_list.extend_from_slice(&base_gid.to_be_bytes());
        push_u24(&mut clip_list, 12);
        // ClipBoxFormat1: format (1) + xMin, yMin, xMax, yMax (i16 x 4)
        clip_list.push(1u8);
        clip_list.extend_from_slice(&x0.to_be_bytes());
        clip_list.extend_from_slice(&y0.to_be_bytes());
        clip_list.extend_from_slice(&x1.to_be_bytes());
        clip_list.extend_from_slice(&y1.to_be_bytes());
    }

    let mut buf = Vec::new();
    buf.extend_from_slice(&1u16.to_be_bytes()); // version 1
    buf.extend_from_slice(&0u16.to_be_bytes()); // numBaseGlyphRecords (v0)
    buf.extend_from_slice(&0u32.to_be_bytes()); // baseGlyphRecordsOffset (v0)
    buf.extend_from_slice(&0u32.to_be_bytes()); // layerRecordsOffset (v0)
    buf.extend_from_slice(&0u16.to_be_bytes()); // numLayerRecords (v0)
    buf.extend_from_slice(&base_list_offset.to_be_bytes());
    buf.extend_from_slice(&layer_list_offset.to_be_bytes());
    buf.extend_from_slice(&clip_list_offset.to_be_bytes());
    buf.extend_from_slice(&0u32.to_be_bytes()); // varIdxMapOffset
    buf.extend_from_slice(&0u32.to_be_bytes()); // itemVariationStoreOffset
    buf.extend_from_slice(&base_list);
    buf.extend_from_slice(&layer_list);
    buf.extend_from_slice(&clip_list);
    buf
}

/// Encodes `PaintSolid` (format 2): 6 bytes.
fn paint_solid(palette_index: u16, alpha: f32) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(2u8);
    b.extend_from_slice(&palette_index.to_be_bytes());
    b.extend_from_slice(&f2dot14(alpha).to_be_bytes());
    b
}

/// Encodes `PaintGlyph` (format 10) wrapping `inner_paint` immediately after it.
fn paint_glyph(gid: u16, inner_paint: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(10u8);
    push_u24(&mut b, 6); // paintOffset = 1 + 3 + 2
    b.extend_from_slice(&gid.to_be_bytes());
    b.extend_from_slice(inner_paint);
    b
}

/// Encodes a `ColorLine` (`extend`: 0=Pad, 1=Repeat, 2=Reflect; `stops`: `(offset, palette_idx, alpha)`).
fn color_line(extend: u8, stops: &[(f32, u16, f32)]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(extend);
    b.extend_from_slice(&(stops.len() as u16).to_be_bytes());
    for &(off, pal, alpha) in stops {
        b.extend_from_slice(&f2dot14(off).to_be_bytes());
        b.extend_from_slice(&pal.to_be_bytes());
        b.extend_from_slice(&f2dot14(alpha).to_be_bytes());
    }
    b
}

/// Encodes `PaintLinearGradient` (format 4).
fn paint_linear_gradient(p0: [i16; 2], p1: [i16; 2], p2: [i16; 2], extend: u8, stops: &[(f32, u16, f32)]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(4u8);
    push_u24(&mut b, 16); // colorLineOffset = 1 + 3 + 12
    for v in [p0[0], p0[1], p1[0], p1[1], p2[0], p2[1]] {
        b.extend_from_slice(&v.to_be_bytes());
    }
    b.extend_from_slice(&color_line(extend, stops));
    b
}

/// Encodes `PaintRadialGradient` (format 6).
fn paint_radial_gradient(
    c0: [i16; 2],
    r0: u16,
    c1: [i16; 2],
    r1: u16,
    extend: u8,
    stops: &[(f32, u16, f32)],
) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(6u8);
    push_u24(&mut b, 16);
    b.extend_from_slice(&c0[0].to_be_bytes());
    b.extend_from_slice(&c0[1].to_be_bytes());
    b.extend_from_slice(&r0.to_be_bytes());
    b.extend_from_slice(&c1[0].to_be_bytes());
    b.extend_from_slice(&c1[1].to_be_bytes());
    b.extend_from_slice(&r1.to_be_bytes());
    b.extend_from_slice(&color_line(extend, stops));
    b
}

/// Encodes `PaintSweepGradient` (format 8). OpenType angles are `(deg - 180) / 180` in `F2Dot14`.
fn paint_sweep_gradient(c0: [i16; 2], start_deg: f32, end_deg: f32, extend: u8, stops: &[(f32, u16, f32)]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(8u8);
    push_u24(&mut b, 12); // 1 + 3 + 4 + 4
    b.extend_from_slice(&c0[0].to_be_bytes());
    b.extend_from_slice(&c0[1].to_be_bytes());
    b.extend_from_slice(&f2dot14((start_deg - 180.0) / 180.0).to_be_bytes());
    b.extend_from_slice(&f2dot14((end_deg - 180.0) / 180.0).to_be_bytes());
    b.extend_from_slice(&color_line(extend, stops));
    b
}

/// Encodes `PaintTranslate` (format 14).
fn paint_translate(dx: i16, dy: i16, child: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(14u8);
    push_u24(&mut b, 8);
    b.extend_from_slice(&dx.to_be_bytes());
    b.extend_from_slice(&dy.to_be_bytes());
    b.extend_from_slice(child);
    b
}

/// Encodes `PaintTransform` (format 12) with Affine2x3 `[xx, yx, xy, yy, dx, dy]`.
fn paint_transform(m: [f32; 6], child: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(12u8);
    push_u24(&mut b, 7 + 24); // paintOffset after Affine2x3
    push_u24(&mut b, 7); // transformOffset
    for v in m {
        b.extend_from_slice(&fixed(v).to_be_bytes());
    }
    b.extend_from_slice(child);
    b
}

/// Encodes `PaintComposite` (format 32).
fn paint_composite(mode: u8, src: &[u8], dst: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(32u8);
    let src_off = 8u32;
    let dst_off = src_off + src.len() as u32;
    push_u24(&mut b, src_off);
    b.push(mode);
    push_u24(&mut b, dst_off);
    b.extend_from_slice(src);
    b.extend_from_slice(dst);
    b
}

fn sample_rgba(bitmap: &GlyphBitmap, x: u32, y: u32) -> [u8; 4] {
    let rgba = bitmap.as_color().expect("color glyph bitmap");
    let idx = (y * rgba.size.width + x) as usize * 4;
    [rgba.data[idx], rgba.data[idx + 1], rgba.data[idx + 2], rgba.data[idx + 3]]
}

#[test]
fn colr_v0_rasterizes_outline_less_base_glyph_with_layered_colors() {
    // Glyph 0: .notdef, Glyph 1: outline-less base mapped to 'S',
    // Glyph 2: red top half, Glyph 3: blue bottom half.
    let font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: None },
            RectGlyph { advance: 1000, rect: Some([0, 500, 1000, 1000]) },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 500]) },
        ],
        &[(u16::from(b'S'), 1)],
        Some(build_colr_v0(&[(1, 0, 2)], &[(2, 0), (3, 1)])),
        Some(build_cpal(&[[255, 0, 0, 255], [0, 0, 255, 255]])),
    );

    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    assert!(shaper.valid());
    let id = shaper.glyph_of('S').expect("COLRv0 base glyph without outline is still recognized");
    assert_eq!(id.code, 1);

    let glyph = shaper.rasterize_glyph(id);
    assert!(glyph.metrics.is_color);
    assert_eq!(glyph.metrics.texture_scale, [2.0, 2.0]);
    assert_eq!(glyph.metrics.advance, 24);
    let rgba = glyph.bitmap.as_color().expect("color RGBA bitmap");
    assert_eq!(rgba.size.width, 48);
    assert_eq!(rgba.size.height, 48);

    // Top half (y = 12 in y-down bitmap) is red; bottom half (y = 36) is blue.
    assert_eq!(sample_rgba(&glyph.bitmap, 24, 12), [255, 0, 0, 255]);
    assert_eq!(sample_rgba(&glyph.bitmap, 24, 36), [0, 0, 255, 255]);
}

#[test]
fn colr_v0_pure_foreground_sentinel_draws_white_tint_mask() {
    let font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) }],
        &[(u16::from(b'F'), 1)],
        Some(build_colr_v0(&[(1, 0, 1)], &[(1, 0xFFFF)])),
        Some(build_cpal(&[[255, 0, 0, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font.clone());
    let glyph = shaper.rasterize_glyph(shaper.glyph_of('F').unwrap());
    assert!(glyph.metrics.is_color);
    assert!(glyph.metrics.tint_with_text_color, "pure-0xFFFF glyph marks itself for GPU text-color tinting");
    assert_eq!(sample_rgba(&glyph.bitmap, 24, 24), [255, 255, 255, 255]);

    // An explicit palette override for 0xFFFF bakes that color and disables GPU tinting.
    let overridden = Shaper::with_palette(
        GlyphFont::face(NonZeroU16::MIN),
        font,
        400.0,
        false,
        FontPalette::default(),
        &[(0xFFFF, [10, 200, 80, 255])],
    );
    let glyph_override = overridden.rasterize_glyph(overridden.glyph_of('F').unwrap());
    assert!(!glyph_override.metrics.tint_with_text_color);
    assert_eq!(sample_rgba(&glyph_override.bitmap, 24, 24), [10, 200, 80, 255]);

    // Two overlapping 0xFFFF layers must NOT use single-mask GPU tinting,
    // because per-layer SrcOver compositing of translucent foreground color
    // produces ~75% alpha in the overlap rather than 50%.
    let two_layer_font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: None },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
        ],
        &[(u16::from(b'O'), 1)],
        Some(build_colr_v0(&[(1, 0, 2)], &[(2, 0xFFFF), (3, 0xFFFF)])),
        Some(build_cpal(&[[255, 0, 0, 255]])),
    );
    let two_layer_default = Shaper::new(GlyphFont::face(NonZeroU16::MIN), two_layer_font.clone());
    let default_overlap = two_layer_default.rasterize_glyph(two_layer_default.glyph_of('O').unwrap());
    assert!(
        !default_overlap.metrics.tint_with_text_color,
        "ForegroundDetector must reject multi-fill 0xFFFF glyphs even without a palette override"
    );
    assert_eq!(sample_rgba(&default_overlap.bitmap, 24, 24), [0, 0, 0, 255]);

    let two_layer = Shaper::with_palette(
        GlyphFont::face(NonZeroU16::MIN),
        two_layer_font,
        400.0,
        false,
        FontPalette::default(),
        &[(0xFFFF, [255, 0, 0, 128])],
    );
    let overlap_glyph = two_layer.rasterize_glyph(two_layer.glyph_of('O').unwrap());
    assert!(!overlap_glyph.metrics.tint_with_text_color);
    let px = sample_rgba(&overlap_glyph.bitmap, 24, 24);
    assert!((185..=200).contains(&px[3]), "two 50%-alpha SrcOver layers must yield ~75% alpha: {px:?}");
}

#[test]
fn colr_v1_linear_gradient_interpolates_horizontally() {
    let paint =
        paint_glyph(1, &paint_linear_gradient([0, 0], [1000, 0], [0, 1000], 0, &[(0.0, 0, 1.0), (1.0, 1, 1.0)]));
    let font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) }],
        &[(u16::from(b'L'), 1)],
        Some(build_colr_v1(1, &paint, None, &[])),
        Some(build_cpal(&[[255, 0, 0, 255], [0, 0, 255, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let glyph = shaper.rasterize_glyph(shaper.glyph_of('L').unwrap());
    let left = sample_rgba(&glyph.bitmap, 2, 24);
    let mid = sample_rgba(&glyph.bitmap, 24, 24);
    let right = sample_rgba(&glyph.bitmap, 45, 24);
    // OpenType interpolates gradients in linear-light RGB (0.5 linear -> ~188 sRGB;
    // small linear fractions like 2.5/48 encode to ~65 sRGB).
    assert!(left[0] > 240 && left[2] < 80, "left edge should be red: {left:?}");
    assert!(
        (175..=200).contains(&mid[0]) && (175..=200).contains(&mid[2]),
        "midpoint should blend in linear light: {mid:?}"
    );
    assert!(right[2] > 240 && right[0] < 80, "right edge should be blue: {right:?}");
}

#[test]
fn colr_v1_radial_gradient_transitions_from_center_to_rim() {
    let paint =
        paint_glyph(1, &paint_radial_gradient([500, 500], 0, [500, 500], 500, 0, &[(0.0, 0, 1.0), (1.0, 1, 1.0)]));
    let font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) }],
        &[(u16::from(b'R'), 1)],
        Some(build_colr_v1(1, &paint, None, &[])),
        Some(build_cpal(&[[255, 255, 0, 255], [0, 0, 255, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let glyph = shaper.rasterize_glyph(shaper.glyph_of('R').unwrap());
    let center = sample_rgba(&glyph.bitmap, 24, 24);
    let corner = sample_rgba(&glyph.bitmap, 2, 2);
    assert!(center[0] > 240 && center[1] > 240 && center[2] < 65, "center yellow: {center:?}");
    assert!(corner[2] > 240 && corner[0] < 25, "corner blue: {corner:?}");
}

#[test]
fn colr_v1_sweep_gradient_sweeps_counter_clockwise_in_font_space() {
    // 0° (+x) = red -> 180° (-x, via +y top half) = green, Pad.
    // Top half (+y in font space, low y in bitmap) should blend red -> green,
    // while bottom half (-y in font space) pads to red/green endpoints.
    let paint = paint_glyph(1, &paint_sweep_gradient([500, 500], 0.0, 180.0, 0, &[(0.0, 0, 1.0), (1.0, 1, 1.0)]));
    let font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) }],
        &[(u16::from(b'W'), 1)],
        Some(build_colr_v1(1, &paint, None, &[])),
        Some(build_cpal(&[[255, 0, 0, 255], [0, 255, 0, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let glyph = shaper.rasterize_glyph(shaper.glyph_of('W').unwrap());
    // Just above +x (angle ~15° CCW): mostly red.
    let east_north = sample_rgba(&glyph.bitmap, 44, 20);
    // Straight up (+y, angle 90° CCW): 50/50 red+green.
    let north = sample_rgba(&glyph.bitmap, 24, 6);
    // Just above -x (angle ~165° CCW): mostly green.
    let west_north = sample_rgba(&glyph.bitmap, 4, 20);
    assert!(east_north[0] > 180 && east_north[1] < 80, "east-north should be near red: {east_north:?}");
    assert!(
        (170..=205).contains(&north[0]) && (170..=205).contains(&north[1]),
        "north should be linear mid blend: {north:?}"
    );
    assert!(west_north[1] > 180 && west_north[0] < 80, "west-north should be near green: {west_north:?}");
}

#[test]
fn colr_v1_transform_and_clip_box_crop_oversized_sub_glyph_cleanly() {
    // Sub-glyph extends [-500, -500]..[1500, 1500] (well outside ClipBox [0, 0]..[1000, 1000]),
    // translated by (+100, +100) and scaled; the ClipBox must fill cleanly with no row bleed.
    let inner = paint_glyph(2, &paint_solid(0, 1.0));
    let transformed = paint_translate(100, 100, &paint_transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &inner));
    let font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: None },
            RectGlyph { advance: 1000, rect: Some([-500, -500, 1500, 1500]) },
        ],
        &[(u16::from(b'C'), 1)],
        Some(build_colr_v1(1, &transformed, Some([0, 0, 1000, 1000]), &[])),
        Some(build_cpal(&[[0, 200, 100, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let glyph = shaper.rasterize_glyph(shaper.glyph_of('C').unwrap());
    let rgba = glyph.bitmap.as_color().unwrap();
    assert_eq!(rgba.size.width, 48);
    assert_eq!(rgba.size.height, 48);
    // Every pixel inside the clip box must be solidly filled with [0, 200, 100, 255].
    for y in [0, 10, 24, 47] {
        for x in [0, 10, 24, 47] {
            assert_eq!(sample_rgba(&glyph.bitmap, x, y), [0, 200, 100, 255], "at ({x}, {y})");
        }
    }
}

#[test]
fn colr_v1_composite_modes_blend_and_respect_active_clip() {
    // Dst: full green [0, 255, 0, 255].
    // Src (in right half only): red [255, 0, 0, 255], composited with Multiply (mode 23) -> black where both overlap,
    // while left half keeps green!
    let dst = paint_glyph(1, &paint_solid(0, 1.0));
    let src = paint_glyph(2, &paint_solid(1, 1.0));
    let comp = paint_composite(23, &src, &dst); // 23 = CompositeMode::Multiply
    let font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
            RectGlyph { advance: 1000, rect: Some([500, 0, 1000, 1000]) },
        ],
        &[(u16::from(b'M'), 1)],
        Some(build_colr_v1(1, &comp, None, &[])),
        Some(build_cpal(&[[0, 255, 0, 255], [255, 0, 0, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let glyph = shaper.rasterize_glyph(shaper.glyph_of('M').unwrap());
    assert_eq!(sample_rgba(&glyph.bitmap, 12, 24), [0, 255, 0, 255], "unoverlapped left half stays green");
    assert_eq!(sample_rgba(&glyph.bitmap, 36, 24), [0, 0, 0, 255], "red * green = black");

    // A composite inside a PaintGlyph must apply the outer clip once, not twice.
    // Glyph 2 spans x = [0, 510] -> right edge at 510 * 0.048 = 24.48 px (~48%
    // coverage on pixel x = 24). Compositing an opaque green backdrop with a
    // transparent source must yield ~48% alpha (~122), not ~23% (~59).
    let transparent_src = paint_glyph(1, &paint_solid(1, 0.0));
    let nested = paint_glyph(2, &paint_composite(3, &transparent_src, &dst));
    let font2 = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
            RectGlyph { advance: 1000, rect: Some([0, 0, 510, 1000]) },
        ],
        &[(u16::from(b'K'), 1)],
        Some(build_colr_v1(1, &nested, None, &[])),
        Some(build_cpal(&[[0, 255, 0, 255], [255, 0, 0, 255]])),
    );
    let shaper2 = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font2);
    let glyph2 = shaper2.rasterize_glyph(shaper2.glyph_of('K').unwrap());
    let edge = sample_rgba(&glyph2.bitmap, 24, 24);
    assert!((110..=140).contains(&edge[3]), "outer clip applied once at ~50% edge, not squared: {edge:?}");
}

#[test]
fn colr_v1_paint_cycle_falls_back_to_monochrome_outline_without_panicking() {
    // PaintColrGlyph (format 11) referencing base glyph 1 itself -> cycle error!
    let mut cycle = Vec::new();
    cycle.push(11u8);
    cycle.extend_from_slice(&1u16.to_be_bytes());
    let font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: Some([100, 100, 900, 900]) }],
        &[(u16::from(b'X'), 1)],
        Some(build_colr_v1(1, &cycle, None, &[])),
        Some(build_cpal(&[[255, 0, 0, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let id = shaper.glyph_of('X').unwrap();
    let glyph = shaper.rasterize_glyph(id);
    // Falls back cleanly to monochrome outline rather than panicking.
    assert!(!glyph.metrics.is_color);
    assert!(glyph.bitmap.as_alpha().is_some_and(|a| a.data.iter().any(|&v| v > 0)));
}

#[test]
fn rasterize_sdf_batch_keeps_color_glyphs_as_rgba_and_converts_monochrome_to_sdf() {
    // Glyph 1: monochrome 'A'; Glyph 2: COLRv0 'B'.
    let font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 800, rect: Some([100, 0, 700, 700]) },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
        ],
        &[(u16::from(b'A'), 1), (u16::from(b'B'), 2)],
        Some(build_colr_v0(&[(2, 0, 1)], &[(2, 0)])),
        Some(build_cpal(&[[20, 180, 240, 255]])),
    );
    let font_id = GlyphFont::face(NonZeroU16::MIN);
    let shaper = Shaper::new(font_id, font);
    let mut shaped = ShapedText::default();
    shaper.shape(&['A', 'B'], ShapeDirection::LeftToRight, None, &mut shaped);
    assert_eq!(shaped.glyphs, [GlyphID::with_type(1, font_id), GlyphID::with_type(2, font_id)]);

    let batch = FontFaceShaper::rasterize_sdf_batch(&shaper, &shaped.glyphs);
    assert_eq!(batch.len(), 2);
    assert!(!batch[0].metrics.is_color);
    assert!(batch[0].bitmap.as_alpha().is_some());
    assert!(batch[1].metrics.is_color);
    assert_eq!(sample_rgba(&batch[1].bitmap, 24, 24), [20, 180, 240, 255]);
}

/// Builds a `CPAL` v1 table with multiple palettes (each same length) and
/// `paletteTypes` flags (`0x0001` = light, `0x0002` = dark).
fn build_cpal_v1(palettes: &[&[[u8; 4]]], palette_types: &[u32]) -> Vec<u8> {
    let entries_per = palettes[0].len() as u16;
    let num_palettes = palettes.len() as u16;
    let total_records = entries_per * num_palettes;
    // CPAL v1 header: version(2) + numPaletteEntries(2) + numPalettes(2) +
    // numColorRecords(2) + colorRecordsArrayOffset(4) + colorRecordIndices(2*N)
    // + paletteTypesArrayOffset(4) + paletteLabelsArrayOffset(4) + paletteEntryLabelsArrayOffset(4).
    let header_len = 12 + usize::from(num_palettes) * 2 + 12;
    let records_offset = header_len as u32;
    let types_offset = records_offset + u32::from(total_records) * 4;
    let mut buf = Vec::new();
    buf.extend_from_slice(&1u16.to_be_bytes()); // version 1
    buf.extend_from_slice(&entries_per.to_be_bytes());
    buf.extend_from_slice(&num_palettes.to_be_bytes());
    buf.extend_from_slice(&total_records.to_be_bytes());
    buf.extend_from_slice(&records_offset.to_be_bytes());
    for i in 0..num_palettes {
        buf.extend_from_slice(&(i * entries_per).to_be_bytes());
    }
    buf.extend_from_slice(&types_offset.to_be_bytes()); // paletteTypesArrayOffset
    buf.extend_from_slice(&0u32.to_be_bytes()); // paletteLabelsArrayOffset
    buf.extend_from_slice(&0u32.to_be_bytes()); // paletteEntryLabelsArrayOffset
    for palette in palettes {
        for &[r, g, b, a] in *palette {
            buf.extend_from_slice(&[b, g, r, a]);
        }
    }
    for &ty in palette_types {
        buf.extend_from_slice(&ty.to_be_bytes());
    }
    buf
}

#[test]
fn cpal_v1_light_dark_index_palettes_and_overrides() {
    let font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) }],
        &[(u16::from(b'P'), 1)],
        Some(build_colr_v0(&[(1, 0, 1)], &[(1, 0)])),
        Some(build_cpal_v1(
            &[&[[255, 0, 0, 255]], &[[0, 220, 240, 255]], &[[250, 200, 0, 255]]],
            &[0, 0x0002, 0x0001], // 0 = neutral, 1 = dark, 2 = light
        )),
    );
    let fid = GlyphFont::face(NonZeroU16::MIN);
    let sample = |palette: FontPalette, overrides: &[(u16, [u8; 4])]| {
        let shaper = Shaper::with_palette(fid, font.clone(), 400.0, false, palette, overrides);
        let id = shaper.glyph_of('P').unwrap();
        sample_rgba(&shaper.rasterize_glyph(id).bitmap, 24, 24)
    };
    assert_eq!(sample(FontPalette::Index(0), &[]), [255, 0, 0, 255]);
    assert_eq!(sample(FontPalette::Dark, &[]), [0, 220, 240, 255]);
    assert_eq!(sample(FontPalette::Light, &[]), [250, 200, 0, 255]);
    assert_eq!(sample(FontPalette::Index(2), &[]), [250, 200, 0, 255]);
    assert_eq!(sample(FontPalette::Dark, &[(0, [140, 20, 220, 255])]), [140, 20, 220, 255]);
}

#[test]
fn mixed_foreground_and_fixed_palette_gradient_uses_default_or_override_foreground() {
    // Glyph 1: fixed palette color.
    // Glyph 2: COLRv1 linear gradient from 0xFFFF foreground to fixed blue (mixed, so not GPU-tinted).
    let paint =
        paint_glyph(2, &paint_linear_gradient([0, 0], [1000, 0], [0, 1000], 0, &[(0.0, 0xFFFF, 1.0), (1.0, 0, 1.0)]));
    let font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
        ],
        &[(u16::from(b'A'), 1), (u16::from(b'B'), 2)],
        Some({
            let mut v1 = build_colr_v1(2, &paint, None, &[]);
            let v0_base = v1.len() as u32;
            v1.extend_from_slice(&1u16.to_be_bytes());
            v1.extend_from_slice(&0u16.to_be_bytes());
            v1.extend_from_slice(&1u16.to_be_bytes());
            let v0_layer = v1.len() as u32;
            v1.extend_from_slice(&1u16.to_be_bytes());
            v1.extend_from_slice(&0u16.to_be_bytes());
            v1[2..4].copy_from_slice(&1u16.to_be_bytes());
            v1[4..8].copy_from_slice(&v0_base.to_be_bytes());
            v1[8..12].copy_from_slice(&v0_layer.to_be_bytes());
            v1[12..14].copy_from_slice(&1u16.to_be_bytes());
            v1
        }),
        Some(build_cpal(&[[0, 0, 255, 255]])),
    );

    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font.clone());
    let fixed_id = shaper.glyph_of('A').unwrap();
    let mixed_id = shaper.glyph_of('B').unwrap();
    assert!(shaper.is_color_glyph(fixed_id));
    assert!(shaper.is_color_glyph(mixed_id));

    // Default 0xFFFF in mixed glyph is opaque black -> midpoint between black and blue is ~(0, 0, 188).
    let default_glyph = shaper.rasterize_color_glyph(mixed_id, 2);
    assert!(!default_glyph.metrics.tint_with_text_color);
    let mid_default = sample_rgba(&default_glyph.bitmap, 24, 24);
    assert!(mid_default[0] < 10 && mid_default[1] < 10 && (175..=200).contains(&mid_default[2]), "{mid_default:?}");

    // `palette_overrides` for 0xFFFF overrides the foreground stop in mixed glyphs.
    let red_shaper = Shaper::with_palette(
        GlyphFont::face(NonZeroU16::MIN),
        font,
        400.0,
        false,
        FontPalette::default(),
        &[(0xFFFF, [255, 0, 0, 255])],
    );
    let red_glyph = red_shaper.rasterize_color_glyph(mixed_id, 2);
    assert!(!red_glyph.metrics.tint_with_text_color);
    let mid_red = sample_rgba(&red_glyph.bitmap, 24, 24);
    assert!((175..=200).contains(&mid_red[0]) && mid_red[1] < 10 && (175..=200).contains(&mid_red[2]), "{mid_red:?}");
}

#[test]
fn color_glyph_scales_across_demand_buckets_and_clamps_oversized_glyphs() {
    let font = build_font(
        &[
            RectGlyph { advance: 500, rect: None },
            RectGlyph { advance: 1000, rect: Some([0, 0, 1000, 1000]) },
            RectGlyph { advance: 4000, rect: Some([0, 0, 4000, 1000]) },
        ],
        &[(u16::from(b'S'), 1), (u16::from(b'W'), 2)],
        Some(build_colr_v0(&[(1, 0, 1), (2, 1, 1)], &[(1, 0), (2, 0)])),
        Some(build_cpal(&[[0, 200, 120, 255]])),
    );
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), font);
    let square = shaper.glyph_of('S').unwrap();
    for scale in [1u8, 2, 4, 8] {
        let g = shaper.rasterize_color_glyph(square, scale);
        let expected_px = 24 * u32::from(scale);
        assert_eq!(g.bitmap.size().width, expected_px);
        assert_eq!(g.bitmap.size().height, expected_px);
        assert_eq!(g.metrics.texture_scale, [f32::from(scale), f32::from(scale)]);
        assert_eq!(g.metrics.width, 24);
        assert_eq!(g.metrics.height, 24);
    }

    // 4-em wide glyph at scale 8 would be 768 px wide (> MAX_COLOR_DIMENSION = 512):
    // must clamp smoothly to <= 512 px with proportional texture_scale rather than dropping.
    let wide = shaper.glyph_of('W').unwrap();
    let clamped = shaper.rasterize_color_glyph(wide, 8);
    let rgba = clamped.bitmap.as_color().expect("clamped glyph still draws");
    assert!(rgba.size.width <= 512 && rgba.size.width >= 500, "width={}", rgba.size.width);
    assert!(clamped.metrics.texture_scale[0] < 8.0 && clamped.metrics.texture_scale[0] > 5.0);
    assert_eq!(clamped.metrics.texture_scale[0], clamped.metrics.texture_scale[1]);
}

#[test]
fn sbix_png_strikes_preserve_native_resolution_and_downsample_when_oversized() {
    use mln_style::bitmap::PremultipliedImage;
    use mln_style::size::Size;

    // Build an `sbix` table with two strikes: 48 ppem (red) and 160 ppem (green).
    let make_png = |side: u32, rgba: [u8; 4]| {
        crate::image::encode_png(&PremultipliedImage::from_vec(
            Size::new(side, side),
            rgba.repeat((side * side) as usize),
        ))
    };
    let build_sbix = |strikes: &[(u16, &[u8])]| {
        // sbix header: version(2) + flags(2) + numStrikes(4) + strikeOffsets(4*N)
        let mut sbix = Vec::new();
        sbix.extend_from_slice(&1u16.to_be_bytes());
        sbix.extend_from_slice(&1u16.to_be_bytes());
        sbix.extend_from_slice(&(strikes.len() as u32).to_be_bytes());
        let mut offset = 8u32 + strikes.len() as u32 * 4;
        let mut strike_blobs = Vec::new();
        for &(ppem, png) in strikes {
            // Strike: ppem(2) + ppi(2) + glyphDataOffsets[numGlyphs+1 = 3](12) + glyph 1 record(8 + png.len())
            let mut s = Vec::new();
            s.extend_from_slice(&ppem.to_be_bytes());
            s.extend_from_slice(&72u16.to_be_bytes());
            let g0_off = 16u32;
            let g1_off = 16u32;
            let g2_off = g1_off + 8 + png.len() as u32;
            s.extend_from_slice(&g0_off.to_be_bytes());
            s.extend_from_slice(&g1_off.to_be_bytes());
            s.extend_from_slice(&g2_off.to_be_bytes());
            // GlyphData for glyph 1: originOffsetX(2) + originOffsetY(2) + graphicType("png ") + data
            s.extend_from_slice(&0i16.to_be_bytes());
            s.extend_from_slice(&0i16.to_be_bytes());
            s.extend_from_slice(b"png ");
            s.extend_from_slice(png);
            sbix.extend_from_slice(&offset.to_be_bytes());
            offset += s.len() as u32;
            strike_blobs.push(s);
        }
        for blob in strike_blobs {
            sbix.extend_from_slice(&blob);
        }
        sbix
    };

    let png48 = make_png(48, [220, 40, 40, 255]);
    let png160 = make_png(160, [40, 220, 40, 255]);

    // Font with both 48 ppem and 160 ppem strikes: scale 2 selects native 48 ppem losslessly.
    let base_font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: None }],
        &[(u16::from(b'E'), 1)],
        None,
        None,
    );
    let attach_sbix = |sbix: Vec<u8>| {
        // Rebuild SFNT with sbix table attached.
        let mut tables = Vec::new();
        let num_tables = u16::from_be_bytes([base_font[4], base_font[5]]) as usize;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = [base_font[rec], base_font[rec + 1], base_font[rec + 2], base_font[rec + 3]];
            let off = u32::from_be_bytes(base_font[rec + 8..rec + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(base_font[rec + 12..rec + 16].try_into().unwrap()) as usize;
            tables.push((tag, base_font[off..off + len].to_vec()));
        }
        tables.push((*b"sbix", sbix));
        build_sfnt(tables)
    };

    let two_strike_font = attach_sbix(build_sbix(&[(48, &png48), (160, &png160)]));
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), two_strike_font);
    let id = shaper.glyph_of('E').expect("outline-less sbix glyph recognized");
    assert!(shaper.is_color_glyph(id));
    let g2 = shaper.rasterize_color_glyph(id, 2);
    assert_eq!(g2.bitmap.size(), Size::new(48, 48));
    assert_eq!(g2.metrics.texture_scale, [2.0, 2.0]);
    assert_eq!(sample_rgba(&g2.bitmap, 24, 24), [220, 40, 40, 255]);

    // Font with ONLY a 160 ppem strike: scale 1 (target 24 ppem) downsamples to 24x24 cleanly.
    let huge_only_font = attach_sbix(build_sbix(&[(160, &png160)]));
    let shaper_huge = Shaper::new(GlyphFont::face(NonZeroU16::MIN), huge_only_font);
    let id_huge = shaper_huge.glyph_of('E').unwrap();
    let g1 = shaper_huge.rasterize_color_glyph(id_huge, 1);
    assert_eq!(g1.bitmap.size(), Size::new(24, 24));
    assert_eq!(g1.metrics.texture_scale, [1.0, 1.0]);
    assert_eq!(sample_rgba(&g1.bitmap, 12, 12), [40, 220, 40, 255]);
}

#[test]
fn cbdt_anisotropic_strike_preserves_independent_x_and_y_texture_scales() {
    use mln_style::bitmap::PremultipliedImage;
    use mln_style::size::Size;

    let make_png = |w: u32, h: u32, rgba: [u8; 4]| {
        crate::image::encode_png(&PremultipliedImage::from_vec(Size::new(w, h), rgba.repeat((w * h) as usize)))
    };

    // Builds an OpenType CBLC + CBDT (format 17: SmallGlyphMetrics + PNG) pair
    // for glyph 1 with one strike at `(ppem_x, ppem_y)`.
    let build_cbdt = |ppem_x: u8, ppem_y: u8, w: u8, h: u8, png: &[u8]| -> (Vec<u8>, Vec<u8>) {
        let mut cbdt = Vec::new();
        cbdt.extend_from_slice(&3u16.to_be_bytes());
        cbdt.extend_from_slice(&0u16.to_be_bytes());
        let glyph_offset = cbdt.len() as u32;
        cbdt.push(h);
        cbdt.push(w);
        cbdt.push(0); // bearingX
        cbdt.push(h); // bearingY
        cbdt.push(w); // advance
        cbdt.extend_from_slice(&(png.len() as u32).to_be_bytes());
        cbdt.extend_from_slice(png);
        let glyph_len = cbdt.len() as u32 - glyph_offset;

        let subtable_array_off = 8u32 + 48u32;
        let index_tables_size = 8u32 + 8u32 + 8u32;
        let mut cblc = Vec::new();
        cblc.extend_from_slice(&3u16.to_be_bytes());
        cblc.extend_from_slice(&0u16.to_be_bytes());
        cblc.extend_from_slice(&1u32.to_be_bytes());
        // BitmapSizeTable (48 bytes)
        cblc.extend_from_slice(&subtable_array_off.to_be_bytes());
        cblc.extend_from_slice(&index_tables_size.to_be_bytes());
        cblc.extend_from_slice(&1u32.to_be_bytes());
        cblc.extend_from_slice(&0u32.to_be_bytes());
        cblc.extend_from_slice(&[0u8; 12]);
        cblc.extend_from_slice(&[0u8; 12]);
        cblc.extend_from_slice(&1u16.to_be_bytes());
        cblc.extend_from_slice(&1u16.to_be_bytes());
        cblc.push(ppem_x);
        cblc.push(ppem_y);
        cblc.push(32);
        cblc.push(1);
        // IndexSubTableArray[0] (8 bytes)
        cblc.extend_from_slice(&1u16.to_be_bytes());
        cblc.extend_from_slice(&1u16.to_be_bytes());
        cblc.extend_from_slice(&8u32.to_be_bytes());
        // IndexSubTable1 (16 bytes)
        cblc.extend_from_slice(&1u16.to_be_bytes());
        cblc.extend_from_slice(&17u16.to_be_bytes());
        cblc.extend_from_slice(&glyph_offset.to_be_bytes());
        cblc.extend_from_slice(&0u32.to_be_bytes());
        cblc.extend_from_slice(&glyph_len.to_be_bytes());

        (cblc, cbdt)
    };

    let base_font = build_font(
        &[RectGlyph { advance: 500, rect: None }, RectGlyph { advance: 1000, rect: None }],
        &[(u16::from(b'E'), 1)],
        None,
        None,
    );
    let attach_cbdt = |cblc: Vec<u8>, cbdt: Vec<u8>| {
        let mut tables = Vec::new();
        let num_tables = u16::from_be_bytes([base_font[4], base_font[5]]) as usize;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = [base_font[rec], base_font[rec + 1], base_font[rec + 2], base_font[rec + 3]];
            let off = u32::from_be_bytes(base_font[rec + 8..rec + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(base_font[rec + 12..rec + 16].try_into().unwrap()) as usize;
            tables.push((tag, base_font[off..off + len].to_vec()));
        }
        tables.push((*b"CBLC", cblc));
        tables.push((*b"CBDT", cbdt));
        build_sfnt(tables)
    };

    // Native anisotropic strike: 48x24 pixels at ppem_x=48, ppem_y=24 -> logical 24x24.
    let png_aniso = make_png(48, 24, [30, 120, 240, 255]);
    let (cblc, cbdt) = build_cbdt(48, 24, 48, 24, &png_aniso);
    let shaper = Shaper::new(GlyphFont::face(NonZeroU16::MIN), attach_cbdt(cblc, cbdt));
    let id = shaper.glyph_of('E').expect("CBDT glyph recognized");
    let native = shaper.rasterize_color_glyph(id, 1);
    assert_eq!(native.bitmap.size(), Size::new(48, 24));
    assert_eq!(native.metrics.texture_scale, [2.0, 1.0]);
    assert_eq!(native.metrics.width, 24);
    assert_eq!(native.metrics.height, 24);

    // Oversized anisotropic strike: 160x80 at ppem_x=160, ppem_y=80, requested at scale 1 (24 ppem)
    // downsamples each axis to target ppem while preserving logical 24x24 dimensions.
    let png_huge = make_png(160, 80, [30, 120, 240, 255]);
    let (cblc_huge, cbdt_huge) = build_cbdt(160, 80, 160, 80, &png_huge);
    let shaper_huge = Shaper::new(GlyphFont::face(NonZeroU16::MIN), attach_cbdt(cblc_huge, cbdt_huge));
    let id_huge = shaper_huge.glyph_of('E').unwrap();
    let downsampled = shaper_huge.rasterize_color_glyph(id_huge, 1);
    assert_eq!(downsampled.bitmap.size(), Size::new(24, 24));
    assert_eq!(downsampled.metrics.texture_scale, [1.0, 1.0]);
    assert_eq!(downsampled.metrics.width, 24);
    assert_eq!(downsampled.metrics.height, 24);

    // Mixed CBDT strikes: a 24 ppem 8-bit grayscale mask strike (format 1) and
    // a 48 ppem 32-bit PNG strike (format 17). Requesting 1x (24 ppem) must
    // skip the unsupported mask strike and rasterize the 48 ppem PNG strike.
    let png48 = make_png(48, 48, [10, 220, 90, 255]);
    let mut mixed_cbdt = Vec::new();
    mixed_cbdt.extend_from_slice(&3u16.to_be_bytes());
    mixed_cbdt.extend_from_slice(&0u16.to_be_bytes());
    // Format 1 grayscale glyph (SmallGlyphMetrics 5 bytes + 24*24 mask bytes)
    let mask_off = mixed_cbdt.len() as u32;
    mixed_cbdt.extend_from_slice(&[24, 24, 0, 24, 24]);
    mixed_cbdt.extend(std::iter::repeat_n(255u8, 24 * 24));
    let mask_len = mixed_cbdt.len() as u32 - mask_off;
    // Format 17 PNG glyph
    let png_off = mixed_cbdt.len() as u32;
    mixed_cbdt.extend_from_slice(&[48, 48, 0, 48, 48]);
    mixed_cbdt.extend_from_slice(&(png48.len() as u32).to_be_bytes());
    mixed_cbdt.extend_from_slice(&png48);
    let png_len = mixed_cbdt.len() as u32 - png_off;

    let mut mixed_cblc = Vec::new();
    mixed_cblc.extend_from_slice(&3u16.to_be_bytes());
    mixed_cblc.extend_from_slice(&0u16.to_be_bytes());
    mixed_cblc.extend_from_slice(&2u32.to_be_bytes()); // 2 strikes
    let sub0_off = 8u32 + 2 * 48;
    let sub_size = 8u32 + 16;
    let sub1_off = sub0_off + sub_size;
    for (sub_off, ppem, bit_depth) in [(sub0_off, 24u8, 8u8), (sub1_off, 48u8, 32u8)] {
        mixed_cblc.extend_from_slice(&sub_off.to_be_bytes());
        mixed_cblc.extend_from_slice(&sub_size.to_be_bytes());
        mixed_cblc.extend_from_slice(&1u32.to_be_bytes());
        mixed_cblc.extend_from_slice(&0u32.to_be_bytes());
        mixed_cblc.extend_from_slice(&[0u8; 24]);
        mixed_cblc.extend_from_slice(&1u16.to_be_bytes());
        mixed_cblc.extend_from_slice(&1u16.to_be_bytes());
        mixed_cblc.push(ppem);
        mixed_cblc.push(ppem);
        mixed_cblc.push(bit_depth);
        mixed_cblc.push(1);
    }
    for (image_format, data_off, data_len) in [(1u16, mask_off, mask_len), (17u16, png_off, png_len)] {
        mixed_cblc.extend_from_slice(&1u16.to_be_bytes());
        mixed_cblc.extend_from_slice(&1u16.to_be_bytes());
        mixed_cblc.extend_from_slice(&8u32.to_be_bytes());
        mixed_cblc.extend_from_slice(&1u16.to_be_bytes());
        mixed_cblc.extend_from_slice(&image_format.to_be_bytes());
        mixed_cblc.extend_from_slice(&data_off.to_be_bytes());
        mixed_cblc.extend_from_slice(&0u32.to_be_bytes());
        mixed_cblc.extend_from_slice(&data_len.to_be_bytes());
    }
    let shaper_mixed = Shaper::new(GlyphFont::face(NonZeroU16::MIN), attach_cbdt(mixed_cblc, mixed_cbdt));
    let id_mixed = shaper_mixed.glyph_of('E').expect("mixed CBDT color glyph recognized");
    assert!(shaper_mixed.is_color_glyph(id_mixed));
    let at_1x = shaper_mixed.rasterize_color_glyph(id_mixed, 1);
    assert!(at_1x.metrics.is_color, "1x request must skip 24 ppem grayscale mask and decode 48 ppem PNG");
    assert_eq!(at_1x.bitmap.size(), Size::new(48, 48));
    assert_eq!(sample_rgba(&at_1x.bitmap, 24, 24), [10, 220, 90, 255]);
}
