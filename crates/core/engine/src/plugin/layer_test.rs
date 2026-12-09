use super::*;

#[test]
fn tile_ids_that_are_not_tiles_are_rejected() {
    let cases = [
        (
            "overscaled_z below canonical_z",
            TileId { overscaled_z: 1, wrap: 0, canonical_z: 2, canonical_x: 0, canonical_y: 0 },
            false,
            true,
        ),
        (
            "canonical_x outside the zoom",
            TileId { overscaled_z: 1, wrap: 0, canonical_z: 1, canonical_x: 2, canonical_y: 0 },
            false,
            false,
        ),
        (
            "canonical_y outside the zoom",
            TileId { overscaled_z: 1, wrap: 0, canonical_z: 1, canonical_x: 0, canonical_y: 2 },
            false,
            false,
        ),
        (
            "canonical_z above 32",
            TileId { overscaled_z: 33, wrap: 0, canonical_z: 33, canonical_x: 0, canonical_y: 0 },
            false,
            false,
        ),
    ];
    for (name, tile, overscaled_ok, unwrapped_ok) in cases {
        assert_eq!(overscaled_tile_id(tile).is_ok(), overscaled_ok, "overscaled: {name}");
        assert_eq!(unwrapped_tile_id(tile).is_ok(), unwrapped_ok, "unwrapped: {name}");
    }
}

#[test]
fn tile_ids_that_are_tiles_are_accepted() {
    let overscaled = TileId { overscaled_z: 3, wrap: 0, canonical_z: 2, canonical_x: 3, canonical_y: 0 };
    assert_eq!(overscaled_tile_id(overscaled).unwrap(), OverscaledTileID::with_zxy(3, 0, 2, 3, 0));
    let unwrapped = TileId { overscaled_z: 2, wrap: -1, canonical_z: 2, canonical_x: 3, canonical_y: 0 };
    assert_eq!(unwrapped_tile_id(unwrapped).unwrap(), UnwrappedTileID::with_wrap(-1, CanonicalTileID::new(2, 3, 0)));
}
