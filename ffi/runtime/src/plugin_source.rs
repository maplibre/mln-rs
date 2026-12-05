//! The plugin sources of maps' styles, whose tiles a host's plugin supplies,
//! as the map commands that reload their tiles reach them.
//!
//! An adapter registers each plugin source type's name, and attaches what
//! reloads a source's tiles ([`SourceTiles`]) to the source's instance while
//! the source is in a map. A command finds a map's source by name and reaches
//! the tiles attached to its instance.

use std::sync::{Arc, LazyLock, Weak};

use mln_style::Source;
use mln_style::geo::LatLngBounds;
use mln_style::hash::{HashMap, HashSet};
use mln_style::source::SourceInstance;
use mln_style::source::dynamic::DynamicSourceData;
use mln_style::tile_id::CanonicalTileID;
use parking_lot::Mutex;

/// What reloads the tiles of a plugin source in a map.
pub trait SourceTiles: Send + Sync {
    /// Asks for `tile` again when the map needs it.
    fn invalidate_tile(&self, tile: CanonicalTileID);
    /// Asks again for the tiles intersecting `bounds` that the map still
    /// needs.
    fn invalidate_region(&self, bounds: LatLngBounds);
    /// Clears every live and cached tile, so that each loads anew.
    fn clear_tiles(&self);
}

type Attached = HashMap<SourceInstance, Vec<Weak<dyn SourceTiles>>>;

static ATTACHED: LazyLock<Mutex<Attached>> = LazyLock::new(Mutex::default);
static SOURCE_TYPES: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);

/// Makes sources of the type `name` plugin sources.
pub fn register_source_type(name: &'static str) {
    SOURCE_TYPES.lock().insert(name);
}

/// Whether `source` is of a type that [`register_source_type`] registered.
#[must_use]
pub fn is_plugin_source(source: &Source) -> bool {
    DynamicSourceData::recover(source).is_some() && SOURCE_TYPES.lock().contains(source.info().name)
}

/// Attaches `tiles` to `instance`, once, until it is detached or dropped.
pub fn attach(instance: SourceInstance, tiles: &Arc<dyn SourceTiles>) {
    let tiles = Arc::downgrade(tiles);
    let mut attached = ATTACHED.lock();
    let list = attached.entry(instance).or_default();
    list.retain(|live| live.strong_count() > 0);
    if !list.iter().any(|live| live.ptr_eq(&tiles)) {
        list.push(tiles);
    }
}

/// Detaches `tiles` from `instance`.
pub fn detach(instance: SourceInstance, tiles: &Arc<dyn SourceTiles>) {
    let tiles = Arc::downgrade(tiles);
    let mut attached = ATTACHED.lock();
    if let Some(list) = attached.get_mut(&instance) {
        list.retain(|live| live.strong_count() > 0 && !live.ptr_eq(&tiles));
        if list.is_empty() {
            attached.remove(&instance);
        }
    }
}

/// Runs `f` on each of the tiles attached to `instance`, outside the lock.
pub fn for_each(instance: SourceInstance, mut f: impl FnMut(&dyn SourceTiles)) {
    let live: Vec<Arc<dyn SourceTiles>> = {
        let mut attached = ATTACHED.lock();
        let Some(list) = attached.get_mut(&instance) else { return };
        let mut live = Vec::with_capacity(list.len());
        list.retain(|tiles| tiles.upgrade().map(|tiles| live.push(tiles)).is_some());
        if list.is_empty() {
            attached.remove(&instance);
        }
        live
    };
    for tiles in live {
        f(&*tiles);
    }
}
