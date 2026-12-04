//! The JSON that callers pass to a map: its fallback font faces and the
//! state of its features.

use mln_runtime::FeatureState;
use mln_style::error::Error;

use crate::parse_thread;

/// Checks the fallback font faces that `json` names on the parse thread, so
/// that a caller can reject them before it creates a map with them. `name`
/// names them in diagnostics.
///
/// # Errors
///
/// An invalid argument when `json` isn't a valid list of font faces. A
/// failure when the parse thread can't run it.
pub fn check_fallback_font_faces(json: &str, name: &'static str) -> Result<(), Error> {
    let json = json.to_owned();
    parse_thread::run(move || mln_style::parse_fallback_font_faces(&json).map(drop))?
        .map_err(|error| Error::invalid_argument(format!("{name} is invalid: {}", error.message)))
}

/// The feature state that the JSON object `json` holds, parsed on the parse
/// thread.
///
/// # Errors
///
/// An invalid argument when `json` is empty, isn't JSON, or isn't an
/// object. A failure when the parse thread can't run it.
pub fn feature_state(json: &str) -> Result<FeatureState, Error> {
    if json.is_empty() {
        return Err(Error::invalid_argument("feature state must not be empty"));
    }
    let json = json.to_owned();
    parse_thread::run(move || match serde_json::from_str(&json) {
        Ok(serde_json::Value::Object(members)) => Ok(members
            .iter()
            .map(|(key, member)| (key.clone(), mln_style::conversion::json_to_value(member)))
            .collect()),
        Ok(_) => Err(Error::invalid_argument("feature state must be a JSON object")),
        Err(error) => Err(Error::invalid_argument(format!("feature state isn't valid JSON: {error}"))),
    })?
}

#[cfg(test)]
mod tests {
    use mln_style::feature::Value;

    use super::*;

    #[test]
    fn a_feature_state_is_one_json_object() {
        let state = feature_state(r#"{"hover":true,"rank":2}"#).unwrap();
        assert_eq!(state.get("hover"), Some(&Value::Bool(true)));
        for (json, expected) in [
            ("", "feature state must not be empty"),
            ("[]", "feature state must be a JSON object"),
            ("{", "feature state isn't valid JSON"),
        ] {
            let message = feature_state(json).unwrap_err().message;
            assert!(message.starts_with(expected), "{message}");
        }
    }

    #[test]
    fn fallback_font_faces_that_dont_parse_are_invalid() {
        let message = check_fallback_font_faces("{", "fallback font faces").unwrap_err().message;
        assert!(message.starts_with("fallback font faces is invalid"), "{message}");
    }
}
