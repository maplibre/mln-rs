//! Reload the tiles of sources whose tiles a host's plugin supplies.

use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use mln_style::source::SourceInstance;

use crate::api::map::{LatLngBounds, Map, MapUpdate};
use crate::api::style::CanonicalTileId;
use crate::plugin_source::{self, SourceTiles};
use crate::vocab::Completion;
use crate::{ffi, style};

/// Runs `reload` on the tiles of the plugin source named `source_id`, with
/// `checked`, in its place among the map's commands.
fn reload<T: Send + 'static>(
    map: &Map,
    source_id: &str,
    checked: Result<T, Error>,
    reload: impl Fn(&dyn SourceTiles, &T) + Send + 'static,
) -> Result<Completion<MapUpdate>, Error> {
    style::require_text(source_id, "source_id")?;
    let id = source_id.to_owned();
    let find = move |core: &mut mln_engine::map::Map| -> Result<SourceInstance, Error> {
        let source = core.source(&id).ok_or_else(|| Error::not_found(format!("source \"{id}\" does not exist")))?;
        if !plugin_source::is_plugin_source(source) {
            return Err(Error::invalid_argument(format!("source \"{id}\" is not a plugin source")));
        }
        Ok(source.instance())
    };
    let handle = map.inner().clone();
    let sent = map.inner().with_core(move |core| {
        let value = checked?;
        let instance = find(core)?;
        plugin_source::for_each(instance, |tiles| reload(tiles, &value));
        Ok(())
    })?;
    Ok(sent.and_then(move |result: Result<(), Error>| {
        result?;
        let (generation, render_update_generation) =
            handle.snapshot().map_or((0, 0), |snapshot| (snapshot.generation, snapshot.update_generation));
        Ok(MapUpdate { generation, render_update_generation })
    }))
}

#[ffi::export]
impl Map {
    /// Makes a plugin source ask for a tile again when the map needs it.
    ///
    /// `tile_id` uses the source's configured `scheme`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when `tile_id` is out of range or the
    ///   source named `source_id` isn't a plugin source.
    #[ffi(execution = command)]
    pub fn invalidate_source_tile(
        &self,
        source_id: &str,
        tile_id: CanonicalTileId,
    ) -> Result<Completion<MapUpdate>, Error> {
        reload(self, source_id, tile_id.to_tile_id("tile_id"), |tiles, tile| tiles.invalidate_tile(*tile))
    }

    /// Makes a plugin source ask again for the tiles intersecting `bounds`
    /// that the map still needs.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when `bounds` is invalid or the source
    ///   named `source_id` isn't a plugin source.
    #[ffi(execution = command)]
    pub fn invalidate_source_region(
        &self,
        source_id: &str,
        bounds: LatLngBounds,
    ) -> Result<Completion<MapUpdate>, Error> {
        reload(self, source_id, style::bounds(bounds), |tiles, bounds| tiles.invalidate_region(*bounds))
    }

    /// Clears all live and cached tiles of a plugin source so they load
    /// anew.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't a plugin source.
    #[ffi(execution = command)]
    pub fn clear_source_tiles(&self, source_id: &str) -> Result<Completion<MapUpdate>, Error> {
        reload(self, source_id, Ok(()), |tiles, ()| tiles.clear_tiles())
    }
}
