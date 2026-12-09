use mln_style::tile_id::CanonicalTileID;

use super::{read_job_id, write_job_header};
use crate::tile::OverscaledTileID;
use crate::worker::job::{JobId, SourceKey, TileKey};

/// Any job's id: any tile of any source, in any generation, or any
/// resource decode.
fn any_job_id() -> JobId {
    if kani::any() {
        let canonical = CanonicalTileID { z: kani::any(), x: kani::any(), y: kani::any() };
        let id = OverscaledTileID { overscaled_z: kani::any(), wrap: kani::any(), canonical };
        JobId::Tile { tile: TileKey { source: SourceKey(kani::any()), id }, generation: kani::any() }
    } else {
        JobId::Resource(kani::any())
    }
}

/// A frame's header reads back as the job's id, and the bytes after it as
/// the body.
#[kani::proof]
fn a_job_header_reads_back_before_the_body() {
    let id = any_job_id();
    let body: [u8; 2] = kani::any();
    let mut frame = Vec::with_capacity(40);
    write_job_header(&mut frame, &id);
    frame.extend_from_slice(&body);
    let Some((read, rest)) = read_job_id(&frame) else { unreachable!() };
    assert!(read == id && rest == body);
}

/// A header read from any bytes, up to the longest header and one more, is
/// an id and the bytes after it, or none.
#[kani::proof]
fn a_job_header_read_of_any_bytes_is_an_id_or_none() {
    let bytes: [u8; 30] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    if let Some((id, rest)) = read_job_id(&bytes[..len]) {
        let header = match id {
            JobId::Tile { .. } => 29,
            JobId::Resource(_) => 9,
        };
        assert!(rest.len() == len - header && rest.as_ptr() == bytes[header..].as_ptr());
    }
}
