// MapLibre Tiles in a build without the `mlt` feature, which leaves out
// mlt-core. The types keep their names and the tile keeps its bytes, so code
// that makes or forwards MLT data builds either way; a tile reads as one
// without layers, and the first one logs that this build can't decode it.

use std::convert::Infallible;
use std::marker::PhantomData;
use std::sync::{Arc, Once};

use mln_style::feature::{GeometryCollection, Identifier, PropertyMap, ValueRef};
use mln_style::geometry::FeatureType;
use mln_style::sources::tileset::PromoteId;

use crate::log_target;
use crate::tile::TileError;
#[cfg(not(target_family = "wasm"))]
use crate::tile::tile_data::FeatureGroups;

struct MltData {
    bytes: Arc<Vec<u8>>,
    promote_id: Option<Arc<PromoteId>>,
}

/// MapLibre Tile data. Without the `mlt` feature it has no layers.
#[derive(Clone)]
pub struct MltTile(Arc<MltData>);

impl MltTile {
    /// Tile data that decodes `bytes`.
    #[must_use]
    pub fn new(bytes: Arc<Vec<u8>>) -> Self {
        Self::with_promote_id(bytes, None)
    }

    /// Tile data whose features take their ids from the properties that
    /// `promote_id` names.
    #[must_use]
    pub fn with_promote_id(bytes: Arc<Vec<u8>>, promote_id: Option<Arc<PromoteId>>) -> Self {
        MltTile(Arc::new(MltData { bytes, promote_id }))
    }

    /// The source's `promoteId` that the features take their ids from.
    #[must_use]
    pub(crate) fn promote_id(&self) -> Option<&Arc<PromoteId>> {
        self.0.promote_id.as_ref()
    }

    /// The tile's bytes.
    #[must_use]
    pub fn bytes(&self) -> &Arc<Vec<u8>> {
        &self.0.bytes
    }

    #[expect(clippy::unused_self, reason = "the same method as with the mlt feature")]
    pub(crate) fn has_layer(&self, _name: &str) -> bool {
        static UNSUPPORTED: Once = Once::new();
        UNSUPPORTED.call_once(|| {
            tracing::warn!(target: log_target::PARSE_TILE, "MLT tiles draw nothing: built without the mlt feature");
        });
        false
    }

    pub(crate) fn layer(&self, name: &str) -> Option<MltLayer<'_>> {
        self.has_layer(name);
        None
    }
}

/// A layer of an [`MltTile`]. Without the `mlt` feature there are none.
#[derive(Clone, Copy)]
pub struct MltLayer<'a>(Infallible, PhantomData<&'a ()>);

impl<'a> MltLayer<'a> {
    pub(crate) fn name(self) -> &'a str {
        match self.0 {}
    }

    pub(crate) fn extent(self) -> u32 {
        match self.0 {}
    }

    pub(crate) fn len(self) -> usize {
        match self.0 {}
    }

    pub(crate) fn feature(self, _index: usize) -> Result<MltFeature<'a>, TileError> {
        match self.0 {}
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn group_features(self, _keys: &[String]) -> Option<FeatureGroups> {
        match self.0 {}
    }
}

/// A feature of an [`MltLayer`]. Without the `mlt` feature there are none.
#[derive(Clone, Copy)]
pub struct MltFeature<'a>(Infallible, PhantomData<&'a ()>);

#[expect(clippy::trivially_copy_pass_by_ref, reason = "the same methods as with the mlt feature")]
impl MltFeature<'_> {
    pub(crate) fn feature_type(&self) -> FeatureType {
        match self.0 {}
    }

    pub(crate) fn id(&self) -> Identifier {
        match self.0 {}
    }

    pub(crate) fn value_ref(&self, _key: &str) -> Option<ValueRef<'_>> {
        match self.0 {}
    }

    pub(crate) fn properties(&self) -> PropertyMap {
        match self.0 {}
    }

    pub(crate) fn geometry(&self) -> Result<GeometryCollection, TileError> {
        match self.0 {}
    }
}
