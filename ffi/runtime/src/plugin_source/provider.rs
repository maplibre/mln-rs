//! The tiles of plugin sources: a registered type's style sources, each map's
//! origin of their tiles, and the provider that asks the host for each tile
//! once, however many of the map's tiles wait for it, caches its answer, and
//! asks again when the map reloads it.

use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use mln_builtins::sources::geojson::TileFeatures;
use mln_engine::exec::pool::{Pool, TaskGroup};
use mln_engine::map::MapMode;
use mln_engine::source::dynamic::{
    DynamicLoadContext, DynamicOrigin, DynamicOriginUpdate, DynamicSourceHandler, DynamicSourceType, DynamicTileItem,
    DynamicWorldCopy,
};
use mln_engine::source::{Cover, Replier, SourceSummary, TileNecessity, TileTimes};
use mln_engine::storage::Data;
use mln_engine::storage::chrono::Timestamp;
use mln_engine::tile::tile_range::TileRange;
use mln_engine::tile::{MltTile, MvtTile, OverscaledTileID, TileData};
use mln_style::Source;
use mln_style::crs::{WorldBox, WorldMapping};
use mln_style::error::{Error, ErrorKind};
use mln_style::geo::LatLngBounds;
use mln_style::hash::HashMap;
use mln_style::layer::SourceKind;
use mln_style::source::dynamic::{DynamicSourceData, DynamicSourceParser, DynamicStyleSourceType};
use mln_style::source::{SourceInstance, SourceTypeInfo};
use mln_style::tile_id::CanonicalTileID;
use mln_style::tileset::Scheme;
use parking_lot::Mutex;

use super::{SourceTiles, attach, detach, register_source_type};
use crate::api::plugin_source::{
    PluginSourceFetchTileCallback, PluginTileFetchInfo, PluginTileNecessity, PluginTileResponse, PluginTileTimes,
    TileRequest,
};
use crate::api::projection::{CrsBounds, CrsPoint};
use crate::api::style::CanonicalTileId;
use crate::custom_source::{self, InstanceConfig, SourceTypeConfig, TileOptions, resolve_instance_config};
use crate::log_target;
use crate::vocab::{Completion, Json};

/// A host's source type: the callback that its tiles' fetches go to. The
/// registry keeps it alive, and so do the type's sources while a map holds
/// them and its tile requests until the host answers or drops them.
pub(crate) struct SourceHandler {
    pub(crate) callback: Box<dyn PluginSourceFetchTileCallback>,
}

/// Registers the source type `name`, with the defaults of `config`, whose
/// tiles `handler` fetches, after checking that `builder` has no type of
/// that name: only a registration that succeeds leaks the type's
/// process-lifetime state.
///
/// # Errors
///
/// [`ErrorKind::AlreadyExists`] when `builder` has a source type named
/// `name`, and [`ErrorKind::InvalidArgument`] when the library refuses the
/// type.
pub(crate) fn register(
    builder: &mut mln_engine::RegistryBuilder,
    name: String,
    config: SourceTypeConfig,
    handler: &Arc<SourceHandler>,
) -> Result<(), Error> {
    if builder.has_source_type(&name) {
        return Err(Error::new(ErrorKind::AlreadyExists, format!("source type '{name}' is already registered")));
    }
    let defaults = Arc::new(config);
    let name: &'static str = Box::leak(name.into_boxed_str());
    let parser_defaults = Arc::clone(&defaults);
    let parser: DynamicSourceParser =
        Arc::new(move |json: &str| resolve_instance_config(&parser_defaults, json).map(drop));
    let style_type = DynamicStyleSourceType::leak(
        SourceTypeInfo { name, layer_kind: defaults.layer_kind, from_json: true },
        Some(parser),
    )
    .map_err(|e| Error::invalid_argument(e.to_string()))?;
    let source_handler = Arc::new(PluginSourceHandler { defaults, handler: Arc::downgrade(handler) });
    let source_type =
        DynamicSourceType::leak(style_type, source_handler).map_err(|e| Error::invalid_argument(e.to_string()))?;
    builder.add_dynamic_source_type(source_type).map_err(|e| Error::invalid_argument(e.to_string()))?;
    register_source_type(name);
    Ok(())
}

fn flip_y_if_tms(tile: CanonicalTileID, scheme: Scheme) -> CanonicalTileID {
    match scheme {
        Scheme::Xyz => tile,
        Scheme::Tms => {
            let max_y = (1u64 << tile.z) - 1;
            CanonicalTileID::new(tile.z, tile.x, (max_y - u64::from(tile.y)) as u32)
        }
    }
}

fn tile_times(times: PluginTileTimes) -> TileTimes {
    TileTimes {
        modified: times.modified_unix_ms.map(|ms| Timestamp::from_secs(ms / 1000)),
        expires: times.expires_unix_ms.map(|ms| Timestamp::from_secs(ms / 1000)),
        usable_until: None,
    }
}

// ---------------------------------------------------------------------------
// Tile requests
// ---------------------------------------------------------------------------

/// What resolves a request's cancellation.
type Resolve = Box<dyn FnOnce(Result<bool, Error>) + Send>;

/// Whether the library cancelled a request, and the host's wait for it.
#[derive(Default)]
struct Cancellation {
    cancelled: bool,
    waiter: Option<Resolve>,
}

/// What a [`TileRequest`] and its clones share: the fetch until it's
/// answered, and its cancellation.
pub(crate) struct RequestState {
    pending: Mutex<Option<PendingTileRequest>>,
    cancellation: Mutex<Cancellation>,
    /// Keeps the host's callback alive while it may still be answered.
    _handler: Arc<SourceHandler>,
}

impl RequestState {
    /// Answers the request with `response`. A response that the request's
    /// source can't take fails the tile, as dropping the request does.
    pub(crate) fn deliver(&self, response: PluginTileResponse) -> Result<(), Error> {
        let pending =
            self.pending.lock().take().ok_or_else(|| Error::invalid_state("the tile request was answered"))?;
        let waiter = self.cancellation.lock().waiter.take();
        if let Some(waiter) = waiter {
            waiter(Ok(false));
        }
        pending.answer(response)
    }

    /// Completes once the library cancels the request, or the request is
    /// answered or dropped first.
    pub(crate) fn cancellation(&self) -> Result<Completion<bool>, Error> {
        if self.pending.lock().is_none() {
            return Err(Error::invalid_state("the tile request was answered"));
        }
        let mut cancellation = self.cancellation.lock();
        if cancellation.cancelled {
            return Ok(Completion::ready(Ok(true)));
        }
        if cancellation.waiter.is_some() {
            return Err(Error::invalid_state("an earlier cancellation of the tile request is pending"));
        }
        let (completion, resolve) = Completion::channel();
        cancellation.waiter = Some(Box::new(resolve));
        Ok(completion)
    }

    fn cancel(&self) {
        let waiter = {
            let mut cancellation = self.cancellation.lock();
            cancellation.cancelled = true;
            cancellation.waiter.take()
        };
        if let Some(waiter) = waiter {
            waiter(Ok(true));
        }
    }
}

impl Drop for RequestState {
    fn drop(&mut self) {
        if let Some(waiter) = self.cancellation.get_mut().waiter.take() {
            waiter(Ok(false));
        }
    }
}

/// A fetch that the host hasn't answered. Dropping it unanswered fails the
/// tile.
struct PendingTileRequest {
    provider: Weak<PluginProvider>,
    tile_id: CanonicalTileID,
    request_id: u64,
    layer_kind: SourceKind,
    tile_options: Arc<TileOptions>,
    world: WorldMapping,
    answered: bool,
}

impl PendingTileRequest {
    fn answer(mut self, response: PluginTileResponse) -> Result<(), Error> {
        let geometry = |kind: &str| {
            if self.layer_kind == SourceKind::Geometry {
                Ok(())
            } else {
                Err(Error::invalid_argument(format!("a {kind} tile answers only a geometry source's request")))
            }
        };
        let answer = match response {
            PluginTileResponse::GeoJson(payload) => {
                geometry("GeoJSON")?;
                let times = tile_times(payload.times);
                let geojson = custom_source::parse_tile_geojson(&payload.json.0)?;
                self.answered = true;
                if let Some(provider) = self.provider.upgrade() {
                    let (tile_id, request_id) = (self.tile_id, self.request_id);
                    let tile_options = Arc::clone(&self.tile_options);
                    let world = self.world.clone();
                    provider.deliver_answer_with(tile_id, request_id, move || {
                        let features = Arc::new(custom_source::tile_features(geojson, &tile_id, &tile_options, &world));
                        CachedTileAnswer::Features(features, times)
                    });
                }
                return Ok(());
            }
            PluginTileResponse::Mvt(payload) => {
                geometry("MVT")?;
                let data = (!payload.bytes.is_empty()).then(|| Arc::new(payload.bytes));
                CachedTileAnswer::Mvt(data, tile_times(payload.times))
            }
            PluginTileResponse::Mlt(payload) => {
                geometry("MLT")?;
                let data = (!payload.bytes.is_empty()).then(|| Arc::new(payload.bytes));
                CachedTileAnswer::Mlt(data, tile_times(payload.times))
            }
            PluginTileResponse::EncodedImage(payload) => {
                if payload.bytes.is_empty() {
                    return Err(Error::invalid_argument("image bytes must not be empty"));
                }
                let times = tile_times(payload.times);
                match self.layer_kind {
                    SourceKind::Raster => CachedTileAnswer::Raster(Arc::new(payload.bytes), times),
                    SourceKind::RasterDem => CachedTileAnswer::Dem(Arc::new(payload.bytes), times),
                    SourceKind::Geometry | SourceKind::None | SourceKind::Any => {
                        return Err(Error::invalid_argument(
                            "an encoded image answers only a raster or raster DEM source's request",
                        ));
                    }
                }
            }
            PluginTileResponse::Empty(times) => CachedTileAnswer::Empty(tile_times(times)),
            PluginTileResponse::Missing => CachedTileAnswer::Missing,
            PluginTileResponse::Error(error) => {
                self.answered = true;
                if let Some(provider) = self.provider.upgrade() {
                    provider.set_tile_error(
                        self.tile_id,
                        self.request_id,
                        Error::failed(error.message),
                        error.retrying,
                    );
                }
                return Ok(());
            }
        };
        self.answered = true;
        if let Some(provider) = self.provider.upgrade() {
            provider.deliver_answer(self.tile_id, self.request_id, answer);
        }
        Ok(())
    }
}

impl Drop for PendingTileRequest {
    fn drop(&mut self) {
        if !self.answered
            && let Some(provider) = self.provider.upgrade()
        {
            provider.set_tile_error(
                self.tile_id,
                self.request_id,
                Error::failed("tile request was released without an answer"),
                false,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Tile subscription, dedup, caching & invalidation provider
// ---------------------------------------------------------------------------

type SubscriberKey = u64;

#[derive(Clone)]
enum CachedTileAnswer {
    Features(Arc<TileFeatures>, TileTimes),
    Mvt(Option<Data>, TileTimes),
    Mlt(Option<Data>, TileTimes),
    Raster(Data, TileTimes),
    Dem(Data, TileTimes),
    Empty(TileTimes),
    Missing,
}

enum PluginReply {
    Deliver { item: Option<DynamicTileItem>, times: TileTimes },
    Missing,
    Error { error: Error, retrying: bool },
    Stale,
}

impl CachedTileAnswer {
    fn to_reply(&self) -> PluginReply {
        match self {
            Self::Features(features, times) => PluginReply::Deliver {
                item: Some(DynamicTileItem::Geometry(TileData::Features(Arc::clone(features)))),
                times: *times,
            },
            Self::Mvt(data, times) => PluginReply::Deliver {
                item: data.as_ref().map(|d| DynamicTileItem::Geometry(TileData::Mvt(MvtTile::new(Arc::clone(d))))),
                times: *times,
            },
            Self::Mlt(data, times) => PluginReply::Deliver {
                item: data.as_ref().map(|d| DynamicTileItem::Geometry(TileData::Mlt(MltTile::new(Arc::clone(d))))),
                times: *times,
            },
            Self::Raster(data, times) => {
                PluginReply::Deliver { item: Some(DynamicTileItem::Raster(Arc::clone(data))), times: *times }
            }
            Self::Dem(data, times) => {
                PluginReply::Deliver { item: Some(DynamicTileItem::Dem(Arc::clone(data))), times: *times }
            }
            Self::Empty(times) => PluginReply::Deliver { item: None, times: *times },
            Self::Missing => PluginReply::Missing,
        }
    }
}

struct Subscriber {
    key: SubscriberKey,
    replier: Replier<Box<dyn Any + Send>>,
    /// Whether this subscriber actively wants the tile loaded.
    active: bool,
    /// The necessity of this subscriber (`Required` wins over `Optional`).
    necessity: TileNecessity,
}

impl Subscriber {
    fn send(&self, reply: PluginReply) {
        self.replier.send(Box::new(reply));
    }
}

#[derive(Default)]
struct TileState {
    subscribers: Vec<Subscriber>,
    /// Active fetch request ID if a fetch is in flight.
    active_request: Option<u64>,
}

impl TileState {
    fn find(&mut self, key: SubscriberKey) -> Option<&mut Subscriber> {
        self.subscribers.iter_mut().find(|s| s.key == key)
    }

    fn wants_fetch(&self) -> bool {
        self.subscribers.iter().any(|s| s.active)
    }

    fn effective_necessity(&self) -> TileNecessity {
        if self.subscribers.iter().any(|s| s.active && s.necessity == TileNecessity::Required) {
            TileNecessity::Required
        } else {
            TileNecessity::Optional
        }
    }
}

enum Region<'a> {
    LngLat(LatLngBounds),
    World { world_box: WorldBox, world: &'a WorldMapping },
}

impl Region<'_> {
    fn tile_range(&self, z: u8) -> TileRange {
        match self {
            Self::LngLat(bounds) => TileRange::from_lat_lng_bounds(bounds, z),
            Self::World { world_box, world } => TileRange::from_world_box_for(world, world_box, z, z),
        }
    }
}

/// A call to the host that the loader decided on, which the provider makes
/// once the loader's lock is released.
enum HostCall {
    Fetch {
        tile_id: CanonicalTileID,
        necessity: TileNecessity,
        request_id: u64,
    },
    /// Cancels the request of this ID, which the map no longer waits for.
    Cancel(u64),
}

struct TileLoader {
    tile_states: HashMap<CanonicalTileID, TileState>,
    data_cache: HashMap<CanonicalTileID, CachedTileAnswer>,
    next_request_id: u64,
    calls: Vec<HostCall>,
}

impl TileLoader {
    fn new() -> Self {
        Self { tile_states: HashMap::default(), data_cache: HashMap::default(), next_request_id: 1, calls: Vec::new() }
    }

    fn alloc_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    fn fetch_tile(
        &mut self,
        tile_id: &OverscaledTileID,
        key: SubscriberKey,
        replier: Replier<Box<dyn Any + Send>>,
        necessity: TileNecessity,
    ) {
        let canonical = tile_id.canonical;
        let state = self.tile_states.entry(canonical).or_default();
        let index = if let Some(index) = state.subscribers.iter().position(|s| s.key == key) {
            state.subscribers[index].active = true;
            state.subscribers[index].necessity = necessity;
            state.subscribers[index].replier = replier;
            index
        } else {
            state.subscribers.push(Subscriber { key, replier, active: true, necessity });
            state.subscribers.len() - 1
        };
        if let Some(cached) = self.data_cache.get(&canonical) {
            let sub = &state.subscribers[index];
            sub.send(cached.to_reply());
        } else if state.active_request.is_none() {
            let eff = state.effective_necessity();
            let req_id = self.alloc_request_id();
            if let Some(state) = self.tile_states.get_mut(&canonical) {
                state.active_request = Some(req_id);
            }
            self.calls.push(HostCall::Fetch { tile_id: canonical, necessity: eff, request_id: req_id });
        }
    }

    fn cancel_tile(&mut self, tile_id: &OverscaledTileID, key: SubscriberKey) {
        let canonical = tile_id.canonical;
        let Some(state) = self.tile_states.get_mut(&canonical) else {
            return;
        };
        let Some(sub) = state.find(key) else {
            return;
        };
        if !sub.active {
            return;
        }
        sub.active = false;
        self.cancel_if_unneeded(&canonical);
    }

    fn remove_tile(&mut self, tile_id: &OverscaledTileID, key: SubscriberKey) {
        let canonical = tile_id.canonical;
        let Some(state) = self.tile_states.get_mut(&canonical) else {
            return;
        };
        let Some(index) = state.subscribers.iter().position(|s| s.key == key) else {
            return;
        };
        let removed = state.subscribers.remove(index);
        let now_empty = state.subscribers.is_empty();
        if removed.active {
            self.cancel_if_unneeded(&canonical);
        }
        if now_empty {
            self.data_cache.remove(&canonical);
            self.tile_states.remove(&canonical);
        }
    }

    fn is_active_request(&self, tile_id: &CanonicalTileID, request_id: u64) -> bool {
        self.tile_states
            .get(tile_id)
            .is_some_and(|state| state.wants_fetch() && state.active_request == Some(request_id))
    }

    fn deliver_answer(&mut self, tile_id: &CanonicalTileID, request_id: u64, answer: CachedTileAnswer) {
        let Some(state) = self.tile_states.get_mut(tile_id) else {
            return;
        };
        if !state.wants_fetch() || state.active_request != Some(request_id) {
            return;
        }
        state.active_request = None;
        for sub in &state.subscribers {
            sub.send(answer.to_reply());
        }
        self.data_cache.insert(*tile_id, answer);
    }

    fn set_tile_error(&mut self, tile_id: &CanonicalTileID, request_id: u64, error: &Error, retrying: bool) {
        let Some(state) = self.tile_states.get_mut(tile_id) else {
            return;
        };
        if !state.wants_fetch() || state.active_request != Some(request_id) {
            return;
        }
        state.active_request = None;
        for sub in &state.subscribers {
            sub.send(PluginReply::Error { error: error.clone(), retrying });
        }
        self.data_cache.remove(tile_id);
    }

    fn invalidate_tile(&mut self, tile_id: &CanonicalTileID) -> bool {
        self.data_cache.remove(tile_id);
        if let Some(state) = self.tile_states.remove(tile_id) {
            self.invalidate(&state);
            true
        } else {
            false
        }
    }

    fn invalidate_region(&mut self, region: &Region<'_>) -> bool {
        let mut tile_ranges: HashMap<u8, TileRange> = HashMap::default();
        let intersecting: Vec<CanonicalTileID> = self
            .tile_states
            .keys()
            .filter(|tile_id| {
                tile_ranges.entry(tile_id.z).or_insert_with(|| region.tile_range(tile_id.z)).contains(tile_id)
            })
            .copied()
            .collect();
        self.data_cache.retain(|tile_id, _| {
            !tile_ranges.entry(tile_id.z).or_insert_with(|| region.tile_range(tile_id.z)).contains(tile_id)
        });
        let invalidated = !intersecting.is_empty();
        for tile_id in intersecting {
            self.invalidate_tile(&tile_id);
        }
        invalidated
    }

    fn invalidate_all(&mut self) {
        let all: Vec<CanonicalTileID> = self.tile_states.keys().copied().collect();
        for tile_id in all {
            self.invalidate_tile(&tile_id);
        }
        self.data_cache.clear();
    }

    /// Makes the subscribers of a tile that `state` was refetch it, and
    /// cancels the fetch that the tile waited for, whose answer no
    /// subscriber takes now.
    fn invalidate(&mut self, state: &TileState) {
        for sub in &state.subscribers {
            sub.send(PluginReply::Stale);
        }
        if let Some(request_id) = state.active_request {
            self.calls.push(HostCall::Cancel(request_id));
        }
    }

    fn cancel_if_unneeded(&mut self, tile_id: &CanonicalTileID) {
        let Some(state) = self.tile_states.get_mut(tile_id) else {
            return;
        };
        if !state.wants_fetch()
            && let Some(request_id) = state.active_request.take()
        {
            self.calls.push(HostCall::Cancel(request_id));
        }
    }
}

struct PluginProvider {
    handler: Arc<SourceHandler>,
    source_id: String,
    options_json: String,
    layer_kind: SourceKind,
    scheme: Scheme,
    tile_options: Arc<TileOptions>,
    world: WorldMapping,
    loader: Mutex<TileLoader>,
    /// The requests that the host has, by ID, which the provider cancels.
    requests: Mutex<HashMap<u64, Weak<RequestState>>>,
    calls: TaskGroup,
    this: Weak<Self>,
}

impl PluginProvider {
    fn new(
        handler: Arc<SourceHandler>,
        source_id: &str,
        options_json: &str,
        layer_kind: SourceKind,
        config: &InstanceConfig,
        world: WorldMapping,
        pool: &Pool,
    ) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            handler,
            source_id: source_id.to_owned(),
            options_json: options_json.to_owned(),
            layer_kind,
            scheme: config.scheme,
            tile_options: Arc::clone(&config.tile_options),
            world,
            loader: Mutex::new(TileLoader::new()),
            requests: Mutex::new(HashMap::default()),
            calls: TaskGroup::serial(pool),
            this: Weak::clone(this),
        })
    }

    fn fetch_tile(
        &self,
        tile_id: OverscaledTileID,
        key: SubscriberKey,
        replier: Replier<Box<dyn Any + Send>>,
        necessity: TileNecessity,
    ) {
        self.with_loader(move |loader| loader.fetch_tile(&tile_id, key, replier, necessity));
    }

    fn cancel_tile(&self, tile_id: OverscaledTileID, key: SubscriberKey) {
        self.with_loader(move |loader| loader.cancel_tile(&tile_id, key));
    }

    fn remove_tile(&self, tile_id: OverscaledTileID, key: SubscriberKey) {
        self.with_loader(move |loader| loader.remove_tile(&tile_id, key));
    }

    fn deliver_answer(&self, tile_id: CanonicalTileID, request_id: u64, answer: CachedTileAnswer) {
        self.with_loader(move |loader| loader.deliver_answer(&tile_id, request_id, answer));
    }

    fn deliver_answer_with(
        &self,
        tile_id: CanonicalTileID,
        request_id: u64,
        make: impl FnOnce() -> CachedTileAnswer + Send + 'static,
    ) {
        self.call(move |provider| {
            if provider.loader.lock().is_active_request(&tile_id, request_id) {
                let answer = make();
                provider.locked(|loader| loader.deliver_answer(&tile_id, request_id, answer));
            }
        });
    }

    fn set_tile_error(&self, tile_id: CanonicalTileID, request_id: u64, error: Error, retrying: bool) {
        self.with_loader(move |loader| loader.set_tile_error(&tile_id, request_id, &error, retrying));
    }

    fn invalidate_tile(self: &Arc<Self>, external_tile: CanonicalTileID) -> bool {
        let canonical = flip_y_if_tms(external_tile, self.scheme);
        self.locked_async_calls(|loader| loader.invalidate_tile(&canonical))
    }

    fn invalidate_region(self: &Arc<Self>, bounds: LatLngBounds) -> bool {
        let region = if self.world.is_mercator() {
            Region::LngLat(bounds)
        } else {
            Region::World { world_box: self.world.lng_lat_box_to_world_box(&bounds), world: &self.world }
        };
        self.locked_async_calls(|loader| loader.invalidate_region(&region))
    }

    /// Invalidates every active tile synchronously and delivers any queued
    /// cancellations asynchronously, keeping `self` alive until the task
    /// finishes even if the origin has already dropped its provider reference
    /// on `clear_tiles()`.
    fn invalidate_all(self: &Arc<Self>) {
        self.locked_async_calls(TileLoader::invalidate_all);
    }

    fn with_loader(&self, change: impl FnOnce(&mut TileLoader) + Send + 'static) {
        self.call(move |provider| provider.locked(change));
    }

    /// Mutates the loader synchronously under the lock so tile-store replies
    /// (`PluginReply::Stale`) are queued before the map command returns, while
    /// dispatching any host callbacks asynchronously on `self.calls`.
    fn locked_async_calls<R>(self: &Arc<Self>, change: impl FnOnce(&mut TileLoader) -> R) -> R {
        let (result, calls) = {
            let mut loader = self.loader.lock();
            let result = change(&mut loader);
            (result, core::mem::take(&mut loader.calls))
        };
        if !calls.is_empty() {
            let provider = Arc::clone(self);
            self.calls.spawn(move || provider.dispatch_calls(calls));
        }
        result
    }

    fn locked(&self, change: impl FnOnce(&mut TileLoader)) {
        let calls = {
            let mut loader = self.loader.lock();
            change(&mut loader);
            core::mem::take(&mut loader.calls)
        };
        self.dispatch_calls(calls);
    }

    fn dispatch_calls(&self, calls: Vec<HostCall>) {
        for call in calls {
            match call {
                HostCall::Fetch { tile_id, necessity, request_id } => {
                    self.dispatch_fetch(tile_id, necessity, request_id);
                }
                HostCall::Cancel(request_id) => {
                    let request = self.requests.lock().remove(&request_id).and_then(|request| request.upgrade());
                    if let Some(request) = request {
                        request.cancel();
                    }
                }
            }
        }
    }

    fn dispatch_fetch(&self, tile_id: CanonicalTileID, necessity: TileNecessity, request_id: u64) {
        let pending = PendingTileRequest {
            provider: Weak::clone(&self.this),
            tile_id,
            request_id,
            layer_kind: self.layer_kind,
            tile_options: Arc::clone(&self.tile_options),
            world: self.world.clone(),
            answered: false,
        };
        let request = Arc::new(RequestState {
            pending: Mutex::new(Some(pending)),
            cancellation: Mutex::default(),
            _handler: Arc::clone(&self.handler),
        });
        {
            let mut requests = self.requests.lock();
            requests.retain(|_, request| request.strong_count() > 0);
            requests.insert(request_id, Arc::downgrade(&request));
        }
        let bounds = self.world.tile_matrix_set().tile_bounds(tile_id.z, tile_id.x, tile_id.y);
        let host_tile = flip_y_if_tms(tile_id, self.scheme);
        let info = PluginTileFetchInfo {
            source_id: self.source_id.clone(),
            options_json: Json(self.options_json.clone()),
            tile_id: CanonicalTileId { z: u32::from(host_tile.z), x: host_tile.x, y: host_tile.y },
            necessity: match necessity {
                TileNecessity::Required => PluginTileNecessity::Required,
                TileNecessity::Optional => PluginTileNecessity::Optional,
            },
            projection_name: self.world.name().to_owned(),
            tile_bounds: CrsBounds {
                min: CrsPoint { x: bounds.min.x, y: bounds.min.y },
                max: CrsPoint { x: bounds.max.x, y: bounds.max.y },
            },
        };
        self.handler.callback.fetch(info, TileRequest::new(request));
    }

    fn call(&self, call: impl FnOnce(&Self) + Send + 'static) {
        let this = Weak::clone(&self.this);
        self.calls.spawn(move || {
            if let Some(provider) = this.upgrade() {
                call(&provider);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Per-SourceInstance controller map for invalidation commands
// ---------------------------------------------------------------------------

struct SourceController {
    provider: Mutex<Option<Weak<PluginProvider>>>,
    invalidate_epoch: AtomicU64,
    clear_epoch: AtomicU64,
}

impl SourceController {
    fn new() -> Self {
        Self { provider: Mutex::new(None), invalidate_epoch: AtomicU64::new(0), clear_epoch: AtomicU64::new(0) }
    }

    fn set_provider(&self, provider: Option<&Arc<PluginProvider>>) {
        *self.provider.lock() = provider.map(Arc::downgrade);
    }

    fn current_provider(&self) -> Option<Arc<PluginProvider>> {
        self.provider.lock().as_ref().and_then(Weak::upgrade)
    }

    fn invalidate_epoch(&self) -> u64 {
        self.invalidate_epoch.load(Ordering::Acquire)
    }

    fn clear_epoch(&self) -> u64 {
        self.clear_epoch.load(Ordering::Acquire)
    }
}

impl SourceTiles for SourceController {
    fn invalidate_tile(&self, tile: CanonicalTileID) {
        if let Some(provider) = self.current_provider()
            && provider.invalidate_tile(tile)
        {
            self.invalidate_epoch.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn invalidate_region(&self, bounds: LatLngBounds) {
        if let Some(provider) = self.current_provider()
            && provider.invalidate_region(bounds)
        {
            self.invalidate_epoch.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn clear_tiles(&self) {
        self.clear_epoch.fetch_add(1, Ordering::AcqRel);
        if let Some(provider) = self.current_provider() {
            provider.invalidate_all();
        }
    }
}

fn register_controller(instance: SourceInstance, controller: &Arc<SourceController>) {
    let tiles: Arc<dyn SourceTiles> = Arc::<SourceController>::clone(controller);
    attach(instance, &tiles);
}

fn unregister_controller(instance: SourceInstance, controller: &Arc<SourceController>) {
    let tiles: Arc<dyn SourceTiles> = Arc::<SourceController>::clone(controller);
    detach(instance, &tiles);
}

// ---------------------------------------------------------------------------
// DynamicOrigin implementation
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum Subscription {
    Unsubscribed,
    Subscribed { id: OverscaledTileID, key: SubscriberKey, replier: Replier<Box<dyn Any + Send>> },
    Stale { id: OverscaledTileID, key: SubscriberKey },
}

impl Subscription {
    fn key(&self) -> Option<(OverscaledTileID, SubscriberKey)> {
        match self {
            Self::Subscribed { id, key, .. } | Self::Stale { id, key } => Some((*id, *key)),
            Self::Unsubscribed => None,
        }
    }
}

struct PluginTile {
    provider: Option<Arc<PluginProvider>>,
    subscription: Subscription,
}

impl Drop for PluginTile {
    fn drop(&mut self) {
        if let (Some(provider), Some((id, key))) = (&self.provider, self.subscription.key()) {
            provider.remove_tile(id, key);
        }
    }
}

struct PluginOrigin {
    defaults: Arc<SourceTypeConfig>,
    handler: Option<Arc<SourceHandler>>,
    source: Option<Source>,
    config: Option<InstanceConfig>,
    options_json: Option<String>,
    provider: Option<Arc<PluginProvider>>,
    world: Option<WorldMapping>,
    keys: SubscriberKey,
    controller: Arc<SourceController>,
    registered_instance: Option<SourceInstance>,
    seen_invalidate_epoch: u64,
    seen_clear_epoch: u64,
}

impl Drop for PluginOrigin {
    fn drop(&mut self) {
        self.controller.set_provider(None);
        if let Some(instance) = self.registered_instance.take() {
            unregister_controller(instance, &self.controller);
        }
    }
}

impl PluginOrigin {
    fn new(defaults: Arc<SourceTypeConfig>, handler: Option<Arc<SourceHandler>>, source: &Source) -> Self {
        let controller = Arc::new(SourceController::new());
        let instance = source.instance();
        register_controller(instance, &controller);
        Self {
            defaults,
            handler,
            source: None,
            config: None,
            options_json: None,
            provider: None,
            world: None,
            keys: 0,
            controller,
            registered_instance: Some(instance),
            seen_invalidate_epoch: 0,
            seen_clear_epoch: 0,
        }
    }

    fn subscribe_and_fetch(&mut self, tile: &mut PluginTile, cx: &mut DynamicLoadContext<'_, '_>) {
        let Some(provider) = &tile.provider else {
            return;
        };
        let necessity = cx.necessity();
        match &tile.subscription {
            Subscription::Subscribed { id, key, replier } => {
                provider.fetch_tile(*id, *key, replier.clone(), necessity);
            }
            Subscription::Stale { .. } | Subscription::Unsubscribed => {
                self.keys += 1;
                let (id, key, replier) = (*cx.id(), self.keys, cx.begin_load());
                provider.fetch_tile(id, key, replier.clone(), necessity);
                tile.subscription = Subscription::Subscribed { id, key, replier };
            }
        }
    }
}

impl DynamicOrigin for PluginOrigin {
    fn kind(&self) -> SourceKind {
        self.defaults.layer_kind
    }

    fn update(&mut self, update: &mut DynamicOriginUpdate<'_>) -> Option<Cover> {
        let source = update.source();
        let data = DynamicSourceData::recover(source)?;
        let instance = source.instance();
        if self.registered_instance != Some(instance) {
            if let Some(old) = self.registered_instance.replace(instance) {
                unregister_controller(old, &self.controller);
            }
            register_controller(instance, &self.controller);
        }

        let previous = self.source.replace(source.clone());
        let same = previous.as_ref().is_some_and(|p| Source::ptr_eq(p, source));
        let options_json = data.options_json();
        let new_config = if same && self.config.is_some() {
            self.config.clone()?
        } else {
            match resolve_instance_config(&self.defaults, options_json) {
                Ok(cfg) => cfg,
                Err(msg) => {
                    tracing::error!(
                        target: log_target::GENERAL,
                        source_id = source.id(),
                        error = %msg,
                        "plugin source has invalid options"
                    );
                    return None;
                }
            }
        };
        let differs = self.config.as_ref() != Some(&new_config);
        let options_changed = self.options_json.as_deref() != Some(options_json);
        let world = update.map().world.clone();
        let new_world = self.world.as_ref() != Some(&world);
        let invalidate_epoch = self.controller.invalidate_epoch();
        let invalidated = invalidate_epoch != self.seen_invalidate_epoch;
        if invalidated {
            self.seen_invalidate_epoch = invalidate_epoch;
        }
        let clear_epoch = self.controller.clear_epoch();
        let cleared = clear_epoch != self.seen_clear_epoch;
        if cleared {
            self.seen_clear_epoch = clear_epoch;
        }

        if (!same && (differs || options_changed)) || new_world || cleared {
            update.clear_tiles();
            self.provider = None;
        } else if invalidated && update.map().mode != MapMode::Continuous {
            // Static/tile renders wait for tile completion; drop settled tile
            // entries so a subsequent still-image render waits for the refetch.
            update.clear_tiles();
        }
        if self.provider.is_none()
            && let Some(handler) = &self.handler
        {
            let provider = PluginProvider::new(
                Arc::clone(handler),
                source.id(),
                options_json,
                self.defaults.layer_kind,
                &new_config,
                world.clone(),
                update.pool(),
            );
            self.controller.set_provider(Some(&provider));
            self.provider = Some(provider);
        }
        if self.defaults.layer_kind == SourceKind::RasterDem {
            update.set_encoding(new_config.dem_encoding);
        }
        self.world = Some(world);
        self.config = Some(new_config.clone());
        if options_changed {
            self.options_json = Some(options_json.to_owned());
        }

        let (round_zoom, overscale) = match self.defaults.layer_kind {
            SourceKind::Geometry => (false, true),
            SourceKind::Raster | SourceKind::RasterDem | SourceKind::None | SourceKind::Any => (true, false),
        };
        Some(Cover {
            tile_size: new_config.tile_size,
            zoom_range: new_config.zoom_range,
            bounds: new_config.bounds,
            round_zoom,
            overscale,
            prefetch: true,
            synchronous: false,
        })
    }

    fn start(&mut self, _cx: &mut DynamicLoadContext<'_, '_>, _copy: Option<DynamicWorldCopy<'_>>) -> Box<dyn Any> {
        Box::new(PluginTile { provider: self.provider.clone(), subscription: Subscription::Unsubscribed })
    }

    fn receive(&mut self, tile: &mut dyn Any, reply: Box<dyn Any + Send>, cx: &mut DynamicLoadContext<'_, '_>) {
        let Ok(reply) = reply.downcast::<PluginReply>() else {
            return;
        };
        match *reply {
            PluginReply::Deliver { item, times } => {
                cx.set_times(times);
                cx.deliver(item);
            }
            PluginReply::Missing => cx.missing(),
            PluginReply::Error { error, retrying } => {
                if retrying {
                    cx.fail_retrying(error);
                } else {
                    cx.fail(error);
                }
            }
            PluginReply::Stale => {
                if let Some(tile) = tile.downcast_mut::<PluginTile>()
                    && let Subscription::Subscribed { id, key, .. } = tile.subscription
                {
                    tile.subscription = Subscription::Stale { id, key };
                }
                cx.changed();
            }
        }
    }

    fn set_necessity(&mut self, tile: &mut dyn Any, previous: TileNecessity, cx: &mut DynamicLoadContext<'_, '_>) {
        let Some(tile) = tile.downcast_mut::<PluginTile>() else {
            return;
        };
        let Some(provider) = tile.provider.clone() else {
            return;
        };
        let fetches_optional = self.config.as_ref().is_some_and(|c| c.fetches_optional);
        let unchanged = previous == cx.necessity();
        if unchanged && matches!(tile.subscription, Subscription::Subscribed { .. }) {
            return;
        }
        let should_fetch = fetches_optional || cx.necessity() == TileNecessity::Required;
        if should_fetch {
            self.subscribe_and_fetch(tile, cx);
        } else if !cx.is_renderable()
            && let Subscription::Subscribed { key, .. } | Subscription::Stale { key, .. } = tile.subscription
        {
            provider.cancel_tile(*cx.id(), key);
        }
    }

    fn retry(&mut self, tile: &mut dyn Any, cx: &mut DynamicLoadContext<'_, '_>) {
        let Some(tile) = tile.downcast_mut::<PluginTile>() else {
            return;
        };
        let fetches_optional = self.config.as_ref().is_some_and(|c| c.fetches_optional);
        if fetches_optional || cx.necessity() == TileNecessity::Required {
            self.subscribe_and_fetch(tile, cx);
        }
    }
}

// ---------------------------------------------------------------------------
// DynamicSourceHandler
// ---------------------------------------------------------------------------

/// A registered type's handler, which the library leaks with the type. It
/// holds the host's callback weakly: the registries that hold the type and
/// the type's sources keep the callback alive.
struct PluginSourceHandler {
    defaults: Arc<SourceTypeConfig>,
    handler: Weak<SourceHandler>,
}

impl DynamicSourceHandler for PluginSourceHandler {
    fn supply(&self, source: &Source) -> Box<dyn DynamicOrigin> {
        Box::new(PluginOrigin::new(Arc::clone(&self.defaults), self.handler.upgrade(), source))
    }

    fn attribution(&self, source: &Source) -> Option<String> {
        let json = DynamicSourceData::recover(source).map_or("{}", DynamicSourceData::options_json);
        let cfg = resolve_instance_config(&self.defaults, json).ok()?;
        cfg.attribution
    }

    fn summary(&self, source: &Source) -> SourceSummary {
        let json = DynamicSourceData::recover(source).map_or("{}", DynamicSourceData::options_json);
        let tile_size = resolve_instance_config(&self.defaults, json).ok().map(|cfg| cfg.tile_size);
        SourceSummary { tile_size, ..SourceSummary::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tms_flip_round_trips_and_matches_tms_row() {
        let xyz = CanonicalTileID::new(2, 1, 0);
        let tms = flip_y_if_tms(xyz, Scheme::Tms);
        assert_eq!(tms, CanonicalTileID::new(2, 1, 3));
        assert_eq!(flip_y_if_tms(tms, Scheme::Tms), xyz);
        assert_eq!(flip_y_if_tms(xyz, Scheme::Xyz), xyz);
    }
}
