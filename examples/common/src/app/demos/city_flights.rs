//! Showcase: "City flights" (Camera API).
//!
//! Scenic flights between world landmarks with selectable camera motion
//! (Fly, Ease, Jump).

use std::time::Duration;

use mln_engine::camera::{
    AnimationOptions, CameraFitArea, CameraFitOptions, CameraFitUpdate, CameraOptions, CameraUpdate, CameraUpdateMode,
    GesturePhase,
};
use mln_engine::geo::EdgeInsets;
use mln_style::geo::{LatLng, LatLngBounds};

use crate::app::{Base, Demo, DemoInfo, HostRequest, PlaceItem, Scene, SegmentOption, Ui};

pub(crate) struct CityFlights {
    motion: String,
    active_place: Option<String>,
}

impl Default for CityFlights {
    fn default() -> Self {
        Self { motion: "fly".to_owned(), active_place: None }
    }
}

impl CityFlights {
    fn camera_mode(&self) -> (CameraUpdateMode, AnimationOptions) {
        match self.motion.as_str() {
            "ease" => (CameraUpdateMode::Ease, AnimationOptions::new(Duration::from_millis(1200))),
            "jump" => (CameraUpdateMode::Jump, AnimationOptions::default()),
            // Stock `fly_to`: lets the camera pick its own natural zoom-out arc and duration.
            _ => (CameraUpdateMode::Fly, AnimationOptions::default()),
        }
    }

    fn move_to(&self, cx: &mut Scene<'_>, lat: f64, lon: f64, zoom: f64, pitch: f64, bearing: f64) {
        if let Ok(center) = LatLng::new(lat, lon) {
            let (mode, animation) = self.camera_mode();
            cx.camera(CameraUpdate {
                mode,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(zoom),
                    pitch: Some(pitch),
                    bearing: Some(bearing),
                    roll: Some(0.0),
                    ..Default::default()
                },
                animation,
                phase: GesturePhase::None,
            });
        }
    }
}

impl Demo for CityFlights {
    fn info() -> DemoInfo {
        DemoInfo {
            id: "city-flights",
            title: "City flights",
            icon: "compass",
            description: "Fly between world landmarks in different camera motions.",
            base: Base::Current,
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some((v, _)) = ui.segmented(
            "motion",
            "Flight style",
            &self.motion,
            vec![
                SegmentOption::new("fly", "Fly"),
                SegmentOption::new("ease", "Ease"),
                SegmentOption::new("jump", "Jump"),
            ],
        ) {
            self.motion = v;
        }
        if let Some((place, cx)) = ui.places(
            "places",
            "Destinations",
            vec![
                PlaceItem::new("manhattan", "Lower Manhattan", "New York · 3D skyline"),
                PlaceItem::new("canyon", "Grand Canyon", "Arizona · 3D terrain"),
                PlaceItem::new("tokyo", "Central Tokyo", "Japan · Urban skyline"),
                PlaceItem::new("alps", "Matterhorn, Alps", "Switzerland · 3D ridges"),
                PlaceItem::new("europe", "Western Europe", "Fit bounds"),
            ],
            self.active_place.clone(),
        ) {
            self.active_place = Some(place.clone());
            match place.as_str() {
                "manhattan" => self.move_to(cx, 40.7082, -74.0112, 15.2, 62.0, 28.0),
                "canyon" => {
                    cx.emit(HostRequest::LoadCatalogStyle("liberty-3d"));
                    self.move_to(cx, 36.1069, -112.1129, 12.2, 68.0, 35.0);
                }
                "tokyo" => self.move_to(cx, 35.6812, 139.7671, 13.6, 54.0, -22.0),
                "alps" => {
                    cx.emit(HostRequest::LoadCatalogStyle("satellite-3d"));
                    self.move_to(cx, 45.9766, 7.6585, 12.5, 72.0, 210.0);
                }
                "europe" => {
                    if let (Ok(sw), Ok(ne)) = (LatLng::new(36.0, -10.0), LatLng::new(60.0, 26.0)) {
                        let (mode, animation) = self.camera_mode();
                        let margin = EdgeInsets::new(48.0, 48.0, 48.0, 48.0);
                        let update =
                            CameraFitUpdate { mode, animation, fit: CameraFitOptions { margin, ..Default::default() } };
                        let _ = cx.map.fit_camera(&CameraFitArea::Bounds(LatLngBounds::hull(sw, ne)), &update);
                    }
                }
                _ => {}
            }
        }
    }
}
