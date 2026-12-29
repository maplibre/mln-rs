//! Convert feature queries and their results at the application boundary.

use std::sync::Arc;

use mln_engine::geo::ScreenCoordinate;
use mln_engine::tile::feature::Feature;
use mln_rpc::api::{QueryGeometry, RenderedFeature, SourceFeature};
use mln_rpc::types::WireScreenPoint;
use mln_style::filter::Filter;

use crate::RenderedQueryGeometry;
use crate::host::error::Error;
use crate::host::{map, parse_thread};

fn point(p: WireScreenPoint) -> ScreenCoordinate {
    ScreenCoordinate::new(p.x, p.y)
}

pub(crate) fn geometry(input: QueryGeometry) -> RenderedQueryGeometry {
    match input {
        QueryGeometry::Point(p) => RenderedQueryGeometry::Point(point(p)),
        QueryGeometry::Box(b) => RenderedQueryGeometry::Box { min: point(b.min), max: point(b.max) },
        QueryGeometry::LineString(points) => RenderedQueryGeometry::LineString(points.into_iter().map(point).collect()),
    }
}

pub(crate) fn filter(handle: u64, json: Option<mln_rpc::api::JsonInput>) -> Result<Option<Filter>, Error> {
    let Some(input) = json
        .map(|json| match json {
            mln_rpc::api::JsonInput::Text(text) => mln_wire::json::JsonInput::Text(text),
            mln_rpc::api::JsonInput::Wire(wire) => mln_wire::json::JsonInput::Wire(wire),
        })
        .filter(|input| !input.is_empty())
    else {
        return Ok(None);
    };
    let functions = Arc::clone(map::resolve(handle)?.map.registry().functions());
    parse_thread::run(move || {
        let document = input
            .parse()
            .map_err(|error| Error::invalid_argument(format!("query filter is not valid JSON: {error}")))?;
        let mut error = mln_style::conversion::Error::default();
        mln_style::filter::convert_filter(&mln_style::conversion::Convertible::from(&document), &functions, &mut error)
            .map(Some)
            .ok_or_else(|| Error::invalid_argument(format!("query filter is invalid: {}", error.message)))
    })?
}

fn feature_json(feature: &Feature) -> String {
    mln_style::feature::geojson::feature_to_string(&feature.to_geojson_feature())
}

pub(crate) fn rendered(feature: Feature) -> RenderedFeature {
    RenderedFeature {
        feature_json: feature_json(&feature),
        layer_id: feature.layer,
        source_id: feature.source,
        source_layer_id: feature.source_layer,
        state: (!feature.state.is_empty()).then(|| mln_style::conversion::feature_object_to_string(&feature.state)),
    }
}

pub(crate) fn source(feature: Feature) -> SourceFeature {
    SourceFeature { feature_json: feature_json(&feature), source_layer_id: feature.source_layer }
}

pub(crate) fn feature_collection(features: &[mln_style::feature::Feature<f64>]) -> String {
    mln_style::feature::geojson::feature_collection_to_string(features)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_feature_collections_have_no_bounding_box() {
        assert_eq!(feature_collection(&[]), r#"{"type":"FeatureCollection","features":[]}"#);
        let point = mln_style::feature::Feature {
            geometry: Some(geo_types::Geometry::Point(geo_types::Point::new(1.0, 2.0))),
            ..mln_style::feature::Feature::default()
        };
        assert_eq!(
            feature_collection(&[point]),
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[1.0,2.0]},"properties":{}}]}"#
        );
    }
}
