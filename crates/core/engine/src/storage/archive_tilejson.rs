// The TileJSON that the MBTiles and PMTiles file sources answer a source
// request with.

use mln_style::conversion::json_write;
use mln_style::feature::{Value, ValueObject};

/// The TileJSON of an archive: `members`, which the archive's tiles determine, then each member of
/// `metadata` that no earlier one names. Metadata members of the wrong type are dropped, and so are
/// those that only the tiles determine, such as `tiles` and the zoom range, whose metadata values
/// may be stale or written as strings.
#[cfg(any(feature = "sqlite-cache", test))]
pub(crate) fn archive_tilejson<'a>(
    members: impl IntoIterator<Item = (&'a str, Value)>,
    metadata: impl IntoIterator<Item = (String, Value)>,
) -> String {
    let mut tilejson = ValueObject::new();
    for (name, value) in members {
        tilejson.insert(name.to_owned(), value);
    }
    finish_archive_tilejson(tilejson, metadata)
}

pub(crate) fn finish_archive_tilejson(
    mut tilejson: ValueObject,
    metadata: impl IntoIterator<Item = (String, Value)>,
) -> String {
    tilejson.insert("tilejson".to_owned(), Value::String("3.0.0".to_owned()));
    tilejson.insert("scheme".to_owned(), Value::String("xyz".to_owned()));
    for (name, value) in metadata {
        let keep = match name.as_str() {
            "tilejson" | "tiles" | "scheme" | "minzoom" | "maxzoom" | "bounds" | "center" => false,
            "attribution" | "description" | "legend" | "name" | "version" => matches!(value, Value::String(_)),
            "vector_layers" => matches!(value, Value::Array(_)),
            _ => true,
        };
        if keep {
            tilejson.entry(name).or_insert(value);
        }
    }
    json_write::value_to_string(&Value::Object(tilejson))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn keeps_the_archives_members_and_drops_mistyped_ones() {
        let Value::Object(metadata) = mln_style::conversion::json_to_value(&json!({
            "name": "metadata",
            "attribution": "© OpenStreetMap",
            "description": 7,
            "minzoom": "0",
            "tiles": ["https://elsewhere/{z}/{x}/{y}"],
            "vector_layers": [{ "id": "water", "fields": {} }],
            "type": "baselayer",
        })) else {
            unreachable!()
        };
        let members = [
            ("tiles", Value::Array(vec![Value::String("pmtiles://a".to_owned())])),
            ("minzoom", Value::Uint(2)),
            ("name", Value::String("archive".to_owned())),
        ];
        let tilejson: serde_json::Value = serde_json::from_str(&archive_tilejson(members, metadata)).unwrap();
        assert_eq!(
            json!({
                "tilejson": "3.0.0",
                "scheme": "xyz",
                "tiles": ["pmtiles://a"],
                "minzoom": 2,
                "name": "archive",
                "attribution": "© OpenStreetMap",
                "vector_layers": [{ "id": "water", "fields": {} }],
                "type": "baselayer",
            }),
            tilejson
        );
    }
}
