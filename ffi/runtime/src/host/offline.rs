//! Conversion between storage values and the application protocol.

use geo_types::Geometry;
use mln_engine::storage::chrono::Timestamp;
use mln_engine::storage::offline::{
    OfflineGeometryRegionDefinition, OfflineRegion, OfflineRegionDefinition, OfflineRegionDownloadState,
    OfflineRegionExpiry, OfflineTilePyramidRegionDefinition,
};
use mln_rpc::api::events::DownloadState;
use mln_rpc::api::{GeoBounds, Region, RegionDefinition, RegionExpiry, RegionShape, RegionUpdate};
use mln_rpc::types::WireLatLng;
use mln_style::geo::{LatLng, LatLngBounds};
use mln_style::geometry::for_each_point;

use crate::host::error::Error;
use crate::host::geo;
use crate::{EventMask, OfflineRegionUpdate};

pub(crate) fn region(value: OfflineRegion) -> Region {
    let OfflineRegion { id, definition, metadata } = value;
    let point = |p: LatLng| WireLatLng { latitude: p.latitude(), longitude: p.longitude() };
    let shape = match &definition {
        OfflineRegionDefinition::TilePyramid(pyramid) => RegionShape::TilePyramid(GeoBounds {
            southwest: point(pyramid.bounds.southwest()),
            northeast: point(pyramid.bounds.northeast()),
        }),
        OfflineRegionDefinition::Geometry(shaped) => {
            RegionShape::Geometry(mln_style::feature::geojson::geometry_to_string(&shaped.geometry))
        }
    };
    Region {
        id,
        metadata,
        definition: RegionDefinition {
            style_url: definition.style_url().to_owned(),
            min_zoom: definition.min_zoom(),
            max_zoom: definition.max_zoom(),
            pixel_ratio: definition.pixel_ratio(),
            include_ideographs: definition.include_ideographs(),
            shape,
        },
    }
}

pub(crate) fn regions(values: Vec<OfflineRegion>) -> Vec<Region> {
    values.into_iter().map(region).collect()
}

pub(crate) fn expiry(expiry: OfflineRegionExpiry) -> RegionExpiry {
    let unix_ms = |time: Timestamp| time.secs_since_epoch().saturating_mul(1000);
    RegionExpiry {
        stale_after_unix_ms: expiry.stale_after.map(unix_ms),
        usable_offline_until_unix_ms: expiry.usable_offline_until.map(unix_ms),
        stale_resource_count: expiry.stale_resource_count,
        unusable_resource_count: expiry.unusable_resource_count,
    }
}

/// The bounds of a tile pyramid, whose southwest corner must not be north or
/// east of its northeast corner.
fn bounds(bounds: GeoBounds) -> Result<LatLngBounds, Error> {
    let invalid = || Error::invalid_argument("offline region bounds are invalid");
    let southwest = geo::wire_lat_lng(bounds.southwest).map_err(|_| invalid())?;
    let northeast = geo::wire_lat_lng(bounds.northeast).map_err(|_| invalid())?;
    if southwest.latitude() > northeast.latitude() || southwest.longitude() > northeast.longitude() {
        return Err(invalid());
    }
    Ok(LatLngBounds::hull(southwest, northeast))
}

/// The GeoJSON geometry of a geometry region, parsed on the parse thread. It
/// must have at least one coordinate.
fn geometry(json: &str) -> Result<Geometry<f64>, Error> {
    if json.is_empty() {
        return Err(Error::invalid_argument("geometry must not be empty"));
    }
    let geometry = geo::geometry(json, "geometry")?;
    let mut points = 0usize;
    for_each_point(&geometry, &mut |_| points += 1);
    if points == 0 {
        return Err(Error::invalid_argument("offline region geometry must contain at least one coordinate"));
    }
    Ok(geometry)
}

pub(crate) fn definition(input: RegionDefinition) -> Result<OfflineRegionDefinition, Error> {
    let RegionDefinition { style_url, min_zoom, max_zoom, pixel_ratio, include_ideographs, shape } = input;
    if style_url.is_empty() {
        return Err(Error::invalid_argument("offline region style URL must not be empty"));
    }
    if style_url.contains('\0') {
        return Err(Error::invalid_argument("offline region style URL must not contain embedded NUL"));
    }
    match shape {
        RegionShape::TilePyramid(area) => Ok(OfflineTilePyramidRegionDefinition::new(
            style_url,
            bounds(area)?,
            min_zoom,
            max_zoom,
            pixel_ratio,
            include_ideographs,
        )?
        .into()),
        RegionShape::Geometry(json) => Ok(OfflineGeometryRegionDefinition::new(
            style_url,
            geometry(&json)?,
            min_zoom,
            max_zoom,
            pixel_ratio,
            include_ideographs,
        )?
        .into()),
    }
}

pub(crate) fn update(input: RegionUpdate) -> Result<OfflineRegionUpdate, Error> {
    let download_state = input.download_state.map(|state| match state {
        DownloadState::Active => OfflineRegionDownloadState::Active,
        DownloadState::Inactive => OfflineRegionDownloadState::Inactive,
    });
    let observed_events = input
        .observed_events
        .map(|events| {
            EventMask::from_bits(events).ok_or_else(|| Error::invalid_argument("event mask contains unknown bits"))
        })
        .transpose()?;
    Ok(OfflineRegionUpdate { metadata: input.metadata, download_state, observed_events })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pyramid() -> RegionDefinition {
        RegionDefinition {
            style_url: "custom://style.json".into(),
            min_zoom: 0.0,
            max_zoom: f64::INFINITY,
            pixel_ratio: 2.0,
            include_ideographs: true,
            shape: RegionShape::TilePyramid(GeoBounds {
                southwest: WireLatLng { latitude: 1.0, longitude: 2.0 },
                northeast: WireLatLng { latitude: 3.0, longitude: 4.0 },
            }),
        }
    }

    fn shaped(json: &str) -> RegionDefinition {
        RegionDefinition { shape: RegionShape::Geometry(json.into()), ..pyramid() }
    }

    #[test]
    fn an_expiry_preserves_missing_times_and_converts_seconds_to_milliseconds() {
        assert_eq!(expiry(OfflineRegionExpiry::default()), RegionExpiry::default());
        let value = expiry(OfflineRegionExpiry {
            stale_after: Some(Timestamp::from_secs(10)),
            usable_offline_until: Some(Timestamp::from_secs(20)),
            stale_resource_count: 3,
            unusable_resource_count: 1,
        });
        assert_eq!(value.stale_after_unix_ms, Some(10_000));
        assert_eq!(value.usable_offline_until_unix_ms, Some(20_000));
        assert_eq!((value.stale_resource_count, value.unusable_resource_count), (3, 1));
    }

    fn message(descriptor: &RegionDefinition) -> String {
        definition(descriptor.clone()).unwrap_err().message().to_owned()
    }

    #[test]
    fn a_region_preserves_its_shape_and_binary_metadata() {
        for input in [pyramid(), shaped(r#"{"type":"LineString","coordinates":[[2.0,1.0],[4.0,3.0]]}"#)] {
            let value =
                region(OfflineRegion { id: 7, definition: definition(input.clone()).unwrap(), metadata: vec![0, 255] });
            assert_eq!(value.id, 7);
            assert_eq!(value.metadata, [0, 255]);
            assert_eq!(value.definition, input);
        }
    }

    #[test]
    fn a_definition_needs_ordered_bounds_and_zooms() {
        let mut inverted = pyramid();
        let mut off_globe = pyramid();
        let mut zooms = pyramid();
        let mut ratio = pyramid();
        let mut no_style = pyramid();
        let RegionShape::TilePyramid(area) = &mut inverted.shape else { unreachable!() };
        area.southwest.longitude = 5.0;
        let RegionShape::TilePyramid(area) = &mut off_globe.shape else { unreachable!() };
        area.northeast.latitude = 91.0;
        zooms.min_zoom = 4.0;
        zooms.max_zoom = 2.0;
        ratio.pixel_ratio = f32::NAN;
        no_style.style_url.clear();
        assert_eq!(message(&inverted), "offline region bounds are invalid");
        assert_eq!(message(&off_globe), "offline region bounds are invalid");
        assert_eq!(message(&zooms), "offline region zoom range is invalid");
        assert_eq!(message(&ratio), "offline region pixel ratio is invalid");
        assert_eq!(message(&no_style), "offline region style URL must not be empty");
    }

    #[test]
    fn a_geometry_is_one_geojson_geometry_with_a_coordinate() {
        assert!(message(&shaped("not json")).starts_with("geometry is not valid JSON"));
        assert!(message(&shaped(r#"{"type":"Point"}"#)).starts_with("geometry is invalid"));
        let feature = r#"{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[1,2]}}"#;
        assert_eq!(message(&shaped(feature)), "geometry must contain one GeoJSON Geometry");
        assert_eq!(
            message(&shaped(r#"{"type":"GeometryCollection","geometries":[]}"#)),
            "offline region geometry must contain at least one coordinate"
        );
        assert_eq!(message(&shaped("")), "geometry must not be empty");
    }

    #[test]
    fn a_metadata_clear_is_distinct_from_an_omitted_update() {
        assert_eq!(update(RegionUpdate::default()).unwrap(), OfflineRegionUpdate::default());
        let clear = RegionUpdate { metadata: Some(Vec::new()), ..RegionUpdate::default() };
        assert_eq!(update(clear).unwrap().metadata, Some(Vec::new()));
        assert!(update(RegionUpdate { observed_events: Some(u64::MAX), ..RegionUpdate::default() }).is_err());
    }
}
