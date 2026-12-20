use super::*;
use crate::conversion::Convertible;
use crate::expression::dsl::{get_str, literal, number};
use crate::expression::{Functions, ParsingContext, Type};
use crate::feature::Value as FeatureValue;
use crate::tests::util::{StubGeometryTileFeature, property_map};

/// Where the expression fails, as `number` does on a string, the property
/// takes the default it's evaluated with.
#[test]
fn falls_back_to_the_given_default_where_evaluation_fails() {
    let no_default = PropertyExpression::<f32>::from_expr(number(get_str("property"), None));
    let with_default =
        PropertyExpression::<f32>::from_expr(number(get_str("property"), Some(literal(Value::Number(0.0)))));
    for (value, expression, evaluated) in [
        (FeatureValue::Uint(1), &with_default, 1.0),
        (FeatureValue::Double(1.0), &with_default, 1.0),
        (FeatureValue::String("1".into()), &with_default, 0.0),
        (FeatureValue::String("1".into()), &no_default, 2.0),
    ] {
        let feature = StubGeometryTileFeature::new(property_map(&[("property", value.clone())]));
        assert_eq!(expression.evaluate(&EvaluationContext::from_feature(Some(&feature)), 2.0), evaluated, "{value:?}");
    }
}

/// The global state an evaluation carries wins; the captured one serves an
/// evaluation that carries none.
#[test]
fn captured_global_state_serves_where_the_evaluation_carries_none() {
    let functions = Functions::with_builtins();
    let json = serde_json::json!(["to-number", ["global-state", "width"]]);
    let mut ctx = ParsingContext::with_expected(&functions, Type::Number);
    let mut expression =
        PropertyExpression::<f32>::from_expr(ctx.parse_expression(&Convertible::from(&json), None).unwrap());
    assert_eq!(expression.global_state_refs(), Some(&VecSet::from(["width".to_owned()])));
    let width = |width: f64| GlobalStateMap::from([("width".to_owned(), FeatureValue::Double(width))]);

    assert_eq!(expression.evaluate(&EvaluationContext::new(0.0), 0.0), 0.0);
    assert_eq!(expression.evaluate(&EvaluationContext::new(0.0).with_global_state(Some(&width(3.0))), 0.0), 3.0);
    expression.capture_global_state(Some(Arc::new(width(3.0))));
    assert_eq!(expression.evaluate(&EvaluationContext::new(0.0), 0.0), 3.0);
    assert_eq!(expression.evaluate(&EvaluationContext::new(0.0).with_global_state(Some(&width(7.0))), 0.0), 7.0);

    let plain = PropertyExpression::<f32>::from_expr(number(get_str("width"), None));
    assert_eq!(plain.global_state_refs(), None);
}

#[test]
fn cached_interpolation_factor_matches_zoom_curve_and_survives_wire() {
    use mln_wire::{Reader, Wire, Writer};

    struct FnCx(Arc<Functions>);
    impl mln_wire::Context for FnCx {
        fn provide<'a>(&'a mut self, request: &mut mln_wire::Request<'a>) {
            request.give::<Functions>(&self.0);
        }
    }

    let functions = Functions::with_builtins();
    let cases = [
        serde_json::json!(["interpolate", ["linear"], ["zoom"], 5, ["get", "a"], 10, ["get", "b"]]),
        serde_json::json!(["interpolate", ["exponential", 1.5], ["zoom"], 4, ["get", "a"], 12, ["get", "b"]]),
        serde_json::json!([
            "interpolate",
            ["cubic-bezier", 0.25, 0.1, 0.25, 1.0],
            ["zoom"],
            2,
            ["get", "a"],
            8,
            ["get", "b"]
        ]),
        serde_json::json!(["step", ["zoom"], ["get", "a"], 6, ["get", "b"], 12, ["get", "c"]]),
        serde_json::json!(["get", "a"]),
    ];
    let range = Range::new(5.0, 6.0);
    for json in cases {
        let mut ctx = ParsingContext::with_expected(&functions, Type::Number);
        let parsed = ctx.parse_layer_property_expression(&Convertible::from(&json)).unwrap();
        let expr = PropertyExpression::<f32>::from_expr(parsed);

        let mut w = Writer::new();
        expr.write(&mut w);
        let bytes = w.finish().unwrap();
        let mut cx = FnCx(Arc::clone(&functions));
        let mut r = Reader::new(&bytes).with_context(&mut cx);
        let decoded = PropertyExpression::<f32>::read(&mut r).unwrap();

        for z in [4.5, 5.0, 5.25, 5.75, 6.0, 6.5] {
            let uncached = match expr.zoom_curve() {
                Some(ZoomCurve::Interpolate(curve)) => curve.interpolation_factor(range, z) as f32,
                Some(ZoomCurve::Step(_)) | None => 0.0,
            };
            assert_eq!(expr.interpolation_factor(range, z), uncached, "{json} @ {z}");
            assert_eq!(decoded.interpolation_factor(range, z), uncached, "decoded {json} @ {z}");
        }
    }
}

#[test]
fn zoom_range_constancy_and_single_stop_interval_match_separate_evaluations() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::color::Color;
    use crate::expression::functions::{DynamicEvaluator, DynamicOverload, Params, register_builtin_functions};
    use crate::types::Rotation;

    #[derive(Debug)]
    struct CountingScale(Arc<AtomicUsize>);
    impl DynamicEvaluator for CountingScale {
        fn evaluate(&self, args: &[Expr], cx: &EvaluationContext<'_>) -> crate::expression::EvaluationResult {
            self.0.fetch_add(1, Ordering::Relaxed);
            let a = args[0].eval_num(cx)?;
            let b = args[1].eval_num(cx)?;
            Ok(Value::Number(a * b))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let mut functions = Functions::new();
    register_builtin_functions(&mut functions).unwrap();
    functions
        .add_dynamic(
            "test:scale",
            vec![DynamicOverload {
                result: Type::Number,
                params: Params::Fixed(vec![Type::Number, Type::Number]),
                dependencies: Dependency::NONE,
                eval: Arc::new(CountingScale(Arc::clone(&calls))),
            }],
        )
        .unwrap();
    let functions = Arc::new(functions);

    let json = serde_json::json!([
        "interpolate",
        ["exponential", 1.5],
        ["zoom"],
        5,
        ["test:scale", ["get", "w"], 1.0],
        10,
        ["test:scale", ["get", "w"], 3.0],
        15,
        ["test:scale", ["get", "w"], 9.0]
    ]);
    let mut ctx = ParsingContext::with_expected(&functions, Type::Number);
    let expr =
        PropertyExpression::<f32>::from_expr(ctx.parse_layer_property_expression(&Convertible::from(&json)).unwrap());

    // Constancy checks across stops [5, 10, 15].
    assert!(expr.is_constant_over_zoom_range(3.0, 4.0));
    assert!(expr.is_constant_over_zoom_range(4.0, 5.0));
    assert!(!expr.is_constant_over_zoom_range(5.0, 6.0));
    assert!(!expr.is_constant_over_zoom_range(9.5, 10.5));
    assert!(expr.is_constant_over_zoom_range(15.0, 16.0));
    assert!(expr.is_constant_over_zoom_range(18.0, 19.0));

    // Straddling interior stop 10 cannot use a single stop interval.
    assert!(expr.single_stop_interval(9.5, 10.5).is_none());

    let feature = StubGeometryTileFeature::new(property_map(&[("w", FeatureValue::Double(2.0))]));
    let base_cx = EvaluationContext::from_feature(Some(&feature));

    for (z0, z1) in [(4.5, 5.5), (5.0, 6.0), (6.0, 7.0), (9.0, 10.0), (10.0, 11.0), (14.5, 15.5)] {
        let interval = expr.single_stop_interval(z0, z1).expect("single interval");
        calls.store(0, Ordering::Relaxed);
        let (min, max) = expr.evaluate_zoom_range(&base_cx, Range::new(z0, z1), Some(interval), -1.0);
        // Each bounding stop is evaluated at most once per feature.
        assert_eq!(calls.load(Ordering::Relaxed), 2, "range [{z0}, {z1}]");

        let expected_min = expr.evaluate(&EvaluationContext { zoom: Some(z0), ..base_cx }, -1.0);
        let expected_max = expr.evaluate(&EvaluationContext { zoom: Some(z1), ..base_cx }, -1.0);
        assert_eq!((min, max), (expected_min, expected_max), "range [{z0}, {z1}]");
    }

    // Color, [f32; 2], Rotation, and boundary error fallback match separate evaluations.
    let color_json = serde_json::json!([
        "interpolate-lab",
        ["linear"],
        ["zoom"],
        4,
        ["to-color", ["get", "c1"], "red"],
        12,
        ["to-color", ["get", "c2"], "blue"]
    ]);
    let mut ctx = ParsingContext::with_expected(&functions, Type::Color);
    let color_expr = PropertyExpression::<Color>::from_expr(
        ctx.parse_layer_property_expression(&Convertible::from(&color_json)).unwrap(),
    );
    let color_feat = StubGeometryTileFeature::new(property_map(&[
        ("c1", FeatureValue::String("#112233".into())),
        ("c2", FeatureValue::String("#445566".into())),
    ]));
    let color_cx = EvaluationContext::from_feature(Some(&color_feat));
    let interval = color_expr.single_stop_interval(6.0, 7.0).unwrap();
    assert_eq!(
        color_expr.evaluate_zoom_range(&color_cx, Range::new(6.0, 7.0), Some(interval), Color::black()),
        (
            color_expr.evaluate(&EvaluationContext { zoom: Some(6.0), ..color_cx }, Color::black()),
            color_expr.evaluate(&EvaluationContext { zoom: Some(7.0), ..color_cx }, Color::black()),
        )
    );

    let rot_expr = PropertyExpression::<Rotation>::from_expr(expr.expression().clone());
    let rot_interval = rot_expr.single_stop_interval(6.0, 7.0).unwrap();
    assert_eq!(
        rot_expr.evaluate_zoom_range(&base_cx, Range::new(6.0, 7.0), Some(rot_interval), Rotation::new(0.0)),
        (
            rot_expr.evaluate(&EvaluationContext { zoom: Some(6.0), ..base_cx }, Rotation::new(0.0)),
            rot_expr.evaluate(&EvaluationContext { zoom: Some(7.0), ..base_cx }, Rotation::new(0.0)),
        )
    );

    // At z=5 (t_min=0), lower stop succeeds while upper stop errors -> min uses lower, max falls back.
    let partial_err_json = serde_json::json!([
        "interpolate",
        ["linear"],
        ["zoom"],
        5,
        ["number", ["get", "ok"]],
        10,
        ["number", ["get", "missing"]]
    ]);
    let mut ctx = ParsingContext::with_expected(&functions, Type::Number);
    let partial_expr = PropertyExpression::<f32>::from_expr(
        ctx.parse_layer_property_expression(&Convertible::from(&partial_err_json)).unwrap(),
    );
    let partial_feat = StubGeometryTileFeature::new(property_map(&[("ok", FeatureValue::Double(7.0))]));
    let partial_cx = EvaluationContext::from_feature(Some(&partial_feat));
    let partial_interval = partial_expr.single_stop_interval(5.0, 6.0).unwrap();
    assert_eq!(
        partial_expr.evaluate_zoom_range(&partial_cx, Range::new(5.0, 6.0), Some(partial_interval), -1.0),
        (7.0, -1.0)
    );

    // Step constancy.
    let step_json = serde_json::json!(["step", ["zoom"], ["get", "w"], 5, 10, 10, 20]);
    let mut ctx = ParsingContext::with_expected(&functions, Type::Number);
    let step_expr = PropertyExpression::<f32>::from_expr(
        ctx.parse_layer_property_expression(&Convertible::from(&step_json)).unwrap(),
    );
    assert!(step_expr.is_constant_over_zoom_range(2.0, 3.0));
    assert!(!step_expr.is_constant_over_zoom_range(4.0, 5.0));
    assert!(step_expr.is_constant_over_zoom_range(5.0, 6.0));
    assert!(!step_expr.is_constant_over_zoom_range(9.0, 10.0));
    assert!(step_expr.is_constant_over_zoom_range(10.0, 11.0));
}
