use mln_style::feature::{Identifier, Value};
use mln_style::string::to_string_double;

#[must_use]
pub fn numeric_value_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Uint(t) => Some(*t as f64),
        Value::Int(t) => Some(*t as f64),
        Value::Double(t) => Some(*t),
        _ => None,
    }
}

fn format_u64(mut value: u64, negative: bool) -> String {
    let mut buf = [0u8; 21];
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if negative {
        pos -= 1;
        buf[pos] = b'-';
    }
    String::from_utf8(buf[pos..].to_vec()).unwrap_or_default()
}

/// The text that names the feature with this ID, or `None` for no ID. A
/// number's text is its shortest decimal form, with no `+` in an exponent
/// (`1e21`), as the C API's feature IDs are compared.
#[must_use]
pub fn feature_id_to_string(id: &Identifier) -> Option<String> {
    match id {
        Identifier::Null => None,
        Identifier::String(value) => Some(value.clone()),
        Identifier::Uint(value) => Some(format_u64(*value, false)),
        Identifier::Int(value) => Some(format_u64(value.unsigned_abs(), *value < 0)),
        Identifier::Double(value) => Some(to_string_double(*value).replacen("e+", "e", 1)),
    }
}

/// A `GeoJSONFeature` plus the source, source layer, style layer and feature
/// state a query fills in. `geometry` is `None` for a null geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feature {
    pub geometry: Option<geo_types::Geometry<f64>>,
    pub properties: mln_style::feature::PropertyMap,
    pub id: Identifier,
    pub source: String,
    /// The source layer a vector tile feature came from. Empty for sources
    /// without source layers, such as GeoJSON.
    pub source_layer: String,
    /// The style layer a rendered-feature query matched. A feature that
    /// several layers render is returned once per layer. Empty for features
    /// from a source-feature query.
    pub layer: String,
    pub state: mln_style::feature::PropertyMap,
}

impl From<mln_style::feature::Feature<f64>> for Feature {
    fn from(f: mln_style::feature::Feature<f64>) -> Self {
        Feature { geometry: f.geometry, properties: f.properties, id: f.id, ..Default::default() }
    }
}

impl Feature {
    /// The `GeoJSONFeature` base.
    #[must_use]
    pub fn to_geojson_feature(&self) -> mln_style::feature::Feature<f64> {
        mln_style::feature::Feature {
            geometry: self.geometry.clone(),
            properties: self.properties.clone(),
            id: self.id.clone(),
        }
    }
}
