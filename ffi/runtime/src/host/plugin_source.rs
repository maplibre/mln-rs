//! Host-provided tile sources. A request owns the tile until one answer or disposal.
//! Tile lifetime is independent of request lifetime, including after a successful answer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mln_builtins::sources::custom::{self, Options, Response};
use mln_engine::source::{TileNecessity, TileReply, TileRequest, TileSourceOptions, TileSourceType, TileTimes};
use mln_engine::storage::chrono::Timestamp;
use mln_rpc::api::events::{Notice, TileTask};
use mln_rpc::api::tiles::{self as wire, TileOutcome};
use mln_rpc::types::WireCanonicalTileId;
use mln_style::error::Error as StyleError;
use mln_style::layer::SourceKind;
use mln_style::tile_id::CanonicalTileID;
use mln_style::tileset::{RasterEncoding, Scheme};

use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::mailbox::Host;
use crate::host::{geo, registry};

struct Subscription {
    host: Host,
    id: u64,
    registered: AtomicBool,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if *self.registered.get_mut() {
            self.host.notify(&Notice::TileSourceReleased(self.id));
        }
    }
}

struct Source {
    subscription: Arc<Subscription>,
    id: String,
    json: String,
    kind: SourceKind,
    options: Options,
}

struct Request {
    source: Arc<Source>,
    tile: TileRequest,
}

static TILE_REQUESTS: HandleTable<Request> = HandleTable::new(HandleKind::TileRequest);

pub(crate) fn dispose_request(request: u64) -> Result<(), Error> {
    TILE_REQUESTS.retire(request).map(drop)
}

impl Source {
    fn key(&self, id: CanonicalTileID) -> wire::SourceTile {
        wire::SourceTile {
            subscription: self.subscription.id,
            source_id: self.id.clone(),
            options_json: self.json.clone(),
            tile_id: WireCanonicalTileId { z: u32::from(id.z), x: id.x, y: id.y },
        }
    }

    fn release(&self, handle: u64, id: CanonicalTileID) {
        self.subscription.host.notify(&Notice::TileReleased(wire::TileRelease { request: handle, tile: self.key(id) }));
    }

    fn fetch(self: &Arc<Self>, tile: TileRequest) {
        if tile.is_cancelled() {
            return;
        }
        let id = tile.id();
        let canonical = tile.canonical();
        let bounds = tile.world().tile_matrix_set().tile_bounds(canonical.z, canonical.x, canonical.y);
        let input = wire::TileFetch {
            tile: self.key(id),
            necessity: match tile.necessity() {
                TileNecessity::Required => wire::TileNecessity::Required,
                TileNecessity::Optional => wire::TileNecessity::Optional,
            },
            projection_name: tile.world().name().to_owned(),
            tile_bounds: wire::CrsBounds {
                min: wire::CrsPoint { x: bounds.min.x, y: bounds.min.y },
                max: wire::CrsPoint { x: bounds.max.x, y: bounds.max.y },
            },
        };
        let request = Arc::new(Request { source: Arc::clone(self), tile });
        let Ok(handle) = TILE_REQUESTS.insert(Arc::clone(&request)) else { return };
        // The second of publication and release sends the release notice.
        // This also orders a release that happens inside a reentrant wake.
        let published_or_released = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&published_or_released);
        let source = Arc::clone(self);
        request.tile.on_release(move || {
            if flag.swap(true, Ordering::AcqRel) {
                source.release(handle, id);
            }
        });
        // An inline answer must be able to take the only remaining reference.
        drop(request);
        if published_or_released.load(Ordering::Acquire) {
            let _ = dispose_request(handle);
            return;
        }
        self.subscription.host.request(
            handle,
            &Notice::TileRequest(TileTask { request: mln_rpc::api::TileRequestHandle(handle), input }),
            &[],
        );
        if published_or_released.swap(true, Ordering::AcqRel) {
            self.release(handle, id);
        }
    }
}

fn options(input: wire::TileSource) -> Result<(String, SourceKind, Options), Error> {
    if input.name.is_empty() || input.name.contains('\0') {
        return Err(Error::invalid_argument("source type name must not be empty or contain NUL"));
    }
    let mut options = Options::default();
    let grid = &mut options.grid;
    if let Some(value) = input.min_zoom {
        grid.zoom_range.min = custom::zoom(value, "min_zoom")?;
    }
    if let Some(value) = input.max_zoom {
        grid.zoom_range.max = custom::zoom(value, "max_zoom")?;
    }
    if let Some(value) = input.tile_size {
        grid.tile_size = TileSourceOptions::tile_size(value)?;
    }
    if let Some(scheme) = input.scheme {
        grid.scheme = match scheme {
            wire::TileScheme::Xyz => Scheme::Xyz,
            wire::TileScheme::Tms => Scheme::Tms,
        };
    }
    grid.bounds = input.bounds.map(geo::bounds).transpose()?;
    if input.attribution.as_ref().is_some_and(|s| s.contains('\0')) {
        return Err(Error::invalid_argument("attribution must not contain NUL"));
    }
    grid.attribution = input.attribution.filter(|s| !s.is_empty());
    grid.fetches_optional = input.fetches_optional.unwrap_or(false);
    let kind = match input.kind {
        wire::TileSourceKind::Geometry(geometry) => {
            let defaults = &mut options.geometry;
            defaults.buffer = geometry.buffer.unwrap_or(defaults.buffer);
            defaults.tolerance = geometry.tolerance.unwrap_or(defaults.tolerance);
            defaults.clip = geometry.clip.unwrap_or(defaults.clip);
            defaults.wrap = geometry.wrap.unwrap_or(defaults.wrap);
            SourceKind::Geometry
        }
        wire::TileSourceKind::Raster => SourceKind::Raster,
        wire::TileSourceKind::RasterDem(encoding) => {
            grid.dem_encoding = match encoding {
                wire::DemEncoding::Mapbox => RasterEncoding::Mapbox,
                wire::DemEncoding::Terrarium => RasterEncoding::Terrarium,
            };
            SourceKind::RasterDem
        }
    };
    options.validate(kind)?;
    Ok((input.name, kind, options))
}

pub(crate) fn register(builder: u64, input: wire::TileSource, host: Host) -> Result<(), Error> {
    let id = input.subscription;
    let (name, kind, defaults) = options(input)?;
    registry::with_builder_and_keep_alive(builder, |inner, keep_alive| {
        let subscription = Arc::new(Subscription { host, id, registered: AtomicBool::new(false) });
        let weak = Arc::downgrade(&subscription);
        TileSourceType::register_json(inner, &name, kind, move |id, json| {
            let subscription = weak.upgrade().ok_or("the source registration expired")?;
            let options = defaults.resolve(kind, json)?;
            let grid = options.grid.clone();
            let source = Arc::new(Source { subscription, id: id.to_owned(), json: json.to_string(), kind, options });
            Ok((grid, move |tile| source.fetch(tile)))
        })?;
        subscription.registered.store(true, Ordering::Release);
        keep_alive.push(subscription);
        Ok(())
    })
}

pub(crate) fn answer(handle: u64, answer: wire::TileAnswer, bytes: &[u8]) -> Result<(), Error> {
    let Request { source, tile } =
        Arc::into_inner(TILE_REQUESTS.remove(handle)?).ok_or_else(|| Error::invalid_state("tile request is in use"))?;
    let response = match answer.outcome {
        TileOutcome::GeoJson => Response::GeoJson(mln_wire::json::JsonSlice::Text(
            std::str::from_utf8(bytes).map_err(|_| Error::invalid_argument("tile GeoJSON must be UTF-8"))?,
        )),
        TileOutcome::GeoJsonWire => Response::GeoJson(mln_wire::json::JsonSlice::Wire(bytes)),
        TileOutcome::Mvt => Response::Mvt(bytes),
        TileOutcome::Mlt => Response::Mlt(bytes),
        TileOutcome::EncodedImage => Response::Image(bytes),
        _ if !bytes.is_empty() => return Err(Error::invalid_argument("unexpected tile payload")),
        TileOutcome::Empty => Response::Empty,
        TileOutcome::Missing => {
            tile.respond(Ok(TileReply::Missing));
            return Ok(());
        }
        TileOutcome::Fail(failure) => {
            let error = StyleError::failed(failure.message);
            if failure.retrying {
                tile.fail_retrying(error);
            } else {
                tile.respond(Err(error));
            }
            return Ok(());
        }
    };
    let timestamp = |ms| Timestamp::from_secs(ms / 1000);
    let times = TileTimes {
        modified: answer.modified_unix_ms.map(timestamp),
        expires: answer.expires_unix_ms.map(timestamp),
        usable_until: None,
    };
    custom::deliver(tile, source.kind, &source.options, response, times)?;
    Ok(())
}
