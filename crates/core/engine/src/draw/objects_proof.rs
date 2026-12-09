use super::segment_start;

/// A range's base vertex splits into the vertex its geometry starts at and
/// a 16-bit base vertex from there: the shared geometry from vertex 0 for a
/// base vertex that fits in 16 bits, and a geometry of its own otherwise. A
/// negative base vertex is an error.
#[kani::proof]
fn a_base_vertex_splits_into_a_segment_and_a_16_bit_base() {
    let base_vertex: i32 = kani::any();
    match segment_start(base_vertex) {
        Some((start, base)) => {
            assert!(base_vertex >= 0);
            assert!(start as i64 + i64::from(base) == i64::from(base_vertex));
            assert!(start == 0 || (base == 0 && start > usize::from(u16::MAX)));
        }
        None => assert!(base_vertex < 0),
    }
}
