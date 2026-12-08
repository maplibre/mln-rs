// The front end over `serde_json_borrow`'s tree, which the style parser
// reads a style's text into. A string that needs no unescaping borrows from
// the text, and an object is a Vec of its members in document order, so
// building the tree allocates little and hashes nothing.
//
// An object can name a key twice. It reads as `JSON.parse` and serde_json's
// map read it: each key once, at its first member's position, with its last
// member's value.

#[cfg(not(target_family = "wasm"))]
use geojson::GeoJson;
pub(crate) use mln_wire::json::{Object as JsonObject, Value as Json};

use super::convertible::{ConversionTraits, Convertible, Error};
use crate::feature::Value;
#[cfg(not(target_family = "wasm"))]
use crate::hash::{HashSet, RandomState};

/// What a member past the end of an array reads as, as in the other front
/// ends.
static NULL: Json<'static> = Json::Null;

/// The value of `object`'s member `key`; of members with that key, the last.
#[must_use]
pub(crate) fn member<'a, 'ctx>(object: &'a JsonObject<'ctx>, key: &str) -> Option<&'a Json<'ctx>> {
    object.as_vec().iter().rev().find(|(name, _)| **name == *key).map(|(_, value)| value)
}

enum MembersIter<'a, 'ctx> {
    Slice(std::slice::Iter<'a, (std::borrow::Cow<'ctx, str>, Json<'ctx>)>),
    Dedup(std::vec::IntoIter<(&'a str, &'a Json<'ctx>)>),
}

impl<'a, 'ctx> Iterator for MembersIter<'a, 'ctx> {
    type Item = (&'a str, &'a Json<'ctx>);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            MembersIter::Slice(iter) => iter.next().map(|(name, value)| (&**name, value)),
            MembersIter::Dedup(iter) => iter.next(),
        }
    }
}

/// The members of `object` in document order, each key once: at its first
/// member's position, with its last member's value.
pub fn members<'a, 'ctx>(object: &'a JsonObject<'ctx>) -> impl Iterator<Item = (&'a str, &'a Json<'ctx>)> {
    if has_duplicate_keys(object) {
        MembersIter::Dedup(dedup_members(object).into_iter())
    } else {
        MembersIter::Slice(object.as_vec().iter())
    }
}

#[cold]
#[inline(never)]
fn dedup_members<'a, 'ctx>(object: &'a JsonObject<'ctx>) -> Vec<(&'a str, &'a Json<'ctx>)> {
    let entries = object.as_vec();
    #[cfg(not(target_family = "wasm"))]
    {
        let mut seen = HashSet::default();
        entries
            .iter()
            .filter(|(name, _)| seen.insert(&**name))
            .filter_map(|(name, _)| Some((&**name, member(object, name)?)))
            .collect()
    }
    #[cfg(target_family = "wasm")]
    {
        let mut out: Vec<(&'a str, &'a Json<'ctx>)> = Vec::new();
        for (name, value) in entries {
            let key: &str = name;
            if let Some(slot) = out.iter_mut().find(|(k, _)| *k == key) {
                slot.1 = value;
            } else {
                out.push((key, value));
            }
        }
        out
    }
}

fn has_duplicate_keys(object: &JsonObject<'_>) -> bool {
    let entries = object.as_vec();
    // Comparing each pair is faster than hashing for the small objects of a
    // style; on wasm32 we also skip HashSet to avoid another map monomorphization.
    #[cfg(not(target_family = "wasm"))]
    if entries.len() > 16 {
        let mut seen = HashSet::with_capacity_and_hasher(entries.len(), RandomState::default());
        return !entries.iter().all(|(name, _)| seen.insert(&**name));
    }
    for (i, (name, _)) in entries.iter().enumerate() {
        if entries[..i].iter().any(|(earlier, _)| earlier == name) {
            return true;
        }
    }
    false
}

impl ConversionTraits for Json<'_> {
    fn is_undefined(&self) -> bool {
        self.is_null()
    }

    fn is_array(&self) -> bool {
        self.is_array()
    }

    fn array_length(&self) -> usize {
        self.as_array().map_or(0, <[_]>::len)
    }

    fn array_member(&self, i: usize) -> Convertible<'_> {
        Convertible::new(self.as_array().and_then(|array| array.get(i)).unwrap_or(&NULL))
    }

    fn is_object(&self) -> bool {
        self.is_object()
    }

    fn object_member(&self, name: &str) -> Option<Convertible<'_>> {
        member(self.as_object()?, name).map(|value| Convertible::new(value))
    }

    fn each_member(&self, f: &mut dyn FnMut(&str, &Convertible<'_>) -> Option<Error>) -> Option<Error> {
        let obj = self.as_object()?;
        if has_duplicate_keys(obj) {
            for (name, value) in dedup_members(obj) {
                if let Some(err) = f(name, &Convertible::new(value)) {
                    return Some(err);
                }
            }
        } else {
            for (name, value) in obj.as_vec() {
                if let Some(err) = f(name, &Convertible::new(value)) {
                    return Some(err);
                }
            }
        }
        None
    }

    fn to_bool(&self) -> Option<bool> {
        self.as_bool()
    }

    fn to_number(&self) -> Option<f32> {
        self.as_f64().map(|d| d as f32)
    }

    fn to_double(&self) -> Option<f64> {
        self.as_f64()
    }

    fn to_string(&self) -> Option<String> {
        self.as_str().map(str::to_owned)
    }

    fn to_value(&self) -> Option<Value> {
        match self {
            Json::Null => Some(Value::Null),
            Json::Bool(b) => Some(Value::Bool(*b)),
            Json::Str(s) => Some(Value::String(s.to_string())),
            Json::Number(_) => Some(number_value(self)),
            Json::Array(_) | Json::Object(_) => None,
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn to_geojson(&self, error: &mut Error) -> Option<GeoJson> {
        match crate::feature::geojson_parse::parse_borrowed(self) {
            Ok(geojson) => Some(geojson),
            Err(e) => {
                error.set(e);
                None
            }
        }
    }

    #[cfg(target_family = "wasm")]
    fn to_parsed_geojson(&self, error: &mut Error) -> Option<crate::feature::geojson::ParsedGeoJson> {
        match crate::feature::geojson_parse::parse_borrowed_direct(self) {
            Ok(geojson) => Some(geojson),
            Err(e) => {
                error.set(e);
                None
            }
        }
    }
}

/// A JSON number's value: the first of an unsigned integer, a signed one and
/// a double that holds it, as in the `serde_json` front end.
fn number_value(json: &Json<'_>) -> Value {
    match (json.as_u64(), json.as_i64()) {
        (Some(u), _) => Value::Uint(u),
        (None, Some(i)) => Value::Int(i),
        (None, None) => Value::Double(json.as_f64().unwrap_or_default()),
    }
}

/// The value of a JSON value, arrays and objects included, as
/// [`json_to_value`](super::json_to_value) reads `serde_json`'s.
#[must_use]
pub(crate) fn borrowed_json_to_value(json: &Json<'_>) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Str(s) => Value::String(s.to_string()),
        Json::Number(_) => number_value(json),
        Json::Array(array) => {
            let mut out = Vec::with_capacity(array.len());
            for item in array {
                out.push(borrowed_json_to_value(item));
            }
            Value::Array(out)
        }
        Json::Object(object) => {
            let mut out = crate::feature::ValueObject::new();
            for (key, member) in members(object) {
                out.insert(key.to_owned(), borrowed_json_to_value(member));
            }
            Value::Object(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Json<'_> {
        mln_wire::json::parse(text).unwrap()
    }

    /// Each accessor reads as it reads the same text through `serde_json`.
    #[test]
    fn reads_as_serde_json() {
        let text = r#"{"a": [1, -2, 3.5, "s", "e\"s", true, null, -0, 18446744073709551615, -9223372036854775808, 1e-320],
                       "b": {"c": 1}}"#;
        let (json, borrowed) = (serde_json::from_str::<serde_json::Value>(text).unwrap(), parse(text));
        let (j, b) = (Convertible::from(&json), Convertible::from(&borrowed));
        assert!(b.is_object() && !b.is_array());
        assert!(b.object_member("missing").is_none());
        let (ja, ba) = (j.object_member("a").unwrap(), b.object_member("a").unwrap());
        assert_eq!(ja.array_length(), ba.array_length());
        for i in 0..=ja.array_length() {
            let (jm, bm) = (ja.array_member(i), ba.array_member(i));
            assert_eq!(jm.is_undefined(), bm.is_undefined(), "{i}");
            assert_eq!(jm.to_value(), bm.to_value(), "{i}");
            assert_eq!(jm.to_number().map(f32::to_bits), bm.to_number().map(f32::to_bits), "{i}");
            assert_eq!(jm.to_double().map(f64::to_bits), bm.to_double().map(f64::to_bits), "{i}");
            assert_eq!(jm.to_string(), bm.to_string(), "{i}");
            assert_eq!(jm.to_bool(), bm.to_bool(), "{i}");
        }
        assert_eq!(crate::conversion::json_to_value(&json), borrowed_json_to_value(&borrowed));
    }

    /// A key named twice reads once, at its first position, with its last
    /// value, as `serde_json`'s map reads it.
    #[test]
    fn duplicate_keys_read_as_serde_json() {
        for count in [3, 20] {
            let fillers: Vec<_> = (0..count).map(|i| format!("\"k{i}\": {i}")).collect();
            let text = format!("{{\"a\": 1, \"b\": 2, {}, \"a\": 3}}", fillers.join(", "));
            let (json, borrowed) = (serde_json::from_str::<serde_json::Value>(&text).unwrap(), parse(&text));
            let mut names = Vec::new();
            Convertible::from(&borrowed).each_member(|name, value| {
                names.push((name.to_owned(), value.to_value()));
                None
            });
            let expected: Vec<_> = json
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, value)| (name.clone(), Convertible::from(value).to_value()))
                .collect();
            assert_eq!(names, expected);
            assert_eq!(Convertible::from(&borrowed).object_member("a").unwrap().to_value(), Some(Value::Uint(3)));
            assert_eq!(crate::conversion::json_to_value(&json), borrowed_json_to_value(&borrowed));
        }
    }

    #[test]
    fn each_member_short_circuits() {
        let json = parse(r#"{"a": 1, "b": 2, "c": 3}"#);
        let mut seen = 0;
        let result = Convertible::from(&json).each_member(|name, _| {
            seen += 1;
            (name == "b").then(|| Error::new("stop"))
        });
        assert_eq!(result, Some(Error::new("stop")));
        assert_eq!(seen, 2);
    }

    #[test]
    fn strings_borrow_from_the_text() {
        let json = parse(r#"{"key": "value", "escaped": "a\"b"}"#);
        let object = json.as_object().unwrap();
        assert!(matches!(member(object, "key"), Some(Json::Str(std::borrow::Cow::Borrowed("value")))));
        assert_eq!(member(object, "escaped").and_then(Json::as_str), Some("a\"b"));
    }

    #[test]
    fn reads_geojson() {
        let text = r#"{"type": "FeatureCollection", "features": [
            {"type": "Feature", "id": 1, "properties": {"a": [1, {"b": null}]},
             "geometry": {"type": "Point", "coordinates": [1, 2]}}]}"#;
        let mut error = Error::default();
        let borrowed =
            Convertible::from(&parse(text)).to_geojson(&mut error).unwrap_or_else(|| panic!("{}", error.message));
        assert_eq!(borrowed, text.parse::<GeoJson>().unwrap());

        let mut error = Error::default();
        assert!(Convertible::from(&parse(r#"{"type": "Pointy"}"#)).to_geojson(&mut error).is_none());
        assert_ne!(error.message, "");
    }
}
