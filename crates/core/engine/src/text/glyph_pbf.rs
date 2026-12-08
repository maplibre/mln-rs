#[cfg(not(target_family = "wasm"))]
use buffa::DecodeError;
#[cfg(not(target_family = "wasm"))]
use buffa::encoding::{Tag, WireType, skip_field};
#[cfg(not(target_family = "wasm"))]
use buffa::types::{borrow_bytes, decode_sint32, decode_uint32};
use mln_style::bitmap::AlphaImage;
use mln_style::size::Size;

use crate::text::glyph::{Glyph, GlyphID, GlyphRange};

/// Compact zero-`unsafe` protobuf wire reader shared by glyph PBF and MVT
/// decoding on `wasm32`, avoiding `buffa` and `fast_mvt`.
#[cfg(any(target_family = "wasm", test))]
pub(crate) mod pb {
    #[inline(never)]
    pub(crate) fn read_varint(buf: &mut &[u8]) -> Result<u64, ()> {
        let mut val = 0u64;
        let mut shift = 0u32;
        loop {
            let (&b, rest) = buf.split_first().ok_or(())?;
            *buf = rest;
            if shift == 63 && b > 1 {
                return Err(());
            }
            val |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(val);
            }
            shift += 7;
            if shift >= 64 {
                return Err(());
            }
        }
    }

    #[inline(never)]
    pub(crate) fn read_tag(buf: &mut &[u8]) -> Result<(u32, u8), ()> {
        let raw = u32::try_from(read_varint(buf)?).map_err(|_| ())?;
        let field = raw >> 3;
        if field == 0 {
            return Err(());
        }
        Ok((field, (raw & 7) as u8))
    }

    #[inline(never)]
    pub(crate) fn read_bytes<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8], ()> {
        let len = usize::try_from(read_varint(buf)?).map_err(|_| ())?;
        let (head, tail) = buf.split_at_checked(len).ok_or(())?;
        *buf = tail;
        Ok(head)
    }

    pub(crate) fn read_str<'a>(buf: &mut &'a [u8]) -> Result<&'a str, ()> {
        core::str::from_utf8(read_bytes(buf)?).map_err(|_| ())
    }

    #[inline(never)]
    pub(crate) fn read_fixed32(buf: &mut &[u8]) -> Result<[u8; 4], ()> {
        let (head, tail) = buf.split_at_checked(4).ok_or(())?;
        *buf = tail;
        head.try_into().map_err(|_| ())
    }

    #[inline(never)]
    pub(crate) fn read_fixed64(buf: &mut &[u8]) -> Result<[u8; 8], ()> {
        let (head, tail) = buf.split_at_checked(8).ok_or(())?;
        *buf = tail;
        head.try_into().map_err(|_| ())
    }

    pub(crate) fn zigzag32(v: u32) -> i32 {
        ((v >> 1) as i32) ^ -((v & 1) as i32)
    }

    pub(crate) fn zigzag64(v: u64) -> i64 {
        ((v >> 1) as i64) ^ -((v & 1) as i64)
    }

    #[inline(never)]
    pub(crate) fn skip_field(wire: u8, buf: &mut &[u8]) -> Result<(), ()> {
        skip_field_depth(wire, buf, 32)
    }

    fn skip_field_depth(wire: u8, buf: &mut &[u8], depth: u8) -> Result<(), ()> {
        match wire {
            0 => {
                read_varint(buf)?;
                Ok(())
            }
            1 => {
                read_fixed64(buf)?;
                Ok(())
            }
            2 => {
                read_bytes(buf)?;
                Ok(())
            }
            3 => {
                let next_depth = depth.checked_sub(1).ok_or(())?;
                loop {
                    let (_, inner_wire) = read_tag(buf)?;
                    if inner_wire == 4 {
                        return Ok(());
                    }
                    skip_field_depth(inner_wire, buf, next_depth)?;
                }
            }
            5 => {
                read_fixed32(buf)?;
                Ok(())
            }
            _ => Err(()),
        }
    }
}

/// Error decoding a glyph PBF stream on `wasm32`.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError;

#[cfg(target_family = "wasm")]
impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("glyph pbf error")
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for DecodeError {}

/// The valid glyphs of a glyph PBF within `glyph_range`. Fails on a
/// malformed protobuf (varints, truncated data).
#[cfg(not(target_family = "wasm"))]
pub fn parse_glyph_pbf(glyph_range: GlyphRange, data: &[u8]) -> Result<Vec<Glyph>, DecodeError> {
    let mut result = Vec::with_capacity(256);
    // glyphs { repeated fontstack stacks = 1; }
    for_each_field(data, |tag, buf| {
        if tag.field_number() != 1 || tag.wire_type() != WireType::LengthDelimited {
            return Ok(false);
        }
        // fontstack { repeated glyph glyphs = 3; }
        for_each_field(borrow_bytes(buf)?, |tag, buf| {
            if tag.field_number() != 3 || tag.wire_type() != WireType::LengthDelimited {
                return Ok(false);
            }
            result.extend(parse_glyph(glyph_range, borrow_bytes(buf)?)?);
            Ok(true)
        })?;
        Ok(true)
    })?;
    Ok(result)
}

#[cfg(target_family = "wasm")]
pub fn parse_glyph_pbf(glyph_range: GlyphRange, data: &[u8]) -> Result<Vec<Glyph>, DecodeError> {
    parse_glyph_pbf_compact(glyph_range, data).map_err(|()| DecodeError)
}

#[cfg(any(target_family = "wasm", test))]
fn parse_glyph_pbf_compact(glyph_range: GlyphRange, mut data: &[u8]) -> Result<Vec<Glyph>, ()> {
    let mut result = Vec::with_capacity(256);
    while !data.is_empty() {
        let (field, wire) = pb::read_tag(&mut data)?;
        if field == 1 && wire == 2 {
            let mut stack = pb::read_bytes(&mut data)?;
            while !stack.is_empty() {
                let (sf, sw) = pb::read_tag(&mut stack)?;
                if sf == 3 && sw == 2 {
                    if let Some(glyph) = parse_glyph_compact(glyph_range, pb::read_bytes(&mut stack)?)? {
                        result.push(glyph);
                    }
                } else {
                    pb::skip_field(sw, &mut stack)?;
                }
            }
        } else {
            pb::skip_field(wire, &mut data)?;
        }
    }
    Ok(result)
}

#[cfg(any(target_family = "wasm", test))]
fn parse_glyph_compact(glyph_range: GlyphRange, mut data: &[u8]) -> Result<Option<Glyph>, ()> {
    let mut glyph = Glyph::default();
    let mut glyph_data: &[u8] = &[];
    let mut id = None;
    let mut seen: u8 = 0;

    while !data.is_empty() {
        let (field, wire) = pb::read_tag(&mut data)?;
        match (field, wire) {
            (1, 0) => id = Some(pb::read_varint(&mut data)? as u32),
            (2, 2) => glyph_data = pb::read_bytes(&mut data)?,
            (3, 0) => {
                glyph.metrics.width = pb::read_varint(&mut data)? as u32;
                seen |= 1;
            }
            (4, 0) => {
                glyph.metrics.height = pb::read_varint(&mut data)? as u32;
                seen |= 2;
            }
            (5, 0) => {
                glyph.metrics.left = pb::zigzag32(pb::read_varint(&mut data)? as u32) as f32;
                seen |= 4;
            }
            (6, 0) => {
                glyph.metrics.top = pb::zigzag32(pb::read_varint(&mut data)? as u32) as f32;
                seen |= 8;
            }
            (7, 0) => {
                glyph.metrics.advance = pb::read_varint(&mut data)? as u32;
                seen |= 16;
            }
            _ => pb::skip_field(wire, &mut data)?,
        }
    }

    Ok(finish_glyph(glyph_range, glyph, glyph_data, id, seen == 31))
}

/// Reads the fields of the message in `data`: `read` reads the value of
/// the field `tag` from the buffer, or returns `false` to skip it.
#[cfg(not(target_family = "wasm"))]
fn for_each_field<'a>(
    mut data: &'a [u8],
    mut read: impl FnMut(Tag, &mut &'a [u8]) -> Result<bool, DecodeError>,
) -> Result<(), DecodeError> {
    while !data.is_empty() {
        let tag = Tag::decode(&mut data)?;
        if !read(tag, &mut data)? {
            skip_field(tag, &mut data)?;
        }
    }
    Ok(())
}

/// One `glyph` message: `None` for a glyph to discard.
#[cfg(not(target_family = "wasm"))]
fn parse_glyph(glyph_range: GlyphRange, data: &[u8]) -> Result<Option<Glyph>, DecodeError> {
    let mut glyph = Glyph::default();
    let mut glyph_data: &[u8] = &[];

    let mut id = None;
    let mut seen: u8 = 0;

    for_each_field(data, |tag, buf| {
        match (tag.field_number(), tag.wire_type()) {
            (1, WireType::Varint) => {
                id = Some(decode_uint32(buf)?);
            }
            (2, WireType::LengthDelimited) => {
                // bitmap
                glyph_data = borrow_bytes(buf)?;
            }
            (3, WireType::Varint) => {
                glyph.metrics.width = decode_uint32(buf)?;
                seen |= 1;
            }
            (4, WireType::Varint) => {
                glyph.metrics.height = decode_uint32(buf)?;
                seen |= 2;
            }
            (5, WireType::Varint) => {
                glyph.metrics.left = decode_sint32(buf)? as f32;
                seen |= 4;
            }
            (6, WireType::Varint) => {
                glyph.metrics.top = decode_sint32(buf)? as f32;
                seen |= 8;
            }
            (7, WireType::Varint) => {
                glyph.metrics.advance = decode_uint32(buf)?;
                seen |= 16;
            }
            _ => return Ok(false),
        }
        Ok(true)
    })?;

    Ok(finish_glyph(glyph_range, glyph, glyph_data, id, seen == 31))
}

fn finish_glyph(
    glyph_range: GlyphRange,
    mut glyph: Glyph,
    glyph_data: &[u8],
    id: Option<u32>,
    has_all_metrics: bool,
) -> Option<Glyph> {
    // Only treat this glyph as a correct glyph if it has all required
    // fields. It also needs to satisfy a few metrics conditions that
    // ensure that the glyph isn't bogus. All other glyphs are
    // malformed. We're also discarding all glyphs that are outside
    // the expected glyph range, including those whose ID is past the BMP.
    let code = id.and_then(|id| u16::try_from(id).ok())?;
    glyph.id = GlyphID::new(code);
    let m = &glyph.metrics;
    if !has_all_metrics
        || m.width >= 256
        || m.height >= 256
        || m.left < -128.0
        || m.left >= 128.0
        || m.top < -128.0
        || m.top >= 128.0
        || m.advance >= 256
        || !(glyph_range.first..=glyph_range.second).contains(&code)
    {
        return None;
    }

    // If the area of width/height is non-zero, we need to adjust the
    // expected size with the implicit border size, otherwise we
    // expect there to be no bitmap at all.
    if m.width != 0 && m.height != 0 {
        let border = u32::from(Glyph::BORDER_SIZE);
        let size = Size::new(m.width + 2 * border, m.height + 2 * border);
        let Ok(bitmap) = AlphaImage::from_slice(size, glyph_data) else {
            return None;
        };
        glyph.bitmap = bitmap;
    }

    Some(glyph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::glyph::GlyphFont;

    fn fixture(path: &str) -> Vec<u8> {
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("testdata").join(path);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn parsing_skips_invalid_glyphs() {
        // The fixture holds one valid glyph among invalid ones.
        let sdfs = parse_glyph_pbf(
            GlyphRange::new(0, 255, GlyphFont::FontPBF),
            &fixture("test/fixtures/resources/fake_glyphs-0-255.pbf"),
        )
        .unwrap();
        assert_eq!(sdfs.len(), 1);

        let sdf = &sdfs[0];
        assert_eq!(69, sdf.id.code);
        let mut expected = AlphaImage::new(Size::new(7, 7));
        expected.fill(b'x');
        assert_eq!(expected, sdf.bitmap);
        assert_eq!(1, sdf.metrics.width);
        assert_eq!(1, sdf.metrics.height);
        assert_eq!(20.0, sdf.metrics.left);
        assert_eq!(2.0, sdf.metrics.top);
        assert_eq!(8, sdf.metrics.advance);
    }

    #[test]
    fn compact_glyph_pbf_matches_buffa() {
        for path in ["test/fixtures/resources/fake_glyphs-0-255.pbf", "test/fixtures/resources/glyphs.pbf"] {
            let bytes = fixture(path);
            let range = GlyphRange::new(0, 255, GlyphFont::FontPBF);
            let expected = parse_glyph_pbf(range, &bytes).unwrap();
            let actual = parse_glyph_pbf_compact(range, &bytes).unwrap();
            assert_eq!(actual, expected);
            assert!(parse_glyph_pbf_compact(range, &bytes[..bytes.len() / 2]).is_err());
        }
        assert!(parse_glyph_pbf_compact(GlyphRange::new(0, 255, GlyphFont::FontPBF), &[0xff; 12]).is_err());
    }
}
