//! Find the features on the map or in a source.

use std::sync::Arc;

use mln_engine::geo::ScreenCoordinate;
use mln_runtime::{RenderedQueryOptions, SourceQueryOptions};
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use mln_style::expression::Functions;

use crate::api::map::{ScreenBox, ScreenPoint};
use crate::api::render_session::RenderSession;
use crate::vocab::{Completion, Json};
use crate::{ffi, query};

/// A line through points on the screen.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenLineString {
    pub points: Vec<ScreenPoint>,
}

/// The screen area that a rendered feature query covers, in logical pixels
/// from the map's top-left corner.
#[ffi::union(sized, c_kind = "rendered_query_geometry_type")]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum RenderedQueryGeometry {
    Point(ScreenPoint) = 1,
    /// A box covers only its part inside the map, so a box past every edge
    /// covers the whole map.
    Box(ScreenBox) = 2,
    /// A line through one or more points.
    LineString(ScreenLineString) = 3,
}

impl TryFrom<RenderedQueryGeometry> for mln_runtime::RenderedQueryGeometry {
    type Error = Error;

    fn try_from(geometry: RenderedQueryGeometry) -> Result<Self, Error> {
        let point = |point: ScreenPoint| ScreenCoordinate::new(point.x, point.y);
        Ok(match geometry {
            RenderedQueryGeometry::Point(at) => Self::Point(point(at)),
            RenderedQueryGeometry::Box(screen_box) => {
                Self::Box { min: point(screen_box.min), max: point(screen_box.max) }
            }
            RenderedQueryGeometry::LineString(line) if line.points.is_empty() => {
                return Err(Error::invalid_argument("a query's line string must contain points"));
            }
            RenderedQueryGeometry::LineString(line) => Self::LineString(line.points.into_iter().map(point).collect()),
        })
    }
}

/// Options for [`RenderSession::query_rendered_features`].
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderedFeatureQueryOptions {
    /// The layers to query. Without them, the query covers every layer.
    pub layer_ids: Vec<String>,
    /// A [filter](https://maplibre.org/maplibre-style-spec/expressions/) that
    /// each feature must match. Without one, every feature matches.
    pub filter: Option<Json>,
}

/// Options for [`RenderSession::query_source_features`].
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceFeatureQueryOptions {
    /// The source layers to query. A vector source finds features only in the
    /// source layers named here.
    pub source_layer_ids: Vec<String>,
    /// A [filter](https://maplibre.org/maplibre-style-spec/expressions/) that
    /// each feature must match. Without one, every feature matches.
    pub filter: Option<Json>,
}

/// A feature that a rendered feature query found.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderedFeature {
    /// The feature, as a GeoJSON feature.
    pub feature: Json,
    /// The layer that drew the feature.
    pub layer_id: String,
    pub source_id: String,
    /// The feature's source layer, or none when its source has none.
    pub source_layer_id: Option<String>,
    /// The feature's state, as a JSON object, or none when it has no state.
    pub state: Option<Json>,
}

/// A feature that a source feature query found.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceFeature {
    /// The feature, as a GeoJSON feature.
    pub feature: Json,
    /// The feature's source layer, or none when its source has none.
    pub source_layer_id: Option<String>,
}

#[ffi::export]
impl RenderSession {
    /// Finds the features that the session drew in an area of the screen.
    ///
    /// The query reads the last frame that the session rendered. A feature
    /// that several layers draw appears once for each layer. The topmost
    /// layer's features come first, and the bottom layer's last.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a point isn't finite, the line
    ///   string has no points, or the filter isn't a valid filter.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the query runs.
    #[ffi(execution = query)]
    pub fn query_rendered_features(
        &self,
        geometry: RenderedQueryGeometry,
        options: RenderedFeatureQueryOptions,
    ) -> Result<Completion<Vec<RenderedFeature>>, Error> {
        let functions = self.functions();
        let layer_ids = (!options.layer_ids.is_empty()).then_some(options.layer_ids);
        let filter = filter(options.filter.as_ref(), &functions)?;
        let options = RenderedQueryOptions::new(layer_ids, filter);
        let completion = self.inner().query_rendered_features(geometry.try_into()?, options)?;
        Ok(completion.map(|features| features.iter().map(rendered_feature).collect()))
    }

    /// Finds the features of the source named `source_id`.
    ///
    /// The query covers only the tiles that the source has loaded for the
    /// current view. A source loads tiles only while a visible layer uses it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty, or the
    ///   filter isn't a valid filter.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the query runs.
    #[ffi(execution = query)]
    pub fn query_source_features(
        &self,
        source_id: &str,
        options: SourceFeatureQueryOptions,
    ) -> Result<Completion<Vec<SourceFeature>>, Error> {
        let functions = self.functions();
        let source_layers = (!options.source_layer_ids.is_empty()).then_some(options.source_layer_ids);
        let filter = filter(options.filter.as_ref(), &functions)?;
        let options = SourceQueryOptions::new(source_layers, filter);
        let completion = self.inner().query_source_features(source_id, options)?;
        Ok(completion.map(|features| {
            features
                .iter()
                .map(|feature| SourceFeature { feature: feature_json(feature), source_layer_id: source_layer(feature) })
                .collect()
        }))
    }

    /// Reads the children of a cluster in a clustered GeoJSON source.
    ///
    /// `cluster_id` is the `cluster_id` property of a cluster feature. The
    /// result is a GeoJSON feature collection of the clusters and points that
    /// the cluster splits into at the next zoom level.
    ///
    /// The query reads the source's data from the session's most recent
    /// render attempt, so a change to the data shows once the session tries
    /// to render again.
    ///
    /// A cluster ID belongs to one version of the source's data. After the
    /// data changes, feature queries can return IDs from the earlier version
    /// until the source's tiles reload, and such an ID fails as not found or
    /// names a different cluster. Query the features again for current IDs.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the session's most recent render attempt
    ///   had no source named `source_id`, or the source has no cluster
    ///   `cluster_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source isn't a GeoJSON source
    ///   with clustering turned on.
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the query runs.
    #[ffi(execution = query)]
    pub fn get_cluster_children(&self, source_id: &str, cluster_id: u32) -> Result<Completion<Json>, Error> {
        let completion = self.inner().cluster_children(source_id, cluster_id)?;
        Ok(completion.map(|features| feature_collection(&features)))
    }

    /// Reads the points in a cluster of a clustered GeoJSON source.
    ///
    /// `cluster_id` is the `cluster_id` property of a cluster feature. The
    /// result is a GeoJSON feature collection of the original point features.
    /// It skips the first `offset` points and then holds up to `limit` of
    /// them, so a `limit` of 0 gives an empty collection.
    ///
    /// A cluster ID can go out of date as
    /// [`RenderSession::get_cluster_children`] describes.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the session's most recent render attempt
    ///   had no source named `source_id`, or the source has no cluster
    ///   `cluster_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source isn't a GeoJSON source
    ///   with clustering turned on.
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the query runs.
    #[ffi(execution = query)]
    pub fn get_cluster_leaves(
        &self,
        source_id: &str,
        cluster_id: u32,
        limit: u32,
        offset: u32,
    ) -> Result<Completion<Json>, Error> {
        let completion = self.inner().cluster_leaves(source_id, cluster_id, limit, offset)?;
        Ok(completion.map(|features| feature_collection(&features)))
    }

    /// Reads the zoom level at which a cluster of a clustered GeoJSON source
    /// splits.
    ///
    /// `cluster_id` is the `cluster_id` property of a cluster feature. At the
    /// result's zoom level, the cluster splits into two or more clusters or
    /// points.
    ///
    /// A cluster ID can go out of date as
    /// [`RenderSession::get_cluster_children`] describes.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the session's most recent render attempt
    ///   had no source named `source_id`, or the source has no cluster
    ///   `cluster_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source isn't a GeoJSON source
    ///   with clustering turned on.
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the query runs.
    #[ffi(execution = query)]
    pub fn get_cluster_expansion_zoom(&self, source_id: &str, cluster_id: u32) -> Result<Completion<u32>, Error> {
        let completion = self.inner().cluster_expansion_zoom(source_id, cluster_id)?;
        Ok(completion.map(u32::from))
    }
}

impl RenderSession {
    /// The expression functions of the session's map, which its queries'
    /// filters are parsed against.
    fn functions(&self) -> Arc<Functions> {
        Arc::clone(self.map().inner().registry().functions())
    }
}

/// The filter of a query's options, or none.
fn filter(json: Option<&Json>, functions: &Arc<Functions>) -> Result<Option<mln_style::filter::Filter>, Error> {
    json.map_or(Ok(None), |json| query::filter(&json.0, functions))
}

fn feature_json(feature: &mln_engine::tile::feature::Feature) -> Json {
    Json(geojson::Feature::from(&feature.to_geojson_feature()).to_string())
}

fn source_layer(feature: &mln_engine::tile::feature::Feature) -> Option<String> {
    (!feature.source_layer.is_empty()).then(|| feature.source_layer.clone())
}

fn rendered_feature(feature: &mln_engine::tile::feature::Feature) -> RenderedFeature {
    let state = (!feature.state.is_empty()).then(|| {
        let state = mln_style::feature::Value::Object(feature.state.clone());
        Json(mln_style::conversion::value_to_json(&state).to_string())
    });
    RenderedFeature {
        feature: feature_json(feature),
        layer_id: feature.layer.clone(),
        source_id: feature.source.clone(),
        source_layer_id: source_layer(feature),
        state,
    }
}

/// The GeoJSON feature collection of `features`.
fn feature_collection(features: &[mln_style::feature::Feature<f64>]) -> Json {
    // Not `collect()`: geojson's `FromIterator` gives an empty collection the
    // bounding box `[]`, which isn't valid GeoJSON.
    let collection = geojson::FeatureCollection {
        features: features.iter().map(geojson::Feature::from).collect(),
        ..geojson::FeatureCollection::default()
    };
    Json(collection.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_feature_collections_have_no_bounding_box() {
        assert_eq!(feature_collection(&[]).0, r#"{"type":"FeatureCollection","features":[]}"#);
        let point = mln_style::feature::Feature {
            geometry: Some(geo_types::Geometry::Point(geo_types::Point::new(1.0, 2.0))),
            ..mln_style::feature::Feature::default()
        };
        assert_eq!(
            feature_collection(&[point]).0,
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[1.0,2.0]},"properties":{}}]}"#
        );
    }

    #[test]
    fn geometries_become_the_runtimes() {
        let (min, max) = (ScreenPoint { x: 1.0, y: 2.0 }, ScreenPoint { x: 3.0, y: 4.0 });
        let coordinate = |point: ScreenPoint| ScreenCoordinate::new(point.x, point.y);
        let line = |points: Vec<ScreenPoint>| RenderedQueryGeometry::LineString(ScreenLineString { points });
        let cases = [
            (
                RenderedQueryGeometry::Box(ScreenBox { min, max }),
                Some(mln_runtime::RenderedQueryGeometry::Box { min: coordinate(min), max: coordinate(max) }),
            ),
            (
                line(vec![min, max]),
                Some(mln_runtime::RenderedQueryGeometry::LineString(vec![coordinate(min), coordinate(max)])),
            ),
            (line(Vec::new()), None),
        ];
        for (geometry, expected) in cases {
            assert_eq!(mln_runtime::RenderedQueryGeometry::try_from(geometry).ok(), expected);
        }
    }
}
