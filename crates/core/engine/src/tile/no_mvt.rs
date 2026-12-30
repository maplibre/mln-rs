// Mapbox Vector Tiles in a build without the `mvt` feature, which leaves out
// fast-mvt. Mirrors `no_mlt.rs`: the types keep their names and bytes, while
// tiles read as empty.

use std::convert::Infallible;
use std::marker::PhantomData;
use std::sync::{Arc, Once};

use mln_style::feature::{GeometryCollection, Identifier, PropertyMap, ValueRef};
use mln_style::geometry::{FeatureType, Point};
use mln_style::hash::HashMap;
use mln_style::sources::tileset::PromoteId;

use crate::log_target;
use crate::tile::TileError;
use crate::tile::tile_data::FeatureGroups;

struct MvtData {
    bytes: Arc<Vec<u8>>,
    promote_id: Option<Arc<PromoteId>>,
}

/// Mapbox Vector Tile data. Without the `mvt` feature it has no layers.
#[derive(Clone)]
pub struct MvtTile(Arc<MvtData>);

impl MvtTile {
    #[must_use]
    pub fn new(bytes: Arc<Vec<u8>>) -> Self {
        Self::with_promote_id(bytes, None)
    }

    #[must_use]
    pub fn with_promote_id(bytes: Arc<Vec<u8>>, promote_id: Option<Arc<PromoteId>>) -> Self {
        MvtTile(Arc::new(MvtData { bytes, promote_id }))
    }

    #[must_use]
    pub(crate) fn promote_id(&self) -> Option<&Arc<PromoteId>> {
        self.0.promote_id.as_ref()
    }

    #[must_use]
    pub fn bytes(&self) -> &Arc<Vec<u8>> {
        &self.0.bytes
    }

    #[expect(clippy::unused_self, clippy::unnecessary_wraps, reason = "same method as with the mvt feature")]
    pub(crate) fn has_layer(&self, _name: &str) -> Result<bool, TileError> {
        static UNSUPPORTED: Once = Once::new();
        UNSUPPORTED.call_once(|| {
            tracing::warn!(target: log_target::PARSE_TILE, "MVT tiles draw nothing: built without the mvt feature");
        });
        Ok(false)
    }

    pub(crate) fn layer(&self, name: &str) -> Result<Option<MvtLayer<'_>>, TileError> {
        let _ = self.has_layer(name)?;
        Ok(None)
    }

    #[cfg(test)]
    #[expect(clippy::unused_self, clippy::unnecessary_wraps, reason = "same method as with the mvt feature")]
    pub(crate) fn layer_names(&self) -> Result<Vec<String>, TileError> {
        Ok(Vec::new())
    }
}

pub(crate) struct MvtLayers<'a>(PhantomData<&'a ()>);

impl<'a> MvtLayers<'a> {
    pub(crate) fn new(_tile: &'a MvtTile) -> Self {
        MvtLayers(PhantomData)
    }

    #[expect(clippy::unused_self, clippy::unnecessary_wraps, reason = "same method as with the mvt feature")]
    pub(crate) fn layer(&self, _name: &str) -> Result<Option<MvtLayer<'_>>, TileError> {
        Ok(None)
    }
}

#[derive(Clone)]
pub struct MvtLayer<'a>(Infallible, PhantomData<&'a ()>);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub(crate) struct ValueCode(u32);

impl ValueCode {
    pub(crate) fn get(self) -> Option<u32> {
        (self.0 != u32::MAX).then_some(self.0)
    }
}

pub(crate) struct MvtKeyCodes {
    #[expect(dead_code, reason = "constructed in filter_groups.rs to match mvt::MvtKeyCodes")]
    pub(crate) geom_types: Box<[u8]>,
    pub(crate) columns: HashMap<String, Option<Box<[ValueCode]>>>,
}

pub(crate) fn group_from_mvt_codes(_codes: &MvtKeyCodes, _keys: &[String], _count: usize) -> Option<FeatureGroups> {
    None
}

impl<'a> MvtLayer<'a> {
    pub(crate) fn name(&self) -> &'a str {
        match self.0 {}
    }

    pub(crate) fn extent(&self) -> u32 {
        match self.0 {}
    }

    pub(crate) fn len(&self) -> usize {
        match self.0 {}
    }

    pub(crate) fn value_at(&self, _index: u32) -> Option<ValueRef<'a>> {
        match self.0 {}
    }

    pub(crate) fn feature(&self, _i: usize) -> Result<MvtFeature<'a>, TileError> {
        match self.0 {}
    }

    pub(crate) fn extract_key_codes(&self, _keys: &[String], _target: &mut MvtKeyCodes) -> bool {
        match self.0 {}
    }

    pub(crate) fn group_features(&self, _keys: &[String]) -> Option<FeatureGroups> {
        match self.0 {}
    }
}

#[derive(Clone, Copy)]
pub struct MvtFeature<'a>(Infallible, PhantomData<&'a ()>);

#[expect(clippy::trivially_copy_pass_by_ref, reason = "same methods as with the mvt feature")]
impl MvtFeature<'_> {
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

    pub(super) fn decode_geometry_into(
        &self,
        _points: &mut Vec<Point<i16>>,
        _ring_ends: &mut Vec<u32>,
    ) -> Result<(), TileError> {
        match self.0 {}
    }
}

pub(super) struct MvtTagPool(Infallible);

impl MvtTagPool {
    pub(super) fn new(layer: &MvtLayer<'_>) -> Self {
        match layer.0 {}
    }

    #[expect(clippy::trivially_copy_pass_by_ref, reason = "same method as with the mvt feature")]
    pub(super) fn push(&mut self, _feature: &MvtFeature<'_>) -> Result<(), TileError> {
        match self.0 {}
    }

    pub(super) fn shrink_to_fit(&mut self) {
        match self.0 {}
    }

    pub(super) fn keys(&self) -> &[String] {
        match self.0 {}
    }

    pub(super) fn feature_tags(&self, _feature: usize) -> &[[u32; 2]] {
        match self.0 {}
    }

    pub(super) fn get(&self, _feature: usize, _key: &str) -> Option<&mln_style::feature::Value> {
        match self.0 {}
    }

    pub(super) fn properties(&self, _feature: usize) -> PropertyMap {
        match self.0 {}
    }
}
