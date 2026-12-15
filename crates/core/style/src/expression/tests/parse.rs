use super::parse_expression;
use crate::conversion::Convertible;
use crate::expression::{Functions, ParsingContext, is_expression};

#[test]
fn every_operator_of_the_style_spec_is_an_expression() {
    // The style spec copy that style-codegen generates from, which lies outside
    // this package, so the test carries it rather than reading it where it runs.
    let text = include_str!("../../../../../../tools/style-codegen/v8.json");
    let spec: serde_json::Value = serde_json::from_str(text).unwrap();
    let operators = spec["expression_name"]["values"].as_object().expect("expression_name.values");
    for name in operators.keys() {
        let document = serde_json::json!([name]);
        assert!(is_expression(&Convertible::from(&document), &Functions::with_builtins()), "{name}");
    }
}

/// Forms the style spec doesn't define are parse errors, and a global
/// state's name is a string literal, not an expression that makes one.
#[test]
fn forms_outside_the_spec_fail_to_parse() {
    for document in [
        serde_json::json!(["image", "a", "b"]),
        serde_json::json!(["array", "image", ["literal", []]]),
        serde_json::json!(["global-state", ["literal", "a"]]),
        serde_json::json!(["global-state", ["get", "key"]]),
    ] {
        assert!(parse_expression(&document).is_err(), "{document}");
    }
}

/// Parsing folds an expression to a literal when nothing it reads can change
/// between evaluations.
#[test]
fn constant_expressions_fold_to_literals() {
    for (document, folds) in [
        (serde_json::json!(["+", 1, ["*", 2, 3]]), true),
        (serde_json::json!(["semiliteral", [1, ["+", 2, 3]]]), true),
        (serde_json::json!(["global-state", "showLabels"]), false),
        (serde_json::json!(["resolved-locale", ["collator", {"locale": "de"}]]), false),
        (serde_json::json!(["image", "airport-11"]), false),
    ] {
        let expression = parse_expression(&document).unwrap();
        assert_eq!(expression.literal_value().is_some(), folds, "{document}");
    }
}

/// A padding that constant folding made a literal keeps its type through
/// JSON where nothing expects a padding, as beside a branch that is one
/// only when it is evaluated.
#[test]
fn a_folded_padding_is_a_padding_again_after_a_round_trip() {
    let document =
        serde_json::json!(["to-string", ["case", ["has", "x"], ["to-padding", 4], ["to-padding", ["get", "p"]]]]);
    let serialized = parse_expression(&document).unwrap().serialize();
    let mut ctx = ParsingContext::new(&Functions::with_builtins());
    let Some(reparsed) = ctx.parse_expression(&Convertible::from(&serialized), None) else {
        panic!("{}", ctx.combined_errors());
    };
    assert_eq!(reparsed.serialize(), serialized);
}
