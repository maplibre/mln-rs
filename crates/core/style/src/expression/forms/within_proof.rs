use super::*;

/// Any point of a feature in a tile of the pyramid down to zoom 32: its
/// `i16` offset from the tile's corner plus the corner's coordinate.
fn any_feature_x() -> i64 {
    let (offset, column): (i16, u32) = kani::any();
    i64::from(offset) + tile_shift(column)
}

/// The width of the world in the coordinates of the tiles at a zoom of the
/// pyramid.
fn any_world_size() -> i64 {
    let z: u8 = kani::any();
    kani::assume(z <= 32);
    i64::from(EXTENT) << z
}

/// Moving a feature's point toward the polygons' box doesn't overflow,
/// whatever the box, an empty one among them, and moves it by a whole world
/// or not at all. The box it updates then holds the point.
#[kani::proof]
fn update_point_moves_a_point_by_a_world_or_not_at_all() {
    let x = any_feature_x();
    let y: i64 = kani::any();
    let world_size = any_world_size();
    let poly_bbox: BBox<i64> = kani::any();
    let mut bbox: BBox<i64> = kani::any();
    let mut point = Point::new(x, y);
    update_point(&mut point, &mut bbox, &poly_bbox, world_size);
    let shift = point.x - x;
    assert!(shift == 0 || shift == world_size || shift == -world_size);
    assert!(point.y == y);
    assert!(bbox[0] <= point.x && point.x <= bbox[2] && bbox[1] <= point.y && point.y <= bbox[3]);
}
