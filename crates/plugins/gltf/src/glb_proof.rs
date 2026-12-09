use super::*;

/// The most bytes of a GLB file the chunk proofs make up.
const FILE: usize = 36;

fn any_component_type() -> ComponentType {
    match kani::any::<u8>() % 6 {
        0 => ComponentType::I8,
        1 => ComponentType::U8,
        2 => ComponentType::I16,
        3 => ComponentType::U16,
        4 => ComponentType::U32,
        _ => ComponentType::F32,
    }
}

fn any_accessor_type() -> AccessorType {
    match kani::any::<u8>() % 7 {
        0 => AccessorType::Scalar,
        1 => AccessorType::Vec2,
        2 => AccessorType::Vec3,
        3 => AccessorType::Vec4,
        4 => AccessorType::Mat2,
        5 => AccessorType::Mat3,
        _ => AccessorType::Mat4,
    }
}

/// Any buffer view, whatever bytes it claims.
fn any_view() -> BufferView {
    BufferView { byte_offset: kani::any(), byte_length: kani::any(), byte_stride: kani::any() }
}

/// Any accessor of buffer view 0, or of a view that isn't there, or of none.
fn any_accessor() -> Accessor {
    let buffer_view = if kani::any() { Some(kani::any::<usize>() % 2) } else { None };
    Accessor {
        buffer_view,
        byte_offset: kani::any(),
        component_type: any_component_type(),
        normalized: kani::any(),
        count: kani::any(),
        ty: any_accessor_type(),
        sparse: None,
    }
}

/// Any bytes up to `FILE` long split into chunks or an error, without a
/// panic. A file that splits starts with the GLB magic and version 2, and
/// its JSON chunk is the file's bytes after the first chunk header, as many
/// as that header says.
#[kani::proof]
#[kani::unwind(6)]
fn any_bytes_split_into_chunks_or_an_error() {
    let bytes: [u8; FILE] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= FILE);
    let bytes = &bytes[..len];
    if let Ok(chunks) = split_chunks(bytes) {
        assert!(bytes[0..4] == *b"glTF");
        assert!(bytes[4..8] == [2, 0, 0, 0]);
        assert!(bytes[16..20] == *b"JSON");
        let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        assert!(std::ptr::eq(chunks.json, &bytes[20..20 + json_len]));
    }
}

/// A file of a JSON chunk, a chunk of another type and a BIN chunk splits
/// into its JSON and BIN chunks.
#[kani::proof]
#[kani::unwind(5)]
fn a_file_splits_into_the_chunks_it_was_written_from() {
    let (json_len, bin_len, other_type): (usize, usize, u32) = kani::any();
    kani::assume(json_len <= 4 && bin_len <= 4 && other_type != CHUNK_BIN);
    let mut file = [0u8; 12 + 3 * 8 + 4 + 4];
    file[0..4].copy_from_slice(&GLB_MAGIC.to_le_bytes());
    file[4..8].copy_from_slice(&GLB_VERSION.to_le_bytes());
    let mut at = 12;
    let mut chunk = |chunk_type: u32, len: usize| {
        file[at..at + 4].copy_from_slice(&(len as u32).to_le_bytes());
        file[at + 4..at + 8].copy_from_slice(&chunk_type.to_le_bytes());
        at += 8 + len;
        at - len..at
    };
    let json = chunk(CHUNK_JSON, json_len);
    chunk(other_type, 0);
    let bin = chunk(CHUNK_BIN, bin_len);
    file[8..12].copy_from_slice(&(at as u32).to_le_bytes());

    let Ok(chunks) = split_chunks(&file) else { panic!("the file doesn't split") };
    assert!(std::ptr::eq(chunks.json, &file[json]));
    assert!(chunks.bin.is_some_and(|chunk| std::ptr::eq(chunk, &file[bin])));
}

/// Reading a component at any offset of any bytes gives a value where the
/// component's bytes are in them, and an error, without a panic, where they
/// aren't.
#[kani::proof]
fn a_component_read_is_a_value_exactly_where_its_bytes_are() {
    let bytes: [u8; 8] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let slice = &bytes[..len];
    let (offset, normalized): (usize, bool) = kani::any();
    let ty = any_component_type();
    let fits = offset as u128 + ty.byte_size() as u128 <= len as u128;
    assert!(read_component_f32(slice, offset, ty, normalized).is_ok() == fits);
    let unsigned = matches!(ty, ComponentType::U8 | ComponentType::U16 | ComponentType::U32);
    assert!(read_uint(slice, offset, ty).is_ok() == (unsigned && fits));
}

/// An accessor's slice holds every component of every element, for any
/// buffer view and any accessor: the last component of the last element
/// reads, at `read_accessor_floats`'s offset, which is the largest.
///
/// For a BIN chunk of up to 32 bytes.
#[kani::proof]
fn an_accessor_slice_holds_every_element() {
    let bin = [0u8; 32];
    let bin_len: usize = kani::any();
    kani::assume(bin_len <= bin.len());
    let views = [any_view()];
    let acc = any_accessor();
    let Ok(Some((slice, stride))) = accessor_slice(&views, &bin[..bin_len], &acc) else { return };
    if acc.count == 0 {
        return;
    }
    let size = acc.component_type.byte_size();
    let offset = (acc.count - 1) * stride + (acc.ty.components() - 1) * size;
    assert!(read_component_f32(slice, offset, acc.component_type, acc.normalized).is_ok());
}

/// A sparse accessor's indices or values take exactly `count` elements'
/// bytes, for any buffer view, offset, count and element size.
///
/// For a BIN chunk of up to 32 bytes.
#[kani::proof]
fn a_sparse_slice_holds_exactly_its_elements() {
    let bin = [0u8; 32];
    let bin_len: usize = kani::any();
    kani::assume(bin_len <= bin.len());
    let views = [any_view()];
    let (view_idx, byte_offset, count, elem_size): (usize, usize, usize, usize) = kani::any();
    if let Ok(slice) = sparse_view_slice(&views, &bin[..bin_len], view_idx, byte_offset, count, elem_size) {
        assert!(slice.len() as u128 == count as u128 * elem_size as u128);
    }
}
