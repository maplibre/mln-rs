//! The Camera popover's controls, organized into four compact tabs (`Pose`,
//! `Limits`, `Elastic`, and `Detents`) mirroring `CameraOptions`,
//! `CameraLimits`, per-axis `CameraElasticity`, and `CameraDetents`.

use std::time::Duration;

use mln_engine::Map;
use mln_engine::camera::{
    AnimationOptions, AxisElasticity, BearingLimit, CameraDetents, CameraElasticity, CameraOptions,
    CameraSettingsOptions, Detent, GlobePanMode, PitchLimit,
};
use mln_engine::map::CameraSettings;
use mln_style::expression::CubicBezierInterpolator;

use super::{CameraField, HostRequest, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PitchLimitPreset {
    Dynamic,
    Fixed,
    Flat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BearingLimitPreset {
    Auto,
    Free,
    Locked,
}

/// Active tab of the Camera popover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CameraTab {
    #[default]
    Pose,
    Limits,
    Elastic,
    Detents,
}

/// Selected axis in the `Detents` tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DetentAxis {
    #[default]
    Bearing,
    Zoom,
    Pitch,
}

impl DetentAxis {
    const fn index(self) -> usize {
        match self {
            Self::Zoom => 0,
            Self::Bearing => 1,
            Self::Pitch => 2,
        }
    }

    const fn spacing_range(self) -> (f64, f64, f64, &'static str) {
        match self {
            Self::Bearing => (15.0, 360.0, 15.0, "°"),
            Self::Zoom => (0.25, 4.0, 0.25, ""),
            Self::Pitch => (15.0, 90.0, 15.0, "°"),
        }
    }

    const fn width_range(self) -> (f64, f64, f64, &'static str) {
        match self {
            Self::Bearing => (1.0, 45.0, 1.0, "°"),
            Self::Zoom => (0.05, 0.50, 0.05, ""),
            Self::Pitch => (1.0, 30.0, 1.0, "°"),
        }
    }
}

/// Selected axis in the `Elastic` tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ElasticAxis {
    #[default]
    Pan,
    Zoom,
    Pitch,
    Bearing,
}

impl ElasticAxis {
    const fn get(self, values: CameraElasticity) -> AxisElasticity {
        match self {
            Self::Pan => values.pan,
            Self::Zoom => values.zoom,
            Self::Pitch => values.pitch,
            Self::Bearing => values.bearing,
        }
    }

    const fn overscroll_range(self) -> (f64, f64, f64, &'static str) {
        match self {
            Self::Pan => (10.0, 300.0, 10.0, " px"),
            Self::Zoom => (0.05, 2.0, 0.05, ""),
            Self::Pitch => (1.0, 25.0, 1.0, "°"),
            Self::Bearing => (1.0, 45.0, 1.0, "°"),
        }
    }
}

/// Camera popover state mirrored from the host map's `CameraSettings`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CameraPanelState {
    tab: CameraTab,
    elastic_axis: ElasticAxis,
    detent_axis: DetentAxis,
    min_zoom: f64,
    max_zoom: f64,
    pitch_preset: PitchLimitPreset,
    pitch_low_zoom: f64,
    pitch_high_zoom: f64,
    pitch_low: f64,
    pitch_high: f64,
    bearing_preset: BearingLimitPreset,
    bearing_min_zoom: f64,
    bearing_locked: f64,
    globe_trackball: bool,
    elasticity: CameraElasticity,
    /// Remembers each axis's last enabled elasticity parameters so toggling an
    /// axis off and back on restores the user's tuned spring settings.
    remembered_elasticity: CameraElasticity,
    /// Camera detents indexed by `[zoom, bearing, pitch]`.
    detents: [Detent; 3],
    /// Remembers each axis's last enabled detent parameters across toggles.
    remembered_detents: [Detent; 3],
}

impl Default for CameraPanelState {
    fn default() -> Self {
        Self {
            tab: CameraTab::Pose,
            elastic_axis: ElasticAxis::Pan,
            detent_axis: DetentAxis::Bearing,
            min_zoom: 0.0,
            max_zoom: 22.0,
            pitch_preset: PitchLimitPreset::Dynamic,
            pitch_low_zoom: 3.0,
            pitch_high_zoom: 16.0,
            pitch_low: 0.0,
            pitch_high: 85.0,
            bearing_preset: BearingLimitPreset::Auto,
            bearing_min_zoom: BearingLimit::DEFAULT_LOCKED_BELOW_ZOOM,
            bearing_locked: 0.0,
            globe_trackball: false,
            elasticity: CameraElasticity::DEFAULT,
            remembered_elasticity: CameraElasticity::DEFAULT,
            detents: [Detent::DISABLED, Detent::BEARING, Detent::DISABLED],
            remembered_detents: [Detent::ZOOM, Detent::BEARING, Detent::PITCH],
        }
    }
}

impl CameraPanelState {
    /// Synchronizes panel state from the map's live [`CameraSettings`]. Returns
    /// whether any displayed state changed.
    pub(super) fn sync_bounds(&mut self, bounds: &CameraSettings) -> bool {
        let before = *self;
        self.min_zoom = bounds.min_zoom.clamp(0.0, 22.0);
        self.max_zoom = bounds.max_zoom.clamp(self.min_zoom, 22.0);
        match bounds.max_pitch {
            PitchLimit::Curve { low_zoom, high_zoom, low_pitch, high_pitch, .. } => {
                self.pitch_preset = PitchLimitPreset::Dynamic;
                self.pitch_low_zoom = low_zoom.clamp(0.0, 21.5);
                self.pitch_high_zoom = high_zoom.clamp(self.pitch_low_zoom + 0.5, 22.0);
                self.pitch_low = low_pitch.clamp(0.0, 85.0);
                self.pitch_high = high_pitch.clamp(self.pitch_low, 85.0);
            }
            PitchLimit::Fixed(pitch) if pitch <= 1e-6 => {
                self.pitch_preset = PitchLimitPreset::Flat;
            }
            PitchLimit::Fixed(pitch) => {
                self.pitch_preset = PitchLimitPreset::Fixed;
                self.pitch_high = pitch.clamp(0.0, 85.0);
            }
        }
        match bounds.bearing {
            BearingLimit::LockedBelow { min_zoom, bearing } => {
                self.bearing_preset = BearingLimitPreset::Auto;
                self.bearing_min_zoom = min_zoom.clamp(0.0, 16.0);
                self.bearing_locked = bearing;
            }
            BearingLimit::Free => {
                self.bearing_preset = BearingLimitPreset::Free;
            }
            BearingLimit::Locked { bearing } => {
                self.bearing_preset = BearingLimitPreset::Locked;
                self.bearing_locked = bearing;
            }
        }
        self.globe_trackball = bounds.globe_pan_mode == GlobePanMode::Trackball;
        let CameraDetents { zoom, bearing, pitch } = bounds.detents;
        self.detents = [zoom, bearing, pitch];
        for (saved, active) in self.remembered_detents.iter_mut().zip(self.detents) {
            if active.is_enabled() {
                *saved = active;
            }
        }
        self.elasticity = bounds.elasticity;
        if bounds.elasticity.pan.is_enabled() {
            self.remembered_elasticity.pan = bounds.elasticity.pan;
        }
        if bounds.elasticity.zoom.is_enabled() {
            self.remembered_elasticity.zoom = bounds.elasticity.zoom;
        }
        if bounds.elasticity.pitch.is_enabled() {
            self.remembered_elasticity.pitch = bounds.elasticity.pitch;
        }
        if bounds.elasticity.bearing.is_enabled() {
            self.remembered_elasticity.bearing = bounds.elasticity.bearing;
        }
        *self != before
    }

    pub(super) fn ui(&mut self, ui: &mut Ui<'_>) {
        let _ = ui.select(
            "camera-tab",
            "",
            &mut self.tab,
            &[
                (CameraTab::Pose, "pose", "Pose"),
                (CameraTab::Limits, "limits", "Limits"),
                (CameraTab::Elastic, "elastic", "Elastic"),
                (CameraTab::Detents, "detents", "Detents"),
            ],
        );
        match self.tab {
            CameraTab::Pose => self.pose(ui),
            CameraTab::Limits => self.limits(ui),
            CameraTab::Elastic => self.elastic(ui),
            CameraTab::Detents => self.detents(ui),
        }
    }

    fn pose(&mut self, ui: &mut Ui<'_>) {
        for (field, id, label, range) in [
            (CameraField::Pitch, "pitch", "Tilt", 0.0..=85.0),
            (CameraField::Bearing, "bearing", "Bearing", -180.0..=180.0),
            (CameraField::Roll, "roll", "Roll", -45.0..=45.0),
            (CameraField::Fov, "fov", "Field of view", 20.0..=70.0),
        ] {
            if let Some((value, cx)) = ui.live_slider(id, label, field, range) {
                let mut camera = CameraOptions::default();
                match field {
                    CameraField::Pitch => camera.pitch = Some(value),
                    CameraField::Bearing => camera.bearing = Some(value),
                    CameraField::Roll => camera.roll = Some(value),
                    CameraField::Fov => camera.fov = Some(value),
                }
                cx.map.jump_to(&camera);
            }
        }
        if let Some(cx) = ui.select(
            "globe-pan",
            "Globe pan",
            &mut self.globe_trackball,
            &[(false, "turntable", "Turntable"), (true, "trackball", "Trackball")],
        ) {
            let _ = cx.map.set_camera_settings(&CameraSettingsOptions {
                globe_pan_mode: Some(if self.globe_trackball {
                    GlobePanMode::Trackball
                } else {
                    GlobePanMode::Turntable
                }),
                bearing: self.globe_trackball.then_some(BearingLimit::Free),
                ..Default::default()
            });
            self.sync_bounds(&cx.map.camera_settings());
            cx.emit(HostRequest::SetGlobeTrackball(self.globe_trackball));
        }
    }

    fn limits(&mut self, ui: &mut Ui<'_>) {
        if let Some(cx) = ui.slider("min-zoom", "Min zoom", &mut self.min_zoom, 0.0..=22.0, 0.5, "") {
            self.max_zoom = self.max_zoom.max(self.min_zoom);
            self.apply_zoom_limits(cx.map);
        }
        if let Some(cx) = ui.slider("max-zoom", "Max zoom", &mut self.max_zoom, 0.0..=22.0, 0.5, "") {
            self.min_zoom = self.min_zoom.min(self.max_zoom);
            self.apply_zoom_limits(cx.map);
        }
        if let Some(cx) = ui.select(
            "pitch-limit",
            "Pitch limit",
            &mut self.pitch_preset,
            &[
                (PitchLimitPreset::Dynamic, "dynamic", "Dynamic"),
                (PitchLimitPreset::Fixed, "fixed", "Fixed"),
                (PitchLimitPreset::Flat, "flat", "Flat"),
            ],
        ) {
            self.apply_pitch_limit(cx.map, true);
        }
        if self.pitch_preset != PitchLimitPreset::Flat
            && let Some(cx) = ui.slider("pitch-high", "Max pitch", &mut self.pitch_high, 0.0..=85.0, 1.0, "°")
        {
            self.pitch_low = self.pitch_low.min(self.pitch_high);
            self.apply_pitch_limit(cx.map, false);
        }
        if self.pitch_preset == PitchLimitPreset::Dynamic {
            if let Some(cx) = ui.slider("pitch-low-zoom", "Ramp start", &mut self.pitch_low_zoom, 0.0..=21.5, 0.5, "") {
                self.pitch_high_zoom = self.pitch_high_zoom.max(self.pitch_low_zoom + 0.5);
                self.apply_pitch_limit(cx.map, false);
            }
            if let Some(cx) = ui.slider("pitch-high-zoom", "Ramp end", &mut self.pitch_high_zoom, 0.5..=22.0, 0.5, "") {
                self.pitch_low_zoom = self.pitch_low_zoom.min(self.pitch_high_zoom - 0.5);
                self.apply_pitch_limit(cx.map, false);
            }
        }
        if let Some(cx) = ui.select(
            "bearing-limit",
            "Bearing limit",
            &mut self.bearing_preset,
            &[
                (BearingLimitPreset::Auto, "auto", "Auto"),
                (BearingLimitPreset::Free, "free", "Free"),
                (BearingLimitPreset::Locked, "locked", "North"),
            ],
        ) {
            self.apply_bearing_limit(cx.map, true);
        }
        if self.bearing_preset == BearingLimitPreset::Auto
            && let Some(cx) =
                ui.slider("bearing-min-zoom", "Lock below zoom", &mut self.bearing_min_zoom, 0.0..=16.0, 0.5, "")
        {
            self.apply_bearing_limit(cx.map, false);
        }
    }

    fn apply_zoom_limits(&mut self, map: &mut Map) {
        let _ = map.set_camera_settings(&CameraSettingsOptions {
            min_zoom: Some(self.min_zoom),
            max_zoom: Some(self.max_zoom),
            ..Default::default()
        });
        self.sync_bounds(&map.camera_settings());
    }

    fn elastic(&mut self, ui: &mut Ui<'_>) {
        let _ = ui.select(
            "elastic-axis",
            "Axis",
            &mut self.elastic_axis,
            &[
                (ElasticAxis::Pan, "pan", "Pan"),
                (ElasticAxis::Zoom, "zoom", "Zoom"),
                (ElasticAxis::Pitch, "pitch", "Pitch"),
                (ElasticAxis::Bearing, "bearing", "Bearing"),
            ],
        );
        let mut axis = self.elastic_axis.get(self.elasticity);
        let mut enabled = axis.is_enabled();
        if let Some(cx) = ui.switch("elastic-enabled", "Enabled", &mut enabled) {
            let next = if enabled { self.elastic_axis.get(self.remembered_elasticity) } else { AxisElasticity::NONE };
            self.apply_elasticity(cx.map, next);
        }
        if !enabled {
            return;
        }
        let (min, max, step, unit) = self.elastic_axis.overscroll_range();
        if let Some(cx) = ui.slider("elastic-overscroll", "Overscroll", &mut axis.max_overscroll, min..=max, step, unit)
        {
            self.apply_elasticity(cx.map, axis);
        }
        if let Some(cx) = ui.slider("elastic-resistance", "Resistance", &mut axis.resistance, 0.10..=1.0, 0.05, "") {
            self.apply_elasticity(cx.map, axis);
        }
        let mut ms = axis.response.as_secs_f64() * 1000.0;
        if let Some(cx) = ui.slider("elastic-response", "Response", &mut ms, 100.0..=800.0, 20.0, " ms") {
            axis.response = Duration::from_millis(ms.round() as u64);
            self.apply_elasticity(cx.map, axis);
        }
        if let Some(cx) = ui.slider("elastic-damping", "Damping", &mut axis.damping_ratio, 0.20..=1.50, 0.05, "") {
            self.apply_elasticity(cx.map, axis);
        }
    }

    fn detents(&mut self, ui: &mut Ui<'_>) {
        let _ = ui.select(
            "detent-axis",
            "Axis",
            &mut self.detent_axis,
            &[
                (DetentAxis::Bearing, "bearing", "Bearing"),
                (DetentAxis::Zoom, "zoom", "Zoom"),
                (DetentAxis::Pitch, "pitch", "Pitch"),
            ],
        );
        let idx = self.detent_axis.index();
        let mut detent = self.detents[idx];
        let mut enabled = detent.is_enabled();
        if let Some(cx) = ui.switch("detent-enabled", "Enabled", &mut enabled) {
            self.apply_detent(cx.map, if enabled { self.remembered_detents[idx] } else { Detent::DISABLED });
        }
        if !enabled {
            return;
        }
        let (min, max, step, unit) = self.detent_axis.spacing_range();
        let display = if self.detent_axis == DetentAxis::Zoom {
            format!("{:.2}", detent.spacing)
        } else {
            format!("{}{unit}", detent.spacing)
        };
        if let Some((spacing, cx)) =
            ui.slider_display("detent-spacing", "Spacing", detent.spacing, min..=max, step, display)
        {
            detent.spacing = spacing;
            self.apply_detent(cx.map, detent);
        }
        let (min, max, step, unit) = self.detent_axis.width_range();
        if let Some(cx) = ui.slider("detent-width", "Width", &mut detent.width, min..=max, step, unit) {
            self.apply_detent(cx.map, detent);
        }
        if let Some(cx) = ui.slider("detent-strength", "Strength", &mut detent.strength, 0.05..=1.0, 0.05, "") {
            self.apply_detent(cx.map, detent);
        }
    }

    fn apply_pitch_limit(&mut self, map: &mut Map, animated: bool) {
        let max_pitch = match self.pitch_preset {
            PitchLimitPreset::Dynamic => PitchLimit::Curve {
                low_zoom: self.pitch_low_zoom,
                high_zoom: self.pitch_high_zoom,
                low_pitch: self.pitch_low,
                high_pitch: self.pitch_high,
                curve: CubicBezierInterpolator::EASE_IN_OUT,
            },
            PitchLimitPreset::Fixed => PitchLimit::Fixed(self.pitch_high),
            PitchLimitPreset::Flat => PitchLimit::Fixed(0.0),
        };
        let _ = map.set_camera_settings(&CameraSettingsOptions {
            max_pitch: Some(max_pitch),
            animation: animated.then(|| AnimationOptions::new(Duration::from_millis(400))),
            ..Default::default()
        });
        self.sync_bounds(&map.camera_settings());
    }

    fn apply_bearing_limit(&mut self, map: &mut Map, animated: bool) {
        let bearing = match self.bearing_preset {
            BearingLimitPreset::Auto => {
                BearingLimit::LockedBelow { min_zoom: self.bearing_min_zoom, bearing: self.bearing_locked }
            }
            BearingLimitPreset::Free => BearingLimit::Free,
            BearingLimitPreset::Locked => BearingLimit::Locked { bearing: self.bearing_locked },
        };
        let _ = map.set_camera_settings(&CameraSettingsOptions {
            bearing: Some(bearing),
            animation: animated.then(|| AnimationOptions::new(Duration::from_millis(400))),
            ..Default::default()
        });
        self.sync_bounds(&map.camera_settings());
    }

    fn apply_elasticity(&mut self, map: &mut Map, axis: AxisElasticity) {
        match self.elastic_axis {
            ElasticAxis::Pan => self.elasticity.pan = axis,
            ElasticAxis::Zoom => self.elasticity.zoom = axis,
            ElasticAxis::Pitch => self.elasticity.pitch = axis,
            ElasticAxis::Bearing => self.elasticity.bearing = axis,
        }
        let _ =
            map.set_camera_settings(&CameraSettingsOptions { elasticity: Some(self.elasticity), ..Default::default() });
        self.sync_bounds(&map.camera_settings());
    }

    fn apply_detent(&mut self, map: &mut Map, value: Detent) {
        let mut detents = map.camera_settings().detents;
        match self.detent_axis {
            DetentAxis::Zoom => detents.zoom = value,
            DetentAxis::Bearing => detents.bearing = value,
            DetentAxis::Pitch => detents.pitch = value,
        }
        let _ = map.set_camera_settings(&CameraSettingsOptions { detents: Some(detents), ..Default::default() });
        self.sync_bounds(&map.camera_settings());
    }
}

/// The bound options that toggle trackball globe panning and free bearing.
#[must_use]
pub fn free_bearing_options(free_bearing: bool) -> CameraSettingsOptions {
    CameraSettingsOptions {
        globe_pan_mode: Some(if free_bearing { GlobePanMode::Trackball } else { GlobePanMode::Turntable }),
        bearing: Some(if free_bearing { BearingLimit::Free } else { BearingLimit::DEFAULT }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::camera::{BearingLimit, CameraDetents, PitchLimit};
    use mln_engine::{Context, ContextOptions, MapOptions};
    use mln_style::size::Size;

    use crate::app::{App, ControlValue, Panel};

    fn assert_near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-6, "expected {expected}, got {actual}");
    }

    #[test]
    fn a_late_pose_edit_cannot_move_the_camera_after_switching_tabs() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let mut map = context.create_map(MapOptions::default()).unwrap();
        let mut app = App::new();
        app.edit(Panel::Camera.edit("roll", ControlValue::Number(24.0)), &mut map);
        assert_near(map.camera().roll, 24.0);
        app.edit(Panel::Camera.edit("camera-tab", ControlValue::String("limits".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("roll", ControlValue::Number(5.0)), &mut map);
        assert_near(map.camera().roll, 24.0);
    }

    #[test]
    fn camera_panel_tabs_configure_limits_and_per_axis_elasticity() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let options = MapOptions { size: Size::new(512, 512), scale_factor: 1.0, ..Default::default() };
        let mut map = context.create_map(options).unwrap();
        let mut app = App::new();
        app.sync_camera_settings(&map.camera_settings());

        // Pose tab starts active with pose sliders + globe pan.
        let pose_ids: Vec<_> = app.snapshot().camera.into_iter().map(|c| c.id).collect();
        assert_eq!(pose_ids, vec!["camera-tab", "pitch", "bearing", "roll", "fov", "globe-pan"]);

        // Switch to Limits tab and configure zoom, pitch curve, and bearing lock threshold.
        app.edit(Panel::Camera.edit("camera-tab", ControlValue::String("limits".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("min-zoom", ControlValue::Number(3.0)), &mut map);
        app.edit(Panel::Camera.edit("max-zoom", ControlValue::Number(14.0)), &mut map);
        app.edit(Panel::Camera.edit("pitch-high", ControlValue::Number(70.0)), &mut map);
        app.edit(Panel::Camera.edit("pitch-low-zoom", ControlValue::Number(4.0)), &mut map);
        app.edit(Panel::Camera.edit("pitch-high-zoom", ControlValue::Number(12.0)), &mut map);
        app.edit(Panel::Camera.edit("bearing-min-zoom", ControlValue::Number(7.5)), &mut map);

        let bounds = map.camera_settings();
        assert_near(bounds.min_zoom, 3.0);
        assert_near(bounds.max_zoom, 14.0);
        let PitchLimit::Curve { low_zoom, high_zoom, high_pitch, .. } = bounds.max_pitch else {
            panic!("expected curved pitch limit, got {:?}", bounds.max_pitch);
        };
        assert_near(low_zoom, 4.0);
        assert_near(high_zoom, 12.0);
        assert_near(high_pitch, 70.0);
        assert_eq!(bounds.bearing, BearingLimit::LockedBelow { min_zoom: 7.5, bearing: 0.0 });

        // Switch to Elastic tab: disable pan independently, tune pan & pitch
        // springs, verify bearing stays untouched, and re-enabling pan restores
        // its prior overscroll.
        app.edit(Panel::Camera.edit("camera-tab", ControlValue::String("elastic".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("elastic-overscroll", ControlValue::Number(180.0)), &mut map);
        assert_near(map.camera_settings().elasticity.pan.max_overscroll, 180.0);
        app.edit(Panel::Camera.edit("elastic-enabled", ControlValue::Bool(false)), &mut map);
        assert!(!map.camera_settings().elasticity.pan.is_enabled());
        assert!(map.camera_settings().elasticity.zoom.is_enabled());
        assert!(map.camera_settings().elasticity.pitch.is_enabled());
        assert!(map.camera_settings().elasticity.bearing.is_enabled());

        app.edit(Panel::Camera.edit("elastic-axis", ControlValue::String("zoom".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("elastic-enabled", ControlValue::Bool(false)), &mut map);
        assert!(!map.camera_settings().elasticity.zoom.is_enabled());

        app.edit(Panel::Camera.edit("elastic-axis", ControlValue::String("pitch".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("elastic-overscroll", ControlValue::Number(18.0)), &mut map);
        app.edit(Panel::Camera.edit("elastic-damping", ControlValue::Number(0.6)), &mut map);
        app.edit(Panel::Camera.edit("elastic-response", ControlValue::Number(440.0)), &mut map);
        let pitch_el = map.camera_settings().elasticity.pitch;
        assert_near(pitch_el.max_overscroll, 18.0);
        assert_near(pitch_el.damping_ratio, 0.6);
        assert_eq!(pitch_el.response.as_millis(), 440);
        // Bearing remained at default.
        assert_near(map.camera_settings().elasticity.bearing.max_overscroll, 15.0);

        // Re-enabling pan and zoom restores their previous overscroll values.
        app.edit(Panel::Camera.edit("elastic-axis", ControlValue::String("pan".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("elastic-enabled", ControlValue::Bool(true)), &mut map);
        assert_near(map.camera_settings().elasticity.pan.max_overscroll, 180.0);
        app.edit(Panel::Camera.edit("elastic-axis", ControlValue::String("zoom".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("elastic-enabled", ControlValue::Bool(true)), &mut map);
        assert_near(map.camera_settings().elasticity.zoom.max_overscroll, 0.75);

        // Switch to Detents tab: tune bearing, toggle off and back on to verify
        // tuned parameters are restored, and enable zoom detent independently.
        app.edit(Panel::Camera.edit("camera-tab", ControlValue::String("detents".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("detent-width", ControlValue::Number(18.0)), &mut map);
        assert_near(map.camera_settings().detents.bearing.width, 18.0);
        app.edit(Panel::Camera.edit("detent-enabled", ControlValue::Bool(false)), &mut map);
        assert_eq!(map.camera_settings().detents, CameraDetents::NONE);
        app.edit(Panel::Camera.edit("detent-enabled", ControlValue::Bool(true)), &mut map);
        assert_near(map.camera_settings().detents.bearing.width, 18.0);
        app.edit(Panel::Camera.edit("detent-axis", ControlValue::String("zoom".to_owned())), &mut map);
        app.edit(Panel::Camera.edit("detent-enabled", ControlValue::Bool(true)), &mut map);
        let detents = map.camera_settings().detents;
        assert!(detents.zoom.is_enabled() && detents.bearing.is_enabled() && !detents.pitch.is_enabled());
    }
}
