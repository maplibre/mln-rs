// The style's text is read into a `serde_json_borrow` tree, whose strings
// borrow from the text and whose objects keep their members in document
// order (conversion/borrowed.rs). The message of a JSON
// syntax error is serde_json's.

use std::sync::Arc;

use crate::collections::VecSet;
use crate::constants::DEFAULT_TRANSITION_DURATION;
use crate::conversion::borrowed::{Json, JsonObject, borrowed_json_to_value, member, members};
use crate::conversion::{Convertible, Error, convert};
use crate::expression::GlobalStateMap;
use crate::font_face::{FontFace, FontFaceRange, FontFaces};
use crate::geo::LatLng;
#[cfg(not(target_family = "wasm"))]
use crate::hash::HashMap;
use crate::layer::{FontStack, InvalidProperty, Layer, convert_layer_with, set_paint_properties};
use crate::light::{Light, convert_light};
use crate::log_target;
use crate::member::{Members, Place, is_extension_member};
use crate::projection::{Projection, convert_projection};
use crate::property::transition::PropertyTransition;
use crate::registry::StyleRegistry;
use crate::sky::{Sky, convert_sky};
use crate::source::{Source, convert_source};
use crate::sprite::Sprite;
use crate::terrain::{Terrain, convert_terrain};

/// What `Parser::parse` returns: a style that isn't one fails with
/// [`ErrorKind::InvalidArgument`](crate::error::ErrorKind).
pub(crate) type StyleParseResult = Result<(), crate::error::Error>;

/// Reads a style's JSON, against the expression functions and layer types of
/// a [`StyleRegistry`].
pub struct Parser {
    registry: Arc<StyleRegistry>,
    pub sprites: Vec<Sprite>,
    pub glyph_url: String,
    pub font_faces: Option<Arc<FontFaces>>,
    pub sources: Vec<Source>,
    pub(crate) layers: Vec<Layer>,

    pub(crate) transition: PropertyTransition,
    pub(crate) light: Light,
    pub(crate) sky: Option<Sky>,
    pub(crate) terrain: Option<Terrain>,
    pub(crate) projection: Projection,
    /// The root's extension members.
    pub(crate) members: Members,

    /// Default values of the root "state" property, keyed by state property
    /// name, used by the "global-state" expression.
    pub(crate) global_state_defaults: GlobalStateMap,

    pub(crate) name: String,
    pub(crate) lat_lng: LatLng,
    pub(crate) zoom: f64,
    pub(crate) bearing: f64,
    pub(crate) pitch: f64,
    pub(crate) roll: f64,
    pub(crate) center_altitude: f64,
}

impl Parser {
    /// A parser of styles whose layers and expressions are `registry`'s.
    #[must_use]
    pub fn new(registry: &Arc<StyleRegistry>) -> Self {
        Parser {
            registry: Arc::clone(registry),
            sprites: Vec::new(),
            glyph_url: String::new(),
            font_faces: None,
            sources: Vec::new(),
            layers: Vec::new(),
            transition: PropertyTransition::with_duration(DEFAULT_TRANSITION_DURATION),
            light: Light::new(),
            sky: None,
            terrain: None,
            projection: Projection::new(),
            members: Members::default(),
            global_state_defaults: GlobalStateMap::new(),
            name: String::new(),
            lat_lng: LatLng::default(),
            zoom: 0.0,
            bearing: 0.0,
            pitch: 0.0,
            roll: 0.0,
            center_altitude: 0.0,
        }
    }
}

impl Parser {
    /// The style's projection.
    #[must_use]
    pub fn projection(&self) -> &Projection {
        &self.projection
    }
}

fn is_number(value: &Json<'_>) -> bool {
    value.is_number()
}

fn number_or_zero(value: &Json<'_>) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

#[inline(never)]
fn read_opt_number(object: &JsonObject<'_>, key: &str, dst: &mut f64) {
    if let Some(value) = member(object, key)
        && is_number(value)
    {
        *dst = number_or_zero(value);
    }
}

impl Parser {
    pub fn parse(&mut self, json: &str) -> StyleParseResult {
        let document: Json<'_> = match mln_wire::json::parse(json) {
            Ok(document) => document,
            Err(error) => return Err(crate::error::Error::invalid_argument(error)),
        };

        let Some(object) = document.as_object() else {
            return Err(crate::error::Error::invalid_argument("style must be an object"));
        };

        if let Some(version_value) = member(object, "version") {
            // A number's integer part; anything else is no version.
            let version = if is_number(version_value) {
                version_value.as_i64().unwrap_or_else(|| number_or_zero(version_value) as i64)
            } else {
                0
            };
            if version != 8 {
                crate::log_warn!(
                    target: log_target::PARSE_STYLE,
                    "current renderer implementation only supports style spec version 8; using an outdated style will cause rendering errors"
                );
            }
        }

        if let Some(value) = member(object, "name")
            && let Some(name) = value.as_str()
        {
            self.name = name.to_owned();
        }

        if let Some(value) = member(object, "center") {
            let mut error = Error::default();
            match convert::<LatLng>(&Convertible::from(value), &mut error) {
                Some(lat_lng) => self.lat_lng = lat_lng,
                None => {
                    crate::log_warn!(target: log_target::PARSE_STYLE, "center coordinate must be a longitude, latitude pair");
                }
            }
        }

        read_opt_number(object, "centerAltitude", &mut self.center_altitude);
        read_opt_number(object, "zoom", &mut self.zoom);
        read_opt_number(object, "bearing", &mut self.bearing);
        read_opt_number(object, "pitch", &mut self.pitch);
        read_opt_number(object, "roll", &mut self.roll);

        if let Some(value) = member(object, "transition") {
            self.parse_transition(value);
        }

        if let Some(value) = member(object, "light") {
            self.parse_light(value);
        }

        if let Some(value) = member(object, "terrain") {
            self.parse_terrain(value);
        }
        if let Some(value) = member(object, "sky") {
            self.parse_sky(value);
        }

        if let Some(value) = member(object, "projection") {
            self.parse_projection(value);
        }

        if let Some(value) = member(object, "state") {
            self.parse_state(value);
        }

        if let Some(value) = member(object, "sources") {
            self.parse_sources(value);
        }

        if let Some(value) = member(object, "layers") {
            self.parse_layers(value);
        }

        if let Some(value) = member(object, "sprite") {
            self.parse_sprites(value);
        }

        if let Some(glyphs) = member(object, "glyphs")
            && let Some(glyphs) = glyphs.as_str()
        {
            self.glyph_url = glyphs.to_owned();
        }

        if let Some(faces) = member(object, "font-faces")
            && let Some(faces) = faces.as_object()
        {
            self.font_faces = Some(Arc::new(parse_font_faces(faces)));
        }

        for (name, value) in members(object) {
            if is_extension_member(name) {
                self.parse_member(name, value);
            }
        }

        // Call for side effect of logging warnings for invalid values.
        let _ = self.font_stacks();

        Ok(())
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn parse_transition(&mut self, value: &Json<'_>) {
        let mut error = Error::default();
        let Some(converted) = convert::<PropertyTransition>(&Convertible::from(value), &mut error) else {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style transition is invalid");
            return;
        };

        self.transition = converted;
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn parse_light(&mut self, value: &Json<'_>) {
        let mut error = Error::default();
        let Some(converted) = convert_light(&Convertible::from(value), self.registry.functions(), &mut error) else {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style light is invalid");
            return;
        };

        self.light = converted;
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn parse_sky(&mut self, value: &Json<'_>) {
        let mut error = Error::default();
        let Some(converted) = convert_sky(&Convertible::from(value), self.registry.functions(), &mut error) else {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style sky is invalid");
            return;
        };

        self.sky = Some(converted);
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn parse_terrain(&mut self, value: &Json<'_>) {
        let mut error = Error::default();
        let Some(converted) = convert_terrain(&Convertible::from(value), &mut error) else {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style terrain is invalid");
            return;
        };

        self.terrain = Some(converted);
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn parse_projection(&mut self, value: &Json<'_>) {
        let mut error = Error::default();
        let Some(converted) = convert_projection(&Convertible::from(value), self.registry.functions(), &mut error)
        else {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style projection is invalid");
            return;
        };

        self.projection = converted;
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn parse_member(&mut self, name: &str, value: &Json<'_>) {
        match self.registry.member_value(Place::Root, name, &Convertible::from(value)) {
            Ok(value) => self.members.set(name, value),
            Err(error) => {
                crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style member is invalid");
            }
        }
    }

    #[inline(never)]
    fn parse_state(&mut self, value: &Json<'_>) {
        let Some(object) = value.as_object() else {
            crate::log_warn!(target: log_target::PARSE_STYLE, "state must be an object");
            return;
        };

        for (property_name, definition) in members(object) {
            let Some(member_object) = definition.as_object() else {
                crate::log_warn!(target: log_target::PARSE_STYLE, property = property_name, "state property must be an object");
                continue;
            };
            let Some(default) = member(member_object, "default") else {
                continue;
            };
            // emplace: the first definition wins.
            self.global_state_defaults
                .entry(property_name.to_owned())
                .or_insert_with(|| borrowed_json_to_value(default));
        }
    }

    #[inline(never)]
    fn parse_sources(&mut self, value: &Json<'_>) {
        let Some(object) = value.as_object() else {
            crate::log_warn!(target: log_target::PARSE_STYLE, "sources must be an object");
            return;
        };

        for (id, property) in members(object) {
            let mut error = Error::default();
            let Some(source) = convert_source(&Convertible::from(property), &mut error, id, &self.registry) else {
                crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style source is invalid");
                continue;
            };

            self.sources.push(source);
        }
    }

    #[inline(never)]
    fn parse_sprites(&mut self, value: &Json<'_>) {
        if let Some(url) = value.as_str() {
            let sprite = Sprite::new("default", url);
            self.sprites.push(sprite);
        } else if let Some(array) = value.as_array() {
            let mut sprite_ids = VecSet::new();
            for sprite_value in array {
                if !sprite_value.is_object() {
                    crate::log_warn!(target: log_target::PARSE_STYLE, "sprite child must be an object");
                    continue;
                }

                let mut error = Error::default();
                let Some(sprite) = convert::<Sprite>(&Convertible::from(sprite_value), &mut error) else {
                    crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style sprite is invalid");
                    continue;
                };

                if sprite_ids.contains(&sprite.id) {
                    crate::log_warn!(target: log_target::PARSE_STYLE, "sprite ids must be unique");
                    continue;
                }

                sprite_ids.insert(sprite.id.clone());
                self.sprites.push(sprite);
            }
        } else {
            crate::log_warn!(target: log_target::PARSE_STYLE, "sprite must be an object or string");
        }
    }

    #[inline(never)]
    fn parse_layers(&mut self, value: &Json<'_>) {
        let Some(array) = value.as_array() else {
            crate::log_warn!(target: log_target::PARSE_STYLE, "layers must be an array");
            return;
        };

        let mut layers_map = LayerEntries::new();

        for layer_value in array {
            let Some(layer_object) = layer_value.as_object() else {
                crate::log_warn!(target: log_target::PARSE_STYLE, "layer must be an object");
                continue;
            };

            let Some(id) = member(layer_object, "id") else {
                crate::log_warn!(target: log_target::PARSE_STYLE, "layer must have an id");
                continue;
            };

            let Some(id) = id.as_str() else {
                crate::log_warn!(target: log_target::PARSE_STYLE, "layer id must be a string");
                continue;
            };

            if layers_map.contains(id) {
                crate::log_warn!(target: log_target::PARSE_STYLE, layer_id = %id, "duplicate layer id");
                continue;
            }

            layers_map.insert(id, LayerEntry { id, value: layer_value, layer: None });
        }

        // Store a stack of layer indices we're parsing right now. This is to
        // prevent reference cycles.
        let mut stack: Vec<usize> = Vec::new();

        for i in 0..layers_map.len() {
            parse_layer(&self.registry, i, &mut layers_map, &mut stack);
        }

        layers_map.drain_into(&mut self.layers);
    }

    /// Statically evaluate layer properties to determine what font stacks are used.
    #[must_use]
    pub fn font_stacks(&self) -> VecSet<FontStack> {
        crate::layer::font_stacks(self.layers.iter().map(Layer::style))
    }

    /// The URLs of the files that the layers' resource properties name in
    /// the style alone.
    #[must_use]
    pub fn resource_urls(&self) -> VecSet<String> {
        crate::layer::resource_urls(self.layers.iter().map(Layer::style))
    }
}

struct LayerEntry<'a, 'b> {
    id: &'a str,
    value: &'a Json<'b>,
    layer: Option<Layer>,
}

struct LayerEntries<'a, 'b> {
    entries: Vec<LayerEntry<'a, 'b>>,
    #[cfg(not(target_family = "wasm"))]
    by_id: HashMap<&'a str, usize>,
}

impl<'a, 'b> LayerEntries<'a, 'b> {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            #[cfg(not(target_family = "wasm"))]
            by_id: HashMap::default(),
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.by_id.get(id).copied()
        }
        #[cfg(target_family = "wasm")]
        {
            self.entries.iter().position(|entry| entry.id == id)
        }
    }

    fn contains(&self, id: &str) -> bool {
        self.index_of(id).is_some()
    }

    fn insert(&mut self, id: &'a str, entry: LayerEntry<'a, 'b>) {
        #[cfg(not(target_family = "wasm"))]
        self.by_id.insert(id, self.entries.len());
        #[cfg(target_family = "wasm")]
        let _ = id;
        self.entries.push(entry);
    }

    fn drain_into(self, out: &mut Vec<Layer>) {
        for entry in self.entries {
            if let Some(layer) = entry.layer {
                out.push(layer);
            }
        }
    }
}

fn parse_layer(registry: &StyleRegistry, idx: usize, layers_map: &mut LayerEntries<'_, '_>, stack: &mut Vec<usize>) {
    let Some(entry) = layers_map.entries.get(idx) else {
        return;
    };
    if entry.layer.is_some() {
        // Skip parsing this again. We already have a valid layer definition.
        return;
    }
    let id = entry.id;
    let value = entry.value;

    // Make sure we have not previously attempted to parse this layer.
    if stack.contains(&idx) {
        crate::log_warn!(target: log_target::PARSE_STYLE, layer_id = id, "layer reference is circular");
        return;
    }

    if let Some(ref_val) = value.as_object().and_then(|object| member(object, "ref")) {
        // This layer is referencing another layer. Recursively parse that layer.
        let Some(ref_) = ref_val.as_str() else {
            crate::log_warn!(target: log_target::PARSE_STYLE, layer_id = id, "layer ref must be a string");
            return;
        };

        let Some(ref_idx) = layers_map.index_of(ref_) else {
            crate::log_warn!(target: log_target::PARSE_STYLE, layer_id = id, ref_layer_id = ref_, "layer references an unknown layer");
            return;
        };

        // Recursively parse the referenced layer.
        stack.push(idx);
        parse_layer(registry, ref_idx, layers_map, stack);
        stack.pop();

        let Some(reference) = layers_map.entries.get(ref_idx).and_then(|e| e.layer.as_ref()) else {
            return;
        };

        let mut layer = reference.clone_ref(id);
        if let Some(error) = set_paint_properties(&mut layer, &Convertible::from(value), InvalidProperty::Skip) {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Layer paint properties are invalid");
        }
        layers_map.entries[idx].layer = Some(layer);
    } else {
        let mut error = Error::default();
        let Some(converted) =
            convert_layer_with(registry, &Convertible::from(value), &mut error, InvalidProperty::Skip)
        else {
            crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Style layer is invalid");
            return;
        };
        layers_map.entries[idx].layer = Some(converted);
    }
}

/// Parses a font file of a font face: an object with a `url`, and with an
/// optional `unicode-range` that limits the code points the font draws. Adds a
/// warning for each range it can't read, and skips the range.
fn parse_font_file(face_name: &str, font_file: &JsonObject<'_>, warnings: &mut Vec<String>) -> FontFace {
    let mut font_face = FontFace { name: face_name.to_owned(), url: String::new(), ranges: vec![ALL_CODE_POINTS] };

    if let Some(url) = member(font_file, "url").and_then(Json::as_str) {
        font_face.url = url.to_owned();
    }

    if let Some(unicode_range) = member(font_file, "unicode-range") {
        font_face.ranges.clear();
        if let Some(ranges) = unicode_range.as_array() {
            for range in ranges {
                let Some(range_string) = range.as_str() else {
                    continue;
                };
                if range_string.len() <= 2 {
                    continue;
                }
                // Skips the `U+` prefix's bytes; the range is ASCII if it's
                // valid.
                let range_string = &range_string.as_bytes()[2..];
                let Some(pos) = range_string.iter().position(|&b| b == b'-') else {
                    continue;
                };
                let (start, end) = (&range_string[..pos], &range_string[pos + 1..]);
                if start.is_empty() || end.is_empty() {
                    continue;
                }
                // Each end is a whole hex number.
                let parse = |s: &[u8]| {
                    let s = std::str::from_utf8(s).ok()?;
                    u32::from_str_radix(s, 16).ok()
                };
                match (parse(start), parse(end)) {
                    (Some(start), Some(end)) => font_face.ranges.push((start, end)),
                    _ => warnings.push(crate::error::diag_owned!(
                        "invalid unicode-range",
                        "Invalid unicode-range in font-face: {}",
                        String::from_utf8_lossy(range_string)
                    )),
                }
            }
        }
    }

    font_face
}

/// Parses fallback font faces from `json`, an array of font files in the format
/// of a font face in a style's `font-faces`, without a font name. It fails with
/// [`ErrorKind::InvalidArgument`](crate::error::ErrorKind) if `json` isn't such an
/// array.
pub fn parse_fallback_font_faces(json: &str) -> Result<FontFaces, crate::error::Error> {
    let document: Json<'_> = mln_wire::json::parse(json).map_err(crate::error::Error::invalid_argument)?;
    let Some(files) = document.as_array() else {
        return Err(crate::error::Error::invalid_argument(crate::error::diag_str!(
            "invalid font-faces",
            "fallback font faces must be an array"
        )));
    };

    let mut font_faces = FontFaces::new();
    for font_file in files {
        let Some(font_file) = font_file.as_object() else {
            return Err(crate::error::Error::invalid_argument(crate::error::diag_str!(
                "invalid font-faces",
                "each fallback font face must be an object"
            )));
        };
        let mut warnings = Vec::new();
        let font_face = parse_font_file("", font_file, &mut warnings);
        if let Some(warning) = warnings.into_iter().next() {
            return Err(crate::error::Error::invalid_argument(warning));
        }
        if font_face.url.is_empty() {
            return Err(crate::error::Error::invalid_argument(crate::error::diag_str!(
                "invalid font-faces",
                "each fallback font face must have a url"
            )));
        }
        if font_face.ranges.is_empty() {
            return Err(crate::error::Error::invalid_argument(crate::error::diag_str!(
                "invalid font-faces",
                "each fallback font face must cover a unicode-range"
            )));
        }
        font_faces.push(font_face);
    }
    Ok(font_faces)
}

/// The "font-faces" block of `Parser::parse` (`MLN_TEXT_SHAPING_HARFBUZZ`).
#[inline(never)]
fn parse_font_faces(faces: &JsonObject<'_>) -> FontFaces {
    let mut font_faces = FontFaces::new();
    for (face_name, face_value) in members(faces) {
        if let Some(files) = face_value.as_array() {
            // If the face is an array, we assume it is a list of font file
            // objects.
            for font_file in files {
                let Some(font_file) = font_file.as_object() else {
                    continue;
                };
                let mut warnings = Vec::new();
                let font_face = parse_font_file(face_name, font_file, &mut warnings);
                for warning in warnings {
                    crate::log_warn!(target: log_target::PARSE_STYLE, warning = %warning, "Font-face definition is invalid");
                }

                if !font_face.name.is_empty() && !font_face.url.is_empty() && !font_face.ranges.is_empty() {
                    font_faces.push(font_face);
                } else {
                    crate::log_warn!(target: log_target::PARSE_STYLE, font_face = face_name, "Invalid font-face definition");
                }
            }
        } else if let Some(url) = face_value.as_str() {
            font_faces.push(FontFace {
                name: face_name.to_owned(),
                url: url.to_owned(),
                ranges: vec![ALL_CODE_POINTS],
            });
        } else {
            crate::log_warn!(target: log_target::PARSE_STYLE, "font-face must be an object or array");
        }
    }
    font_faces
}

/// The range of a font face without a `unicode-range`: every code point.
const ALL_CODE_POINTS: FontFaceRange = (0, 0x0010_FFFF);

#[cfg(test)]
#[path = "parse_test.rs"]
mod tests;
