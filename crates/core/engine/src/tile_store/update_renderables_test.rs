use std::collections::BTreeMap;

use super::*;

/// How far a stored tile got.
#[derive(Clone, Copy, Debug)]
enum State {
    /// Nothing to show, and no source tried yet.
    Pending,
    /// Nothing to show; the cache was tried.
    Tried,
    /// Nothing to show; loaded, so the network has nothing for it either.
    Loaded,
    /// Loaded, and the source doesn't have it: only a parent from this zoom
    /// level up stands in for it.
    Missing(u8),
    /// Ready to render.
    Ready,
}

/// Tiles stored under their own ids, and what an update did with them.
#[derive(Default)]
struct Tiles {
    tiles: BTreeMap<OverscaledTileID, State>,
    rendered: Vec<OverscaledTileID>,
    occluded: Vec<UnwrappedTileID>,
    required: Vec<OverscaledTileID>,
    optional: Vec<OverscaledTileID>,
    created: Vec<OverscaledTileID>,
}

impl RenderablesContext for Tiles {
    fn existing_tile(&mut self, id: &OverscaledTileID) -> Option<OverscaledTileID> {
        self.tiles.contains_key(id).then_some(*id)
    }

    fn create_tile(&mut self, id: &OverscaledTileID) -> Option<OverscaledTileID> {
        self.tiles.insert(*id, State::Pending);
        self.created.push(*id);
        Some(*id)
    }

    fn retain_tile(&mut self, tile: &OverscaledTileID, necessity: TileNecessity) {
        match necessity {
            TileNecessity::Required => self.required.push(*tile),
            TileNecessity::Optional => self.optional.push(*tile),
        }
    }

    fn render_tile(&mut self, id: &UnwrappedTileID, tile: &OverscaledTileID) {
        assert_eq!(*id, tile.to_unwrapped(), "a tile renders where it is");
        self.rendered.push(*tile);
    }

    fn occlude_tile(&mut self, id: &UnwrappedTileID) {
        self.occluded.push(*id);
    }

    fn prefetched_tiles(&self) -> Vec<PrefetchedTile> {
        self.tiles.keys().map(|id| (*id, *id)).collect()
    }

    fn is_renderable(&self, tile: &OverscaledTileID) -> bool {
        matches!(self.tiles[tile], State::Ready)
    }

    fn has_tried_cache(&self, tile: &OverscaledTileID) -> bool {
        !matches!(self.tiles[tile], State::Pending)
    }

    fn is_loaded(&self, tile: &OverscaledTileID) -> bool {
        matches!(self.tiles[tile], State::Loaded | State::Missing(_) | State::Ready)
    }

    fn lowest_stand_in(&self, tile: &OverscaledTileID) -> Option<u8> {
        match self.tiles[tile] {
            State::Missing(zoom) => Some(zoom),
            _ => None,
        }
    }
}

/// Tile `z/x/y`.
fn t(z: u8, x: u32, y: u32) -> OverscaledTileID {
    OverscaledTileID::from_zxy(z, x, y)
}

/// Tile `z/x/y`, overscaled to `overscaled_z`.
fn o(overscaled_z: u8, (z, x, y): (u8, u32, u32)) -> OverscaledTileID {
    OverscaledTileID::with_zxy(overscaled_z, 0, z, x, y)
}

/// Tile `z/x/y` of the world copy `wrap`.
fn w(wrap: i16, (z, x, y): (u8, u32, u32)) -> OverscaledTileID {
    OverscaledTileID::with_zxy(z, wrap, z, x, y)
}

struct Case {
    what: &'static str,
    zoom_range: (u8, u8),
    max_parent_overscale_factor: Option<u8>,
    ideal: Vec<OverscaledTileID>,
    stored: Vec<(OverscaledTileID, State)>,
    rendered: Vec<OverscaledTileID>,
    required: Vec<OverscaledTileID>,
    optional: Vec<OverscaledTileID>,
    created: Vec<OverscaledTileID>,
}

impl Default for Case {
    fn default() -> Self {
        Case {
            what: "",
            zoom_range: (0, 16),
            max_parent_overscale_factor: None,
            ideal: Vec::new(),
            stored: Vec::new(),
            rendered: Vec::new(),
            required: Vec::new(),
            optional: Vec::new(),
            created: Vec::new(),
        }
    }
}

/// Each ideal tile renders itself once it's ready. Until then, it's
/// required, and what's ready of its children, or else of its nearest
/// parent, renders in its place, retained as optional; a missing parent is
/// created once the tile below it tried the cache, and is required once
/// that tile loaded without data. Only a parent stands in for a tile its
/// source doesn't have, from the zoom level its source allows.
#[test]
fn renderables_stand_in_for_the_ideal_tiles_that_arent_ready() {
    use State::*;
    let cases = [
        Case {
            what: "a ready ideal tile",
            ideal: vec![t(1, 1, 1)],
            stored: vec![(t(1, 1, 1), Ready)],
            rendered: vec![t(1, 1, 1)],
            required: vec![t(1, 1, 1)],
            ..Case::default()
        },
        Case {
            what: "a missing ideal tile, without parents",
            ideal: vec![t(1, 0, 1)],
            required: vec![t(1, 0, 1)],
            created: vec![t(1, 0, 1)],
            ..Case::default()
        },
        Case {
            what: "an ideal tile that tried the cache",
            ideal: vec![t(1, 0, 1)],
            stored: vec![(t(1, 0, 1), Tried)],
            required: vec![t(1, 0, 1)],
            optional: vec![t(0, 0, 0)],
            created: vec![t(0, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent that isn't ready",
            ideal: vec![t(2, 0, 0)],
            stored: vec![(t(1, 0, 0), Pending), (t(2, 0, 0), Pending)],
            required: vec![t(2, 0, 0)],
            optional: vec![t(1, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a ready parent",
            ideal: vec![t(1, 0, 1), t(1, 1, 0)],
            stored: vec![(t(0, 0, 0), Ready), (t(1, 0, 1), Pending)],
            rendered: vec![t(0, 0, 0)],
            required: vec![t(1, 0, 1), t(1, 1, 0)],
            optional: vec![t(0, 0, 0)],
            created: vec![t(1, 1, 0)],
            ..Case::default()
        },
        Case {
            what: "a ready parent beside a ready ideal tile",
            ideal: vec![t(1, 0, 0), t(1, 0, 1)],
            stored: vec![(t(0, 0, 0), Ready), (t(1, 0, 1), Ready)],
            rendered: vec![t(0, 0, 0), t(1, 0, 1)],
            required: vec![t(1, 0, 0), t(1, 0, 1)],
            optional: vec![t(0, 0, 0)],
            created: vec![t(1, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a ready tile that isn't a parent",
            ideal: vec![t(2, 0, 0)],
            stored: vec![(t(1, 1, 0), Ready), (t(2, 0, 0), Tried)],
            required: vec![t(2, 0, 0)],
            optional: vec![t(1, 0, 0)],
            created: vec![t(1, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "the ready parent of the next ideal tile",
            ideal: vec![t(2, 0, 0), t(2, 2, 0)],
            stored: vec![(t(1, 1, 0), Ready), (t(1, 0, 0), Pending), (t(2, 0, 0), Tried)],
            rendered: vec![t(1, 1, 0)],
            required: vec![t(2, 0, 0), t(2, 2, 0)],
            optional: vec![t(1, 0, 0), t(1, 1, 0)],
            created: vec![t(2, 2, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent below the zoom range",
            zoom_range: (2, 16),
            ideal: vec![t(2, 0, 0)],
            stored: vec![(t(1, 0, 0), Ready), (t(2, 0, 0), Tried)],
            required: vec![t(2, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "some ready children, and no parent",
            ideal: vec![t(0, 0, 0)],
            stored: vec![(t(1, 0, 0), Ready), (t(1, 1, 0), Ready)],
            rendered: vec![t(1, 0, 0), t(1, 1, 0)],
            required: vec![t(0, 0, 0)],
            optional: vec![t(1, 0, 0), t(1, 1, 0)],
            created: vec![t(0, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "ready grandchildren, and no child or parent",
            ideal: vec![t(0, 0, 0)],
            stored: vec![(t(0, 0, 0), Pending), (t(2, 0, 0), Ready), (t(2, 1, 0), Ready)],
            rendered: vec![t(2, 0, 0), t(2, 1, 0)],
            required: vec![t(0, 0, 0)],
            optional: vec![t(2, 0, 0), t(2, 1, 0)],
            ..Case::default()
        },
        Case {
            what: "some ready children and a ready parent",
            ideal: vec![t(1, 0, 0)],
            stored: vec![(t(0, 0, 0), Ready), (t(2, 0, 0), Ready), (t(2, 0, 1), Ready), (t(2, 1, 0), Ready)],
            rendered: vec![t(0, 0, 0), t(2, 0, 0), t(2, 0, 1), t(2, 1, 0)],
            required: vec![t(1, 0, 0)],
            optional: vec![t(0, 0, 0), t(2, 0, 0), t(2, 0, 1), t(2, 1, 0)],
            created: vec![t(1, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "every child ready, and a ready parent",
            ideal: vec![t(1, 0, 0)],
            stored: vec![
                (t(0, 0, 0), Ready),
                (t(1, 0, 0), Pending),
                (t(2, 0, 0), Ready),
                (t(2, 0, 1), Ready),
                (t(2, 1, 0), Ready),
                (t(2, 1, 1), Ready),
            ],
            rendered: vec![t(2, 0, 0), t(2, 0, 1), t(2, 1, 0), t(2, 1, 1)],
            required: vec![t(1, 0, 0)],
            optional: vec![t(2, 0, 0), t(2, 0, 1), t(2, 1, 0), t(2, 1, 1)],
            ..Case::default()
        },
        Case {
            what: "a parent that two ideal tiles share",
            ideal: vec![t(8, 0, 0), t(8, 1, 0)],
            stored: vec![(t(4, 0, 0), Ready)],
            rendered: vec![t(4, 0, 0)],
            required: vec![t(8, 0, 0), t(8, 1, 0)],
            optional: vec![t(4, 0, 0)],
            created: vec![t(8, 0, 0), t(8, 1, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent in another world copy",
            ideal: vec![w(-1, (1, 1, 0)), t(1, 0, 0), t(1, 1, 0), w(1, (1, 0, 0))],
            stored: vec![(t(0, 0, 0), Ready)],
            rendered: vec![t(0, 0, 0)],
            required: vec![w(-1, (1, 1, 0)), t(1, 0, 0), t(1, 1, 0), w(1, (1, 0, 0))],
            optional: vec![t(0, 0, 0)],
            created: vec![w(-1, (1, 1, 0)), t(1, 0, 0), t(1, 1, 0), w(1, (1, 0, 0))],
            ..Case::default()
        },
        Case {
            what: "a parent that tried the cache, and its missing parent",
            ideal: vec![t(6, 0, 0)],
            stored: vec![(t(6, 0, 0), Tried), (t(5, 0, 0), Tried)],
            required: vec![t(6, 0, 0)],
            optional: vec![t(5, 0, 0), t(4, 0, 0)],
            created: vec![t(4, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "parents that tried the cache, up to a ready one",
            ideal: vec![t(6, 0, 0)],
            stored: vec![(t(6, 0, 0), Tried), (t(5, 0, 0), Tried), (t(4, 0, 0), Tried), (t(3, 0, 0), Ready)],
            rendered: vec![t(3, 0, 0)],
            required: vec![t(6, 0, 0)],
            optional: vec![t(5, 0, 0), t(4, 0, 0), t(3, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent's ascent stops at the maximum overscale factor",
            max_parent_overscale_factor: Some(3),
            ideal: vec![t(4, 0, 0)],
            stored: vec![(t(0, 0, 0), Ready)],
            required: vec![t(4, 0, 0)],
            created: vec![t(4, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent at the maximum overscale factor",
            max_parent_overscale_factor: Some(4),
            ideal: vec![t(4, 0, 0)],
            stored: vec![(t(0, 0, 0), Ready)],
            rendered: vec![t(0, 0, 0)],
            required: vec![t(4, 0, 0)],
            optional: vec![t(0, 0, 0)],
            created: vec![t(4, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a missing tile's parents stop at its lowest stand-in",
            ideal: vec![t(6, 0, 0)],
            stored: vec![(t(6, 0, 0), Missing(4)), (t(5, 0, 0), Loaded), (t(4, 0, 0), Loaded), (t(3, 0, 0), Ready)],
            required: vec![t(6, 0, 0), t(5, 0, 0), t(4, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a missing tile's parent rather than its children",
            ideal: vec![t(6, 0, 0)],
            stored: vec![
                (t(6, 0, 0), Missing(4)),
                (t(7, 0, 0), Ready),
                (t(7, 1, 0), Ready),
                (t(7, 0, 1), Ready),
                (t(7, 1, 1), Ready),
                (t(5, 0, 0), Ready),
            ],
            rendered: vec![t(5, 0, 0)],
            required: vec![t(6, 0, 0), t(5, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "no children of a missing tile without a parent in reach",
            ideal: vec![t(6, 0, 0)],
            stored: vec![(t(6, 0, 0), Missing(6)), (t(7, 0, 0), Ready)],
            required: vec![t(6, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a missing tile's parent at its lowest stand-in",
            ideal: vec![t(6, 0, 0)],
            stored: vec![(t(6, 0, 0), Missing(3)), (t(5, 0, 0), Loaded), (t(4, 0, 0), Loaded), (t(3, 0, 0), Ready)],
            rendered: vec![t(3, 0, 0)],
            required: vec![t(6, 0, 0), t(5, 0, 0), t(4, 0, 0), t(3, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent past another missing tile's lowest stand-in",
            ideal: vec![t(6, 0, 0), t(5, 1, 0)],
            stored: vec![
                (t(6, 0, 0), Missing(4)),
                (t(5, 0, 0), Loaded),
                (t(4, 0, 0), Loaded),
                (t(5, 1, 0), Missing(2)),
                (t(3, 0, 0), Ready),
            ],
            rendered: vec![t(3, 0, 0)],
            required: vec![t(6, 0, 0), t(5, 0, 0), t(4, 0, 0), t(5, 1, 0), t(4, 0, 0), t(3, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "an ideal tile that loaded without data",
            zoom_range: (0, 6),
            ideal: vec![t(6, 0, 0)],
            stored: vec![(t(6, 0, 0), Loaded)],
            required: vec![t(6, 0, 0), t(5, 0, 0)],
            created: vec![t(5, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "overscaled tiles that loaded without data",
            zoom_range: (0, 2),
            ideal: vec![o(4, (2, 0, 0))],
            stored: vec![
                (o(4, (2, 0, 0)), Loaded),
                (o(3, (2, 0, 0)), Loaded),
                (t(2, 0, 0), Loaded),
                (t(1, 0, 0), Ready),
            ],
            rendered: vec![t(1, 0, 0)],
            required: vec![o(4, (2, 0, 0)), o(3, (2, 0, 0)), t(2, 0, 0), t(1, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a deeper tile past the maximum zoom",
            zoom_range: (0, 2),
            ideal: vec![t(2, 0, 0)],
            stored: vec![(t(3, 0, 0), Ready), (t(2, 0, 0), Tried)],
            required: vec![t(2, 0, 0)],
            optional: vec![t(1, 0, 0)],
            created: vec![t(1, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "the tile an overscaled ideal tile is cut from",
            zoom_range: (0, 2),
            ideal: vec![o(3, (2, 0, 0))],
            stored: vec![(t(2, 0, 0), Ready)],
            rendered: vec![t(2, 0, 0)],
            required: vec![o(3, (2, 0, 0))],
            optional: vec![t(2, 0, 0)],
            created: vec![o(3, (2, 0, 0))],
            ..Case::default()
        },
        Case {
            what: "a ready overscaled ideal tile",
            zoom_range: (0, 2),
            ideal: vec![o(3, (2, 0, 0))],
            stored: vec![(t(2, 0, 0), Ready), (o(3, (2, 0, 0)), Ready)],
            rendered: vec![o(3, (2, 0, 0))],
            required: vec![o(3, (2, 0, 0))],
            ..Case::default()
        },
        Case {
            what: "a tile and the same tile overscaled",
            zoom_range: (0, 2),
            ideal: vec![t(2, 0, 0)],
            stored: vec![(t(2, 0, 0), Ready), (o(3, (2, 0, 0)), Ready)],
            rendered: vec![t(2, 0, 0)],
            required: vec![t(2, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "the overscaled tile of a missing one at the maximum zoom",
            zoom_range: (0, 2),
            ideal: vec![t(2, 0, 0)],
            stored: vec![(o(3, (2, 0, 0)), Ready)],
            rendered: vec![o(3, (2, 0, 0))],
            required: vec![t(2, 0, 0)],
            optional: vec![o(3, (2, 0, 0))],
            created: vec![t(2, 0, 0)],
            ..Case::default()
        },
        Case {
            what: "a parent of an overscaled ideal tile that tried the cache",
            zoom_range: (0, 2),
            ideal: vec![o(3, (2, 0, 0))],
            stored: vec![(o(3, (2, 0, 0)), Tried), (t(1, 0, 0), Ready)],
            rendered: vec![t(1, 0, 0)],
            required: vec![o(3, (2, 0, 0))],
            optional: vec![t(2, 0, 0), t(1, 0, 0)],
            created: vec![t(2, 0, 0)],
            ..Case::default()
        },
    ];
    for case in cases {
        let mut tiles = Tiles { tiles: case.stored.into_iter().collect(), ..Tiles::default() };
        let zoom_range = Range::new(case.zoom_range.0, case.zoom_range.1);
        update_renderables(&mut tiles, &case.ideal, zoom_range, case.max_parent_overscale_factor);
        for list in [&mut tiles.rendered, &mut tiles.required, &mut tiles.optional, &mut tiles.created] {
            list.sort();
        }
        let sorted = |mut list: Vec<OverscaledTileID>| {
            list.sort();
            list
        };
        let what = case.what;
        assert_eq!(sorted(case.rendered), tiles.rendered, "{what}: rendered");
        assert_eq!(sorted(case.required), tiles.required, "{what}: required");
        assert_eq!(sorted(case.optional), tiles.optional, "{what}: optional");
        assert_eq!(sorted(case.created), tiles.created, "{what}: created");
    }
}

#[test]
fn uncovered_ideal_tiles_emit_occluders_regardless_of_order() {
    use State::*;

    // Missing z6 tile capped at z4 shares z3 ancestor with a missing z5 tile
    // capped at z2. Whether z6 or z5 runs first, z6 is occluded and z3 renders.
    for ideal in [vec![t(6, 0, 0), t(5, 1, 0)], vec![t(5, 1, 0), t(6, 0, 0)]] {
        let mut tiles = Tiles {
            tiles: [
                (t(6, 0, 0), Missing(4)),
                (t(5, 0, 0), Loaded),
                (t(4, 0, 0), Loaded),
                (t(5, 1, 0), Missing(2)),
                (t(3, 0, 0), Ready),
            ]
            .into_iter()
            .collect(),
            ..Tiles::default()
        };
        update_renderables(&mut tiles, &ideal, Range::new(0, 16), None);
        assert_eq!(vec![t(3, 0, 0)], tiles.rendered, "ideal = {ideal:?}");
        assert_eq!(vec![t(6, 0, 0).to_unwrapped()], tiles.occluded, "ideal = {ideal:?}");
    }

    // When the cached ancestor hit IS within the second tile's reach (z4 >= 4),
    // the second tile is covered—not occluded—and doesn't fall back to
    // prefetched children.
    let mut tiles = Tiles {
        tiles: [
            (t(5, 1, 0), Missing(2)),
            (t(6, 0, 0), Pending),
            (t(5, 0, 0), Loaded),
            (t(4, 0, 0), Ready),
            (t(8, 0, 0), Ready),
        ]
        .into_iter()
        .collect(),
        ..Tiles::default()
    };
    update_renderables(&mut tiles, &[t(5, 1, 0), t(6, 0, 0)], Range::new(0, 16), Some(2));
    assert_eq!(vec![t(4, 0, 0)], tiles.rendered);
    assert_eq!(Vec::<UnwrappedTileID>::new(), tiles.occluded);

    // Non-sparse max_parent_overscale_factor cap: z6 capped at z5 is occluded
    // while z5 capped at z4 renders z4.
    let mut tiles = Tiles {
        tiles: [(t(6, 0, 0), Pending), (t(5, 0, 0), Pending), (t(5, 1, 0), Pending), (t(4, 0, 0), Ready)]
            .into_iter()
            .collect(),
        ..Tiles::default()
    };
    update_renderables(&mut tiles, &[t(5, 1, 0), t(6, 0, 0)], Range::new(0, 16), Some(1));
    assert_eq!(vec![t(4, 0, 0)], tiles.rendered);
    assert_eq!(vec![t(6, 0, 0).to_unwrapped()], tiles.occluded);
}
