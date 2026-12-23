//! Seattle's freeways for the "Sunlight & shadows" showcase: the decks and
//! ramps of I-5 and I-90, and the streets that bridge them, at their heights, so
//! that they shade and shadow each other.

use serde_json::{Value, json};

use crate::lab::ProbeCx;

/// See assets/seattle-freeways/README.md.
const ROADS: &str = include_str!("../../../assets/seattle-freeways/roads.json");
const SOURCE: &str = "lab-freeways";
/// At zoom 0 at Seattle's latitude.
const PIXELS_PER_METER: f64 = 512.0 / (40_075_016.7 * 0.6743);
/// How many decks are above each other at most, the ground's among them.
const LEVELS: u8 = 5;

/// What the freeways changed in the style, to put it back.
pub(super) struct Freeways {
    terrain: Option<String>,
    /// The base style's flat roads that the decks replace, and their visibility.
    flat: Vec<(String, Option<String>)>,
}

impl Freeways {
    /// Raises the freeways, under the layer `before`. The ground is flat: the
    /// terrain has the cut that I-5 runs in, but not the decks over it.
    pub(super) fn attach(cx: &mut ProbeCx<'_>, before: &str) -> Freeways {
        let mut saved = Freeways { terrain: None, flat: Vec::new() };
        cx.add_source_json(SOURCE, &format!(r#"{{"type":"geojson","heightMode":"ground","data":{ROADS}}}"#));
        cx.edit_style(|style| {
            saved.terrain = style.root_property_json("terrain")?;
            style.set_root_property_json("terrain", "null")?;
            let replaced = |id: &str| {
                ["road_motorway", "road_one_way", "bridge_", "highway-shield"].iter().any(|flat| id.starts_with(flat))
            };
            let flat: Vec<String> =
                style.layers().map(|layer| layer.id().to_owned()).filter(|id| replaced(id)).collect();
            for id in flat {
                let visibility = style.layer_property_json(&id, "visibility")?;
                style.set_layer_property_json(&id, "visibility", r#""none""#)?;
                saved.flat.push((id, visibility));
            }
            let before = style.layer(before).is_some().then_some(before);
            for layer in layers() {
                style.add_layer_json(&layer.to_string(), before)?;
            }
            Ok(())
        });
        saved
    }

    /// Puts the style back.
    pub(super) fn detach(self, cx: &mut ProbeCx<'_>) {
        for layer in layers() {
            cx.remove_layer(layer["id"].as_str().unwrap_or_default());
        }
        cx.remove_source(SOURCE);
        cx.edit_style(|style| {
            style.set_root_property_json("terrain", self.terrain.as_deref().unwrap_or("null"))?;
            for (id, visibility) in &self.flat {
                style.set_layer_property_json(id, "visibility", visibility.as_deref().unwrap_or("null"))?;
            }
            Ok(())
        });
    }
}

/// Each level's parapets, then its deck, over the levels below.
fn layers() -> Vec<Value> {
    let kind = |freeway: &str, street: &str| json!(["match", ["get", "kind"], "freeway", freeway, street]);
    // As wide as in reality.
    let meters = |wider: f64| {
        let pixels = |zoom: i32| json!(["*", ["+", ["get", "width"], wider], PIXELS_PER_METER * 2_f64.powi(zoom)]);
        json!(["interpolate", ["exponential", 2], ["zoom"], 10, pixels(10), 20, pixels(20)])
    };
    let layer = |part: &str, level: u8, paint: Value| {
        json!({
            "id": format!("{SOURCE}-{part}-{level}"),
            "type": "line",
            "source": SOURCE,
            "filter": ["==", ["get", "level"], level],
            "layout": { "line-join": "round", "line-cap": if part == "deck" { "round" } else { "butt" } },
            "paint": paint,
        })
    };
    let levels = (0..LEVELS).flat_map(|level| {
        [
            layer("parapet", level, json!({ "line-color": kind("#c98f4e", "#b9b4ab"), "line-width": meters(1.6) })),
            layer("deck", level, json!({ "line-color": kind("#ffcc88", "#ffffff"), "line-width": meters(0.0) })),
        ]
    });
    levels.collect()
}
