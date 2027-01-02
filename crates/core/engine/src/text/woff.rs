// Decodes WOFF and WOFF2 font files to the SFNT (TrueType or OpenType) font
// they hold, before a face reads it. The wuff crate decodes both; WOFF's zlib streams inflate through flate2, which
// the rest of the workspace uses too.

use std::error::Error;

use flate2::{Decompress, FlushDecompress, Status};

use crate::text::glyph::FontData;

/// Why a WOFF or WOFF2 file didn't decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum WoffError {
    /// The WOFF file is malformed (its decoder gives no detail).
    #[error("invalid WOFF file")]
    InvalidWoff,
    /// The WOFF2 file is malformed (its decoder gives no detail).
    #[error("invalid WOFF2 file")]
    InvalidWoff2,
}

/// Whether `data` starts with the WOFF or WOFF2 signature.
#[cfg(test)]
#[must_use]
pub(crate) fn is_woff(data: &[u8]) -> bool {
    matches!(data.get(..4), Some(b"wOFF" | b"wOF2"))
}

/// Whether `data` starts with the WOFF2 signature (`wOF2`).
#[cfg(any(target_family = "wasm", test))]
#[must_use]
pub(crate) fn is_woff2(data: &[u8]) -> bool {
    data.get(..4) == Some(b"wOF2")
}

/// Location and validated uncompressed size of a WOFF2 file's single Brotli
/// payload stream.
#[cfg(any(target_family = "wasm", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Woff2BrotliStream {
    pub(crate) offset: usize,
    pub(crate) len: usize,
    pub(crate) uncompressed_size: usize,
}

/// `data` as an SFNT font: decoded when it is a WOFF or WOFF2 file, with the
/// same face, else `data` itself, uncopied and unchecked.
pub(crate) fn to_sfnt(data: FontData) -> Result<FontData, WoffError> {
    let decoded = match data.as_bytes().get(..4) {
        Some(b"wOFF") => decode_woff(data.as_bytes())?,
        // In split browser builds, WOFF2 decoding happens asynchronously before
        // opening `Shaper` (either via `DecompressionStream("brotli")` or the
        // lazy `split_brotli` chunk) so `split_shaper` never links Brotli.
        #[cfg(not(all(target_family = "wasm", mln_wasm_split)))]
        Some(b"wOF2") => decode_woff2(data.as_bytes())?,
        #[cfg(all(target_family = "wasm", mln_wasm_split))]
        Some(b"wOF2") => return Err(WoffError::InvalidWoff2),
        _ => return Ok(data),
    };
    Ok(FontData::from(decoded).with_face_index(data.face_index()).with_variations(data.variations().to_vec()))
}

/// Validates a WOFF2 container's header, table directory, and plausibility
/// bounds, returning the byte slice and expected uncompressed size of its
/// Brotli stream without linking or running the Rust Brotli decoder.
#[cfg(any(target_family = "wasm", test))]
pub(crate) fn inspect_woff2_brotli_stream(data: &[u8]) -> Result<Woff2BrotliStream, WoffError> {
    let mut found = None;
    let base = data.as_ptr() as usize;
    let end = base.saturating_add(data.len());
    let _ = wuff::decompress_woff2_with_custom_brotli(data, &mut |compressed, uncompressed_size| {
        let ptr = compressed.as_ptr() as usize;
        if ptr >= base && ptr.saturating_add(compressed.len()) <= end {
            found = Some(Woff2BrotliStream { offset: ptr - base, len: compressed.len(), uncompressed_size });
        }
        Err("probe only".into())
    });
    found.ok_or(WoffError::InvalidWoff2)
}

/// Reconstructs an SFNT font from a WOFF2 container and its already-decompressed
/// Brotli payload (for example from the browser's `DecompressionStream("brotli")`).
#[cfg(any(target_family = "wasm", test))]
pub(crate) fn reconstruct_woff2(data: &[u8], decompressed: Vec<u8>) -> Result<Vec<u8>, WoffError> {
    let mut payload = Some(decompressed);
    wuff::decompress_woff2_with_custom_brotli(data, &mut |_, expected_size| {
        let bytes = payload.take().ok_or("WOFF2 stream already consumed")?;
        if bytes.len() != expected_size {
            return Err("decompressed WOFF2 stream length mismatch".into());
        }
        Ok(bytes)
    })
    .map_err(|_| WoffError::InvalidWoff2)
}

/// Decodes a WOFF2 file. A collection decodes to a TrueType collection.
pub(crate) fn decode_woff2(data: &[u8]) -> Result<Vec<u8>, WoffError> {
    wuff::decompress_woff2(data).map_err(|_| WoffError::InvalidWoff2)
}

/// Decodes a WOFF file: its tables, uncompressed, behind an SFNT header and
/// table directory. The checksums and the metadata aren't checked.
pub(crate) fn decode_woff(data: &[u8]) -> Result<Vec<u8>, WoffError> {
    if !tables_are_disjoint(data) {
        return Err(WoffError::InvalidWoff);
    }
    wuff::decompress_woff1_with_custom_z(data, &mut inflate).map_err(|_| WoffError::InvalidWoff)
}

/// Whether the table directory of WOFF file `data` reads, with no two
/// tables' data overlapping. wuff checks that each table's data is in the
/// file but not this, and with it the decoded font is no larger than the
/// file's tables inflate to: tables sharing one zlib stream could otherwise
/// repeat it into a huge font.
fn tables_are_disjoint(data: &[u8]) -> bool {
    let read_u32 = |at: usize| Some(u64::from(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?)));
    let Some(&[high, low]) = data.get(12..14) else {
        return false;
    };
    let ranges: Option<Vec<(u64, u64)>> = (0..usize::from(u16::from_be_bytes([high, low])))
        .map(|i| {
            let entry = 44 + i * 20;
            let offset = read_u32(entry + 4)?;
            Some((offset, offset + read_u32(entry + 8)?))
        })
        .collect();
    let Some(mut ranges) = ranges else {
        return false;
    };
    ranges.sort_unstable();
    ranges.windows(2).all(|pair| pair[0].1 <= pair[1].0)
}

/// Deflate's largest ratio of output to input, from the zlib manual.
const MAX_DEFLATE_RATIO: usize = 1032;

/// Inflates a WOFF table's zlib stream, which must hold exactly `length`
/// bytes. A `length` beyond what the stream can inflate to fails before
/// anything is allocated, so a small file can't claim a huge font.
fn inflate(compressed: &[u8], length: usize) -> Result<Vec<u8>, Box<dyn Error>> {
    if length > compressed.len().saturating_mul(MAX_DEFLATE_RATIO) {
        return Err("table longer than its zlib stream can inflate to".into());
    }
    let mut table = Vec::new();
    table.try_reserve_exact(length)?;
    let mut inflater = Decompress::new(true);
    match inflater.decompress_vec(compressed, &mut table, FlushDecompress::Finish)? {
        Status::StreamEnd if table.len() == length => Ok(table),
        _ => Err("zlib stream not of the table's length".into()),
    }
}
