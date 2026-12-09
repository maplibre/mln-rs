use super::*;

fn c(z: u8, x: u32, y: u32) -> CanonicalTileID {
    CanonicalTileID::new(z, x, y)
}

fn o(z: u8, x: u32, y: u32) -> OverscaledTileID {
    OverscaledTileID::from_zxy(z, x, y)
}

fn ow(overscaled_z: u8, wrap: i16, canonical: CanonicalTileID) -> OverscaledTileID {
    OverscaledTileID::new(overscaled_z, wrap, canonical)
}

fn u(z: u8, x: i64, y: i64) -> UnwrappedTileID {
    UnwrappedTileID::new(z, x, y)
}

fn uw(wrap: i16, canonical: CanonicalTileID) -> UnwrappedTileID {
    UnwrappedTileID::with_wrap(wrap, canonical)
}

#[test]
fn overscaled_ids_order_by_zoom_then_overscaling() {
    assert_eq!(ow(4, 0, c(4, 2, 3)), o(4, 2, 3));
    for other in [ow(5, 0, c(4, 2, 3)), o(4, 2, 4), o(4, 3, 3), o(5, 2, 3)] {
        assert_ne!(o(4, 2, 3), other);
    }
    for overscaled_z in 5..=7 {
        assert!(o(4, 2, 3) < ow(overscaled_z, 0, c(4, 2, 3)));
    }
}

#[test]
fn an_unwrapped_id_overscales_and_an_overscaled_one_unwraps() {
    for z in [4, 5, 8, 32] {
        assert_eq!(u(4, 2, 3).overscale_to(z), ow(z, 0, c(4, 2, 3)));
    }
    for (z, wrap) in [(4, 0), (4, -1), (4, 1), (5, 0), (5, -1), (5, 1)] {
        assert_eq!(ow(z, wrap, c(4, 2, 3)).to_unwrapped(), uw(wrap, c(4, 2, 3)));
    }
}

/// An id isn't a child of an id at a deeper overscaled zoom, even of
/// another source, whose tile holds its own.
#[test]
fn an_overscaled_id_is_not_a_child_of_a_deeper_id() {
    assert!(!ow(4, 0, c(4, 2, 3)).is_child_of(&ow(5, 0, c(3, 1, 1))));
}

#[test]
fn unwrapped_ids_order_by_world_then_tile_and_have_four_children_in_their_world() {
    assert!(u(0, 0, 0) < u(1, 0, 0));
    assert!(u(1, 0, 0) < u(0, 1, 0));
    assert_eq!([u(1, 0, 0), u(1, 0, 1), u(1, 1, 0), u(1, 1, 1)], u(0, 0, 0).children());
    assert_eq!([u(1, -2, 0), u(1, -2, 1), u(1, -1, 0), u(1, -1, 1)], u(0, -1, 0).children());
}

#[test]
fn ids_format_as_zoom_x_y_and_wrap_or_overscaled_zoom() {
    assert_eq!("4/2/3=>6", ow(6, 0, c(4, 2, 3)).to_string());
    assert_eq!("4/2/3+1", uw(1, c(4, 2, 3)).to_string());
    assert_eq!("4/2/3-1", uw(-1, c(4, 2, 3)).to_string());
    assert_eq!("4/2/3+0", uw(0, c(4, 2, 3)).to_string());
}
