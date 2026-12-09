use super::{Frame, frame_at, layer_name, read_varint_u32, rebase_triangles};

/// Where stored vertex `i` of a feature whose rings are `rings` lands once
/// decoded: as far past its ring's first decoded vertex as past its first
/// stored one. `None` past the last ring.
fn decoded_place(rings: &[(u32, u32)], i: u64) -> Option<u64> {
    let (mut stored, mut decoded) = (0u64, 0u64);
    let mut k = 0;
    while k < rings.len() {
        let (stored_len, decoded_len) = rings[k];
        if i < stored + u64::from(stored_len) {
            return Some(decoded + (i - stored));
        }
        stored += u64::from(stored_len);
        decoded += u64::from(decoded_len);
        k += 1;
    }
    None
}

/// Rebasing takes every corner to its vertex's place among the feature's
/// decoded vertices, and keeps what `out` held. It fails, appending
/// nothing, for a corner outside the feature's vertices, and for rings
/// whose counts pass `u32` or that decode shorter than they are stored. For
/// two corners and three rings, any of them empty, which stand for fewer.
#[kani::proof]
#[kani::unwind(5)]
fn rebased_corners_are_their_vertices_decoded_places() {
    let rings: [(u32, u32); 3] = kani::any();
    let rings = &rings[..];
    let corners: [u32; 2] = kani::any();
    let corners = &corners[..];
    let first_vertex: u32 = kani::any();

    let mut out = vec![7];
    let ok = rebase_triangles(corners, first_vertex, rings, &mut Vec::new(), &mut out);

    let (mut stored, mut decoded, mut well_formed) = (0u64, 0u64, true);
    let mut k = 0;
    while k < rings.len() {
        well_formed &= rings[k].1 >= rings[k].0;
        stored += u64::from(rings[k].0);
        decoded += u64::from(rings[k].1);
        k += 1;
    }
    well_formed &= decoded <= u64::from(u32::MAX);
    let mut inside = true;
    let mut j = 0;
    while j < corners.len() {
        inside &= corners[j] >= first_vertex && u64::from(corners[j] - first_vertex) < stored;
        j += 1;
    }
    assert!(ok == (well_formed && inside));
    assert!(out[0] == 7);
    if ok {
        assert!(out.len() == 1 + corners.len());
        let mut j = 0;
        while j < corners.len() {
            let place = decoded_place(rings, u64::from(corners[j] - first_vertex));
            assert!(place == Some(u64::from(out[1 + j])));
            j += 1;
        }
    } else {
        assert!(out.len() == 1);
    }
}

/// Reading a `u32` varint from any bytes gives the number that its first one
/// to five bytes encode, the last of them without the continuation bit, or
/// nothing when those bytes end without one or encode a number past
/// `u32::MAX`.
#[kani::proof]
#[kani::unwind(7)]
fn a_varint_read_is_the_u32_its_bytes_encode() {
    let bytes: [u8; 6] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let bytes = &bytes[..len];
    // The number the bytes encode, and how many they take, in `u64`.
    let mut encoded = None;
    let (mut value, mut i) = (0u64, 0);
    while i < bytes.len() && i < 5 {
        value |= u64::from(bytes[i] & 0x7f) << (7 * i);
        if bytes[i] & 0x80 == 0 {
            encoded = Some((value, i + 1));
            break;
        }
        i += 1;
    }
    let expected = encoded.and_then(|(value, len)| Some((u32::try_from(value).ok()?, len)));
    assert!(read_varint_u32(bytes) == expected);
}

/// Every `u32` reads back from its shortest varint.
#[kani::proof]
#[kani::unwind(7)]
fn a_varint_reads_back_every_u32() {
    let value: u32 = kani::any();
    let mut bytes = [0u8; 5];
    let (mut rest, mut len) = (value, 0);
    loop {
        bytes[len] = (rest & 0x7f) as u8;
        rest >>= 7;
        len += 1;
        if rest == 0 {
            break;
        }
        bytes[len - 1] |= 0x80;
    }
    assert!(read_varint_u32(&bytes[..len]) == Some((value, len)));
}

/// Any bytes, up to eight of them, frame a layer at any place before their
/// end, or fail, without a panic: the frame's tag and body follow its
/// header within the bytes, and its body holds the name of a Tag01 layer or
/// fails.
#[kani::proof]
#[kani::unwind(9)]
fn any_bytes_frame_a_layer_within_them_or_fail() {
    let bytes: [u8; 8] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let bytes = &bytes[..len];
    let pos: usize = kani::any();
    kani::assume(pos < len);
    if let Ok(Frame { tag, body }) = frame_at(bytes, pos) {
        assert!(pos + 1 < body.start && body.start <= body.end && body.end <= len);
        assert!(tag == bytes[body.start - 1] && tag < 0x80);
        if let Ok(name) = layer_name(&bytes[body.clone()]) {
            assert!(!name.is_empty() && name.len() < body.len());
        }
    }
}
