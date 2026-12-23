//! Satellites around the globe of the "Night sky" showcase, at their true
//! heights. Their orbits have the real altitudes, inclinations and periods; where
//! the satellites are on them is made up.

use serde_json::{Value, json};

use crate::lab::{Control, ControlValue, ProbeCx, SegmentOption};

const ORBIT_SOURCE: &str = "orbits";
const ORBIT_LAYER: &str = "orbits-line";
const SATELLITE_SOURCE: &str = "satellites";
const SATELLITE_LAYER: &str = "satellites-mark";

const EARTH_RADIUS_KM: f64 = 6371.0;
/// The Earth's gravitational parameter, in km³/s².
const EARTH_GRAVITY: f64 = 398_600.4;
/// How long the Earth takes to turn once against the stars, in minutes.
const DAY_MINUTES: f64 = 1436.07;

struct Satellite {
    altitude_km: f64,
    /// The orbit's tilt from the equator, and where it crosses it northward.
    inclination: f64,
    node: f64,
    /// How far along the orbit from there the satellite starts.
    phase: f64,
    color: &'static str,
}

struct Constellation {
    id: &'static str,
    name: &'static str,
    caption: &'static str,
    /// How many times faster than in reality the time passes.
    speed: f64,
    satellites: fn() -> Vec<Satellite>,
}

const CONSTELLATIONS: &[Constellation] = &[
    Constellation {
        id: "low",
        name: "Low orbit",
        caption: "Space Station 420 km (gold) · Hubble 520 km (cyan) · Landsat 705 km (pink)",
        speed: 150.0,
        satellites: || {
            let satellite = |altitude_km, inclination, node, phase, color| Satellite {
                altitude_km,
                inclination,
                node,
                phase,
                color,
            };
            vec![
                satellite(420.0, 51.6, -70.0, 20.0, "#fbbf24"),
                satellite(520.0, 28.5, 40.0, 200.0, "#22d3ee"),
                satellite(705.0, 98.2, -10.0, 60.0, "#f472b6"),
            ]
        },
    },
    Constellation {
        id: "navigation",
        name: "GPS",
        caption: "24 GPS satellites in 6 orbits, 20,200 km up",
        speed: 1500.0,
        satellites: || {
            const COLORS: [&str; 6] = ["#fbbf24", "#22d3ee", "#f472b6", "#a3e635", "#c084fc", "#fb923c"];
            (0..24)
                .map(|satellite| {
                    let (plane, slot) = (satellite / 4, satellite % 4);
                    Satellite {
                        altitude_km: 20_200.0,
                        inclination: 55.0,
                        node: 60.0 * f64::from(plane),
                        phase: 90.0 * f64::from(slot) + 15.0 * f64::from(plane),
                        color: COLORS[plane as usize],
                    }
                })
                .collect()
        },
    },
];

impl Satellite {
    fn radius_km(&self) -> f64 {
        EARTH_RADIUS_KM + self.altitude_km
    }

    fn period_minutes(&self) -> f64 {
        std::f64::consts::TAU * (self.radius_km().powi(3) / EARTH_GRAVITY).sqrt() / 60.0
    }

    /// The longitude, latitude and height over the Earth at `minutes` of the
    /// place `angle` degrees along the orbit. The longitude goes on past 180°,
    /// so that the places of an arc connect.
    fn place(&self, angle: f64, minutes: f64) -> [f64; 3] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let (sin_tilt, cos_tilt) = self.inclination.to_radians().sin_cos();
        let latitude = (sin * sin_tilt).asin().to_degrees();
        let turned = (sin * cos_tilt).atan2(cos).to_degrees();
        // How far around, in whole turns too, east or for a retrograde orbit west.
        let around = if cos_tilt < 0.0 { -angle } else { angle };
        let turned = turned + 360.0 * ((around - turned) / 360.0).round();
        [self.node + turned - 360.0 * minutes / DAY_MINUTES, latitude, self.altitude_km * 1000.0]
    }

    /// The feature of the orbit from `start` to `end` degrees along it.
    fn arc(&self, start: f64, end: f64, minutes: f64) -> Value {
        let steps = ((end - start) / 3.0).ceil().max(2.0) as u32;
        let base = self.place(start, minutes)[0];
        let shift = 360.0 * (base / 360.0).round();
        let places: Vec<[f64; 3]> = (0..=steps)
            .map(|step| {
                let [lon, lat, height] =
                    self.place(start + (end - start) * f64::from(step) / f64::from(steps), minutes);
                [lon - shift, lat, height]
            })
            .collect();
        json!({
            "type": "Feature",
            "properties": { "color": self.color },
            "geometry": { "type": "LineString", "coordinates": places },
        })
    }
}

/// The orbits that the globe shows, and their time.
pub(super) struct Orbits {
    shown: Option<&'static Constellation>,
    playing: bool,
    minutes: f64,
}

impl Default for Orbits {
    fn default() -> Self {
        Self { shown: CONSTELLATIONS.first(), playing: true, minutes: 0.0 }
    }
}

impl Orbits {
    /// How many times as far from the Earth's center as its surface the
    /// orbits reach.
    pub(super) fn reach(&self) -> f64 {
        let reach = |satellite: &Satellite| satellite.radius_km() / EARTH_RADIUS_KM;
        self.shown.map_or(1.0, |shown| (shown.satellites)().iter().map(reach).fold(1.0, f64::max))
    }

    fn data(&self) -> [Value; 2] {
        let satellites = self.shown.map_or_else(Vec::new, |shown| (shown.satellites)());
        let mut orbits: Vec<Value> = Vec::new();
        let mut last = None;
        for satellite in &satellites {
            // Satellites that follow each other share an orbit.
            let orbit = (satellite.altitude_km, satellite.inclination, satellite.node);
            if last != Some(orbit) {
                orbits.push(satellite.arc(0.0, 360.0, self.minutes));
                last = Some(orbit);
            }
        }
        let marks: Vec<Value> = satellites
            .iter()
            .map(|satellite| {
                let at = satellite.phase + 360.0 * self.minutes / satellite.period_minutes();
                satellite.arc(at - 0.8, at + 0.8, self.minutes)
            })
            .collect();
        [orbits, marks].map(|features| json!({ "type": "FeatureCollection", "features": features }))
    }

    pub(super) fn attach(&self, cx: &mut ProbeCx<'_>) {
        for layer in [ORBIT_LAYER, SATELLITE_LAYER] {
            cx.remove_layer(layer);
        }
        for source in [ORBIT_SOURCE, SATELLITE_SOURCE] {
            cx.remove_source(source);
        }
        if self.shown.is_none() {
            return;
        }
        let [orbits, marks] = self.data();
        cx.add_raised_source(ORBIT_SOURCE, &orbits);
        cx.add_raised_source(SATELLITE_SOURCE, &marks);
        let layer = |id: &str, source: &str, cap: &str, paint: Value| {
            json!({
                "id": id, "type": "line", "source": source, "paint": paint,
                "layout": { "line-cap": cap, "org.maplibre.mlnrs:line-pitch-alignment": "viewport" },
            })
        };
        let orbit = json!({ "line-color": ["get", "color"], "line-width": 2, "line-opacity": 0.8 });
        let mark = json!({ "line-color": "#ffffff", "line-width": 9 });
        cx.add_layer_json(&layer(ORBIT_LAYER, ORBIT_SOURCE, "butt", orbit).to_string(), None);
        cx.add_layer_json(&layer(SATELLITE_LAYER, SATELLITE_SOURCE, "round", mark).to_string(), None);
    }

    pub(super) fn controls(&self) -> Vec<Control> {
        let mut options = vec![SegmentOption::new("off", "Off")];
        options.extend(CONSTELLATIONS.iter().map(|shown| SegmentOption::new(shown.id, shown.name)));
        let shown = self.shown.map_or("off", |shown| shown.id);
        let mut controls = vec![Control::segmented_compact("orbits", "Orbits", shown, options)];
        if let Some(shown) = self.shown {
            controls.extend([
                Control::stat("orbits-caption", shown.caption),
                Control::play("orbits-playing", "Move satellites", "Stop satellites", self.playing),
            ]);
        }
        controls
    }

    /// Takes the change of a control, if it is one of these. Returns whether it
    /// is.
    pub(super) fn on_control(&mut self, id: &str, value: &ControlValue, cx: &mut ProbeCx<'_>) -> bool {
        match (id, value) {
            ("orbits", ControlValue::String(shown)) => {
                self.shown = CONSTELLATIONS.iter().find(|constellation| constellation.id == shown);
                self.attach(cx);
            }
            ("orbits-playing", ControlValue::Bool(playing)) => self.playing = *playing,
            _ => return false,
        }
        true
    }

    pub(super) fn needs_tick(&self) -> bool {
        self.playing && self.shown.is_some()
    }

    pub(super) fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) {
        let Some(shown) = self.shown else { return };
        self.minutes += dt_ms.max(0.0) / 60_000.0 * shown.speed;
        let [orbits, marks] = self.data();
        cx.set_raised_data(ORBIT_SOURCE, orbits);
        cx.set_raised_data(SATELLITE_SOURCE, marks);
    }
}
