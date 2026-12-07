use mln_gfx::gpu::GpuError;

use super::segment_start;

#[test]
fn ranges_past_a_draws_base_vertex_start_their_own_geometry() {
    for (base_vertex, expected) in [
        (0, Some((0, 0))),
        (4, Some((0, 4))),
        (65_535, Some((0, u16::MAX))),
        (65_536, Some((65_536, 0))),
        (i32::MAX, Some((i32::MAX as usize, 0))),
        (-1, None),
        (i32::MIN, None),
    ] {
        match (segment_start(base_vertex), expected) {
            (Ok(start), Some(expected)) => assert_eq!(start, expected, "{base_vertex}"),
            (Err(GpuError::Invalid(_)), None) => {}
            (start, _) => panic!("{base_vertex}: {start:?}"),
        }
    }
}
