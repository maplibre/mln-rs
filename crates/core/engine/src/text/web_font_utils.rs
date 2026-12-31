//! Pure-Rust helpers for the browser's tiered font-face shaper:
//!
//! 1. [`run_needs_harfrust`]: decides whether a text run can stay on the
//!    zero-Wasm browser `FontFace` + `OffscreenCanvas` fast path (or the
//!    color-only `mln_web_shaper_color` module) or must upgrade to full
//!    HarfRust OpenType shaping (`mln_web_shaper`).
//! 2. [`build_sentinel_ttf`]: builds a ~360-byte OpenType-valid sentinel font
//!    whose `cmap` Format 13 maps every non-NUL Unicode scalar to an empty
//!    32-em-wide glyph, allowing Canvas `measureText` to detect missing glyphs
//!    in a loaded `FontFace` with zero OS font fallback leakage.

use crate::text::ShapeDirection;

/// Logical advance (in `em` units) of glyph 1 in [`build_sentinel_ttf`].
/// At 48 px/em this measures as `1536 px`, far above any normal glyph.
pub(crate) const SENTINEL_ADVANCE_EM: f64 = 32.0;

/// Whether shaping `text` in `direction` and `language` (on a font with or
/// without a `GSUB` table) requires full HarfRust OpenType shaping.
#[must_use]
pub(crate) fn run_needs_harfrust(
    text: &[char],
    direction: ShapeDirection,
    language: Option<&str>,
    has_gsub: bool,
) -> bool {
    if direction != ShapeDirection::LeftToRight {
        return true;
    }
    if has_gsub && language.is_some_and(|tag| !tag.is_empty()) {
        return true;
    }
    text.iter().any(|&c| char_needs_harfrust(c))
}

fn char_needs_harfrust(c: char) -> bool {
    if crate::text::shaper::is_nonspacing_mark(c)
        || mln_style::i18n::extends_previous(c)
        || mln_style::i18n::is_variation_selector(c)
    {
        return true;
    }
    match c {
        // Format controls, joiners, soft hyphen, bidi overrides/isolates.
        '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' => true,
        // Simple LTR scripts that shape 1-char-to-1-glyph without GSUB
        // reordering: Latin, Greek, Cyrillic, general punctuation/symbols,
        // CJK, Kana, Hangul Syllables, Private Use icons, half/fullwidth.
        '\u{0000}'..='\u{02FF}'
        | '\u{0370}'..='\u{052F}'
        | '\u{1E00}'..='\u{27BF}'
        | '\u{2E80}'..='\u{9FFF}'
        | '\u{AC00}'..='\u{D7AF}'
        | '\u{E000}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FFEF}'
        | '\u{20000}'..='\u{3FFFF}' => false,
        // Everything else (Arabic, Hebrew, Indic, Thai, Lao, Tibetan, Khmer,
        // Myanmar, Hangul Jamo, Emoji, etc.) uses HarfRust.
        _ => true,
    }
}

/// Precomputed 580-byte OTS-valid TrueType font (`unitsPerEm = 1000`) whose
/// `cmap` Format 13 maps `U+0001..=U+10FFFF` to glyph 1 (empty outline,
/// advance width `32000` font units = `32.0 em`). Verified against
/// `build_sentinel_ttf()` in unit tests.
#[cfg_attr(not(any(target_family = "wasm", test)), expect(dead_code))]
pub(crate) const SENTINEL_TTF: &[u8] = &[
    0x00, 0x01, 0x00, 0x00, 0x00, 0x0A, 0x00, 0x80, 0x00, 0x03, 0x00, 0x20, 0x4F, 0x53, 0x2F, 0x32, 0x08, 0x5A, 0x06,
    0x84, 0x00, 0x00, 0x00, 0xAC, 0x00, 0x00, 0x00, 0x60, 0x63, 0x6D, 0x61, 0x70, 0x00, 0x21, 0x00, 0x56, 0x00, 0x00,
    0x01, 0x0C, 0x00, 0x00, 0x00, 0x30, 0x67, 0x6C, 0x79, 0x66, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x3C, 0x00,
    0x00, 0x00, 0x04, 0x68, 0x65, 0x61, 0x64, 0x5F, 0x82, 0x41, 0x49, 0x00, 0x00, 0x01, 0x40, 0x00, 0x00, 0x00, 0x36,
    0x68, 0x68, 0x65, 0x61, 0x03, 0x22, 0x7C, 0x3B, 0x00, 0x00, 0x01, 0x78, 0x00, 0x00, 0x00, 0x24, 0x68, 0x6D, 0x74,
    0x78, 0x7E, 0xF4, 0x00, 0x00, 0x00, 0x00, 0x01, 0x9C, 0x00, 0x00, 0x00, 0x08, 0x6C, 0x6F, 0x63, 0x61, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0xA4, 0x00, 0x00, 0x00, 0x06, 0x6D, 0x61, 0x78, 0x70, 0x00, 0x03, 0x00, 0x00, 0x00,
    0x00, 0x01, 0xAC, 0x00, 0x00, 0x00, 0x20, 0x6E, 0x61, 0x6D, 0x65, 0x03, 0xB2, 0x14, 0x3A, 0x00, 0x00, 0x01, 0xCC,
    0x00, 0x00, 0x00, 0x58, 0x70, 0x6F, 0x73, 0x74, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x02, 0x24, 0x00, 0x00, 0x00,
    0x20, 0x00, 0x04, 0x01, 0xF4, 0x01, 0x90, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x20, 0xFF, 0xFF, 0x03, 0x20, 0xFF, 0x38, 0x00, 0x00, 0x03,
    0x20, 0x00, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xF4, 0x02, 0xBC, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x14, 0x00, 0x03, 0x00, 0x0A, 0x00,
    0x00, 0x00, 0x14, 0x00, 0x0D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x10, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x00, 0x01, 0x00, 0x00, 0xCA, 0x00, 0xEB, 0xDF, 0x5F, 0x0F, 0x3C, 0xF5, 0x00, 0x0B, 0x03, 0xE8, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x64, 0x00, 0x64, 0x00, 0x00, 0x00, 0x08, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x03, 0x20, 0xFF, 0x38, 0x00, 0x00, 0x7D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x01, 0xF4, 0x00, 0x00, 0x7D, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x36, 0x00, 0x03, 0x00, 0x01, 0x04, 0x09, 0x00, 0x01, 0x00,
    0x14, 0x00, 0x00, 0x00, 0x03, 0x00, 0x01, 0x04, 0x09, 0x00, 0x02, 0x00, 0x0E, 0x00, 0x14, 0x00, 0x03, 0x00, 0x01,
    0x04, 0x09, 0x00, 0x04, 0x00, 0x14, 0x00, 0x00, 0x00, 0x03, 0x00, 0x01, 0x04, 0x09, 0x00, 0x06, 0x00, 0x14, 0x00,
    0x00, 0x00, 0x6D, 0x00, 0x6C, 0x00, 0x6E, 0x00, 0x6D, 0x00, 0x69, 0x00, 0x73, 0x00, 0x73, 0x00, 0x69, 0x00, 0x6E,
    0x00, 0x67, 0x00, 0x52, 0x00, 0x65, 0x00, 0x67, 0x00, 0x75, 0x00, 0x6C, 0x00, 0x61, 0x00, 0x72, 0x00, 0x03, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

#[cfg(test)]
fn sfnt_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let (chunks, rem) = data.as_chunks::<4>();
    for &chunk in chunks {
        sum = sum.wrapping_add(u32::from_be_bytes(chunk));
    }
    if !rem.is_empty() {
        let mut last = [0u8; 4];
        last[..rem.len()].copy_from_slice(rem);
        sum = sum.wrapping_add(u32::from_be_bytes(last));
    }
    sum
}

#[cfg(test)]
#[must_use]
fn build_sentinel_ttf() -> Vec<u8> {
    // 1. OS/2 (version 4, 96 bytes)
    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&4u16.to_be_bytes()); // version
    os2[2..4].copy_from_slice(&500i16.to_be_bytes()); // xAvgCharWidth
    os2[4..6].copy_from_slice(&400u16.to_be_bytes()); // usWeightClass
    os2[6..8].copy_from_slice(&5u16.to_be_bytes()); // usWidthClass
    os2[62..64].copy_from_slice(&0x0040u16.to_be_bytes()); // fsSelection = REGULAR
    os2[64..66].copy_from_slice(&0x0020u16.to_be_bytes()); // usFirstCharIndex
    os2[66..68].copy_from_slice(&0xFFFFu16.to_be_bytes()); // usLastCharIndex
    os2[68..70].copy_from_slice(&800i16.to_be_bytes()); // sTypoAscender
    os2[70..72].copy_from_slice(&(-200i16).to_be_bytes()); // sTypoDescender
    os2[74..76].copy_from_slice(&800u16.to_be_bytes()); // usWinAscent
    os2[76..78].copy_from_slice(&200u16.to_be_bytes()); // usWinDescent
    os2[86..88].copy_from_slice(&500i16.to_be_bytes()); // sxHeight
    os2[88..90].copy_from_slice(&700i16.to_be_bytes()); // sCapHeight

    // 2. cmap (2 records: (0, 4) and (3, 10) -> Format 13 subtable)
    let mut cmap = Vec::with_capacity(48);
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&2u16.to_be_bytes()); // numTables
    // Record 0: Unicode full repertoire (0, 4) -> offset 20
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&4u16.to_be_bytes());
    cmap.extend_from_slice(&20u32.to_be_bytes());
    // Record 1: Windows Unicode full repertoire (3, 10) -> offset 20
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&10u16.to_be_bytes());
    cmap.extend_from_slice(&20u32.to_be_bytes());
    // Format 13 subtable (28 bytes)
    cmap.extend_from_slice(&13u16.to_be_bytes()); // format
    cmap.extend_from_slice(&0u16.to_be_bytes()); // reserved
    cmap.extend_from_slice(&28u32.to_be_bytes()); // length
    cmap.extend_from_slice(&0u32.to_be_bytes()); // language
    cmap.extend_from_slice(&1u32.to_be_bytes()); // numGroups
    cmap.extend_from_slice(&1u32.to_be_bytes()); // startCharCode
    cmap.extend_from_slice(&0x0010_FFFFu32.to_be_bytes()); // endCharCode
    cmap.extend_from_slice(&1u32.to_be_bytes()); // glyphID

    // 3. glyf (4 zero bytes; both glyphs are empty)
    let glyf = vec![0u8; 4];

    // 4. head (54 bytes)
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // version 1.0
    head[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // fontRevision 1.0
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    head[16..18].copy_from_slice(&0x000Bu16.to_be_bytes()); // flags
    head[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
    head[40..42].copy_from_slice(&100i16.to_be_bytes()); // xMax
    head[42..44].copy_from_slice(&100i16.to_be_bytes()); // yMax
    head[46..48].copy_from_slice(&8u16.to_be_bytes()); // lowestRecPPEM
    head[48..50].copy_from_slice(&2i16.to_be_bytes()); // fontDirectionHint

    // 5. hhea (36 bytes)
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // version 1.0
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes()); // ascender
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
    hhea[10..12].copy_from_slice(&32000u16.to_be_bytes()); // advanceWidthMax
    hhea[18..20].copy_from_slice(&1i16.to_be_bytes()); // caretSlopeRise
    hhea[34..36].copy_from_slice(&2u16.to_be_bytes()); // numberOfHMetrics

    // 6. hmtx (2 glyphs: .notdef = 500, sentinel = 32000)
    let mut hmtx = Vec::with_capacity(8);
    hmtx.extend_from_slice(&500u16.to_be_bytes());
    hmtx.extend_from_slice(&0i16.to_be_bytes());
    hmtx.extend_from_slice(&32000u16.to_be_bytes());
    hmtx.extend_from_slice(&0i16.to_be_bytes());

    // 7. loca (short format: 3 u16 offsets = [0, 0, 0])
    let loca = vec![0u8; 6];

    // 8. maxp (version 1.0, 32 bytes, numGlyphs = 2)
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&2u16.to_be_bytes());

    // 9. name (format 0 with minimal Windows English records)
    let name_str = b"\0m\0l\0n\0m\0i\0s\0s\0i\0n\0g"; // "mlnmissing" UTF-16BE (20 bytes)
    let sub_str = b"\0R\0e\0g\0u\0l\0a\0r"; // "Regular" UTF-16BE (14 bytes)
    let records: [(u16, u16, u16); 4] = [
        (1, name_str.len() as u16, 0),
        (2, sub_str.len() as u16, name_str.len() as u16),
        (4, name_str.len() as u16, 0),
        (6, name_str.len() as u16, 0),
    ];
    let string_offset = 6 + records.len() * 12;
    let mut name = Vec::with_capacity(string_offset + name_str.len() + sub_str.len());
    name.extend_from_slice(&0u16.to_be_bytes()); // format
    name.extend_from_slice(&(records.len() as u16).to_be_bytes()); // count
    name.extend_from_slice(&(string_offset as u16).to_be_bytes()); // stringOffset
    for (name_id, len, off) in records {
        name.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
        name.extend_from_slice(&1u16.to_be_bytes()); // encodingID = Unicode BMP
        name.extend_from_slice(&0x0409u16.to_be_bytes()); // languageID = en-US
        name.extend_from_slice(&name_id.to_be_bytes());
        name.extend_from_slice(&len.to_be_bytes());
        name.extend_from_slice(&off.to_be_bytes());
    }
    name.extend_from_slice(name_str);
    name.extend_from_slice(sub_str);

    // 10. post (version 3.0, 32 bytes)
    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    // Assemble tables in ascending ASCII tag order.
    let tables: [([u8; 4], Vec<u8>); 10] = [
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
        (*b"name", name),
        (*b"post", post),
    ];

    let num_tables = tables.len() as u16;
    let entry_selector = 15 - num_tables.leading_zeros() as u16;
    let search_range = (1u16 << entry_selector) << 4;
    let range_shift = (num_tables << 4) - search_range;

    let mut out = Vec::with_capacity(512);
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // sfntVersion = TrueType
    out.extend_from_slice(&num_tables.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let dir_start = out.len();
    out.resize(dir_start + tables.len() * 16, 0);

    let mut head_offset = 0usize;
    for (i, (tag, body)) in tables.iter().enumerate() {
        let offset = out.len();
        if tag == b"head" {
            head_offset = offset;
        }
        let checksum = sfnt_checksum(body);
        let entry = &mut out[dir_start + i * 16..dir_start + (i + 1) * 16];
        entry[0..4].copy_from_slice(tag);
        entry[4..8].copy_from_slice(&checksum.to_be_bytes());
        entry[8..12].copy_from_slice(&(offset as u32).to_be_bytes());
        entry[12..16].copy_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(body);
        let pad = (4 - (out.len() % 4)) % 4;
        out.resize(out.len() + pad, 0);
    }

    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(sfnt_checksum(&out));
    out[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_ltr_runs_stay_off_harfrust_while_complex_runs_upgrade() {
        let to_chars = |s: &str| s.chars().collect::<Vec<_>>();
        // Simple English, French, German, Vietnamese precomposed, Greek, Russian, CJK, Hangul
        for s in ["New York", "München", "Château", "Hà Nội", "Αθήνα", "Москва", "東京都", "서울특별시", "123-45"]
        {
            assert!(
                !run_needs_harfrust(&to_chars(s), ShapeDirection::LeftToRight, None, true),
                "{s:?} should stay on fast path"
            );
        }
        // Language tag with GSUB upgrades (e.g. Serbian locl or zh-Hant)
        assert!(run_needs_harfrust(&to_chars("Москва"), ShapeDirection::LeftToRight, Some("sr"), true));
        assert!(!run_needs_harfrust(&to_chars("Москва"), ShapeDirection::LeftToRight, Some("sr"), false));
        // RTL and vertical always upgrade
        assert!(run_needs_harfrust(&to_chars("abc"), ShapeDirection::RightToLeft, None, false));
        assert!(run_needs_harfrust(&to_chars("東京"), ShapeDirection::TopToBottom, None, false));
        // Complex scripts and combining marks always upgrade
        for s in ["مرحبا", "שלום", "हिन्दी", "ខ្មែរ", "กรุงเทพ", "e\u{0301}", "a\u{200D}b", "😀"]
        {
            assert!(
                run_needs_harfrust(&to_chars(s), ShapeDirection::LeftToRight, None, false),
                "{s:?} should trigger HarfRust upgrade"
            );
        }
    }

    #[cfg(feature = "font-face-outline")]
    #[test]
    fn sentinel_ttf_parses_and_maps_all_unicode_to_wide_glyph() {
        use skrifa::{Font, GlyphId};

        assert_eq!(SENTINEL_TTF, build_sentinel_ttf().as_slice());
        let font = Font::new(SENTINEL_TTF.to_vec(), 0).expect("sentinel TTF must parse");
        assert!(font.charmap().has_unicode());
        for c in ['A', ' ', 'é', '東', 'ខ', '\u{1F600}'] {
            assert_eq!(font.charmap().map_unicode(c), Some(GlyphId::new(1)), "U+{:04X}", u32::from(c));
        }
        let adv = font.glyph_metrics().scaled_f32(24.0).h_advance(GlyphId::new(1));
        assert!((adv - (SENTINEL_ADVANCE_EM as f32 * 24.0)).abs() < 0.01, "got {adv}");
    }
}
