use super::super::within::COORDINATE_LIMIT;
use super::*;

/// The largest coordinate, in magnitude, that `within` gives the geometry
/// tests: its polygons' are clamped to it, and its features' are within
/// 2^47.
const BOUND: i64 = COORDINATE_LIMIT;

fn any_point() -> Point<i64> {
    let (x, y): (i64, i64) = kani::any();
    kani::assume(-BOUND <= x && x <= BOUND && -BOUND <= y && y <= BOUND);
    Point::new(x, y)
}

/// Any difference of two coordinates, each within [`BOUND`].
fn any_difference() -> Point<i128> {
    let (x, y): (i128, i128) = kani::any();
    let limit = 2 * i128::from(BOUND);
    kani::assume(-limit <= x && x <= limit && -limit <= y && y <= limit);
    Point::new(x, y)
}

/// The cross product of any two differences of coordinates fits in `i128`.
/// `segment_intersect_segment` and `point_on_boundary` compute only such
/// products, and products of two differences, which are its terms.
#[kani::proof]
fn the_cross_product_of_two_differences_fits() {
    let _ = cross::<i64>(&any_difference(), &any_difference());
}

/// Whether a ray crosses an edge is decided without overflow.
#[kani::proof]
fn a_ray_crossing_does_not_overflow() {
    let (p, p1, p2) = (any_point(), any_point(), any_point());
    let _ = ray_intersect(&p, &p1, &p2);
}
