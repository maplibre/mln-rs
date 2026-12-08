use std::io::Write;

/// Compresses `raw` into a zlib stream (`windowBits = MAX_WBITS`) at
/// `Z_DEFAULT_COMPRESSION` (level 6), `memLevel` 8, `Z_DEFAULT_STRATEGY`.
///
/// The compressed bytes (and so their length) can differ from those of
/// another zlib implementation at the same settings.
pub fn compress(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    encoder.write_all(raw).map_err(|_| "failed to deflate".to_owned())?;
    encoder.finish().map_err(|_| "failed to deflate".to_owned())
}

/// Whether `v` is longer than two bytes and starts with a gzip or zlib header
/// (with one of the four usual zlib compression levels).
#[must_use]
pub(crate) fn is_compressed(v: &[u8]) -> bool {
    if v.len() > 2 {
        let (byte0, byte1) = (v[0], v[1]);
        if byte0 == 0x1f && byte1 == 0x8b {
            // gzip (rfc1952)
            return true;
        } else if byte0 == 0x78 {
            // zlib (rfc1950)
            return matches!(
                byte1,
                0x01 // 78 01 - No Compression/low
                | 0x5E // 78 5E - Fast Compression
                | 0x9C // 78 9C - Default Compression
                | 0xDA // 78 DA - Best Compression
            );
        }
    }
    false
}

/// Inflates a zlib or gzip stream (zlib's header auto-detection,
/// `MAX_WBITS + 32`). Bytes after the end of the stream are ignored, and a
/// stream that ends early is an error.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn decompress(raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        // gzip (rfc1952): one member; zlib checks the CRC-32 and size trailer.
        let mut decoder = flate2::bufread::GzDecoder::new(raw);
        let mut result = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut result).map_err(|e| e.to_string())?;
        return Ok(result);
    }

    let mut inflate = flate2::Decompress::new(true);
    let mut result = Vec::new();
    let mut out = [0u8; 16384];
    loop {
        let consumed = inflate.total_in() as usize;
        let before = inflate.total_out();
        let status = inflate
            .decompress(&raw[consumed.min(raw.len())..], &mut out, flate2::FlushDecompress::None)
            .map_err(|e| e.to_string())?;
        let produced = (inflate.total_out() - before) as usize;
        result.extend_from_slice(&out[..produced]);
        match status {
            flate2::Status::StreamEnd => return Ok(result),
            // zlib's inflate returns Z_BUF_ERROR when no progress is possible.
            flate2::Status::BufError => return Err("decompression error".to_owned()),
            flate2::Status::Ok => {
                if produced == 0 && inflate.total_in() as usize == consumed {
                    return Err("decompression error".to_owned());
                }
            }
        }
    }
}

/// Inflates a zlib or gzip stream on wasm32 with a compact pure-Rust
/// RFC-1950/1951/1952 decoder, avoiding both `zlib-rs`'s CRC tables and
/// `miniz_oxide` + `simd_adler32`.
#[cfg(target_family = "wasm")]
pub(crate) fn decompress(raw: &[u8]) -> Result<Vec<u8>, String> {
    decompress_compact(raw)
}

/// Inflates a zlib stream on wasm32, failing if the uncompressed output would
/// exceed `max_len` bytes.
#[cfg(any(target_family = "wasm", test))]
pub(crate) fn inflate_zlib_with_limit(raw: &[u8], max_len: usize) -> Result<Vec<u8>, ()> {
    inflate_zlib(raw, max_len)
}

#[cfg(any(target_family = "wasm", test))]
const fn make_crc32_nibble_table() -> [u32; 16] {
    let mut table = [0u32; 16];
    let mut i = 0;
    while i < 16 {
        let mut crc = i as u32;
        let mut b = 0;
        while b < 4 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            b += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

#[cfg(any(target_family = "wasm", test))]
fn crc32_ieee(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 16] = make_crc32_nibble_table();
    let mut crc = !0u32;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0x0f) as usize] ^ (crc >> 4);
        crc = TABLE[((crc ^ u32::from(byte >> 4)) & 0x0f) as usize] ^ (crc >> 4);
    }
    !crc
}

#[cfg(any(target_family = "wasm", test))]
fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut s1, mut s2) = (1u32, 0u32);
    for chunk in bytes.chunks(5552) {
        for &b in chunk {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= MOD;
        s2 %= MOD;
    }
    (s2 << 16) | s1
}

#[cfg(any(target_family = "wasm", test))]
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    bits: u32,
}

#[cfg(any(target_family = "wasm", test))]
impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, buf: 0, bits: 0 }
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, ()> {
        while self.bits < n {
            let &byte = self.data.get(self.pos).ok_or(())?;
            self.pos += 1;
            self.buf |= u32::from(byte) << self.bits;
            self.bits += 8;
        }
        let val = self.buf & ((1u32 << n) - 1);
        self.buf >>= n;
        self.bits -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop_bits = self.bits & 7;
        self.buf >>= drop_bits;
        self.bits -= drop_bits;
        self.pos -= (self.bits / 8) as usize;
        self.buf = 0;
        self.bits = 0;
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], ()> {
        let end = self.pos.checked_add(len).ok_or(())?;
        let slice = self.data.get(self.pos..end).ok_or(())?;
        self.pos = end;
        Ok(slice)
    }
}

#[cfg(any(target_family = "wasm", test))]
struct Huffman {
    counts: [u16; 16],
    symbols: [u16; 288],
}

#[cfg(any(target_family = "wasm", test))]
impl Huffman {
    fn from_lengths(lengths: &[u8]) -> Result<Self, ()> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            let slot = counts.get_mut(usize::from(len)).ok_or(())?;
            *slot += 1;
        }
        let mut left: i32 = 1;
        for &c in &counts[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(());
            }
        }
        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + counts[len];
        }
        let mut symbols = [0u16; 288];
        for (sym, &len) in lengths.iter().enumerate() {
            let len = usize::from(len);
            if len != 0 {
                let slot = usize::from(offsets[len]);
                offsets[len] += 1;
                *symbols.get_mut(slot).ok_or(())? = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    #[inline(never)]
    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, ()> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0usize);
        for &count in &self.counts[1..] {
            code |= br.read_bits(1)? as i32;
            let count_i = i32::from(count);
            if code - count_i < first {
                return self.symbols.get(index + (code - first) as usize).copied().ok_or(());
            }
            index += usize::from(count);
            first = (first + count_i) << 1;
            code <<= 1;
        }
        Err(())
    }
}

#[cfg(any(target_family = "wasm", test))]
fn inflate_raw_into(raw: &[u8], out: &mut Vec<u8>, max_out: usize) -> Result<usize, ()> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227,
        258,
    ];
    const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097,
        6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] =
        [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
    const CL_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

    let mut br = BitReader::new(raw);
    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        if btype == 0 {
            br.align_byte();
            let hdr = br.read_slice(4)?;
            let len = u16::from_le_bytes([hdr[0], hdr[1]]);
            let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
            if len != !nlen {
                return Err(());
            }
            let len = usize::from(len);
            if out.len().saturating_add(len) > max_out {
                return Err(());
            }
            out.extend_from_slice(br.read_slice(len)?);
        } else if btype == 1 || btype == 2 {
            let (lit_tree, dist_tree) = if btype == 1 {
                let mut lit_lens = [8u8; 288];
                lit_lens[144..256].fill(9);
                lit_lens[256..280].fill(7);
                (Huffman::from_lengths(&lit_lens)?, Huffman::from_lengths(&[5u8; 32])?)
            } else {
                let hlit = br.read_bits(5)? as usize + 257;
                let hdist = br.read_bits(5)? as usize + 1;
                let hclen = br.read_bits(4)? as usize + 4;
                if hlit > 286 || hdist > 30 {
                    return Err(());
                }
                let mut cl_lens = [0u8; 19];
                for &idx in &CL_ORDER[..hclen] {
                    cl_lens[idx] = br.read_bits(3)? as u8;
                }
                let cl_tree = Huffman::from_lengths(&cl_lens)?;
                let mut lens = [0u8; 286 + 30];
                let total = hlit + hdist;
                let mut i = 0;
                while i < total {
                    let sym = cl_tree.decode(&mut br)?;
                    let (val, repeat) = match sym {
                        0..=15 => (sym as u8, 1usize),
                        16 => {
                            let prev = i.checked_sub(1).and_then(|p| lens.get(p).copied()).ok_or(())?;
                            (prev, br.read_bits(2)? as usize + 3)
                        }
                        17 => (0, br.read_bits(3)? as usize + 3),
                        18 => (0, br.read_bits(7)? as usize + 11),
                        _ => return Err(()),
                    };
                    if i + repeat > total {
                        return Err(());
                    }
                    lens[i..i + repeat].fill(val);
                    i += repeat;
                }
                if lens[256] == 0 {
                    return Err(());
                }
                (Huffman::from_lengths(&lens[..hlit])?, Huffman::from_lengths(&lens[hlit..total])?)
            };

            loop {
                let sym = lit_tree.decode(&mut br)?;
                match sym.cmp(&256) {
                    std::cmp::Ordering::Less => {
                        if out.len() >= max_out {
                            return Err(());
                        }
                        out.push(sym as u8);
                    }
                    std::cmp::Ordering::Equal => break,
                    std::cmp::Ordering::Greater => {
                        let li = usize::from(sym - 257);
                        let &base = LEN_BASE.get(li).ok_or(())?;
                        let &extra = LEN_EXTRA.get(li).ok_or(())?;
                        let length = usize::from(base) + br.read_bits(u32::from(extra))? as usize;
                        let di = usize::from(dist_tree.decode(&mut br)?);
                        let &dbase = DIST_BASE.get(di).ok_or(())?;
                        let &dextra = DIST_EXTRA.get(di).ok_or(())?;
                        let dist = usize::from(dbase) + br.read_bits(u32::from(dextra))? as usize;
                        if dist == 0 || out.len().saturating_add(length) > max_out {
                            return Err(());
                        }
                        let start = out.len().checked_sub(dist).ok_or(())?;
                        out.reserve(length);
                        for j in 0..length {
                            let &b = out.get(start + j).ok_or(())?;
                            out.push(b);
                        }
                    }
                }
            }
        } else {
            return Err(());
        }
        if bfinal != 0 {
            br.align_byte();
            return Ok(br.pos);
        }
    }
}

#[cfg(any(target_family = "wasm", test))]
fn inflate_zlib(raw: &[u8], max_len: usize) -> Result<Vec<u8>, ()> {
    if raw.len() < 6 {
        return Err(());
    }
    let (cmf, flg) = (raw[0], raw[1]);
    if (cmf & 0x0f) != 8 || (cmf >> 4) > 7 || (flg & 0x20) != 0 || (u16::from(cmf) * 256 + u16::from(flg)) % 31 != 0 {
        return Err(());
    }
    let mut out = Vec::new();
    let consumed = inflate_raw_into(&raw[2..], &mut out, max_len)?;
    let trailer = raw.get(2 + consumed..2 + consumed + 4).ok_or(())?;
    let expected = u32::from_be_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    if adler32(&out) != expected {
        return Err(());
    }
    Ok(out)
}

#[cfg(any(target_family = "wasm", test))]
fn decompress_compact(raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut out = Vec::new();
        let mut pos = 0usize;
        while raw.get(pos..pos + 2) == Some(&[0x1f, 0x8b]) {
            if raw.len() < pos + 18 || raw[pos + 2] != 8 {
                return Err(crate::eng_msg!("invalid gzip header"));
            }
            let flg = raw[pos + 3];
            if flg & 0xe0 != 0 {
                return Err(crate::eng_msg!("invalid gzip flags"));
            }
            pos += 10;
            if flg & 0x04 != 0 {
                let xlen = u16::from_le_bytes(
                    raw.get(pos..pos + 2)
                        .and_then(|s| s.try_into().ok())
                        .ok_or_else(|| crate::eng_msg!("invalid gzip header"))?,
                );
                pos = pos.checked_add(2 + usize::from(xlen)).ok_or_else(|| crate::eng_msg!("invalid gzip header"))?;
            }
            for flag in [0x08u8, 0x10u8] {
                if flg & flag != 0 {
                    let nul = raw
                        .get(pos..)
                        .and_then(|s| s.iter().position(|&b| b == 0))
                        .ok_or_else(|| crate::eng_msg!("invalid gzip header"))?;
                    pos += nul + 1;
                }
            }
            if flg & 0x02 != 0 {
                pos += 2;
            }
            if pos + 8 > raw.len() {
                return Err(crate::eng_msg!("invalid gzip header"));
            }
            let member_start = out.len();
            let consumed = inflate_raw_into(&raw[pos..], &mut out, usize::MAX)
                .map_err(|()| crate::eng_msg!("decompression error"))?;
            let trailer =
                raw.get(pos + consumed..pos + consumed + 8).ok_or_else(|| crate::eng_msg!("truncated gzip trailer"))?;
            let expected_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
            let expected_len = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
            let member = &out[member_start..];
            if crc32_ieee(member) != expected_crc || (member.len() as u32) != expected_len {
                return Err(crate::eng_msg!("corrupt gzip stream"));
            }
            pos += consumed + 8;
        }
        return Ok(out);
    }

    inflate_zlib(raw, usize::MAX).map_err(|()| crate::eng_msg!("decompression error"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gzip of `raw()` (Python's gzip module, level 6, mtime 0).
    const GZIP: [u8; 56] = [
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xed, 0xc5, 0xc1, 0x11, 0x00, 0x30, 0x04, 0x00,
        0x30, 0xb4, 0xec, 0x3f, 0xb2, 0x39, 0xdc, 0x25, 0x9f, 0x44, 0xd6, 0xfb, 0x3d, 0x21, 0x49, 0x92, 0x24, 0x49,
        0x92, 0x24, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24, 0x49, 0xd2, 0xe5, 0x16, 0xe9, 0x1c, 0xb5, 0x68, 0x10, 0x27,
        0x00, 0x00,
    ];

    fn raw() -> Vec<u8> {
        (0..10_000u32).map(|i| (i % 7) as u8).collect()
    }

    #[test]
    fn zlib_data_decompresses_to_what_was_compressed() {
        let raw = raw();
        let compressed = compress(&raw).unwrap();
        // zlib header for the default compression level.
        assert_eq!(&compressed[..2], &[0x78, 0x9C]);
        assert!(compressed.len() < raw.len());
        assert_eq!(decompress(&compressed).unwrap(), raw);
        assert!(decompress(&compressed[..compressed.len() / 2]).is_err());
        let mut trailing = compressed;
        trailing.extend_from_slice(b"garbage");
        assert_eq!(decompress(&trailing).unwrap(), raw);
        assert!(decompress(&[]).is_err());
        assert!(decompress(b"not compressed").is_err());
        assert_eq!(decompress(&compress(&[]).unwrap()).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn gzip_data_is_told_by_its_magic_bytes() {
        // gzip is detected by its magic bytes.
        assert_eq!(decompress(&GZIP).unwrap(), raw());
        assert!(decompress(&GZIP[..GZIP.len() - 4]).is_err());
    }

    #[test]
    fn compact_inflater_matches_zlib_and_gzip() {
        let raw = raw();
        let compressed = compress(&raw).unwrap();
        assert_eq!(decompress_compact(&compressed).unwrap(), raw);
        assert!(decompress_compact(&compressed[..compressed.len() / 2]).is_err());
        let mut trailing = compressed.clone();
        trailing.extend_from_slice(b"garbage");
        assert_eq!(decompress_compact(&trailing).unwrap(), raw);
        assert!(decompress_compact(&[]).is_err());
        assert!(decompress_compact(b"not compressed").is_err());
        assert_eq!(decompress_compact(&compress(&[]).unwrap()).unwrap(), Vec::<u8>::new());
        assert_eq!(decompress_compact(&GZIP).unwrap(), raw);
        assert!(decompress_compact(&GZIP[..GZIP.len() - 4]).is_err());
        let mut bad_crc = GZIP;
        bad_crc[GZIP.len() - 8] ^= 0xff;
        assert!(decompress_compact(&bad_crc).is_err());
        let mut bad_adler = compressed.clone();
        *bad_adler.last_mut().unwrap() ^= 0xff;
        assert!(decompress_compact(&bad_adler).is_err());

        // Limit enforcement (used by WOFF table decompression).
        assert_eq!(inflate_zlib_with_limit(&compressed, raw.len()).unwrap(), raw);
        assert!(inflate_zlib_with_limit(&compressed, raw.len() - 1).is_err());

        // Stored blocks (level 0), fixed Huffman (short input), dynamic Huffman (large varied input).
        let varied: Vec<u8> =
            (0..40_000u32).map(|i| ((i.wrapping_mul(2_654_435_761) >> 24) as u8) ^ ((i % 29) as u8)).collect();
        for payload in [&b""[..], &b"hello fixed huffman world!"[..], &raw[..], &varied[..]] {
            for level in [0u32, 1, 6, 9] {
                let mut zenc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(level));
                zenc.write_all(payload).unwrap();
                let zbytes = zenc.finish().unwrap();
                assert_eq!(decompress_compact(&zbytes).unwrap(), payload);
                assert_eq!(decompress(&zbytes).unwrap(), payload);

                let mut genc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(level));
                genc.write_all(payload).unwrap();
                let gbytes = genc.finish().unwrap();
                assert_eq!(decompress_compact(&gbytes).unwrap(), payload);
                assert_eq!(decompress(&gbytes).unwrap(), payload);
            }
        }

        // Gzip with FEXTRA + FNAME + FCOMMENT + FHCRC and multi-member gzip.
        let mut g1 = flate2::GzBuilder::new()
            .filename("tile.pbf")
            .comment("maplibre")
            .extra(b"XY".to_vec())
            .write(Vec::new(), flate2::Compression::default());
        g1.write_all(b"member-one-").unwrap();
        let mut multi = g1.finish().unwrap();
        let mut g2 = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        g2.write_all(b"member-two!").unwrap();
        multi.extend_from_slice(&g2.finish().unwrap());
        assert_eq!(decompress_compact(&multi).unwrap(), b"member-one-member-two!");
    }
}
