//! The filters that callers pass as JSON to feature queries.

use std::sync::Arc;

use mln_style::error::Error;
use mln_style::expression::Functions;
use mln_style::filter::Filter;

use crate::parse_thread;

/// The filter that `json` holds, parsed against `functions` on the parse
/// thread, or none for empty text.
///
/// # Errors
///
/// An invalid argument when `json` isn't JSON or isn't a valid filter. A
/// failure when the parse thread can't run it.
pub fn filter(json: &str, functions: &Arc<Functions>) -> Result<Option<Filter>, Error> {
    if json.is_empty() {
        return Ok(None);
    }
    let (json, functions) = (json.to_owned(), Arc::clone(functions));
    parse_thread::run(move || {
        let document: serde_json::Value = serde_json::from_str(&json)
            .map_err(|error| Error::invalid_argument(format!("query filter is not valid JSON: {error}")))?;
        let mut error = mln_style::conversion::Error::default();
        mln_style::filter::convert_filter(&mln_style::conversion::Convertible::from(&document), &functions, &mut error)
            .map(Some)
            .ok_or_else(|| Error::invalid_argument(format!("query filter is invalid: {}", error.message)))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_filter_is_a_filter_expression_or_nothing() {
        let registry = crate::registry::default_registry();
        let functions = registry.functions();
        assert!(filter("", functions).unwrap().is_none());
        assert!(filter(r#"["==", ["get", "kind"], "park"]"#, functions).unwrap().is_some());
        for (json, expected) in
            [("[", "query filter is not valid JSON"), (r#"["no-such-operator"]"#, "query filter is invalid")]
        {
            let message = filter(json, functions).unwrap_err().message;
            assert!(message.starts_with(expected), "{message}");
        }
    }
}
