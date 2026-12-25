//! The Level of detail popover's controls: how readily the map loads a tile
//! at another zoom than its own, and the overlays that show the tiles it
//! loads, available whatever showcase is active.

use mln_engine::Map;
use mln_engine::camera::TileOptions;
use mln_engine::tile_store::DEFAULT_ZOOM_TOLERANCE;

use super::{ToolState, Ui, apply_tool_overlays};

/// The most zoom tolerance the slider sets, which keeps every tile of the
/// views the demos show at the map's zoom.
const MAX_ZOOM_TOLERANCE: f64 = 8.0;

/// A zoom tolerance by name.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum LodPreset {
    /// The tolerance a map starts with.
    Default,
    /// What MapLibre GL JS does for the view: each tile at the zoom its
    /// size on screen calls for over terrain, on the globe, and on a flat
    /// map whose view reaches past 78.5 degrees from straight down or is
    /// pitched past 60; any other view at one zoom.
    GlJs,
    /// Each tile at the zoom its size on screen calls for.
    BySize,
    /// Every tile at the map's zoom.
    OneZoom,
}

impl LodPreset {
    const OPTIONS: [(Self, &'static str, &'static str); 4] = [
        (Self::Default, "default", "Default"),
        (Self::GlJs, "gl-js", "GL JS"),
        (Self::BySize, "by-size", "By size"),
        (Self::OneZoom, "one-zoom", "One zoom"),
    ];

    /// The preset's tolerance, where it is the same for every view.
    fn fixed(self) -> Option<f64> {
        match self {
            LodPreset::Default => Some(DEFAULT_ZOOM_TOLERANCE),
            LodPreset::GlJs => None,
            LodPreset::BySize => Some(0.0),
            LodPreset::OneZoom => Some(MAX_ZOOM_TOLERANCE),
        }
    }

    /// The preset's tolerance for the view `map` shows.
    fn zoom_tolerance(self, map: &Map) -> f64 {
        self.fixed().unwrap_or_else(|| {
            let camera = map.camera();
            let one_zoom_pitch = (78.5 - camera.fov / 2.0).clamp(0.0, 60.0);
            let by_size =
                map.style().terrain().is_some() || map.snapshot().globe_rendering || camera.pitch > one_zoom_pitch;
            if by_size { 0.0 } else { MAX_ZOOM_TOLERANCE }
        })
    }
}

/// The map's level-of-detail settings, as the popover's controls show them.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LodState {
    zoom_tolerance: f64,
    zoom_shift: f64,
    /// The preset the tolerance is at; `None` once the slider moves it off
    /// every preset's.
    preset: Option<LodPreset>,
}

impl Default for LodState {
    /// The settings a map starts with.
    fn default() -> Self {
        LodState { zoom_tolerance: DEFAULT_ZOOM_TOLERANCE, zoom_shift: 0.0, preset: Some(LodPreset::Default) }
    }
}

impl LodState {
    pub(super) fn apply(&mut self, map: &mut Map) {
        if let Some(preset) = self.preset {
            self.zoom_tolerance = preset.zoom_tolerance(map);
        } else {
            self.zoom_tolerance = self.zoom_tolerance.clamp(0.0, MAX_ZOOM_TOLERANCE);
            self.preset = self.matching_preset();
        }
        self.zoom_shift = self.zoom_shift.clamp(-3.0, 3.0);
        map.set_tile_options(&TileOptions {
            lod_zoom_tolerance: Some(self.zoom_tolerance),
            lod_zoom_shift: Some(self.zoom_shift),
            ..Default::default()
        });
    }

    fn matching_preset(self) -> Option<LodPreset> {
        LodPreset::OPTIONS.into_iter().map(|(p, _, _)| p).find(|p| p.fixed() == Some(self.zoom_tolerance))
    }

    pub(super) fn ui(&mut self, ui: &mut Ui<'_>, tools: &mut ToolState) {
        let choices = LodPreset::OPTIONS.map(|(preset, key, label)| (Some(preset), key, label));
        if let Some(cx) = ui.select("preset", "Preset", &mut self.preset, &choices) {
            self.apply(cx.map);
        }
        if let Some(cx) =
            ui.slider("zoom-tolerance", "Zoom tolerance", &mut self.zoom_tolerance, 0.0..=MAX_ZOOM_TOLERANCE, 0.5, "")
        {
            self.preset = None;
            self.apply(cx.map);
        }
        if let Some(cx) = ui.slider("zoom-shift", "Zoom shift", &mut self.zoom_shift, -3.0..=3.0, 0.5, "") {
            self.apply(cx.map);
        }
        if let Some(cx) = ui.switch("tile-borders", "Tile borders", &mut tools.tile_borders) {
            apply_tool_overlays(cx.map, *tools);
        }
        if let Some(cx) = ui.switch("tile-colors", "Tile colors", &mut tools.tile_colors) {
            apply_tool_overlays(cx.map, *tools);
        }
    }

    /// Moves the tolerance to what the preset calls for in the view `map`
    /// shows now, for a preset that follows the view. Returns whether the
    /// controls changed.
    pub(super) fn follow_view(&mut self, map: &mut Map) -> bool {
        let Some(preset) = self.preset else { return false };
        if preset.fixed().is_some() {
            return false;
        }
        let tolerance = preset.zoom_tolerance(map);
        if self.zoom_tolerance == tolerance {
            return false;
        }
        self.zoom_tolerance = tolerance;
        map.set_tile_options(&TileOptions { lod_zoom_tolerance: Some(tolerance), ..Default::default() });
        true
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::camera::{CameraOptions, CameraSettingsOptions, PitchLimit};
    use mln_engine::{Context, ContextOptions, MapOptions};
    use mln_style::size::Size;

    use crate::app::{App, ControlKind, ControlValue, Panel};

    #[test]
    fn restoring_a_view_applies_presets_and_custom_tolerances_to_the_map_and_panel() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let mut map = context.create_map(MapOptions::default()).unwrap();
        let mut app = App::new();
        let tools = super::ToolState { tile_borders: true, inspect: true, ..Default::default() };
        let lod = serde_json::from_str(r#"{"preset":"one-zoom","zoomTolerance":2.5,"zoomShift":1.5}"#).unwrap();
        app.restore_view(tools, lod, &mut map);
        assert_eq!(app.snapshot().tools, tools);
        assert_eq!(map.snapshot().tile.lod_zoom_tolerance, 8.0);
        assert_eq!(map.snapshot().tile.lod_zoom_shift, 1.5);
        let lod = serde_json::from_str(r#"{"preset":null,"zoomTolerance":1.5,"zoomShift":0}"#).unwrap();
        app.restore_view(tools, lod, &mut map);
        assert_eq!(app.snapshot().lod_settings, lod);
        assert_eq!(map.snapshot().tile.lod_zoom_tolerance, 1.5);
        assert_eq!(map.snapshot().tile.lod_zoom_shift, 0.0);
    }

    #[test]
    fn the_controls_set_the_maps_tile_settings_and_the_tile_overlays() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let options = MapOptions { size: Size::new(256, 256), scale_factor: 1.0, ..Default::default() };
        let mut map = context.create_map(options).unwrap();
        let mut app = App::new();
        let slider = |app: &mut App, id: &str| match app.snapshot().lod.into_iter().find(|control| control.id == id) {
            Some(control) => match control.kind {
                ControlKind::Slider { value, .. } => value,
                kind => panic!("{id} is {kind:?}"),
            },
            None => panic!("no control {id}"),
        };

        // The sliders start at the settings a map starts with.
        let tile = map.snapshot().tile;
        assert_eq!(slider(&mut app, "zoom-tolerance"), tile.lod_zoom_tolerance);
        assert_eq!(slider(&mut app, "zoom-shift"), tile.lod_zoom_shift);

        let revision = app.revision();
        app.edit(Panel::Lod.edit("zoom-tolerance", ControlValue::Number(0.5)), &mut map);
        app.edit(Panel::Lod.edit("zoom-shift", ControlValue::Number(-1.0)), &mut map);
        let tile = map.snapshot().tile;
        assert_eq!((tile.lod_zoom_tolerance, tile.lod_zoom_shift), (0.5, -1.0));
        assert_eq!((slider(&mut app, "zoom-tolerance"), slider(&mut app, "zoom-shift")), (0.5, -1.0));
        assert!(app.revision() > revision);

        // A preset sets the tolerance, and the slider leaves the preset.
        let preset = |app: &mut App| match app.snapshot().lod.into_iter().find(|control| control.id == "preset") {
            Some(control) => match control.kind {
                ControlKind::Segmented { value, .. } => value,
                kind => panic!("the preset is {kind:?}"),
            },
            None => panic!("no preset control"),
        };
        assert_eq!(preset(&mut app), "");
        app.edit(Panel::Lod.edit("preset", ControlValue::String("by-size".to_owned())), &mut map);
        assert_eq!((preset(&mut app).as_str(), map.snapshot().tile.lod_zoom_tolerance), ("by-size", 0.0));
        app.edit(Panel::Lod.edit("preset", ControlValue::String("one-zoom".to_owned())), &mut map);
        assert_eq!((preset(&mut app).as_str(), map.snapshot().tile.lod_zoom_tolerance), ("one-zoom", 8.0));
        app.edit(Panel::Lod.edit("zoom-tolerance", ControlValue::Number(1.0)), &mut map);
        assert_eq!(preset(&mut app), "");
        app.edit(Panel::Lod.edit("zoom-tolerance", ControlValue::Number(2.5)), &mut map);
        assert_eq!(preset(&mut app), "default");

        // GL JS's preset follows the view: one zoom on a flat map up to a
        // pitch of 60 degrees, and each tile by its size past it.
        map.set_camera_settings(&CameraSettingsOptions {
            max_pitch: Some(PitchLimit::Fixed(85.0)),
            ..Default::default()
        })
        .unwrap();
        app.edit(Panel::Lod.edit("preset", ControlValue::String("gl-js".to_owned())), &mut map);
        assert_eq!((preset(&mut app).as_str(), map.snapshot().tile.lod_zoom_tolerance), ("gl-js", 8.0));
        map.jump_to(&CameraOptions { pitch: Some(70.0), ..Default::default() });
        app.sync_lod(&mut map);
        assert_eq!((preset(&mut app).as_str(), slider(&mut app, "zoom-tolerance")), ("gl-js", 0.0));
        assert_eq!(map.snapshot().tile.lod_zoom_tolerance, 0.0);
        map.jump_to(&CameraOptions { pitch: Some(30.0), ..Default::default() });
        app.sync_lod(&mut map);
        assert_eq!(map.snapshot().tile.lod_zoom_tolerance, 8.0);

        // Each overlay has its own switch.
        app.edit(Panel::Lod.edit("tile-borders", ControlValue::Bool(true)), &mut map);
        let tools = app.snapshot().tools;
        assert!(tools.tile_borders && !tools.tile_colors);
        app.edit(Panel::Lod.edit("tile-colors", ControlValue::Bool(true)), &mut map);
        app.edit(Panel::Lod.edit("tile-borders", ControlValue::Bool(false)), &mut map);
        let tools = app.snapshot().tools;
        assert!(!tools.tile_borders && tools.tile_colors);
    }
}
