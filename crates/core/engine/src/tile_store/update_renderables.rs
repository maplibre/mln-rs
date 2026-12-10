// The caller's tile map is a `RenderablesContext`, which names tiles by
// their key in the caller's tile storage (the `OverscaledTileID` the tile
// was stored under).

use mln_style::hash::HashMap;
use mln_style::range::Range;

use crate::tile::{OverscaledTileID, UnwrappedTileID};
use crate::tile_store::tile::TileNecessity;

/// The tile storage and the calls `update_renderables` works with.
pub(crate) trait RenderablesContext {
    /// Returns the key of the existing tile with this id, if there is one.
    fn existing_tile(&mut self, id: &OverscaledTileID) -> Option<OverscaledTileID>;
    /// Creates and stores the tile with this id and returns its key; `None`
    /// if no tile is created (e.g. outside the TileJSON bounds).
    fn create_tile(&mut self, id: &OverscaledTileID) -> Option<OverscaledTileID>;
    fn retain_tile(&mut self, tile: &OverscaledTileID, necessity: TileNecessity);
    fn render_tile(&mut self, id: &UnwrappedTileID, tile: &OverscaledTileID);
    /// Records an ideal tile whose search for a stand-in ancestor stopped
    /// without finding one, so a coarser ancestor standing in for a neighbor
    /// doesn't paint over it.
    fn occlude_tile(&mut self, id: &UnwrappedTileID);

    /// Returns the prefetched tiles, as (tile id, storage key) pairs.
    fn prefetched_tiles(&self) -> Vec<PrefetchedTile>;

    fn is_renderable(&self, tile: &OverscaledTileID) -> bool;
    fn has_tried_cache(&self, tile: &OverscaledTileID) -> bool;
    fn is_loaded(&self, tile: &OverscaledTileID) -> bool;
    /// The lowest zoom level of a parent that may stand in for the tile,
    /// which its source said it doesn't have; `None` doesn't limit it.
    fn lowest_stand_in(&self, tile: &OverscaledTileID) -> Option<u8>;
}

/// A `PrefetchedTileMap` entry: a tile's id, and its key in the storage.
pub(crate) type PrefetchedTile = (OverscaledTileID, OverscaledTileID);

/// What an ancestor ascent passing a tile found.
#[derive(Clone, Copy)]
enum Ascent {
    /// A renderable ancestor at this `overscaled_z`.
    Found(u8),
    /// No renderable ancestor down to this zoom level.
    EmptyDownTo(i32),
}

pub(crate) fn update_renderables<C: RenderablesContext>(
    ctx: &mut C,
    ideal_tile_ids: &[OverscaledTileID],
    zoom_range: Range<u8>,
    max_parent_overscale_factor: Option<u8>,
) {
    // The parents an ascent passed, each with what the ascent found: either
    // a renderable ancestor's zoom level, or the lowest zoom level searched
    // without finding one. Another ascent stops at a cached hit (treating it
    // as a stand-in only if that ancestor is within its own reach), or at an
    // empty search that reached at least as low.
    let mut checked: HashMap<OverscaledTileID, Ascent> = HashMap::default();
    let mut covered;
    let mut parent_or_child_tile_found;
    let mut overscaled_z: i32;

    // for (all in the set of ideal tiles of the source) {
    for ideal_data_tile_id in ideal_tile_ids {
        debug_assert!(ideal_data_tile_id.canonical.z >= zoom_range.min);
        debug_assert!(ideal_data_tile_id.canonical.z <= zoom_range.max);
        debug_assert!(ideal_data_tile_id.overscaled_z >= ideal_data_tile_id.canonical.z);

        let ideal_render_tile_id = ideal_data_tile_id.to_unwrapped();
        let ideal_tile = match ctx.existing_tile(ideal_data_tile_id) {
            Some(tile) => tile,
            None => match ctx.create_tile(ideal_data_tile_id) {
                Some(tile) => tile,
                // For source types where TileJSON.bounds is set, tiles
                // outside the bounds are not created
                None => continue,
            },
        };

        // if (source has the tile and bucket is loaded) {
        if ctx.is_renderable(&ideal_tile) {
            ctx.retain_tile(&ideal_tile, TileNecessity::Required);
            ctx.render_tile(&ideal_render_tile_id, &ideal_tile);
        } else {
            // We are now attempting to load child and parent tiles.
            let mut parent_has_tried_optional = ctx.has_tried_cache(&ideal_tile);
            let mut parent_is_loaded = ctx.is_loaded(&ideal_tile);

            // The tile isn't loaded yet, but retain it anyway because it's an
            // ideal tile.
            ctx.retain_tile(&ideal_tile, TileNecessity::Required);
            // A tile its source doesn't have, which only parents from a zoom
            // level up may stand in for, takes no children in its place.
            let lowest_stand_in = ctx.lowest_stand_in(&ideal_tile);
            covered = true;
            parent_or_child_tile_found = false;
            overscaled_z = i32::from(ideal_data_tile_id.overscaled_z) + 1;
            if lowest_stand_in.is_some() {
                covered = false;
            } else if overscaled_z > i32::from(zoom_range.max) {
                // We're looking for an overzoomed child tile.
                let child_data_tile_id = ideal_data_tile_id.scaled_to(overscaled_z as u8);
                let tile = ctx.existing_tile(&child_data_tile_id);
                match tile {
                    Some(tile) if ctx.is_renderable(&tile) => {
                        ctx.retain_tile(&tile, TileNecessity::Optional);
                        ctx.render_tile(&ideal_render_tile_id, &tile);
                        parent_or_child_tile_found = true;
                    }
                    _ => covered = false,
                }
            } else {
                // Check all four actual child tiles.
                for child_tile_id in ideal_data_tile_id.canonical.children() {
                    let child_data_tile_id =
                        OverscaledTileID::new(overscaled_z as u8, ideal_render_tile_id.wrap, child_tile_id);
                    let tile = ctx.existing_tile(&child_data_tile_id);
                    match tile {
                        Some(tile) if ctx.is_renderable(&tile) => {
                            ctx.retain_tile(&tile, TileNecessity::Optional);
                            ctx.render_tile(&child_data_tile_id.to_unwrapped(), &tile);
                            parent_or_child_tile_found = true;
                        }
                        _ => {
                            // At least one child tile doesn't exist, so we
                            // are going to look for parents as well.
                            covered = false;
                        }
                    }
                }
            }

            if !covered {
                // We couldn't find child tiles that entirely cover the ideal
                // tile.
                overscaled_z = i32::from(ideal_data_tile_id.overscaled_z) - 1;
                // Request / render parent tiles only down to the lowest
                // stand-in and within the maximum overscale factor.
                let mut lowest_z = i32::from(zoom_range.min).max(lowest_stand_in.map_or(0, i32::from));
                if let Some(max_parent_overscale_factor) = max_parent_overscale_factor {
                    lowest_z = lowest_z
                        .max(i32::from(ideal_data_tile_id.overscaled_z) - i32::from(max_parent_overscale_factor));
                }
                let mut ascent_result = Ascent::EmptyDownTo(lowest_z);
                let mut parent_found = false;
                let mut ascent = Vec::new();
                while overscaled_z >= lowest_z {
                    let parent_data_tile_id = ideal_data_tile_id.scaled_to(overscaled_z as u8);

                    if let Some(&cached) = checked.get(&parent_data_tile_id) {
                        match cached {
                            Ascent::Found(found_z) => {
                                // Break parent tile ascent: this route already
                                // reached a renderable ancestor, which covers
                                // this tile only if it's within its reach.
                                parent_found = i32::from(found_z) >= lowest_z;
                                ascent_result = cached;
                                break;
                            }
                            Ascent::EmptyDownTo(reached_z) if reached_z <= lowest_z => {
                                // Break parent tile ascent: this route has
                                // been searched at least as far before.
                                ascent_result = cached;
                                break;
                            }
                            Ascent::EmptyDownTo(_) => {}
                        }
                    }
                    ascent.push(parent_data_tile_id);

                    let mut tile = ctx.existing_tile(&parent_data_tile_id);
                    if tile.is_none() && (parent_has_tried_optional || parent_is_loaded) {
                        tile = ctx.create_tile(&parent_data_tile_id);
                    }

                    if let Some(tile) = tile {
                        if parent_is_loaded {
                            // Now that we've checked the child and know for
                            // sure that we can't load it, we attempt to load
                            // the parent from the network.
                            ctx.retain_tile(&tile, TileNecessity::Required);
                        } else {
                            // We haven't completed loading the child, so we
                            // only do an optional (cache) request in an
                            // attempt to quickly load data that we can show.
                            ctx.retain_tile(&tile, TileNecessity::Optional);
                        }

                        // Save the current values, since they're the parent
                        // of the next iteration of the parent tile ascent
                        // loop.
                        parent_has_tried_optional = ctx.has_tried_cache(&tile);
                        parent_is_loaded = ctx.is_loaded(&tile);

                        if ctx.is_renderable(&tile) {
                            ctx.render_tile(&parent_data_tile_id.to_unwrapped(), &tile);
                            parent_found = true;
                            ascent_result = Ascent::Found(overscaled_z as u8);
                            // Break parent tile ascent, since we found one.
                            break;
                        }
                    }
                    overscaled_z -= 1;
                }
                for parent_data_tile_id in ascent {
                    checked.insert(parent_data_tile_id, ascent_result);
                }

                parent_or_child_tile_found |= parent_found;

                if !parent_or_child_tile_found && lowest_stand_in.is_none() {
                    // Reuse prefetched tiles in order to avoid empty screen
                    for (prefetched_data_tile_id, prefetched_tile) in ctx.prefetched_tiles() {
                        let prefetched_render_tile_id = prefetched_data_tile_id.to_unwrapped();
                        if ctx.is_renderable(&prefetched_tile)
                            && prefetched_data_tile_id.canonical.z <= zoom_range.max
                            && prefetched_data_tile_id.is_child_of(ideal_data_tile_id)
                        {
                            ctx.retain_tile(&prefetched_tile, TileNecessity::Optional);
                            ctx.render_tile(&prefetched_render_tile_id, &prefetched_tile);
                        }
                    }
                }

                if !parent_found {
                    ctx.occlude_tile(&ideal_render_tile_id);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "update_renderables_test.rs"]
mod tests;
