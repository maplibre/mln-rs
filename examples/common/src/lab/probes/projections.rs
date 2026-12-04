//! Probe for `mln-rs-projections`: `org.maplibre.planar`, `EPSG:4326`, and
//! `EPSG:3413`.

use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode};
use mln_plugin::{CrsPoint, LatLng as PluginLatLng, ProjectionPlugin as _};
use mln_projections::{EPSG_3413_NAME, EPSG_4326_NAME, PLANAR_NAME, PlanarPlugin};
use mln_style::geo::LatLng;

use crate::lab::{
    ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta, TapEvent,
};
use crate::{PLANAR_HEIGHT_METERS, PLANAR_WIDTH_METERS};

pub(crate) struct ProjectionsProbe {
    crs: String,
    planar: PlanarPlugin,
    readout: String,
}

impl Default for ProjectionsProbe {
    fn default() -> Self {
        Self {
            crs: PLANAR_NAME.to_owned(),
            planar: PlanarPlugin::new(PLANAR_WIDTH_METERS, PLANAR_HEIGHT_METERS),
            readout: "Tap anywhere on the floor plan or map to read projected coordinates.".to_owned(),
        }
    }
}

impl ProjectionsProbe {
    fn planar_ring(&self, corners: &[(f64, f64)]) -> Vec<[f64; 2]> {
        corners
            .iter()
            .filter_map(|&(x, y)| self.planar.inverse(CrsPoint::new(x, y)))
            .map(|ll| [ll.longitude, ll.latitude])
            .collect()
    }

    fn planar_point(&self, x: f64, y: f64) -> [f64; 2] {
        self.planar.inverse(CrsPoint::new(x, y)).map_or([0.0, 0.0], |ll| [ll.longitude, ll.latitude])
    }

    pub(crate) fn build_planar_style(&self) -> String {
        let rooms: [(&str, &str, f64, f64, f64, f64); 7] = [
            ("Building Shell", "#1e293b", 0.0, 0.0, 200.0, 100.0),
            ("Main Atrium", "#334155", 65.0, 25.0, 135.0, 75.0),
            ("Studio A (60×40m)", "#1d4ed8", 5.0, 55.0, 62.0, 95.0),
            ("Studio B (60×45m)", "#0f766e", 5.0, 5.0, 62.0, 50.0),
            ("Lab Bench", "#7c3aed", 138.0, 55.0, 195.0, 95.0),
            ("Conference Room", "#b45309", 138.0, 28.0, 195.0, 52.0),
            ("Cafeteria", "#be123c", 138.0, 5.0, 195.0, 25.0),
        ];
        let mut poly_features = Vec::new();
        let mut label_features = Vec::new();
        for (name, color, x0, y0, x1, y1) in rooms {
            let ring = self.planar_ring(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]);
            poly_features.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "Polygon", "coordinates": [ring] },
                "properties": { "name": name, "color": color }
            }));
            if name != "Building Shell" {
                let pt = self.planar_point(f64::midpoint(x0, x1), f64::midpoint(y0, y1));
                label_features.push(serde_json::json!({
                    "type": "Feature",
                    "geometry": { "type": "Point", "coordinates": pt },
                    "properties": { "name": name }
                }));
            }
        }
        // 20-meter reference grid lines
        let mut grid_features = Vec::new();
        for x in (0..=200).step_by(20) {
            let line = self.planar_ring(&[(f64::from(x), 0.0), (f64::from(x), 100.0)]);
            grid_features.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "LineString", "coordinates": line },
                "properties": {}
            }));
        }
        for y in (0..=100).step_by(20) {
            let line = self.planar_ring(&[(0.0, f64::from(y)), (200.0, f64::from(y))]);
            grid_features.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "LineString", "coordinates": line },
                "properties": {}
            }));
        }

        serde_json::json!({
            "version": 8,
            "name": "Planar Floor Plan (200m × 100m)",
            "projection": { "type": PLANAR_NAME },
            "sources": {
                "rooms": { "type": "geojson", "data": { "type": "FeatureCollection", "features": poly_features } },
                "grid": { "type": "geojson", "data": { "type": "FeatureCollection", "features": grid_features } },
                "labels": { "type": "geojson", "data": { "type": "FeatureCollection", "features": label_features } }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#0b1120" } },
                { "id": "rooms-fill", "type": "fill", "source": "rooms", "paint": { "fill-color": ["get", "color"], "fill-opacity": 0.78 } },
                { "id": "grid-lines", "type": "line", "source": "grid", "paint": { "line-color": "rgba(255,255,255,0.12)", "line-width": 1 } },
                { "id": "rooms-outline", "type": "line", "source": "rooms", "paint": { "line-color": "#e2e8f0", "line-width": 2 } },
                {
                    "id": "rooms-labels",
                    "type": "symbol",
                    "source": "labels",
                    "layout": { "text-field": ["get", "name"], "text-size": 14, "text-allow-overlap": true },
                    "paint": { "text-color": "#f8fafc", "text-halo-color": "#0b1120", "text-halo-width": 1.5 }
                }
            ]
        })
        .to_string()
    }

    pub(crate) fn build_epsg4326_style() -> String {
        let mut lines = Vec::new();
        for lon in (-180..=180).step_by(30) {
            let mut coords = Vec::new();
            for lat in (-85..=85).step_by(5) {
                coords.push([f64::from(lon), f64::from(lat)]);
            }
            lines.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "LineString", "coordinates": coords },
                "properties": { "major": lon == 0 }
            }));
        }
        for lat in (-60..=60).step_by(30) {
            let mut coords = Vec::new();
            for lon in (-180..=180).step_by(10) {
                coords.push([f64::from(lon), f64::from(lat)]);
            }
            lines.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "LineString", "coordinates": coords },
                "properties": { "major": lat == 0 }
            }));
        }
        let cities = [
            ("Amsterdam", 4.90, 52.37),
            ("New York", -74.00, 40.71),
            ("Tokyo", 139.69, 35.69),
            ("Sydney", 151.21, -33.87),
            ("São Paulo", -46.63, -23.55),
            ("Cairo", 31.24, 30.04),
            ("Reykjavik", -21.94, 64.15),
            ("Ushuaia", -68.30, -54.80),
        ];
        let city_features: Vec<serde_json::Value> = cities
            .iter()
            .map(|(name, lon, lat)| {
                serde_json::json!({
                    "type": "Feature",
                    "geometry": { "type": "Point", "coordinates": [lon, lat] },
                    "properties": { "name": format!("{name} ({lat:.0}°, {lon:.0}°)") }
                })
            })
            .collect();

        serde_json::json!({
            "version": 8,
            "name": "EPSG:4326 Plate Carrée",
            "projection": { "type": EPSG_4326_NAME },
            "sources": {
                "graticule": { "type": "geojson", "data": { "type": "FeatureCollection", "features": lines } },
                "cities": { "type": "geojson", "data": { "type": "FeatureCollection", "features": city_features } }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#0c192c" } },
                {
                    "id": "graticule",
                    "type": "line",
                    "source": "graticule",
                    "paint": {
                        "line-color": ["case", ["get", "major"], "#38bdf8", "rgba(148,163,184,0.35)"],
                        "line-width": ["case", ["get", "major"], 2, 1]
                    }
                },
                {
                    "id": "cities-dots",
                    "type": "circle",
                    "source": "cities",
                    "paint": { "circle-radius": 6, "circle-color": "#f59e0b", "circle-stroke-width": 1.5, "circle-stroke-color": "#ffffff" }
                },
                {
                    "id": "cities-labels",
                    "type": "symbol",
                    "source": "cities",
                    "layout": { "text-field": ["get", "name"], "text-size": 12, "text-offset": [0, 1.4], "text-anchor": "top", "text-allow-overlap": true },
                    "paint": { "text-color": "#f8fafc", "text-halo-color": "#0c192c", "text-halo-width": 1.5 }
                }
            ]
        })
        .to_string()
    }

    pub(crate) fn build_epsg3413_style() -> String {
        serde_json::json!({
            "version": 8,
            "name": "EPSG:3413 Arctic",
            "projection": { "type": EPSG_3413_NAME },
            "sources": {
                "blue-marble": {
                    "type": "raster",
                    "tiles": [
                        "https://gibs.earthdata.nasa.gov/wms/epsg3413/best/wms.cgi?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3413&BBOX={bbox}&WIDTH=512&HEIGHT=512&FORMAT=image/png&TRANSPARENT=TRUE&LAYERS=BlueMarble_ShadedRelief_Bathymetry"
                    ],
                    "tileSize": 512,
                    "maxzoom": 6,
                    "attribution": "Imagery: NASA GIBS"
                },
                "coastlines": {
                    "type": "raster",
                    "tiles": [
                        "https://gibs.earthdata.nasa.gov/wms/epsg3413/best/wms.cgi?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3413&BBOX={bbox}&WIDTH=512&HEIGHT=512&FORMAT=image/png&TRANSPARENT=TRUE&LAYERS=Coastlines"
                    ],
                    "tileSize": 512,
                    "maxzoom": 6
                }
            },
            "layers": [
                { "id": "blue-marble", "type": "raster", "source": "blue-marble" },
                { "id": "coastlines", "type": "raster", "source": "coastlines" }
            ]
        })
        .to_string()
    }

    fn load_current(&self, cx: &mut ProbeCx<'_>) {
        // Clear any global projection override so the style's custom CRS takes effect.
        cx.emit(LabEffect::SetProjection(None));
        let (json, lat, lon, zoom) = match self.crs.as_str() {
            EPSG_4326_NAME => (Self::build_epsg4326_style(), 10.0, 0.0, 1.0),
            EPSG_3413_NAME => (Self::build_epsg3413_style(), 78.0, -40.0, 1.2),
            _ => (self.build_planar_style(), 0.0, 0.0, 1.6),
        };
        cx.emit(LabEffect::LoadStyleJson { json, dark: true });
        if let Ok(center) = LatLng::new(lat, lon) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Jump,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(zoom),
                    bearing: Some(0.0),
                    pitch: Some(0.0),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
    }
}

impl Probe for ProjectionsProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "projections",
            title: "Custom Projections (CRS)",
            category: ProbeCategory::Projections,
            summary: "Switch between org.maplibre.planar (indoor floor plan), EPSG:4326 (Plate Carrée), and EPSG:3413 (Arctic Polar Stereographic).",
            checklist: &[
                "Tap rooms on the Planar floor plan to read exact (x, y) meters via PlanarPlugin::forward",
                "Switch to EPSG:4326 and pan horizontally across ±180° to verify wrapping",
                "Switch to EPSG:3413 and verify NASA GIBS Arctic tiles align over Greenland",
            ],
            needs_tap: true,
            owns_style: true,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::choice(
                "crs",
                "Projection plugin",
                &self.crs,
                vec![
                    ChoiceOption::new(PLANAR_NAME, "Planar Floor Plan (org.maplibre.planar)"),
                    ChoiceOption::new(EPSG_4326_NAME, "Plate Carrée (EPSG:4326)"),
                    ChoiceOption::new(EPSG_3413_NAME, "Arctic Polar (EPSG:3413)"),
                ],
            ),
            Control::readout("coords", "Coordinate Readout", &self.readout),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.load_current(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        if id == "crs"
            && let ControlValue::String(crs) = value
        {
            self.crs = crs;
            self.readout = format!("Switched to {}. Tap map to inspect coordinates.", self.crs);
            self.load_current(cx);
        }
    }

    fn on_tap(&mut self, tap: TapEvent, _cx: &mut ProbeCx<'_>) {
        let Some(pos) = tap.lng_lat else {
            self.readout = format!("Tap ({:.0}, {:.0}): off valid projection bounds", tap.screen.x, tap.screen.y);
            return;
        };
        if self.crs == PLANAR_NAME
            && let Some(pt) = self.planar.forward(PluginLatLng::new(pos.latitude(), pos.longitude()))
        {
            self.readout = format!(
                "Planar: x = {:.1} m, y = {:.1} m (of 200 × 100 m)\nLatLng: {:.4}, {:.4}",
                pt.x,
                pt.y,
                pos.latitude(),
                pos.longitude()
            );
        } else {
            self.readout = format!("CRS: {}\nLatLng: {:.5}, {:.5}", self.crs, pos.latitude(), pos.longitude());
        }
    }
}
