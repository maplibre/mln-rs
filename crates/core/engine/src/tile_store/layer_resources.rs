//! The store of the files that dynamic layer types load and decode
//! ([`LayerResource`]), on the render thread.
//!
//! A tile that reaches the render thread asks the store for the resources
//! its buckets name (`hold`). The store keeps one resource per layer type,
//! plugin-defined `kind`, and URL, which it holds weakly: the tiles (or
//! layers) own them, and a resource no holder keeps is gone. It fetches each
//! URL once through the map's [`FileSource`], however many layer types or
//! sub-resource requests share it, and decodes it once per `(layer_type,
//! kind, url)` on [`TileWorkers`] (`Job::Resource`), which runs on worker
//! threads natively and on Web Workers in the browser.
//!
//! A decoder may ask for secondary files (`JobResult::ResourceNeeds`), such as
//! `.bin` buffers and textures referenced by a `.gltf` document. The store
//! resolves relative paths against the parent URL, enforces the parent's
//! local-file trust boundary, fetches the secondary files through
//! `FileSource`, and submits the decode again with them attached. Raw bytes
//! drop as soon as decoding finishes or fails.
//!
//! A load that fails leaves the resource failed while tiles hold it. A tile
//! that asks for it afterwards, after the failure, loads it again if the
//! failure is one that a retry may fix. A load whose waiters all dropped is
//! cancelled (`sweep`).

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};

use mln_style::collections::{VecMap, VecSet};
use mln_style::error::Error;
use mln_style::hash::HashMap;

use crate::layer::dynamic::DynamicLayerType;
use crate::layer::layer_resource::{
    DrawResourceRef, HeldResources, LayerResource, LayoutResource, LayoutResourceKey, ResourceState, SubResourceBytes,
    resolve_sub_resource_url,
};
use crate::layer::layer_type::ErasedLayerType;
use crate::render::events::RendererEvent;
use crate::storage::constants::{FILE_PROTOCOL, MBTILES_PROTOCOL, PMTILES_PROTOCOL};
use crate::storage::response::Reason;
use crate::storage::{FileSource, Request, Resource, Response};
use crate::tile_store::inbox::{InboxSender, TileEvent};
use crate::worker::job::{Job, JobId, JobResult, Run};
use crate::worker::tile_workers::{Jobs, Lane};
use crate::{Registry, log_target};

/// Maximum number of `ResourceNeeds` sub-resource rounds per resource decode.
const MAX_SUB_RESOURCE_ROUNDS: u8 = 4;

/// Maximum total sub-resources a single resource decode may request.
const MAX_SUB_RESOURCES: usize = 64;

/// The answer to a load: the file's bytes, or why it failed.
pub(crate) type LoadResult = Result<Arc<Vec<u8>>, LoadFailure>;

/// Why a load failed, and whether loading again may work.
#[derive(Debug)]
pub(crate) struct LoadFailure {
    error: Error,
    retry: bool,
}

/// What a store needs to load files.
pub(crate) struct LoadCx<'a> {
    pub(crate) file_source: Option<&'a Arc<dyn FileSource>>,
    pub(crate) inbox: &'a InboxSender,
}

/// Keeps a waiting tile's layout resources alive while they load or decode.
#[derive(Default)]
pub(crate) struct LayerResourceWait {
    held: Vec<Arc<LayerResource>>,
    /// The revision at which this wait began, so a retryable failure older
    /// than `since` retries once while a fresh failure settles the wait.
    since: Option<u64>,
}

/// Settled layout resources for one tile's layout resume.
pub(crate) struct ResolvedLayerResources {
    pub(crate) resources: VecMap<LayoutResourceKey, Option<Arc<LayoutResource>>>,
    pub(crate) failed: VecSet<LayoutResourceKey>,
    /// Keeps the underlying `LayerResource`s alive while the resumed tile
    /// layout runs so `LAYOUT | DRAW` resources are still cached when
    /// `hold_resources` claims them on install.
    pub(crate) held: Vec<Arc<LayerResource>>,
}

#[derive(Default)]
pub(crate) struct LayerResourceStore {
    /// Every live resource, by its layer type's address, format `kind`, URL,
    /// and whether the store refused the URL for coming from tile data, so
    /// that a refusal doesn't fail the same URL from the style.
    resources: HashMap<(usize, u32, String, bool), Weak<LayerResource>>,
    /// The loads in flight, by resolved URL.
    loads: HashMap<String, Load>,
    /// Active decode pipelines, keyed by `Arc::as_ptr(&resource).addr()`.
    decodes: HashMap<usize, DecodeState>,
    /// Resource addresses ready to submit as `Job::Resource` on `TileWorkers`.
    queued_decodes: VecDeque<usize>,
    /// In-flight `Job::Resource` jobs, mapping `job_id` to resource address.
    in_flight_jobs: HashMap<u64, usize>,
    /// Layout resources that failed while a tile was waiting for them, so
    /// loading them later triggers a tile relayout.
    failed_layouts: VecSet<LayoutResourceKey>,
    /// Previously failed layout resources that have loaded since the last
    /// [`take_recovered`](Self::take_recovered).
    recovered: VecSet<LayoutResourceKey>,
    requests: u64,
    next_job_id: u64,
    /// The ids of loaded resources ([`ResourceState::Loaded`]).
    loaded: u64,
    /// Counts the changes of resources' states.
    revision: u64,
    events: Vec<RendererEvent>,
}

struct Load {
    id: u64,
    /// Dropping it cancels the load.
    _request: Request,
    /// The resources waiting for this URL (primary or sub-resource).
    waiters: Vec<LoadWaiter>,
}

enum LoadWaiter {
    Primary { resource: Weak<LayerResource>, from_tile_data: bool },
    Sub { resource: Weak<LayerResource>, request: String, url: String },
}

impl LoadWaiter {
    fn is_alive(&self) -> bool {
        match self {
            LoadWaiter::Primary { resource, .. } | LoadWaiter::Sub { resource, .. } => resource.strong_count() > 0,
        }
    }
}

struct DecodeState {
    resource: Weak<LayerResource>,
    bytes: Arc<Vec<u8>>,
    from_tile_data: bool,
    sub_resources: Vec<SubResourceBytes>,
    pending_subs: Vec<(String, String)>,
    rounds: u8,
    in_flight: Option<(u64, Lane)>,
}

impl LayerResourceStore {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn take_events(&mut self) -> Vec<RendererEvent> {
        std::mem::take(&mut self.events)
    }

    /// Layout resources that loaded after a prior failure.
    pub(crate) fn take_recovered(&mut self) -> VecSet<LayoutResourceKey> {
        std::mem::take(&mut self.recovered)
    }

    /// Resolves `wants`, the layout resources a waiting tile needs, once every
    /// one has loaded or failed; returns `None` while any is still loading or
    /// decoding. `wait` keeps them alive meanwhile.
    pub(crate) fn resolve(
        &mut self,
        wants: &VecMap<LayoutResourceKey, bool>,
        wait: &mut LayerResourceWait,
        registry: &Registry,
        cx: &LoadCx<'_>,
    ) -> Option<ResolvedLayerResources> {
        if wants.is_empty() {
            wait.held.clear();
            return Some(ResolvedLayerResources { resources: VecMap::new(), failed: VecSet::new(), held: Vec::new() });
        }
        let since = *wait.since.get_or_insert(self.revision + 1);
        let mut resolved = ResolvedLayerResources { resources: VecMap::new(), failed: VecSet::new(), held: Vec::new() };
        let mut held = Vec::with_capacity(wants.len());
        for (key, &from_tile_data) in wants {
            let Some(layer_type) = registry.layer_type(&key.layer_type).and_then(ErasedLayerType::dynamic) else {
                resolved.resources.insert(key.clone(), None);
                resolved.failed.insert(key.clone());
                continue;
            };
            let entry = DrawResourceRef { kind: key.kind, url: key.url.clone(), from_tile_data };
            let resource = self.resource(layer_type, &entry, since, cx);
            match resource.state() {
                ResourceState::Loading => {}
                ResourceState::Loaded { layout, .. } => {
                    resolved.resources.insert(key.clone(), Some(layout));
                }
                ResourceState::Failed { .. } => {
                    resolved.resources.insert(key.clone(), None);
                    resolved.failed.insert(key.clone());
                    self.failed_layouts.insert(key.clone());
                }
            }
            held.push(resource);
        }
        if resolved.resources.len() < wants.len() {
            wait.held = held;
            return None;
        }
        wait.held.clear();
        resolved.held = held;
        Some(resolved)
    }

    /// The resources of `refs`, which a bucket of `layer_type` names, at the
    /// same indexes. Loads those not loaded yet.
    pub(crate) fn hold(
        &mut self,
        layer_type: &'static DynamicLayerType,
        refs: &[DrawResourceRef],
        cx: &LoadCx<'_>,
    ) -> HeldResources {
        let now = self.revision + 1;
        HeldResources(refs.iter().map(|entry| self.resource(layer_type, entry, now, cx)).collect())
    }

    /// The resource of `entry` for `layer_type`, which loads again if it
    /// failed before revision `since` and a retry may work.
    fn resource(
        &mut self,
        layer_type: &'static DynamicLayerType,
        entry: &DrawResourceRef,
        since: u64,
        cx: &LoadCx<'_>,
    ) -> Arc<LayerResource> {
        let refused = entry.from_tile_data && reads_local_files(&entry.url);
        let key = (std::ptr::from_ref(layer_type).addr(), entry.kind, entry.url.clone(), refused);
        if let Some(resource) = self.resources.get(&key).and_then(Weak::upgrade) {
            if matches!(resource.state(), ResourceState::Failed { retry: true }) && resource.revision() < since {
                self.load_primary(&resource, entry.from_tile_data, cx);
            }
            return resource;
        }
        let resource = Arc::new(LayerResource::new(layer_type, entry.kind, entry.url.clone()));
        self.resources.insert(key, Arc::downgrade(&resource));
        if refused {
            let error = Error::failed("a URL from tile data can't name a local file");
            self.fail(&resource, &error, false);
        } else {
            self.load_primary(&resource, entry.from_tile_data, cx);
        }
        resource
    }

    /// Loads `resource`'s primary file, unless a load of its URL is in flight
    /// already, which it then waits for.
    fn load_primary(&mut self, resource: &Arc<LayerResource>, from_tile_data: bool, cx: &LoadCx<'_>) {
        let addr = Arc::as_ptr(resource).addr();
        self.remove_decode(addr);
        self.set_state(resource, ResourceState::Loading);
        let url = resource.url().to_owned();
        if !self.start_fetch(&url, LoadWaiter::Primary { resource: Arc::downgrade(resource), from_tile_data }, cx) {
            self.fail(resource, &Error::failed("the map has no file source"), false);
        }
    }

    /// Starts (or joins) a `FileSource` fetch for `url` with `waiter`.
    /// Returns `false` when the map has no file source.
    fn start_fetch(&mut self, url: &str, waiter: LoadWaiter, cx: &LoadCx<'_>) -> bool {
        if let Some(load) = self.loads.get_mut(url) {
            load.waiters.push(waiter);
            return true;
        }
        let Some(file_source) = cx.file_source else {
            return false;
        };
        self.requests += 1;
        let id = self.requests;
        let inbox = cx.inbox.clone();
        let callback_url = url.to_owned();
        // Only the first answer applies. A revalidation's not-modified isn't
        // an answer.
        let mut answered = false;
        let (request, responder) = Request::new(move |response: Response| {
            if response.not_modified || std::mem::replace(&mut answered, true) {
                return;
            }
            inbox.send(TileEvent::LayerResource { url: callback_url.clone(), id, result: load_result(response) });
        });
        self.loads.insert(url.to_owned(), Load { id, _request: request, waiters: vec![waiter] });
        file_source.load(&Resource::plugin(url), responder);
        true
    }

    /// Takes in the answer to load `id` of `url`. Queues ready resources for
    /// worker decoding (submitted in `drive`). Returns `true` if any resource
    /// settled (failed) directly here.
    pub(crate) fn take_response(&mut self, url: &str, id: u64, result: LoadResult) -> bool {
        if self.loads.get(url).is_none_or(|load| load.id != id) {
            return false;
        }
        let Some(load) = self.loads.remove(url) else { return false };
        let mut settled = false;
        match result {
            Ok(bytes) => {
                for waiter in load.waiters {
                    match waiter {
                        LoadWaiter::Primary { resource, from_tile_data } => {
                            let Some(resource) = resource.upgrade() else { continue };
                            let addr = Arc::as_ptr(&resource).addr();
                            self.remove_decode(addr);
                            self.decodes.insert(
                                addr,
                                DecodeState {
                                    resource: Arc::downgrade(&resource),
                                    bytes: Arc::clone(&bytes),
                                    from_tile_data,
                                    sub_resources: Vec::new(),
                                    pending_subs: Vec::new(),
                                    rounds: 0,
                                    in_flight: None,
                                },
                            );
                            self.queued_decodes.push_back(addr);
                        }
                        LoadWaiter::Sub { resource, request, url } => {
                            let Some(resource) = resource.upgrade() else { continue };
                            let addr = Arc::as_ptr(&resource).addr();
                            let Some(state) = self.decodes.get_mut(&addr) else { continue };
                            if let Some(pos) =
                                state.pending_subs.iter().position(|(req, u)| req == &request && u == &url)
                            {
                                state.pending_subs.swap_remove(pos);
                                if !state.sub_resources.iter().any(|sub| sub.request == request) {
                                    state.sub_resources.push(SubResourceBytes {
                                        request,
                                        url,
                                        bytes: Arc::clone(&bytes),
                                    });
                                }
                                if state.pending_subs.is_empty() && state.in_flight.is_none() {
                                    self.queued_decodes.push_back(addr);
                                }
                            }
                        }
                    }
                }
            }
            Err(failure) => {
                for waiter in load.waiters {
                    let resource = match waiter {
                        LoadWaiter::Primary { resource, .. } | LoadWaiter::Sub { resource, .. } => resource,
                    };
                    let Some(resource) = resource.upgrade() else { continue };
                    let addr = Arc::as_ptr(&resource).addr();
                    self.remove_decode(addr);
                    self.fail(&resource, &failure.error, failure.retry);
                    settled = true;
                }
            }
        }
        settled
    }

    /// Submits queued `Job::Resource` decodes onto `jobs` while lanes have room.
    pub(crate) fn drive(&mut self, jobs: &mut Jobs, inbox: &InboxSender) {
        while let Some(&addr) = self.queued_decodes.front() {
            let Some(state) = self.decodes.get(&addr) else {
                self.queued_decodes.pop_front();
                continue;
            };
            if state.in_flight.is_some() || !state.pending_subs.is_empty() {
                self.queued_decodes.pop_front();
                continue;
            }
            let Some(resource) = state.resource.upgrade() else {
                self.queued_decodes.pop_front();
                self.decodes.remove(&addr);
                continue;
            };
            let Some(lane) = jobs.lane() else {
                break;
            };
            self.queued_decodes.pop_front();
            self.next_job_id += 1;
            let job_id = self.next_job_id;
            let (bytes, sub_resources) = {
                let Some(state) = self.decodes.get_mut(&addr) else { continue };
                state.in_flight = Some((job_id, lane));
                (Arc::clone(&state.bytes), state.sub_resources.clone())
            };
            self.in_flight_jobs.insert(job_id, addr);
            let run = Run {
                id: JobId::Resource(job_id),
                job: Job::Resource {
                    layer_type: resource.layer_type(),
                    kind: resource.kind(),
                    url: resource.url().to_owned(),
                    bytes,
                    sub_resources,
                },
                superseded: Arc::new(AtomicBool::new(false)),
            };
            jobs.submit(lane, run, inbox);
        }
    }

    /// Applies the worker's reply to `JobId::Resource(job_id)`. Returns `true`
    /// if the resource settled (loaded or failed), so the tile store should
    /// request a redraw.
    pub(crate) fn take_decoded(&mut self, job_id: u64, result: JobResult, cx: &LoadCx<'_>) -> bool {
        let Some(addr) = self.in_flight_jobs.remove(&job_id) else {
            return false;
        };
        let Some(state) = self.decodes.get_mut(&addr) else {
            return false;
        };
        if state.in_flight.is_none_or(|(id, _)| id != job_id) {
            return false;
        }
        state.in_flight = None;
        let Some(resource) = state.resource.upgrade() else {
            self.decodes.remove(&addr);
            return false;
        };

        match result {
            JobResult::Resource(mut decoded) => {
                self.decodes.remove(&addr);
                let key = LayoutResourceKey {
                    layer_type: resource.layer_type().style_type().info().name.to_owned(),
                    kind: resource.kind(),
                    url: resource.url().to_owned(),
                };
                if self.failed_layouts.remove(&key) {
                    self.recovered.insert(key);
                }
                self.loaded += 1;
                let id = self.loaded;
                let layout = Arc::new(LayoutResource { id, bytes: std::mem::take(&mut decoded.layout) });
                self.set_state(&resource, ResourceState::Loaded { id, value: Arc::new(decoded), layout });
                true
            }
            JobResult::ResourceNeeds(requests) => self.handle_sub_resources(addr, &resource, requests, cx),
            JobResult::Failed(error) => {
                self.decodes.remove(&addr);
                self.fail(&resource, &error, false);
                true
            }
            JobResult::Laid(_)
            | JobResult::NeedsDeps(_)
            | JobResult::NeedsData
            | JobResult::Raster(_)
            | JobResult::Dem(_) => {
                self.decodes.remove(&addr);
                self.fail(&resource, &Error::failed("a resource decode job answered as a tile job"), false);
                true
            }
        }
    }

    /// Re-queues any in-flight resource decodes that were running on `lane`.
    pub(crate) fn lane_lost(&mut self, lane: Lane) {
        let lost: Vec<(u64, usize)> = self
            .in_flight_jobs
            .iter()
            .filter_map(|(&job_id, &addr)| {
                let state = self.decodes.get(&addr)?;
                (state.in_flight == Some((job_id, lane))).then_some((job_id, addr))
            })
            .collect();
        for (job_id, addr) in lost {
            self.in_flight_jobs.remove(&job_id);
            if let Some(state) = self.decodes.get_mut(&addr) {
                state.in_flight = None;
                if state.resource.strong_count() > 0 && state.pending_subs.is_empty() {
                    self.queued_decodes.push_back(addr);
                }
            }
        }
    }

    /// Re-queues every in-flight resource decode (called when `TileWorkers`
    /// are replaced).
    pub(crate) fn workers_replaced(&mut self) {
        let jobs = std::mem::take(&mut self.in_flight_jobs);
        for (_, addr) in jobs {
            if let Some(state) = self.decodes.get_mut(&addr) {
                state.in_flight = None;
                if state.resource.strong_count() > 0 && state.pending_subs.is_empty() {
                    self.queued_decodes.push_back(addr);
                }
            }
        }
    }

    fn handle_sub_resources(
        &mut self,
        addr: usize,
        resource: &Arc<LayerResource>,
        requests: Vec<String>,
        cx: &LoadCx<'_>,
    ) -> bool {
        let (from_tile_data, next_round, existing_count, to_fetch) = {
            let Some(state) = self.decodes.get(&addr) else { return false };
            let next_round = state.rounds.saturating_add(1);
            let mut to_fetch = Vec::new();
            for request in requests {
                if state.sub_resources.iter().any(|sub| sub.request == request) {
                    continue;
                }
                to_fetch.push(request);
            }
            (state.from_tile_data, next_round, state.sub_resources.len(), to_fetch)
        };

        if to_fetch.is_empty() {
            self.decodes.remove(&addr);
            self.fail(
                resource,
                &Error::failed("decode_resource requested sub-resources that were already provided"),
                false,
            );
            return true;
        }
        if next_round > MAX_SUB_RESOURCE_ROUNDS {
            self.decodes.remove(&addr);
            self.fail(resource, &Error::failed("decode_resource exceeded maximum sub-resource depth"), false);
            return true;
        }
        if existing_count + to_fetch.len() > MAX_SUB_RESOURCES {
            self.decodes.remove(&addr);
            self.fail(resource, &Error::failed("decode_resource exceeded maximum sub-resource count"), false);
            return true;
        }

        let parent_url = resource.url();
        let mut resolved = Vec::with_capacity(to_fetch.len());
        for request in to_fetch {
            let url = match resolve_sub_resource_url(parent_url, &request) {
                Ok(url) => url,
                Err(error) => {
                    self.decodes.remove(&addr);
                    self.fail(resource, &error, false);
                    return true;
                }
            };
            if from_tile_data && reads_local_files(&url) {
                self.decodes.remove(&addr);
                self.fail(resource, &Error::failed("a sub-resource of tile data can't name a local file"), false);
                return true;
            }
            resolved.push((request, url));
        }

        if let Some(state) = self.decodes.get_mut(&addr) {
            state.rounds = next_round;
            state.pending_subs = resolved.clone();
        }
        for (request, url) in resolved {
            if !self.start_fetch(
                &url,
                LoadWaiter::Sub { resource: Arc::downgrade(resource), request, url: url.clone() },
                cx,
            ) {
                self.decodes.remove(&addr);
                self.fail(resource, &Error::failed("the map has no file source"), false);
                return true;
            }
        }
        false
    }

    fn remove_decode(&mut self, addr: usize) {
        if let Some(state) = self.decodes.remove(&addr)
            && let Some((job_id, _)) = state.in_flight
        {
            self.in_flight_jobs.remove(&job_id);
        }
    }

    /// Cancels the loads that no resource waits for anymore, and forgets
    /// the resources no tile holds.
    pub(crate) fn sweep(&mut self) {
        self.loads.retain(|_, load| {
            load.waiters.retain(LoadWaiter::is_alive);
            !load.waiters.is_empty()
        });
        let dead_decodes: Vec<usize> = self
            .decodes
            .iter()
            .filter_map(|(&addr, state)| (state.resource.strong_count() == 0).then_some(addr))
            .collect();
        for addr in dead_decodes {
            self.remove_decode(addr);
        }
        self.queued_decodes.retain(|addr| self.decodes.contains_key(addr));
        self.resources.retain(|_, resource| resource.strong_count() > 0);
    }

    fn fail(&mut self, resource: &LayerResource, error: &Error, retry: bool) {
        tracing::error!(
            target: log_target::STYLE,
            layer_type = resource.layer_type().style_type().info().name,
            url = resource.url(),
            error = %error,
            "Failed to load a layer resource"
        );
        self.events.push(RendererEvent::ResourceError(error.clone()));
        self.set_state(resource, ResourceState::Failed { retry });
    }

    fn set_state(&mut self, resource: &LayerResource, state: ResourceState) {
        self.revision += 1;
        resource.set_state(state, self.revision);
    }
}

fn load_result(response: Response) -> LoadResult {
    match response.error {
        Some(error) => {
            let retry = matches!(error.reason, Reason::Connection | Reason::Server | Reason::RateLimit);
            Err(LoadFailure { error: Error::failed(error.message), retry })
        }
        None if response.no_content => {
            Err(LoadFailure { error: Error::failed("the response has no content"), retry: false })
        }
        None => Ok(response.data.unwrap_or_default()),
    }
}

/// Whether `url` names a file that a local file source reads.
fn reads_local_files(url: &str) -> bool {
    [FILE_PROTOCOL, MBTILES_PROTOCOL, PMTILES_PROTOCOL]
        .iter()
        .any(|scheme| url.get(..scheme.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme)))
}

#[cfg(test)]
#[path = "layer_resources_test.rs"]
mod tests;
