//! Probe for `org.maplibre.debug-overlays` (`tile-debug-color`,
//! `tile-boundaries`, `collision-boxes`).

use mln_debug_overlays::{COLLISION_BOXES_LAYER_TYPE, TILE_BOUNDARIES_LAYER_TYPE, TILE_DEBUG_COLOR_EXPRESSION};

use crate::lab::{Control, ControlValue, HostState, Probe, ProbeCategory, ProbeCx, ProbeMeta};

const TINT_SOURCE: &str = "lab-debug-world";
const TINT_LAYER: &str = "lab-debug-tile-color";
const BOUNDARIES_LAYER: &str = "lab-debug-tile-boundaries";
const COLLISION_LAYER: &str = "lab-debug-collision-boxes";

pub(crate) struct DebugOverlaysProbe {
    tile_color_alpha: f64,
    show_boundaries: bool,
    boundary_width: f64,
    show_collision_boxes: bool,
    collision_width: f64,
}

impl Default for DebugOverlaysProbe {
    fn default() -> Self {
        Self {
            tile_color_alpha: 0.25,
            show_boundaries: true,
            boundary_width: 1.5,
            show_collision_boxes: true,
            collision_width: 1.0,
        }
    }
}

impl DebugOverlaysProbe {
    fn world_geojson() -> String {
        serde_json::json!({
            "type": "geojson",
            "data": {
                "type": "Feature",
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[-179.9, -85.0], [179.9, -85.0], [179.9, 85.0], [-179.9, 85.0], [-179.9, -85.0]]]
                },
                "properties": {}
            }
        })
        .to_string()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(COLLISION_LAYER);
        cx.remove_layer(BOUNDARIES_LAYER);
        cx.remove_layer(TINT_LAYER);
        cx.remove_source(TINT_SOURCE);

        cx.add_source_json(TINT_SOURCE, &Self::world_geojson());

        let tint = serde_json::json!({
            "id": TINT_LAYER,
            "type": "fill",
            "source": TINT_SOURCE,
            "paint": {
                "fill-color": [TILE_DEBUG_COLOR_EXPRESSION, self.tile_color_alpha]
            }
        })
        .to_string();
        cx.add_layer_json(&tint, None);

        if self.show_boundaries {
            let bounds = serde_json::json!({
                "id": BOUNDARIES_LAYER,
                "type": TILE_BOUNDARIES_LAYER_TYPE,
                "source": TINT_SOURCE,
                "paint": {
                    "tile-boundaries-width": self.boundary_width,
                    "tile-boundaries-color": "#ef4444"
                }
            })
            .to_string();
            cx.add_layer_json(&bounds, None);
        }

        if self.show_collision_boxes {
            let collision = serde_json::json!({
                "id": COLLISION_LAYER,
                "type": COLLISION_BOXES_LAYER_TYPE,
                "paint": {
                    "collision-boxes-width": self.collision_width
                }
            })
            .to_string();
            cx.add_layer_json(&collision, None);
        }
    }
}

impl Probe for DebugOverlaysProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "debug-overlays",
            title: "Debug Overlays & Tile Color",
            category: ProbeCategory::Layers,
            summary: "Deterministic tile-hash tinting (org.maplibre.tile-debug-color), z/x/y tile boundaries, and symbol collision boxes.",
            checklist: &[
                "Pan and zoom to see each canonical z/x/y tile get a stable hash color",
                "Check tile corner labels (z/x/y, overzoom, world copies)",
                "Verify placed (blue) vs collided (red) symbol boxes update dynamically",
            ],
            needs_tap: false,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::slider("alpha", "Tile tint alpha", self.tile_color_alpha, 0.0, 0.8, 0.05, ""),
            Control::toggle("boundaries", "Tile boundaries", self.show_boundaries),
            Control::slider("boundary-width", "Boundary width", self.boundary_width, 0.5, 4.0, 0.5, " px"),
            Control::toggle("collisions", "Collision boxes", self.show_collision_boxes),
            Control::slider("collision-width", "Collision width", self.collision_width, 0.5, 4.0, 0.5, " px"),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("alpha", ControlValue::Number(v)) => {
                self.tile_color_alpha = v;
                let expr = serde_json::json!([TILE_DEBUG_COLOR_EXPRESSION, v]).to_string();
                cx.set_layer_property(TINT_LAYER, "fill-color", &expr);
            }
            ("boundaries", ControlValue::Bool(on)) => {
                self.show_boundaries = on;
                self.attach(cx);
            }
            ("boundary-width", ControlValue::Number(v)) => {
                self.boundary_width = v;
                cx.set_layer_property(BOUNDARIES_LAYER, "tile-boundaries-width", &v.to_string());
            }
            ("collisions", ControlValue::Bool(on)) => {
                self.show_collision_boxes = on;
                self.attach(cx);
            }
            ("collision-width", ControlValue::Number(v)) => {
                self.collision_width = v;
                cx.set_layer_property(COLLISION_LAYER, "collision-boxes-width", &v.to_string());
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(COLLISION_LAYER);
        cx.remove_layer(BOUNDARIES_LAYER);
        cx.remove_layer(TINT_LAYER);
        cx.remove_source(TINT_SOURCE);
    }
}
