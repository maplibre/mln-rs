use super::{byte_range, zxy_to_tileid};

/// The range of any length of bytes at any offset starts at the offset and
/// holds that many bytes; no bytes, or bytes past the last that a `u64`
/// addresses, have none.
#[kani::proof]
fn a_byte_range_holds_the_bytes_at_its_offset() {
    let (offset, length): (u64, u64) = kani::any();
    let end = u128::from(offset) + u128::from(length);
    match byte_range(offset, length) {
        Some((first, last)) => {
            assert!(first == offset && first <= last);
            assert!(u128::from(last) + 1 == end);
        }
        None => assert!(length == 0 || end > u128::from(u64::MAX) + 1),
    }
}

/// Any column and row at any zoom have a tile id when they are a tile of the
/// pyramid that a tile id numbers, zooms 0 to 31, and an error otherwise.
#[kani::proof]
#[kani::unwind(33)]
fn a_tile_has_an_id_when_it_is_in_the_pyramid() {
    let (z, x, y): (u8, u32, u32) = kani::any();
    let in_pyramid = z <= 31 && u64::from(x) < 1u64 << z.min(31) && u64::from(y) < 1u64 << z.min(31);
    assert!(zxy_to_tileid(z, x, y).is_ok() == in_pyramid);
}
