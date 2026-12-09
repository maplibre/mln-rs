use super::CanonicalTileID;

/// Any tile of the pyramid down to zoom `max_z`.
fn any_tile(max_z: u8) -> CanonicalTileID {
    let (z, x, y): (u8, u32, u32) = kani::any();
    kani::assume(z <= max_z);
    kani::assume(u64::from(x) < (1u64 << z));
    kani::assume(u64::from(y) < (1u64 << z));
    CanonicalTileID::new(z, x, y)
}

fn in_pyramid(id: CanonicalTileID) -> bool {
    id.z <= 32 && u64::from(id.x) < (1u64 << id.z) && u64::from(id.y) < (1u64 << id.z)
}

/// A tile's four children are distinct tiles of the pyramid, one zoom down,
/// and children of it.
#[kani::proof]
fn children_are_four_tiles_of_the_pyramid_that_are_children() {
    let tile = any_tile(31);
    let children = tile.children();
    let mut i = 0;
    while i < 4 {
        assert!(in_pyramid(children[i]));
        assert!(children[i].z == tile.z + 1);
        assert!(children[i].is_child_of(&tile));
        let mut j = i + 1;
        while j < 4 {
            assert!(children[i] != children[j]);
            j += 1;
        }
        i += 1;
    }
}

/// Scaling a tile to a zoom above its own gives a tile of the pyramid that
/// it is a child of.
#[kani::proof]
fn scaled_to_a_lower_zoom_is_an_ancestor() {
    let tile = any_tile(32);
    let target_z: u8 = kani::any();
    kani::assume(target_z < tile.z);
    let ancestor = tile.scaled_to(target_z);
    assert!(in_pyramid(ancestor));
    assert!(ancestor.z == target_z);
    assert!(tile.is_child_of(&ancestor));
}

/// Scaling a tile to a zoom below its own gives the top left of the tiles
/// it holds there.
#[kani::proof]
fn scaled_to_a_higher_zoom_is_the_first_descendant() {
    let tile = any_tile(32);
    let target_z: u8 = kani::any();
    kani::assume(tile.z < target_z && target_z <= 32);
    let descendant = tile.scaled_to(target_z);
    assert!(descendant.z == target_z);
    assert!(u64::from(descendant.x) == u64::from(tile.x) << (target_z - tile.z));
    assert!(u64::from(descendant.y) == u64::from(tile.y) << (target_z - tile.z));
    assert!(descendant.is_child_of(&tile));
}

/// Scaling a tile to its own zoom gives the tile.
#[kani::proof]
fn scaled_to_its_own_zoom_is_the_tile() {
    let tile = any_tile(32);
    assert!(tile.scaled_to(tile.z) == tile);
}

/// `is_child_of` is the pyramid's ancestor relation: the tiles that a tile's
/// coordinates shift down to, which a tile itself isn't one of.
#[kani::proof]
fn is_child_of_is_the_ancestor_relation() {
    let (child, parent) = (any_tile(32), any_tile(32));
    let shifts_down_to = parent.z < child.z
        && u64::from(parent.x) == u64::from(child.x) >> (child.z - parent.z)
        && u64::from(parent.y) == u64::from(child.y) >> (child.z - parent.z);
    assert!(child.is_child_of(&parent) == shifts_down_to);
}

/// A child of a child is a child.
#[kani::proof]
fn is_child_of_is_transitive() {
    let (a, b, c) = (any_tile(32), any_tile(32), any_tile(32));
    kani::assume(a.is_child_of(&b) && b.is_child_of(&c));
    assert!(a.is_child_of(&c));
}
