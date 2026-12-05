//! Offline regions: the areas of maps whose resources a runtime's cache
//! database keeps for use without the network.

use mln_engine::storage::chrono::Timestamp;
use mln_engine::storage::offline::OfflineRegion;
use mln_runtime::EventMask;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;

use super::LatLngBounds;
use crate::api::runtime::{OfflineRegionDownloadState, OfflineRegionId, OfflineRegionStatus, Runtime, RuntimeEvents};
use crate::vocab::{Completion, Json};
use crate::{ffi, offline};

/// An offline region that covers a rectangle of the map.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct OfflineTilePyramidRegionDefinition {
    /// The style whose resources the region holds. Maps use the region when
    /// they load the same style URL.
    pub style_url: String,
    pub bounds: LatLngBounds,
    pub min_zoom: f64,
    /// Infinity covers every zoom level that the style's sources have.
    pub max_zoom: f64,
    /// The pixel ratio of the images to download, such as 2 for dense
    /// screens.
    pub pixel_ratio: f32,
    /// Whether the region holds the glyphs of CJK ideographs.
    pub include_ideographs: bool,
}

/// An offline region that covers a GeoJSON geometry.
///
/// The fields other than [`geometry`](Self::geometry) mean the same as those
/// of [`OfflineTilePyramidRegionDefinition`].
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct OfflineGeometryRegionDefinition {
    pub style_url: String,
    /// A GeoJSON geometry with at least one coordinate.
    pub geometry: Json,
    pub min_zoom: f64,
    pub max_zoom: f64,
    pub pixel_ratio: f32,
    pub include_ideographs: bool,
}

/// The area, zoom range, and style that an offline region covers.
#[ffi::union(sized)]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum OfflineRegionDefinition {
    TilePyramid(OfflineTilePyramidRegionDefinition) = 1,
    Geometry(OfflineGeometryRegionDefinition) = 2,
}

/// The definition, checked: a style URL, a geometry with a coordinate or
/// bounds whose corners are in order, an ordered zoom range that isn't
/// negative, and a finite pixel ratio that isn't negative.
impl TryFrom<OfflineRegionDefinition> for mln_engine::storage::offline::OfflineRegionDefinition {
    type Error = Error;

    fn try_from(definition: OfflineRegionDefinition) -> Result<Self, Error> {
        Ok(match definition {
            OfflineRegionDefinition::TilePyramid(pyramid) => {
                let corner = |corner| {
                    mln_style::geo::LatLng::try_from(corner)
                        .map_err(|_| Error::invalid_argument("offline region bounds are invalid"))
                };
                let bounds = offline::bounds(corner(pyramid.bounds.southwest)?, corner(pyramid.bounds.northeast)?)?;
                mln_engine::storage::offline::OfflineTilePyramidRegionDefinition::new(
                    offline::style_url(&pyramid.style_url)?,
                    bounds,
                    pyramid.min_zoom,
                    pyramid.max_zoom,
                    pyramid.pixel_ratio,
                    pyramid.include_ideographs,
                )?
                .into()
            }
            OfflineRegionDefinition::Geometry(shaped) => {
                mln_engine::storage::offline::OfflineGeometryRegionDefinition::new(
                    offline::style_url(&shaped.style_url)?,
                    offline::geometry(&shaped.geometry.0)?,
                    shaped.min_zoom,
                    shaped.max_zoom,
                    shaped.pixel_ratio,
                    shaped.include_ideographs,
                )?
                .into()
            }
        })
    }
}

impl From<&mln_engine::storage::offline::OfflineRegionDefinition> for OfflineRegionDefinition {
    fn from(definition: &mln_engine::storage::offline::OfflineRegionDefinition) -> Self {
        let style_url = definition.style_url().to_owned();
        let (min_zoom, max_zoom) = (definition.min_zoom(), definition.max_zoom());
        let (pixel_ratio, include_ideographs) = (definition.pixel_ratio(), definition.include_ideographs());
        match definition {
            mln_engine::storage::offline::OfflineRegionDefinition::TilePyramid(pyramid) => {
                Self::TilePyramid(OfflineTilePyramidRegionDefinition {
                    style_url,
                    bounds: LatLngBounds {
                        southwest: pyramid.bounds.southwest().into(),
                        northeast: pyramid.bounds.northeast().into(),
                    },
                    min_zoom,
                    max_zoom,
                    pixel_ratio,
                    include_ideographs,
                })
            }
            mln_engine::storage::offline::OfflineRegionDefinition::Geometry(shaped) => {
                Self::Geometry(OfflineGeometryRegionDefinition {
                    style_url,
                    geometry: Json(geojson::Geometry::new((&shaped.geometry).into()).to_string()),
                    min_zoom,
                    max_zoom,
                    pixel_ratio,
                    include_ideographs,
                })
            }
        }
    }
}

/// An offline region in the runtime's cache database.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct OfflineRegionInfo {
    pub id: OfflineRegionId,
    pub definition: OfflineRegionDefinition,
    /// The bytes stored with the region, such as its name.
    pub metadata: Vec<u8>,
}

impl From<OfflineRegion> for OfflineRegionInfo {
    fn from(region: OfflineRegion) -> Self {
        Self { id: OfflineRegionId(region.id), definition: (&region.definition).into(), metadata: region.metadata }
    }
}

/// How long the resources that an offline region holds stay usable.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfflineRegionExpiry {
    /// When the first of the region's resources goes stale, which may have
    /// passed. Maps show a stale resource while they check it with the
    /// server, unless it must be checked first, and the region's download
    /// refreshes it. Without it, no resource ever goes stale.
    #[ffi(bit = 0)]
    pub stale_after_unix_ms: Option<i64>,
    /// When the first of the region's resources that the server requires
    /// checking once stale stops being usable without the server, which may
    /// have passed. Refresh the region before then to keep all of it usable
    /// offline. Without it, every resource stays usable offline.
    #[ffi(bit = 1)]
    pub usable_offline_until_unix_ms: Option<i64>,
    /// The resources that are stale now, tiles included.
    pub stale_resource_count: u64,
    /// The stale resources that maps can't use now without the server.
    pub unusable_resource_count: u64,
}

impl From<mln_engine::storage::offline::OfflineRegionExpiry> for OfflineRegionExpiry {
    fn from(expiry: mln_engine::storage::offline::OfflineRegionExpiry) -> Self {
        let unix_ms = |time: Timestamp| time.secs_since_epoch().saturating_mul(1000);
        Self {
            stale_after_unix_ms: expiry.stale_after.map(unix_ms),
            usable_offline_until_unix_ms: expiry.usable_offline_until.map(unix_ms),
            stale_resource_count: expiry.stale_resource_count,
            unusable_resource_count: expiry.unusable_resource_count,
        }
    }
}

#[ffi::export]
impl Runtime {
    /// Creates an offline region in the runtime's cache database.
    ///
    /// `metadata` holds any bytes to store with the region, such as its name.
    /// The region doesn't download until
    /// [`Runtime::set_offline_region_download_state`] makes its download
    /// active.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the definition has no style URL,
    ///   bounds whose corners are off the globe or out of order, a geometry
    ///   that isn't a GeoJSON geometry with a coordinate, a negative or
    ///   reversed zoom range, or a negative or infinite pixel ratio.
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    #[ffi(execution = operation)]
    pub fn create_offline_region(
        &self,
        definition: OfflineRegionDefinition,
        metadata: &[u8],
    ) -> Result<Completion<OfflineRegionInfo>, Error> {
        let definition = mln_engine::storage::offline::OfflineRegionDefinition::try_from(definition)?;
        let created = self.inner().offline().create_region(definition, metadata.to_vec())?;
        Ok(created.map(OfflineRegionInfo::from))
    }

    /// Reads the offline region `region_id`, or none when the cache database
    /// has no region with that ID.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    #[ffi(execution = query)]
    pub fn get_offline_region(
        &self,
        region_id: OfflineRegionId,
    ) -> Result<Completion<Option<OfflineRegionInfo>>, Error> {
        let region = self.inner().offline().region(region_id.0)?;
        Ok(region.map(|region| region.map(OfflineRegionInfo::from)))
    }

    /// Lists the offline regions in the runtime's cache database.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    #[ffi(execution = query)]
    pub fn list_offline_regions(&self) -> Result<Completion<Vec<OfflineRegionInfo>>, Error> {
        let regions = self.inner().offline().regions()?;
        Ok(regions.map(|regions| regions.into_iter().map(OfflineRegionInfo::from).collect()))
    }

    /// Copies the offline regions of another cache database into the
    /// runtime's cache database.
    ///
    /// A region whose definition and metadata match one that the runtime's
    /// database already has isn't copied again. The result lists the
    /// runtime's copy of each region in the other database.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `side_database_path` isn't a
    ///   readable database file.
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    #[ffi(execution = operation)]
    pub fn merge_offline_regions(&self, side_database_path: &str) -> Result<Completion<Vec<OfflineRegionInfo>>, Error> {
        let regions = self.inner().offline().merge_regions(side_database_path)?;
        Ok(regions.map(|regions| regions.into_iter().map(OfflineRegionInfo::from).collect()))
    }

    /// Replaces the metadata of the offline region `region_id`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = operation)]
    pub fn update_offline_region_metadata(
        &self,
        region_id: OfflineRegionId,
        metadata: &[u8],
    ) -> Result<Completion<OfflineRegionInfo>, Error> {
        let updated = self.inner().offline().update_region_metadata(region_id.0, metadata.to_vec())?;
        Ok(updated.map(OfflineRegionInfo::from))
    }

    /// Reads the download progress of the offline region `region_id`.
    ///
    /// While the download is active, the counts cover what it has visited.
    /// Once it's inactive, they cover every resource the region holds,
    /// including those that only earlier versions of its style listed, so the
    /// completed counts can exceed the required counts.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = query)]
    pub fn get_offline_region_status(
        &self,
        region_id: OfflineRegionId,
    ) -> Result<Completion<OfflineRegionStatus>, Error> {
        let status = self.inner().offline().region_status(region_id.0)?;
        Ok(status.map(|status| OfflineRegionStatus::from(&status)))
    }

    /// Reads how long the resources of the offline region `region_id` stay
    /// usable.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = query)]
    pub fn get_offline_region_expiry(
        &self,
        region_id: OfflineRegionId,
    ) -> Result<Completion<OfflineRegionExpiry>, Error> {
        let expiry = self.inner().offline().region_expiry(region_id.0)?;
        Ok(expiry.map(OfflineRegionExpiry::from))
    }

    /// Selects the events that the runtime reports about the download of the
    /// offline region `region_id`.
    ///
    /// `events` holds events of [`RuntimeEvents::ALL_RUNTIME_EVENTS`] and
    /// replaces the region's previous selection. No events stops the
    /// region's events.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `events` holds a map's event.
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = operation)]
    pub fn set_offline_region_observed(
        &self,
        region_id: OfflineRegionId,
        events: RuntimeEvents,
    ) -> Result<Completion<()>, Error> {
        self.inner().offline().set_region_observed(region_id.0, EventMask::from(events))
    }

    /// Starts or pauses the download of the offline region `region_id`.
    ///
    /// A download fetches the resources that the region lacks, and checks
    /// those that are stale with the server, keeping each stored copy until
    /// its refresh arrives. Setting the state that the download already has
    /// does nothing. A download stops when the runtime closes.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = operation)]
    pub fn set_offline_region_download_state(
        &self,
        region_id: OfflineRegionId,
        state: OfflineRegionDownloadState,
    ) -> Result<Completion<()>, Error> {
        self.inner().offline().set_region_download_state(region_id.0, state)
    }

    /// Makes each resource of the offline region `region_id` stale, so maps
    /// check it with the server when they next use it.
    ///
    /// The region keeps its resources, and maps show them while they check
    /// them, except those that the server requires checking first. Starting
    /// the region's download again checks every resource with the server. If
    /// the style or a TileJSON document is then missing or invalid, the
    /// download reports an offline region response error and goes on from the
    /// stored copy. Resources that the current style no longer lists stay in
    /// the region until it's deleted.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = operation)]
    pub fn invalidate_offline_region(&self, region_id: OfflineRegionId) -> Result<Completion<()>, Error> {
        self.inner().offline().invalidate_region(region_id.0)
    }

    /// Deletes the offline region `region_id` from the runtime's cache
    /// database.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    /// - [`ErrorKind::Unsupported`] without a cache database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the cache database has no region
    ///   `region_id`.
    #[ffi(execution = operation)]
    pub fn delete_offline_region(&self, region_id: OfflineRegionId) -> Result<Completion<()>, Error> {
        self.inner().offline().delete_region(region_id.0)
    }
}

#[cfg(test)]
mod tests {
    use mln_style::error::ErrorKind;

    use super::*;
    use crate::api::map::LatLng;

    fn pyramid() -> OfflineTilePyramidRegionDefinition {
        OfflineTilePyramidRegionDefinition {
            style_url: "custom://style.json".to_owned(),
            bounds: LatLngBounds {
                southwest: LatLng { latitude: 1.0, longitude: 2.0 },
                northeast: LatLng { latitude: 3.0, longitude: 4.0 },
            },
            min_zoom: 0.0,
            max_zoom: f64::INFINITY,
            pixel_ratio: 2.0,
            include_ideographs: true,
        }
    }

    fn checked(
        definition: OfflineRegionDefinition,
    ) -> Result<mln_engine::storage::offline::OfflineRegionDefinition, Error> {
        mln_engine::storage::offline::OfflineRegionDefinition::try_from(definition)
    }

    #[test]
    fn a_checked_definition_reads_back_as_it_was_given() {
        let line = r#"{"type":"LineString","coordinates":[[2.0,1.0],[4.0,3.0]]}"#;
        let geometry = OfflineGeometryRegionDefinition {
            style_url: "custom://style.json".to_owned(),
            geometry: Json(line.to_owned()),
            min_zoom: 5.0,
            max_zoom: 6.0,
            pixel_ratio: 1.0,
            include_ideographs: false,
        };
        for given in [OfflineRegionDefinition::TilePyramid(pyramid()), OfflineRegionDefinition::Geometry(geometry)] {
            let mut read = OfflineRegionDefinition::from(&checked(given.clone()).unwrap());
            // The geometry reads back as the same JSON value, which may be
            // written differently.
            if let (OfflineRegionDefinition::Geometry(read), OfflineRegionDefinition::Geometry(given)) =
                (&mut read, &given)
            {
                let value = |json: &Json| serde_json::from_str::<serde_json::Value>(&json.0).unwrap();
                assert_eq!(value(&read.geometry), value(&given.geometry));
                read.geometry = given.geometry.clone();
            }
            assert_eq!(read, given);
        }
    }

    #[test]
    fn a_definition_needs_a_style_ordered_bounds_and_zooms_and_a_finite_ratio() {
        type Spoil = fn(&mut OfflineTilePyramidRegionDefinition);
        let cases: [(Spoil, &str); 5] = [
            (|pyramid| pyramid.bounds.southwest.longitude = 5.0, "offline region bounds are invalid"),
            (|pyramid| pyramid.bounds.northeast.latitude = 91.0, "offline region bounds are invalid"),
            (|pyramid| (pyramid.min_zoom, pyramid.max_zoom) = (4.0, 2.0), "offline region zoom range is invalid"),
            (|pyramid| pyramid.pixel_ratio = f32::NAN, "offline region pixel ratio is invalid"),
            (|pyramid| pyramid.style_url.clear(), "offline region style URL must not be empty"),
        ];
        for (spoil, message) in cases {
            let mut definition = pyramid();
            spoil(&mut definition);
            let error = checked(OfflineRegionDefinition::TilePyramid(definition)).unwrap_err();
            assert_eq!((error.kind, error.message.as_str()), (ErrorKind::InvalidArgument, message));
        }
    }

    #[test]
    fn an_expiry_gives_its_times_in_unix_milliseconds() {
        let expiry = OfflineRegionExpiry::from(mln_engine::storage::offline::OfflineRegionExpiry {
            stale_after: Some(Timestamp::from_secs(10)),
            stale_resource_count: 3,
            unusable_resource_count: 1,
            ..Default::default()
        });
        let expected = OfflineRegionExpiry {
            stale_after_unix_ms: Some(10_000),
            usable_offline_until_unix_ms: None,
            stale_resource_count: 3,
            unusable_resource_count: 1,
        };
        assert_eq!(expiry, expected);
    }
}
