//! Probe for `org.maplibre.is-open-now` (`mln-rs-opening-hours`).

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_opening_hours::IS_OPEN_NOW_EXPRESSION;
use mln_style::geo::LatLng;

use crate::lab::{ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta};

const SOURCE_ID: &str = "lab-opening-hours-pois";
const CIRCLE_LAYER: &str = "lab-opening-hours-circles";
const LABEL_LAYER: &str = "lab-opening-hours-labels";

/// Monday 2024-01-08 00:00:00 UTC (a normal non-holiday week).
const MONDAY_MIDNIGHT_UNIX: i64 = 1_704_672_000;

const DAYS: [(&str, &str); 7] = [
    ("0", "Monday"),
    ("1", "Tuesday"),
    ("2", "Wednesday"),
    ("3", "Thursday"),
    ("4", "Friday"),
    ("5", "Saturday"),
    ("6", "Sunday"),
];

pub(crate) struct OpeningHoursProbe {
    /// 0 = Monday .. 6 = Sunday.
    day_index: u32,
    /// Minutes past midnight, 0..=1425 in 15-minute steps.
    minute_of_day: u32,
    auto_advance: bool,
    elapsed_ms: f64,
}

impl Default for OpeningHoursProbe {
    fn default() -> Self {
        Self { day_index: 2, minute_of_day: 14 * 60 + 30, auto_advance: false, elapsed_ms: 0.0 }
    }
}

impl OpeningHoursProbe {
    #[must_use]
    pub(crate) fn unix_seconds(&self) -> i64 {
        MONDAY_MIDNIGHT_UNIX + i64::from(self.day_index) * 86_400 + i64::from(self.minute_of_day) * 60
    }

    fn formatted_time(&self) -> String {
        format!("{:02}:{:02}", self.minute_of_day / 60, self.minute_of_day % 60)
    }

    fn day_name(&self) -> &'static str {
        DAYS.get(self.day_index as usize).map_or("Monday", |(_, name)| *name)
    }

    fn source_json() -> String {
        let pois = [
            ("24/7 Pharmacy", "24/7", 4.8952, 52.3735),
            ("Morning Bakery", "Mo-Sa 07:00-15:00", 4.8880, 52.3718),
            ("Weekday Office", "Mo-Fr 09:00-17:00", 4.9025, 52.3720),
            ("Split-Shift Café", "Mo-Fr 08:30-12:00, 13:30-18:00", 4.8910, 52.3675),
            ("Canal Bistro", "Tu-Su 11:30-22:00", 4.8995, 52.3678),
            ("Weekend Museum", "Sa-Su 10:00-18:00", 4.8835, 52.3688),
            ("Night Club", "Fr-Sa 21:00-03:00", 4.8955, 52.3652),
            ("Evening Market", "Mo-Su 16:00-23:00", 4.9060, 52.3695),
        ];
        let features: Vec<serde_json::Value> = pois
            .iter()
            .enumerate()
            .map(|(idx, (name, hours, lon, lat))| {
                serde_json::json!({
                    "type": "Feature",
                    "id": idx + 1,
                    "geometry": { "type": "Point", "coordinates": [lon, lat] },
                    "properties": {
                        "name": name,
                        "opening_hours": hours,
                    }
                })
            })
            .collect();
        serde_json::json!({
            "type": "geojson",
            "data": { "type": "FeatureCollection", "features": features }
        })
        .to_string()
    }

    fn attach(cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);

        cx.add_source_json(SOURCE_ID, &Self::source_json());

        let is_open = serde_json::json!([IS_OPEN_NOW_EXPRESSION, ["get", "opening_hours"]]);
        let circles = serde_json::json!({
            "id": CIRCLE_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": ["case", is_open, 11, 8],
                "circle-color": ["case", is_open, "#16a34a", "#dc2626"],
                "circle-stroke-width": 2.5,
                "circle-stroke-color": "#ffffff"
            }
        })
        .to_string();
        cx.add_layer_json(&circles, None);

        let labels = serde_json::json!({
            "id": LABEL_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "text-field": [
                    "concat",
                    ["get", "name"],
                    "\n",
                    ["get", "opening_hours"],
                    " (",
                    ["case", is_open, "OPEN", "CLOSED"],
                    ")"
                ],
                "text-size": 11,
                "text-offset": [0, 1.8],
                "text-anchor": "top",
                "text-allow-overlap": true
            },
            "paint": {
                "text-color": ["case", is_open, "#14532d", "#7f1d1d"],
                "text-halo-color": "#ffffff",
                "text-halo-width": 1.5
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);
    }

    fn sync_clock(&self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::SyncOpeningHoursClock(self.unix_seconds()));
    }
}

impl Probe for OpeningHoursProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "opening-hours",
            title: "Opening Hours",
            category: ProbeCategory::Expressions,
            summary: "HOST-dependent OSM opening_hours evaluation (org.maplibre.is-open-now) with live clock scrubbing and worker sync.",
            checklist: &[
                "Scrub the time slider to watch POIs flip between green (OPEN) and red (CLOSED)",
                "Switch to Saturday/Sunday to verify Weekend Museum opens and Weekday Office closes",
                "On Web, verify tile workers stay synchronized with no stale colors after scrubbing",
            ],
            needs_tap: false,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let summary = format!(
            "Simulated local clock: {} {}\nGreen = OPEN, Red = CLOSED\nPOIs test 24/7, weekday, split-shift, weekend, and overnight rules.",
            self.day_name(),
            self.formatted_time()
        );
        vec![
            Control::choice(
                "day",
                "Day of week",
                self.day_index.to_string(),
                DAYS.iter().map(|(v, l)| ChoiceOption::new(*v, *l)).collect(),
            ),
            Control::slider_display(
                "time",
                "Time of day",
                f64::from(self.minute_of_day),
                0.0,
                1425.0,
                15.0,
                self.formatted_time(),
            ),
            Control::toggle("auto", "Auto-advance clock", self.auto_advance),
            Control::readout("clock", "Clock", summary),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.sync_clock(cx);
        Self::attach(cx);
        if let Ok(center) = LatLng::new(52.3698, 4.8950) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(13.6),
                    pitch: Some(0.0),
                    bearing: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(500)),
                phase: GesturePhase::None,
            });
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.sync_clock(cx);
        Self::attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("day", ControlValue::String(v)) => {
                if let Ok(day) = v.parse::<u32>() {
                    self.day_index = day.min(6);
                    self.sync_clock(cx);
                }
            }
            ("time", ControlValue::Number(v)) => {
                self.minute_of_day = ((v / 15.0).round() as u32 * 15).min(1425);
                self.sync_clock(cx);
            }
            ("auto", ControlValue::Bool(on)) => {
                self.auto_advance = on;
                self.elapsed_ms = 0.0;
            }
            _ => {}
        }
    }

    fn needs_tick(&self) -> bool {
        self.auto_advance
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) {
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms >= 350.0 {
            self.elapsed_ms = 0.0;
            self.minute_of_day += 15;
            if self.minute_of_day >= 1440 {
                self.minute_of_day = 0;
                self.day_index = (self.day_index + 1) % 7;
            }
            self.sync_clock(cx);
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.auto_advance = false;
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);
    }
}
