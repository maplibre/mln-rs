use super::*;

/// The key a subdivider finds a vertex by tells any two tile coordinates
/// apart.
#[kani::proof]
fn a_vertex_key_tells_points_apart() {
    let (a, b): ((i16, i16), (i16, i16)) = kani::any();
    let (a, b) = (Point::new(a.0, a.1), Point::new(b.0, b.1));
    assert!((Subdivider::key(a) == Subdivider::key(b)) == (a == b));
}
