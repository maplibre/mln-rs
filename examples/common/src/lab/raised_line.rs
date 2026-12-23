//! What the showcases of lines above the ground share: a look that suits the
//! scene, which people can change property by property to see what each does.

use std::sync::Arc;

use geojson::GeoJson;
use mln_builtins::sources::geojson as geojson_source;
use mln_style::error::Error;
use mln_style::sources::geojson::GeoJSONOptions;
use mln_style::types::HeightMode;
use serde_json::{Value, json};

use super::{Control, ControlValue, ProbeCx, SegmentOption};

const PITCH_ALIGNMENT: &str = "org.maplibre.mlnrs:line-pitch-alignment";

/// The style properties of a raised line that a showcase lets people change.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RaisedLineStyle {
    /// The source's `heightMode`.
    pub(crate) height_mode: &'static str,
    /// The layout's `line-pitch-alignment`.
    pub(crate) pitch_alignment: &'static str,
    /// `solid`, `cased` or `dashed`.
    pub(crate) look: &'static str,
    pub(crate) join: &'static str,
    pub(crate) cap: &'static str,
    pub(crate) width: f64,
    pub(crate) offset: f64,
    pub(crate) opacity: f64,
}

/// What a change to a line's style takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restyle {
    /// Nothing on the map changes.
    None,
    /// Its layers' properties ([`LineTuning::apply`]).
    Properties,
    /// Its source and layers, which have to be made again.
    Rebuild,
}

/// A line's style, and the one that the showcase recommends, which it starts
/// with.
pub(crate) struct LineTuning {
    recommended: RaisedLineStyle,
    style: RaisedLineStyle,
    /// Whether the controls of the single properties show.
    custom: bool,
    /// The casing's color, and how much wider than the line it is, in pixels.
    casing: (&'static str, f64),
}

const HEIGHT_MODES: &[(&str, &str)] = &[("none", "Ignored"), ("ground", "Above ground"), ("absolute", "Above sea")];
const PITCH_ALIGNMENTS: &[(&str, &str)] = &[("map", "Up (map)"), ("viewport", "You (viewport)")];
const LOOKS: &[(&str, &str)] = &[("solid", "Solid"), ("cased", "Cased"), ("dashed", "Dashed")];
const JOINS: &[(&str, &str)] = &[("miter", "Miter"), ("round", "Round"), ("bevel", "Bevel")];
const CAPS: &[(&str, &str)] = &[("butt", "Butt"), ("round", "Round"), ("square", "Square")];

impl LineTuning {
    pub(crate) fn new(recommended: RaisedLineStyle) -> LineTuning {
        LineTuning { style: recommended.clone(), recommended, custom: false, casing: ("#ffffff", 4.0) }
    }

    /// A casing of `color`, `wider` pixels wider than the line, for one that is
    /// cased.
    pub(crate) fn with_casing(self, color: &'static str, wider: f64) -> LineTuning {
        LineTuning { casing: (color, wider), ..self }
    }

    pub(crate) fn style(&self) -> &RaisedLineStyle {
        &self.style
    }

    pub(crate) fn controls(&self) -> Vec<Control> {
        let options =
            |options: &[(&str, &str)]| options.iter().map(|(id, name)| SegmentOption::new(*id, *name)).collect();
        let style = &self.style;
        let mut controls = vec![Control::segmented(
            "line-style",
            "Line style",
            if self.custom { "custom" } else { "recommended" },
            options(&[("recommended", "Recommended"), ("custom", "Custom")]),
        )];
        if self.custom {
            controls.extend([
                Control::segmented("line-height-mode", "Heights are", style.height_mode, options(HEIGHT_MODES)),
                Control::segmented(
                    "line-pitch-alignment",
                    "Ribbon faces",
                    style.pitch_alignment,
                    options(PITCH_ALIGNMENTS),
                ),
                Control::segmented_compact("line-look", "Look", style.look, options(LOOKS)),
                Control::segmented_compact("line-join", "Corners", style.join, options(JOINS)),
                Control::segmented_compact("line-cap", "Ends", style.cap, options(CAPS)),
                Control::slider("line-width", "Width", style.width, 1.0, 30.0, 0.5, " px"),
                Control::slider("line-offset", "Sideways offset", style.offset, -30.0, 30.0, 1.0, " px"),
                Control::slider("line-opacity", "Opacity", style.opacity, 0.1, 1.0, 0.05, ""),
            ]);
        }
        controls
    }

    /// Takes the change of a control, if it is one of these.
    pub(crate) fn on_control(&mut self, id: &str, value: &ControlValue) -> Restyle {
        let before = self.style.clone();
        match (id, value) {
            ("line-style", ControlValue::String(choice)) => {
                self.custom = choice == "custom";
                if !self.custom {
                    self.style = self.recommended.clone();
                }
            }
            ("line-width", ControlValue::Number(width)) => self.style.width = width.clamp(1.0, 30.0),
            ("line-offset", ControlValue::Number(offset)) => self.style.offset = offset.clamp(-30.0, 30.0),
            ("line-opacity", ControlValue::Number(opacity)) => self.style.opacity = opacity.clamp(0.1, 1.0),
            (_, ControlValue::String(choice)) => {
                let (field, options) = match id {
                    "line-height-mode" => (&mut self.style.height_mode, HEIGHT_MODES),
                    "line-pitch-alignment" => (&mut self.style.pitch_alignment, PITCH_ALIGNMENTS),
                    "line-look" => (&mut self.style.look, LOOKS),
                    "line-join" => (&mut self.style.join, JOINS),
                    "line-cap" => (&mut self.style.cap, CAPS),
                    _ => return Restyle::None,
                };
                if let Some((option, _)) = options.iter().find(|(option, _)| option == choice) {
                    *field = option;
                }
            }
            _ => {}
        }
        let after = &self.style;
        if before == *after {
            Restyle::None
        } else if before.height_mode != after.height_mode || before.look != after.look {
            Restyle::Rebuild
        } else {
            Restyle::Properties
        }
    }

    /// Whether the line can color along a gradient. Dashes and the source's
    /// `lineMetrics`, which a gradient needs, don't draw right together
    /// (<https://github.com/maplibre/mln-rs/issues/2232>).
    pub(crate) fn has_gradient(&self) -> bool {
        self.style.look != "dashed"
    }

    /// A source of `data`, the lines, for [`layers`](Self::layers).
    pub(crate) fn source_json(&self, data: &Value) -> String {
        json!({
            "type": "geojson",
            "data": data,
            "heightMode": self.style.height_mode,
            "lineMetrics": self.has_gradient(),
            "synchronousUpdate": true,
        })
        .to_string()
    }

    /// Replaces the data of a moving `source` of [`moving_source_json`](Self::moving_source_json).
    pub(crate) fn move_source(&self, cx: &mut ProbeCx<'_>, source: &str, data: Value) {
        let options = GeoJSONOptions {
            height_mode: match self.style.height_mode {
                "ground" => HeightMode::Ground,
                "absolute" => HeightMode::Absolute,
                _ => HeightMode::None,
            },
            ..GeoJSONOptions::default()
        };
        let data = serde_json::from_value::<GeoJson>(data)
            .map_err(|err| Error::invalid_argument(err.to_string()))
            .and_then(|data| geojson_source::create_geojson_data(data, &Arc::new(options)));
        cx.edit_style(|style| style.apply(geojson_source::set_data(source, Some(data?))));
    }

    /// A source of `data` that [`move_source`](Self::move_source) moves, with
    /// heights as the line's are read.
    pub(crate) fn moving_source_json(&self, data: &Value) -> String {
        json!({
            "type": "geojson",
            "data": data,
            "heightMode": self.style.height_mode,
            "synchronousUpdate": true,
        })
        .to_string()
    }

    fn layout(&self) -> [(&'static str, Value); 3] {
        let RaisedLineStyle { pitch_alignment, join, cap, .. } = self.style;
        [(PITCH_ALIGNMENT, json!(pitch_alignment)), ("line-join", json!(join)), ("line-cap", json!(cap))]
    }

    /// The paint that all looks share, of the line or of its casing.
    fn paint(&self, casing: bool) -> [(&'static str, Value); 3] {
        let RaisedLineStyle { width, offset, opacity, .. } = self.style;
        let width = if casing { width + self.casing.1 } else { width };
        [("line-width", json!(width)), ("line-offset", json!(offset)), ("line-opacity", json!(opacity))]
    }

    /// The layers that draw `source`'s lines, in order: `id`, painted with
    /// `paint` too, over its casing if it has one.
    pub(crate) fn layers(&self, id: &str, source: &str, paint: &[(&str, Value)]) -> Vec<Value> {
        let layer = |id: &str, paint: Value| {
            let layout: serde_json::Map<String, Value> =
                self.layout().into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
            json!({ "id": id, "type": "line", "source": source, "layout": layout, "paint": paint })
        };
        let mut layers = Vec::new();
        if self.style.look == "cased" {
            let mut casing = json!({ "line-color": self.casing.0 });
            for (name, value) in self.paint(true) {
                casing[name] = value;
            }
            layers.push(layer(&casing_id(id), casing));
        }
        let mut line = json!({});
        for (name, value) in self.paint(false).into_iter().chain(paint.iter().cloned()) {
            line[name] = value;
        }
        if self.style.look == "dashed" {
            line["line-dasharray"] = json!([2, 1]);
        }
        layers.push(layer(id, line));
        layers
    }

    /// Gives the layers of [`layers`](Self::layers) the properties that
    /// [`Restyle::Properties`] changes.
    pub(crate) fn apply(&self, cx: &mut ProbeCx<'_>, id: &str) {
        cx.edit_style(|style| -> Result<(), Error> {
            for (id, casing) in [(casing_id(id), true), (id.to_owned(), false)] {
                if style.layer(&id).is_none() {
                    continue;
                }
                for (name, value) in self.layout().into_iter().chain(self.paint(casing)) {
                    style.set_layer_property_json(&id, name, &value.to_string())?;
                }
            }
            Ok(())
        });
    }

    /// Removes the layers of [`layers`](Self::layers).
    pub(crate) fn remove(cx: &mut ProbeCx<'_>, id: &str) {
        cx.remove_layer(id);
        cx.remove_layer(&casing_id(id));
    }
}

fn casing_id(id: &str) -> String {
    format!("{id}-casing")
}
