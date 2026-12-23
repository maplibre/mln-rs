//! Showcase: "Cable metros" (a GeoJSON source's `heightMode` over terrain):
//! the gondola lines of three cities, hung from their towers, with cabins to
//! ride along with.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::lab::{Control, ControlValue, HostState, LabEffect, PlaceItem, Probe, ProbeCx, ProbeMeta, SegmentOption};

const BASE_STYLE: &str = "liberty-3d";
/// See assets/cable-metros/README.md.
const CITIES: &str = include_str!("../../../assets/cable-metros/cities.json");

const CABLE_SOURCE: &str = "lab-cable";
const CASING_LAYER: &str = "lab-cable-casing";
const CABLE_LAYER: &str = "lab-cable-layer";
const TOWER_SOURCE: &str = "lab-cable-towers";
const TOWER_LAYER: &str = "lab-cable-towers-layer";
const CABIN_SOURCE: &str = "lab-cable-cabins";
const CABIN_OUTLINE_LAYER: &str = "lab-cable-cabins-outline";
const CABIN_LAYER: &str = "lab-cable-cabins-layer";
const STATION_SOURCE: &str = "lab-cable-stations";
const STATION_LAYER: &str = "lab-cable-stations-layer";

const PITCH_ALIGNMENT: &str = "org.maplibre.mlnrs:line-pitch-alignment";

const METERS_PER_DEGREE: f64 = 111_320.0;

/// How much a cable hangs through between two towers, of their distance.
const SAG: f64 = 0.012;
/// How many straight pieces draw a cable between two towers.
const PIECES_PER_SPAN: u32 = 8;
const METERS_BETWEEN_CABINS: f64 = 180.0;
const CABIN_LENGTH: f64 = 5.0;
/// Six times as fast as the real ones.
const METERS_PER_SECOND: f64 = 30.0;
/// How far ahead of its cabin a ride looks.
const LOOK_AHEAD: f64 = 250.0;

#[derive(Deserialize)]
struct City {
    id: String,
    name: String,
    lines: Vec<CableLine>,
    stations: Vec<Station>,
}

#[derive(Deserialize)]
struct CableLine {
    name: String,
    color: String,
    /// From the lower end.
    towers: Vec<Tower>,
}

/// A tower's longitude and latitude, the elevation of the ground there, and how
/// high above it the cable hangs, in meters.
#[derive(Clone, Copy, Deserialize)]
struct Tower(f64, f64, f64, f64);

#[derive(Deserialize)]
struct Station {
    name: String,
    at: [f64; 2],
}

/// A place on a cable: its longitude and latitude, and its height in meters.
type Place = [f64; 3];

impl CableLine {
    /// The places that draw the cable, which hangs through between the towers.
    fn cable(&self) -> Vec<Place> {
        let top = |tower: &Tower| tower.2 + tower.3;
        let mut cable = Vec::new();
        for pair in self.towers.windows(2) {
            let (from, to) = (&pair[0], &pair[1]);
            let sag = SAG * ground_distance([from.0, from.1], [to.0, to.1]);
            for piece in 0..PIECES_PER_SPAN {
                let part = f64::from(piece) / f64::from(PIECES_PER_SPAN);
                let mix = |from: f64, to: f64| from + (to - from) * part;
                let hang = 4.0 * sag * part * (1.0 - part);
                cable.push([mix(from.0, to.0), mix(from.1, to.1), mix(top(from), top(to)) - hang]);
            }
        }
        cable.extend(self.towers.last().map(|tower| [tower.0, tower.1, top(tower)]));
        cable
    }

    fn length(&self) -> f64 {
        self.towers.windows(2).map(|pair| ground_distance([pair[0].0, pair[0].1], [pair[1].0, pair[1].1])).sum()
    }

    /// How much higher the line's highest tower stands than its lowest.
    fn climb(&self) -> f64 {
        let elevations = || self.towers.iter().map(|tower| tower.2);
        elevations().fold(f64::MIN, f64::max) - elevations().fold(f64::MAX, f64::min)
    }
}

/// The distance over the ground between two near places, in meters.
fn ground_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let east = (b[0] - a[0]) * a[1].to_radians().cos();
    east.hypot(b[1] - a[1]) * METERS_PER_DEGREE
}

/// The heading from `a` to a near `b`, in degrees clockwise from north.
fn heading(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((b[0] - a[0]) * a[1].to_radians().cos()).atan2(b[1] - a[1]).to_degrees()
}

/// A cable to go along, and how far along it each of its places is.
struct Track {
    places: Vec<Place>,
    along: Vec<f64>,
}

impl Track {
    fn new(places: Vec<Place>) -> Track {
        let mut along = vec![0.0];
        let mut total = 0.0;
        for pair in places.windows(2) {
            total += ground_distance([pair[0][0], pair[0][1]], [pair[1][0], pair[1][1]]);
            along.push(total);
        }
        Track { places, along }
    }

    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or_default()
    }

    fn at(&self, along: f64) -> Place {
        let next = self.along.partition_point(|&at| at <= along).clamp(1, self.places.len() - 1);
        let (from, to) = (self.places[next - 1], self.places[next]);
        let part = ((along - self.along[next - 1]) / (self.along[next] - self.along[next - 1])).clamp(0.0, 1.0);
        [0, 1, 2].map(|axis| from[axis] + (to[axis] - from[axis]) * part)
    }
}

pub(crate) struct CableMetrosProbe {
    cities: Vec<City>,
    city: usize,
    /// The line to look at or ride, of the city's.
    line: Option<usize>,
    /// The city's cables, for the cabins.
    tracks: Vec<Track>,
    running: bool,
    riding: bool,
    /// How far each cabin has gone from where it started, in meters.
    traveled: f64,
    /// `solid`, `cased` or `dashed`.
    look: String,
    /// The cables' `line-pitch-alignment`.
    alignment: String,
}

impl Default for CableMetrosProbe {
    fn default() -> Self {
        let mut probe = Self {
            cities: serde_json::from_str(CITIES).unwrap_or_default(),
            city: 0,
            line: None,
            tracks: Vec::new(),
            running: true,
            riding: false,
            traveled: 0.0,
            look: "cased".to_owned(),
            alignment: "viewport".to_owned(),
        };
        probe.lay_tracks();
        probe
    }
}

impl CableMetrosProbe {
    fn city(&self) -> Option<&City> {
        self.cities.get(self.city)
    }

    fn lines(&self) -> &[CableLine] {
        self.city().map_or(&[], |city| &city.lines)
    }

    fn lay_tracks(&mut self) {
        self.tracks = self.lines().iter().map(|line| Track::new(line.cable())).collect();
    }

    fn cables(&self) -> Value {
        let features = self.lines().iter().zip(&self.tracks).map(|(line, track)| {
            json!({
                "type": "Feature",
                "properties": { "name": line.name, "color": line.color },
                "geometry": { "type": "LineString", "coordinates": track.places },
            })
        });
        collection(features)
    }

    /// A post from the ground to the cable for each tower.
    fn towers(&self) -> Value {
        let posts: Vec<[Place; 2]> = self
            .lines()
            .iter()
            .flat_map(|line| &line.towers)
            .map(|&Tower(lon, lat, ground, height)| [[lon, lat, ground - 4.0], [lon, lat, ground + height]])
            .collect();
        json!({ "type": "MultiLineString", "coordinates": posts })
    }

    fn cabins(&self) -> Value {
        let mut cabins = Vec::new();
        for (line, track) in self.lines().iter().zip(&self.tracks) {
            let count = (track.length() / METERS_BETWEEN_CABINS).floor().max(1.0) as u32;
            let between = track.length() / f64::from(count);
            for cabin in 0..count {
                let at = f64::from(cabin) * between + self.traveled % between;
                let ends = [at - CABIN_LENGTH / 2.0, at + CABIN_LENGTH / 2.0].map(|end| track.at(end));
                cabins.push(json!({
                    "type": "Feature",
                    "properties": { "color": line.color },
                    "geometry": { "type": "LineString", "coordinates": ends },
                }));
            }
        }
        collection(cabins)
    }

    fn stations(&self) -> Value {
        let stations = self.city().map_or(&[][..], |city| &city.stations);
        let features = stations.iter().map(|station| {
            json!({
                "type": "Feature",
                "properties": { "name": station.name },
                "geometry": { "type": "Point", "coordinates": station.at },
            })
        });
        collection(features)
    }

    fn layers(&self) -> Vec<Value> {
        let by_zoom = |far: f64, near: f64| json!(["interpolate", ["linear"], ["zoom"], 12, far, 17, near]);
        let line = |id: &str, source: &str, alignment: &str, cap: &str, paint: Value| {
            json!({
                "id": id, "type": "line", "source": source, "paint": paint,
                "layout": { "line-join": "round", "line-cap": cap, PITCH_ALIGNMENT: alignment },
            })
        };
        let color = json!(["get", "color"]);
        let posts = json!({ "line-color": "#64748b", "line-width": by_zoom(1.0, 5.0) });
        let casing = json!({ "line-color": "#334155", "line-width": by_zoom(4.0, 7.0) });
        let mut cable = json!({ "line-color": color, "line-width": by_zoom(2.5, 4.5) });
        if self.look == "dashed" {
            cable["line-dasharray"] = json!([3, 1.5]);
        }
        let outline = json!({ "line-color": "#0f172a", "line-width": by_zoom(5.0, 19.0) });
        let cabin = json!({ "line-color": color, "line-width": by_zoom(3.0, 15.0) });
        let mut layers = vec![line(TOWER_LAYER, TOWER_SOURCE, "viewport", "butt", posts)];
        if self.look == "cased" {
            layers.push(line(CASING_LAYER, CABLE_SOURCE, &self.alignment, "butt", casing));
        }
        layers.extend([
            line(CABLE_LAYER, CABLE_SOURCE, &self.alignment, "butt", cable),
            line(CABIN_OUTLINE_LAYER, CABIN_SOURCE, "viewport", "round", outline),
            line(CABIN_LAYER, CABIN_SOURCE, "viewport", "round", cabin),
            json!({
                "id": STATION_LAYER,
                "type": "symbol",
                "source": STATION_SOURCE,
                "layout": { "text-field": ["get", "name"], "text-font": ["Noto Sans Bold"], "text-size": 13 },
                "paint": { "text-color": "#0f172a", "text-halo-color": "#ffffff", "text-halo-width": 2 },
            }),
        ]);
        layers
    }

    fn clear(cx: &mut ProbeCx<'_>) {
        for layer in [STATION_LAYER, CABIN_LAYER, CABIN_OUTLINE_LAYER, CABLE_LAYER, CASING_LAYER, TOWER_LAYER] {
            cx.remove_layer(layer);
        }
        for source in [CABIN_SOURCE, CABLE_SOURCE, TOWER_SOURCE, STATION_SOURCE] {
            cx.remove_source(source);
        }
    }

    fn attach(&mut self, cx: &mut ProbeCx<'_>) {
        Self::clear(cx);
        self.lay_tracks();
        for (id, data) in [(TOWER_SOURCE, self.towers()), (CABLE_SOURCE, self.cables()), (CABIN_SOURCE, self.cabins())]
        {
            cx.add_raised_source(id, &data);
        }
        cx.add_source_json(STATION_SOURCE, &json!({ "type": "geojson", "data": self.stations() }).to_string());
        for layer in self.layers() {
            cx.add_layer_json(&layer.to_string(), None);
        }
    }

    /// Looks at the chosen line from its side, or at the whole city.
    fn look(&self, cx: &mut ProbeCx<'_>) {
        let lines = match self.line.and_then(|line| self.lines().get(line)) {
            Some(line) => std::slice::from_ref(line),
            None => self.lines(),
        };
        let mut towers = lines.iter().flat_map(|line| &line.towers);
        let Some(&first) = towers.next() else { return };
        let bounds = towers.fold([first.0, first.1, first.0, first.1], |[west, south, east, north], tower| {
            [west.min(tower.0), south.min(tower.1), east.max(tower.0), north.max(tower.1)]
        });
        let [west, south, east, north] = bounds;
        let center = [f64::midpoint(west, east), f64::midpoint(south, north)];
        let size = ground_distance([west, south], [east, north]);
        let bearing = match lines {
            [CableLine { towers, .. }] => {
                let last = towers.last().unwrap_or(&first);
                heading([first.0, first.1], [last.0, last.1]) - 50.0
            }
            _ => -40.0,
        };
        cx.camera(CameraUpdate {
            mode: CameraUpdateMode::Ease,
            camera: CameraOptions {
                center: LatLng::new(center[1], center[0]).ok(),
                zoom: Some((80_000_000.0 / size.max(1500.0)).log2()),
                pitch: Some(62.0),
                bearing: Some(bearing),
                roll: Some(0.0),
                ..Default::default()
            },
            animation: AnimationOptions::new(Duration::from_millis(1000)),
            phase: GesturePhase::None,
        });
    }

    /// Moves the camera with a cabin of the chosen line, looking up the line.
    fn ride(&self, cx: &mut ProbeCx<'_>, mode: CameraUpdateMode) {
        let Some(track) = self.tracks.get(self.line.unwrap_or_default()) else { return };
        let along = self.traveled % track.length();
        let [lon, lat, _] = track.at(along);
        // Near the end, on in the direction from before it.
        let start = along.min(track.length() - LOOK_AHEAD).max(0.0);
        let ([from_lon, from_lat, _], [to_lon, to_lat, _]) = (track.at(start), track.at(start + LOOK_AHEAD));
        cx.camera(CameraUpdate {
            mode,
            camera: CameraOptions {
                center: LatLng::new(lat, lon).ok(),
                zoom: Some(16.4),
                pitch: Some(70.0),
                bearing: Some(heading([from_lon, from_lat], [to_lon, to_lat])),
                ..Default::default()
            },
            ..Default::default()
        });
    }
}

fn collection(features: impl IntoIterator<Item = Value>) -> Value {
    let features: Vec<Value> = features.into_iter().collect();
    json!({ "type": "FeatureCollection", "features": features })
}

impl Probe for CableMetrosProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "cable-metros",
            title: "Cable metros",
            icon: "cable-car",
            description: "Ride the gondola lines that link mountain cities.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let mut lines = vec![PlaceItem::new("all", "All lines", "")];
        lines.extend(self.lines().iter().enumerate().map(|(index, line)| {
            let caption = format!("{:.1} km · climbs {:.0} m", line.length() / 1000.0, line.climb());
            PlaceItem::new(index.to_string(), &line.name, caption)
        }));
        let options =
            |options: &[(&str, &str)]| options.iter().map(|(id, name)| SegmentOption::new(*id, *name)).collect();
        vec![
            Control::segmented(
                "city",
                "City",
                self.city().map_or("", |city| &city.id),
                self.cities.iter().map(|city| SegmentOption::new(&city.id, &city.name)).collect(),
            ),
            Control::switch("ride", "Ride along", self.riding),
            Control::play("running", "Run the cabins", "Stop the cabins", self.running),
            Control::segmented_compact(
                "look",
                "Cables",
                &self.look,
                options(&[("solid", "Solid"), ("cased", "Cased"), ("dashed", "Dashed")]),
            ),
            Control::segmented(
                "alignment",
                "Aligned to",
                &self.alignment,
                options(&[("map", "Map"), ("viewport", "Viewport")]),
            ),
            Control::places(
                "line",
                "Lines",
                lines,
                Some(self.line.map_or_else(|| "all".to_owned(), |line| line.to_string())),
            ),
            Control::stat("credit", "Lines © OpenStreetMap contributors · tower heights are estimates"),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadCatalogStyle(BASE_STYLE));
        self.attach(cx);
        self.look(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("city", ControlValue::String(id)) => {
                if let Some(city) = self.cities.iter().position(|city| city.id == id) {
                    self.city = city;
                    self.line = None;
                    self.riding = false;
                    self.attach(cx);
                    self.look(cx);
                }
            }
            ("line", ControlValue::String(line)) => {
                self.line = line.parse().ok();
                self.riding &= self.line.is_some();
                self.traveled = 0.0;
                if !self.riding {
                    self.look(cx);
                }
            }
            ("ride", ControlValue::Bool(riding)) => {
                self.riding = riding;
                if riding {
                    self.line.get_or_insert(0);
                    self.running = true;
                    self.traveled = 0.0;
                    self.ride(cx, CameraUpdateMode::Jump);
                } else {
                    self.look(cx);
                }
            }
            ("running", ControlValue::Bool(running)) => self.running = running,
            ("look", ControlValue::String(look)) => {
                self.look = look;
                self.attach(cx);
            }
            ("alignment", ControlValue::String(alignment)) => {
                self.alignment = alignment;
                self.attach(cx);
            }
            _ => {}
        }
    }

    fn needs_tick(&self) -> bool {
        self.running
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        self.traveled += dt_ms.max(0.0) / 1000.0 * METERS_PER_SECOND;
        cx.set_raised_data(CABIN_SOURCE, self.cabins());
        if self.riding {
            self.ride(cx, CameraUpdateMode::Jump);
        }
        false
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.riding = false;
        Self::clear(cx);
    }
}
