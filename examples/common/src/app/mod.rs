//! The desktop and browser hosts render the same [`AppSnapshot`] and send
//! edits to [`App`]. Each demo owns its controls, state and map behavior.

mod camera;
mod demos;
mod lod;
mod overlays;
mod schema;
mod ui;

use mln_engine::Map;
use mln_engine::camera::CameraUpdate;
use mln_engine::gestures::{GestureAnchor, GestureOptions};
use mln_engine::map::{CameraChange, CameraSettings};
use mln_engine::query::{RenderedQueryGeometry, RenderedQueryOptions};
use mln_style::error::Error;
use mln_style::image::StyleImage;

pub use self::lod::LodState;
pub use self::overlays::apply_tool_overlays;
pub use self::schema::{
    ActiveDemoSnapshot, AppSnapshot, BearingLimitPreset, CameraField, Control, ControlKind, ControlValue, DemoInfo,
    DemoListItem, Inspection, LiveCamera, MapPopup, PitchLimitPreset, PlaceItem, QueryHit, SegmentOption, SegmentStyle,
    TapEvent, ToolState,
};
use self::ui::Ui;

/// Host-level side effects emitted by [`App`] methods.
#[derive(Clone, Debug)]
pub enum HostRequest {
    /// Load a showcase-owned standalone style JSON.
    LoadStyleJson { json: String, dark: bool },
    /// Load a named style from `examples/styles.json` (e.g. `"liberty-3d"`).
    LoadCatalogStyle(&'static str),
    /// Restore the user's selected catalog style after leaving a style-owning showcase.
    RestoreCatalogStyle,
    /// Override the map projection (`None` reverts to the style's own).
    SetProjection(Option<String>),
    /// Emitted when globe trackball panning toggles (`false` = turntable, `true` = trackball)
    /// so hosts that mirror free-bearing state externally can stay in sync.
    SetGlobeTrackball(bool),
    /// Toggle center-anchored zoom/rotation gestures (used while following a live puck).
    SetCenterAnchoredZoom(bool),
    /// Sync `OpeningHoursClock` across map + tile workers and invalidate `org.maplibre.mlnrs.plugin.is-open-now`.
    SyncOpeningHoursClock(i64),
    /// Decode an opaque image from the showcase's asset directory in the browser.
    #[cfg(target_family = "wasm")]
    LoadStyleImage { id: &'static str, file: &'static str },
    /// Fetch a JSON document over HTTP(S) and feed the response back to [`App::on_fetch_result`].
    FetchJson { request_id: u64, url: String },
}

/// Context passed into `Demo` hooks to mutate the live map and queue [`HostRequest`]s.
struct Scene<'a> {
    map: &'a mut Map,
    effects: &'a mut Vec<HostRequest>,
    popup: &'a mut Option<MapPopup>,
    loading: &'a mut bool,
    pending_camera: &'a mut Option<CameraUpdate>,
    next_fetch_id: &'a mut u64,
}

impl Scene<'_> {
    fn emit(&mut self, effect: HostRequest) {
        if matches!(
            effect,
            HostRequest::LoadStyleJson { .. } | HostRequest::LoadCatalogStyle(_) | HostRequest::RestoreCatalogStyle
        ) {
            *self.loading = true;
        }
        self.effects.push(effect);
    }

    fn fetch_json(&mut self, url: impl Into<String>) -> u64 {
        let request_id = *self.next_fetch_id;
        *self.next_fetch_id += 1;
        self.effects.push(HostRequest::FetchJson { request_id, url: url.into() });
        request_id
    }

    fn camera(&mut self, update: CameraUpdate) {
        if *self.loading {
            *self.pending_camera = Some(update);
        } else {
            self.map.update_camera(&update);
        }
    }

    fn ease_to(&mut self, lat: f64, lon: f64, zoom: f64, pitch: f64, bearing: f64) {
        use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdateMode};
        if let Ok(center) = mln_style::geo::LatLng::new(lat, lon) {
            self.camera(CameraUpdate {
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(zoom),
                    pitch: Some(pitch),
                    bearing: Some(bearing),
                    roll: Some(0.0),
                    ..Default::default()
                },
                mode: CameraUpdateMode::Ease,
                animation: AnimationOptions::new(std::time::Duration::from_millis(800)),
                ..Default::default()
            });
        }
    }

    fn set_popup(&mut self, popup: Option<MapPopup>) {
        *self.popup = popup;
    }

    fn add_source_json(&mut self, id: &str, json: &str) {
        log_err(self.map.add_style_source_json(id, json));
    }

    fn remove_source(&mut self, id: &str) {
        log_err(self.map.remove_style_source(id));
    }

    fn add_layer_json(&mut self, json: &str, before: Option<&str>) {
        log_err(self.map.add_style_layer_json(json, before));
    }

    fn add_layer_json_before_first(&mut self, json: &str, candidates: &[&'static str]) {
        log_err(self.map.edit_loaded_style(|style| {
            let before = candidates.iter().copied().find(|id| style.layer(id).is_some());
            style.add_layer_json(json, before)
        }));
    }

    fn add_layer_json_before_labels(&mut self, json: &str, candidates: &[&'static str]) {
        log_err(self.map.edit_loaded_style(|style| {
            let before =
                candidates.iter().copied().find(|id| style.layer(id).is_some()).map(str::to_owned).or_else(|| {
                    style.layers().find(|layer| layer.info().name() == "symbol").map(|layer| layer.id().to_owned())
                });
            style.add_layer_json(json, before.as_deref())
        }));
    }

    fn remove_layer(&mut self, id: &str) {
        log_err(self.map.remove_style_layer(id));
    }

    fn set_layer_property(&mut self, layer_id: &str, property: &str, value_json: &str) {
        log_err(self.map.set_style_layer_property(layer_id, property, value_json));
    }

    fn edit_style(&mut self, edit: impl FnOnce(&mut mln_style::Style) -> Result<(), Error>) {
        log_err(self.map.edit_loaded_style(edit));
    }

    fn set_root_property(&mut self, property: &str, value_json: &str) {
        log_err(self.map.set_style_root_property(property, value_json));
    }

    fn set_style_image(&mut self, image: StyleImage) {
        log_err(self.map.set_style_image(image));
    }

    fn remove_style_image(&mut self, id: &str) {
        log_err(self.map.remove_style_image(id));
    }

    fn video_play(&mut self, source_id: &str) {
        match self.map.video_player(source_id) {
            Ok(player) => player.play(),
            Err(err) => log_err(Err(err)),
        }
    }

    fn video_pause(&mut self, source_id: &str) {
        match self.map.video_player(source_id) {
            Ok(player) => player.pause(),
            Err(err) => log_err(Err(err)),
        }
    }

    fn video_seek(&mut self, source_id: &str, position: std::time::Duration) {
        match self.map.video_player(source_id) {
            Ok(player) => player.seek(position),
            Err(err) => log_err(Err(err)),
        }
    }

    fn video_frame_time(&self, source_id: &str) -> Option<(u64, f64)> {
        let video = self.map.source(source_id)?.data().description()?.downcast_ref::<mln_engine::video::Video>()?;
        let newest = video.frames().newest()?;
        let time = newest.frame.time.filter(|t| t.is_finite() && *t >= 0.0)?;
        Some((newest.generation, time))
    }

    fn video_frame_generation(&self, source_id: &str) -> u64 {
        self.map
            .source(source_id)
            .and_then(|source| source.data().description())
            .and_then(|desc| desc.downcast_ref::<mln_engine::video::Video>())
            .and_then(|video| video.frames().newest())
            .map_or(0, |newest| newest.generation)
    }

    fn bearing_for_heading_at(&self, lat_lng: &mln_style::geo::LatLng, heading_deg: f64) -> Option<f64> {
        self.map.view_converter().bearing_for_heading_at(lat_lng, heading_deg)
    }
}

pub(super) fn log_err(result: Result<(), Error>) {
    if let Err(err) = result {
        tracing::debug!(target: "mln_example::app", error = %err.message, "map command rejected");
    }
}

/// Catalog demos can follow a different style picked by the user.
/// Standalone demos supply their own document for the duration of the visit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    Current,
    Catalog(&'static str),
    Standalone,
}

trait Demo: Send {
    fn info() -> DemoInfo
    where
        Self: Sized;
    fn ui(&mut self, ui: &mut Ui<'_>);
    /// Once per visit. Camera commands wait for the requested style.
    fn open(&mut self, _cx: &mut Scene<'_>) {}
    /// Once for each base style, after terrain and projection have been applied.
    fn setup(&mut self, _cx: &mut Scene<'_>) {}
    fn close(&mut self, _cx: &mut Scene<'_>) {}
    fn on_tap(&mut self, _tap: TapEvent, _cx: &mut Scene<'_>) {}
    fn pick_layers(&self) -> &'static [&'static str] {
        &[]
    }
    fn popup(&self, _tap: TapEvent, _hit: &QueryHit) -> Option<MapPopup> {
        None
    }
    fn on_fetch_result(&mut self, _id: u64, _result: Result<String, String>, _cx: &mut Scene<'_>) -> bool {
        false
    }
    fn needs_tick(&self) -> bool {
        false
    }
    fn tick(&mut self, _dt_ms: f64, _cx: &mut Scene<'_>) -> bool {
        false
    }
    fn on_camera_change(&mut self, _change: CameraChange, _cx: &mut Scene<'_>) -> bool {
        false
    }
    fn tracks_camera(&self) -> bool {
        false
    }
}

struct Entry {
    info: DemoInfo,
    create: fn() -> Box<dyn Demo>,
}

impl Entry {
    fn of<T: Demo + Default + 'static>() -> Self {
        Self { info: T::info(), create: || Box::new(T::default()) }
    }
}

struct Visit {
    info: DemoInfo,
    demo: Box<dyn Demo>,
}

/// Shared application state for the native and browser hosts.
pub struct App {
    gallery: Vec<Entry>,
    active: Option<Visit>,
    tools: ToolState,
    lod: LodState,
    camera: camera::CameraPanelState,
    live_camera: LiveCamera,
    popup: Option<MapPopup>,
    loading: bool,
    pending_camera: Option<CameraUpdate>,
    catalog_camera: Option<CameraUpdate>,
    next_fetch_id: u64,
    revision: u64,
    visit: u32,
    last_frame_ms: Option<f64>,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    #[must_use]
    pub fn new() -> Self {
        Self {
            gallery: demos::gallery(),
            active: None,
            tools: ToolState::default(),
            lod: LodState::default(),
            camera: camera::CameraPanelState::default(),
            live_camera: LiveCamera::default(),
            popup: None,
            loading: false,
            pending_camera: None,
            catalog_camera: None,
            next_fetch_id: 1,
            revision: 1,
            visit: 0,
            last_frame_ms: None,
        }
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn active_demo_id(&self) -> Option<&'static str> {
        self.active.as_ref().map(|v| v.info.id)
    }

    #[must_use]
    pub fn active_owns_style(&self) -> bool {
        self.active.as_ref().is_some_and(|v| v.info.base == Base::Standalone)
    }

    #[must_use]
    pub fn needs_tick(&self) -> bool {
        !self.loading && self.active.as_ref().is_some_and(|v| v.demo.needs_tick())
    }

    pub fn sync_camera_settings(&mut self, settings: &CameraSettings) {
        if self.camera.sync_bounds(settings) {
            self.revision += 1;
        }
    }

    pub fn set_live_camera(&mut self, camera: LiveCamera) {
        if self.live_camera != camera && self.active.as_ref().is_some_and(|v| v.demo.tracks_camera()) {
            self.revision += 1;
        }
        self.live_camera = camera;
    }

    #[must_use]
    pub fn can_hover(&self) -> bool {
        self.tools.inspect && self.popup.is_none()
    }

    pub fn clear_popup(&mut self) {
        if self.popup.take().is_some() {
            self.revision += 1;
        }
    }

    pub fn snapshot(&mut self) -> AppSnapshot {
        let showcases = self
            .gallery
            .iter()
            .map(|entry| {
                let info = entry.info;
                DemoListItem {
                    id: info.id.into(),
                    title: info.title.into(),
                    icon: info.icon.into(),
                    description: info.description.into(),
                }
            })
            .collect();
        let active = self.active.as_mut().map(|visit| {
            let info = visit.info;
            let mut ui = Ui::describe(self.live_camera);
            visit.demo.ui(&mut ui);
            ActiveDemoSnapshot {
                id: info.id.into(),
                title: info.title.into(),
                icon: info.icon.into(),
                description: info.description.into(),
                controls: ui.rows(),
                visit: self.visit,
                owns_style: info.base == Base::Standalone,
            }
        });
        AppSnapshot {
            showcases,
            active,
            camera: self.camera.controls(self.live_camera),
            lod: self.lod.controls(self.tools),
            lod_settings: self.lod,
            tools: self.tools,
            popup: self.popup.clone(),
        }
    }

    fn with_demo(&mut self, map: &mut Map, run: impl FnOnce(&mut dyn Demo, Scene<'_>) -> bool) -> Vec<HostRequest> {
        let Some(active) = &mut self.active else { return Vec::new() };
        let mut effects = Vec::new();
        let scene = Scene {
            map,
            effects: &mut effects,
            popup: &mut self.popup,
            next_fetch_id: &mut self.next_fetch_id,
            loading: &mut self.loading,
            pending_camera: &mut self.pending_camera,
        };
        if run(active.demo.as_mut(), scene) {
            self.revision += 1;
        }
        effects
    }

    fn leave(&mut self, map: &mut Map) -> Vec<HostRequest> {
        self.popup = None;
        self.pending_camera = None;
        self.last_frame_ms = None;
        self.visit = self.visit.wrapping_add(1);
        self.revision += 1;
        let requests = self.with_demo(map, |demo, mut scene| {
            demo.close(&mut scene);
            false
        });
        self.active = None;
        requests
    }

    pub fn select_demo(&mut self, id: Option<&str>, map: &mut Map) -> Vec<HostRequest> {
        let next = match id {
            Some(id) => {
                let Some(entry) = self.gallery.iter().find(|e| e.info.id == id) else { return Vec::new() };
                Some(Visit { info: entry.info, demo: (entry.create)() })
            }
            None => None,
        };
        let restore = self.active_owns_style();
        let mut requests = self.leave(map);
        let base = next.as_ref().map_or(Base::Current, |v| v.info.base);
        if !restore && base == Base::Standalone {
            self.catalog_camera = Some(CameraUpdate {
                camera: mln_engine::camera::CameraOptions::from(map.camera()),
                ..Default::default()
            });
        }
        if restore && base != Base::Standalone {
            self.pending_camera = self.catalog_camera.take();
        }
        self.active = next;
        match base {
            Base::Catalog(key) => {
                self.loading = true;
                requests.push(HostRequest::LoadCatalogStyle(key));
            }
            Base::Current if restore => {
                self.loading = true;
                requests.push(HostRequest::RestoreCatalogStyle);
            }
            _ => {}
        }
        requests.extend(self.with_demo(map, |demo, mut scene| {
            demo.open(&mut scene);
            if !*scene.loading && base != Base::Standalone {
                demo.setup(&mut scene);
            }
            false
        }));
        requests
    }

    pub fn dismiss_style_demo(&mut self, map: &mut Map, next_camera: Option<CameraUpdate>) -> Vec<HostRequest> {
        let requests = self.leave(map);
        self.pending_camera = next_camera.or(self.catalog_camera.take());
        requests
    }

    pub fn style_loading(&mut self) {
        self.loading = true;
    }

    pub fn style_failed(&mut self) {
        self.loading = false;
        self.pending_camera = None;
    }

    pub fn override_camera(&mut self, camera: CameraUpdate) {
        self.pending_camera = Some(camera);
    }

    pub fn finish_style(
        &mut self,
        map: &mut Map,
        terrain: Option<&crate::style::Terrain>,
        projection: Option<&str>,
    ) -> Vec<HostRequest> {
        // A previous document's event can still be queued when the host
        // starts loading a replacement.
        if !map.style_document_loaded() {
            return Vec::new();
        }
        if !self.active_owns_style()
            && let Some(terrain) = terrain
        {
            log_err(crate::style::add_terrain(map, terrain));
        }
        if projection.is_some() {
            log_err(crate::style::set_projection(map, projection));
        }
        self.on_style_loaded(map)
    }

    fn on_style_loaded(&mut self, map: &mut Map) -> Vec<HostRequest> {
        self.loading = false;
        if let Some(update) = self.pending_camera.take() {
            map.update_camera(&update);
        }
        let requests = self.with_demo(map, |demo, mut scene| {
            demo.setup(&mut scene);
            true
        });
        apply_tool_overlays(map, self.tools);
        requests
    }

    /// Ignore input from a sheet that has since closed, even if the new
    /// demo also has a control called "opacity".
    pub fn edit(&mut self, visit: u32, id: &str, value: ControlValue, map: &mut Map) -> Vec<HostRequest> {
        if self.visit != visit {
            return Vec::new();
        }
        self.set_control(id, value, map)
    }

    fn set_control(&mut self, id: &str, value: ControlValue, map: &mut Map) -> Vec<HostRequest> {
        let camera = self.live_camera;
        self.with_demo(map, |demo, scene| {
            demo.ui(&mut Ui::edit(camera, id, value, scene));
            true
        })
    }

    /// Applies a change to one of the snapshot's camera popover controls.
    pub fn set_camera_control(&mut self, id: &str, value: ControlValue, map: &mut Map) -> Vec<HostRequest> {
        let (changed, effects) = self.camera.on_control(id, value, map);
        if changed {
            self.revision += 1;
        }
        effects
    }

    /// Applies a change to one of the snapshot's level-of-detail controls.
    pub fn set_lod_control(&mut self, id: &str, value: &ControlValue, map: &mut Map) -> Vec<HostRequest> {
        match *value {
            ControlValue::Bool(on) => {
                if let Some(tool) = lod::tool(id) {
                    return self.set_tool(tool, on, map);
                }
            }
            ControlValue::Number(value) => {
                if self.lod.set(id, value, map) {
                    self.revision += 1;
                }
            }
            ControlValue::String(ref preset) => {
                if id == "preset" && self.lod.set_preset(preset, map) {
                    self.revision += 1;
                }
            }
            ControlValue::Trigger => {}
        }
        Vec::new()
    }

    /// Keeps a level-of-detail preset that follows the view at what `map`
    /// shows now. Hosts call it each frame.
    pub fn sync_lod(&mut self, map: &mut Map) {
        if self.lod.follow_view(map) {
            self.revision += 1;
        }
    }

    /// Toggles one of the developer tools (`tile-borders`, `tile-colors`,
    /// `label-boxes`, `inspect`).
    pub fn set_tool(&mut self, id: &str, on: bool, map: &mut Map) -> Vec<HostRequest> {
        let changed = match id {
            "tile-borders" if self.tools.tile_borders != on => {
                self.tools.tile_borders = on;
                true
            }
            "tile-colors" if self.tools.tile_colors != on => {
                self.tools.tile_colors = on;
                true
            }
            "label-boxes" if self.tools.label_boxes != on => {
                self.tools.label_boxes = on;
                true
            }
            "inspect" if self.tools.inspect != on => {
                self.tools.inspect = on;
                if !on {
                    self.popup = None;
                }
                true
            }
            _ => false,
        };
        if changed {
            apply_tool_overlays(map, self.tools);
            self.revision += 1;
        }
        Vec::new()
    }

    pub fn on_tap(&mut self, tap: TapEvent, map: &mut Map) -> Vec<HostRequest> {
        self.popup = None;
        self.revision += 1;
        let requests = self.with_demo(map, |demo, mut scene| {
            demo.on_tap(tap, &mut scene);
            false
        });
        let layers = self.active.as_ref().map_or(&[][..], |v| v.demo.pick_layers());
        if layers.is_empty() && !self.tools.inspect {
            return requests;
        }
        let filter = (!self.tools.inspect).then(|| layers.iter().map(|s| (*s).to_owned()).collect());
        let options = RenderedQueryOptions::new(filter, None);
        if let Ok(features) = map.query_rendered_features(&RenderedQueryGeometry::Point(tap.screen), &options) {
            let hits: Vec<_> = features.iter().map(QueryHit::from_feature).collect();
            if let Some(active) = &self.active
                && let Some(hit) = hits.iter().find(|h| layers.contains(&h.layer.as_str()))
            {
                self.popup = active.demo.popup(tap, hit);
            }
            if self.tools.inspect && self.popup.is_none() {
                let mut visible = hits.iter().filter(|h| !overlays::is_tool_overlay_layer(&h.layer));
                self.popup = Some(schema::popup_from_hits(tap, visible.next(), visible.count()));
            }
        }
        requests
    }

    pub fn on_fetch_result(
        &mut self,
        request_id: u64,
        result: Result<String, String>,
        map: &mut Map,
    ) -> Vec<HostRequest> {
        self.with_demo(map, |demo, mut scene| demo.on_fetch_result(request_id, result, &mut scene))
    }

    /// Advance the active animation using the host's monotonic frame clock.
    /// A suspended tab or window should resume without a large step.
    pub fn frame(&mut self, now_ms: f64, map: &mut Map) -> Vec<HostRequest> {
        if !self.needs_tick() {
            self.last_frame_ms = None;
            return Vec::new();
        }
        let Some(previous) = self.last_frame_ms.replace(now_ms) else { return Vec::new() };
        let dt_ms = (now_ms - previous).clamp(0.0, 100.0);
        if dt_ms == 0.0 {
            return Vec::new();
        }
        self.tick(dt_ms, map)
    }

    fn tick(&mut self, dt_ms: f64, map: &mut Map) -> Vec<HostRequest> {
        self.with_demo(map, |demo, mut scene| demo.tick(dt_ms, &mut scene))
    }

    pub fn on_camera_change(&mut self, change: CameraChange, map: &mut Map) -> Vec<HostRequest> {
        self.with_demo(map, |demo, mut scene| demo.on_camera_change(change, &mut scene))
    }
}

/// Updates gesture anchor options for normal browsing (`center_anchored = false`)
/// or live-location following (`center_anchored = true`), preserving any other
/// recognizer settings.
pub fn set_follow(gestures: &mut mln_engine::gestures::GestureRecognizer<Map>, on: bool) {
    let mut options = gestures.options().clone();
    apply_follow_anchors(&mut options, on);
    let _ = gestures.set_options(options);
}

fn apply_follow_anchors(options: &mut GestureOptions, center_anchored: bool) {
    let defaults = GestureOptions::default();
    if center_anchored {
        options.gestures.pinch.zoom_anchor = GestureAnchor::CameraCenter;
        options.gestures.pinch.rotate_anchor = GestureAnchor::CameraCenter;
        options.gestures.double_tap.anchor = GestureAnchor::CameraCenter;
        options.gestures.two_finger_tap.anchor = GestureAnchor::CameraCenter;
        options.gestures.tap_drag.anchor = GestureAnchor::CameraCenter;
        options.gestures.drag.rotate_anchor = GestureAnchor::CameraCenter;
    } else {
        options.gestures.pinch.zoom_anchor = defaults.gestures.pinch.zoom_anchor;
        options.gestures.pinch.rotate_anchor = defaults.gestures.pinch.rotate_anchor;
        options.gestures.double_tap.anchor = defaults.gestures.double_tap.anchor;
        options.gestures.two_finger_tap.anchor = defaults.gestures.two_finger_tap.anchor;
        options.gestures.tap_drag.anchor = defaults.gestures.tap_drag.anchor;
        options.gestures.drag.rotate_anchor = defaults.gestures.drag.rotate_anchor;
    }
}

/// Builds [`GestureOptions`] for normal browsing (`center_anchored = false`)
/// or live-location following (`center_anchored = true`).
#[must_use]
#[cfg(test)]
fn gesture_options_for_follow(center_anchored: bool) -> GestureOptions {
    let mut options = GestureOptions::default();
    apply_follow_anchors(&mut options, center_anchored);
    options
}
