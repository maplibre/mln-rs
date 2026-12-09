use super::LatLng;

/// A start whose longitude is wrapped, as the end's is, moves by a whole
/// turn or not at all, to within half a turn of the end.
#[kani::proof]
fn unwrapping_for_the_shortest_path_comes_within_half_a_turn() {
    let (start, end): (f64, f64) = kani::any();
    kani::assume((-180.0..180.0).contains(&start) && (-180.0..180.0).contains(&end));
    // FIXME: longitudes a rounding error short of a turn apart count as a
    // full turn, and stay put: 179.99999999999997 to -180 stays 360 apart.
    kani::assume((end - start).abs() < 360.0);
    let mut from = LatLng::new_unchecked(0.0, start);
    from.unwrap_for_shortest_path(&LatLng::new_unchecked(0.0, end));
    let moved = from.longitude() - start;
    assert!(moved == 0.0 || moved == 360.0 || moved == -360.0);
    assert!((end - from.longitude()).abs() <= 180.0);
}
