use super::{RANGE_QUADS, draw_range, quad_indexes};

/// Each quad's indexes lie in the draw range that `build_tile_geometry`
/// starts at the multiple of `RANGE_QUADS` below it, and from its base
/// vertex they name the quad's own four vertices, `4 * quad` on: corners 0,
/// 1, 2 and 0, 3, 2. The range ends at the last quad.
///
/// For tiles of quads whose vertices an `i32` base vertex reaches.
#[kani::proof]
fn each_quads_indexes_name_its_vertices_from_its_range() {
    let (quads, quad): (usize, usize) = kani::any();
    kani::assume(quad < quads && quads <= i32::MAX as usize / 4);
    let range = draw_range(quad - quad % RANGE_QUADS, quads);
    let (first_index, index_count) = (u64::from(range.first_index), u64::from(range.index_count));
    let at = 6 * quad as u64;
    assert!(first_index <= at && at + 6 <= first_index + index_count);
    assert!(first_index + index_count <= 6 * quads as u64);
    let indexes = quad_indexes(quad);
    let corners = [0, 1, 2, 0, 3, 2];
    let mut i = 0;
    while i < 6 {
        assert!(i64::from(range.base_vertex) + i64::from(indexes[i]) == 4 * quad as i64 + corners[i]);
        i += 1;
    }
}
