// The module is `let_` because `let` is a Rust keyword.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::sync::Arc;

use mln_wire::{Reader, Wire, Writer};
use smallvec::{SmallVec, smallvec};

use crate::color::Color;
use crate::conversion::{Convertible, json_type};
use crate::expression::parse::{Bindings, ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::{
    EvalResult, EvaluationContext, EvaluationError, EvaluationResult, Expr, Node, Output, SharedExpr, Value,
};
use crate::feature::Value as FeatureValue;

/// Cached result of lazily evaluating one `let` binding.
#[derive(Clone)]
enum MemoValue {
    Num(f64),
    Bool(bool),
    Color(Color),
    Str(String),
    Value(Box<Value>),
    Err(EvaluationError),
}

impl MemoValue {
    fn from_value(value: Value) -> Self {
        match value {
            Value::Number(n) => Self::Num(n),
            Value::Bool(b) => Self::Bool(b),
            Value::Color(c) => Self::Color(c),
            Value::String(s) => Self::Str(s),
            other => Self::Value(Box::new(other)),
        }
    }

    fn to_value(&self) -> EvaluationResult {
        match self {
            Self::Num(n) => Ok(Value::Number(*n)),
            Self::Bool(b) => Ok(Value::Bool(*b)),
            Self::Color(c) => Ok(Value::Color(*c)),
            Self::Str(s) => Ok(Value::String(s.clone())),
            Self::Value(v) => Ok((**v).clone()),
            Self::Err(e) => Err(e.clone()),
        }
    }
}

/// Stack-allocated frame of lazily memoized binding slots for one active `let`
/// expression. Carried through [`EvaluationContext::let_frame`].
#[doc(hidden)]
pub struct LetFrame<'a> {
    slots: SmallVec<[OnceCell<MemoValue>; 4]>,
    parent: Option<&'a LetFrame<'a>>,
}

impl<'a> LetFrame<'a> {
    fn new(binding_count: usize, parent: Option<&'a LetFrame<'a>>) -> Self {
        Self { slots: smallvec![OnceCell::new(); binding_count], parent }
    }
}

thread_local! {
    /// Number of enclosing `Let` nodes currently active on the `mln_wire` write
    /// stack. A `Var` whose `depth` lies within these enclosing `Let`s omits
    /// its bound expression on the wire, avoiding exponential 2^d encoding on
    /// chained `let` expressions.
    static WIRE_WRITE_DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Active enclosing `Let` binding tables on the `mln_wire` read stack,
    /// allowing `Var::read` to recover the shared `Arc<Expr>` in O(1).
    static WIRE_READ_SCOPES: Cell<Vec<Bindings>> = const { Cell::new(Vec::new()) };
}

struct WriteDepthGuard;

impl WriteDepthGuard {
    fn enter() -> Self {
        WIRE_WRITE_DEPTH.with(|d| d.set(d.get() + 1));
        Self
    }
}

impl Drop for WriteDepthGuard {
    fn drop(&mut self) {
        WIRE_WRITE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

struct ReadScopeGuard;

impl ReadScopeGuard {
    fn enter(bindings: Bindings) -> Self {
        WIRE_READ_SCOPES.with(|cell| {
            let mut scopes = cell.take();
            scopes.push(bindings);
            cell.set(scopes);
        });
        Self
    }
}

impl Drop for ReadScopeGuard {
    fn drop(&mut self) {
        WIRE_READ_SCOPES.with(|cell| {
            let mut scopes = cell.take();
            scopes.pop();
            cell.set(scopes);
        });
    }
}

/// `["let", name, value, ..., result]`.
#[derive(Clone, PartialEq)]
pub(crate) struct Let {
    bindings: Bindings,
    result: Expr,
}

impl Wire for Let {
    fn write(&self, w: &mut Writer<'_>) {
        self.bindings.write(w);
        let _guard = WriteDepthGuard::enter();
        self.result.write(w);
    }

    fn read(r: &mut Reader<'_>) -> Option<Self> {
        let bindings = Bindings::read(r)?;
        let _guard = ReadScopeGuard::enter(bindings.clone());
        let result = Expr::read(r)?;
        Some(Let { bindings, result })
    }
}

impl Let {
    pub(crate) fn result(&self) -> &Expr {
        &self.result
    }

    /// Runs `f` with a fresh lazy memo frame for this `let`'s bindings pushed
    /// onto `cx`. Bindings are never evaluated eagerly on entry.
    pub(crate) fn with_frame<R>(&self, cx: &EvaluationContext<'_>, f: impl FnOnce(&EvaluationContext<'_>) -> R) -> R {
        let frame = LetFrame::new(self.bindings.len(), cx.let_frame);
        let child_cx = EvaluationContext { let_frame: Some(&frame), ..*cx };
        f(&child_cx)
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        debug_assert!(value.is_array());

        let length = value.array_length();

        if length < 4 {
            ctx.error(format!("Expected at least 3 arguments, but found {} instead.", length - 1));
            return None;
        }

        let mut bindings = Bindings::new();
        let mut i = 1;
        while i < length - 1 {
            let Some(name) = value.array_member(i).to_string() else {
                ctx.error_at(format!("Expected string, but found {} instead.", json_type(&value.array_member(i))), i);
                return None;
            };

            let is_valid_name = name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
            if !is_valid_name {
                ctx.error_at("Variable names must contain only alphanumeric characters or '_'.".to_owned(), 1);
                return None;
            }

            let binding_value = ctx.parse(&value.array_member(i + 1), i + 1, None, None)?;

            // The first binding of a name wins.
            bindings.entry(name).or_insert_with(|| Arc::new(binding_value));
            i += 2;
        }

        let result = ctx.parse_with_bindings(&value.array_member(length - 1), length - 1, ctx.expected(), &bindings)?;

        Some(Expr::new(Node::Let(Box::new(Let { bindings, result }))))
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        for binding in self.bindings.values() {
            visit(binding);
        }
        visit(&self.result);
    }

    pub(crate) fn serialize(&self) -> FeatureValue {
        let mut serialized = vec![FeatureValue::String("let".to_owned())];
        for (name, value) in &self.bindings {
            serialized.push(FeatureValue::String(name.clone()));
            serialized.push(value.serialize());
        }
        serialized.push(self.result.serialize());
        FeatureValue::Array(serialized)
    }
}

/// `["var", name]`: the expression its enclosing `let` bound to the name,
/// lazily evaluated and memoized in that `let`'s frame on first access.
#[derive(Clone)]
pub(crate) struct Var {
    name: String,
    value: SharedExpr,
    depth: u32,
    slot: u32,
}

impl PartialEq for Var {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.depth == other.depth && self.slot == other.slot
    }
}

impl Wire for Var {
    fn write(&self, w: &mut Writer<'_>) {
        self.name.write(w);
        self.depth.write(w);
        self.slot.write(w);
        let in_enclosing_let = WIRE_WRITE_DEPTH.with(|d| (self.depth as usize) < d.get());
        if in_enclosing_let {
            false.write(w);
        } else {
            true.write(w);
            self.value.write(w);
        }
    }

    fn read(r: &mut Reader<'_>) -> Option<Self> {
        let name = String::read(r)?;
        let depth = u32::read(r)?;
        let slot = u32::read(r)?;
        let has_inline_value = bool::read(r)?;
        let value = if has_inline_value {
            SharedExpr::read(r)?
        } else {
            let resolved = WIRE_READ_SCOPES.with(|cell| {
                let scopes = cell.take();
                let found = scopes
                    .len()
                    .checked_sub(1 + depth as usize)
                    .and_then(|scope_index| scopes.get(scope_index))
                    .and_then(|bindings| bindings.get_index(slot as usize))
                    .map(|(_, expr)| Arc::clone(expr));
                cell.set(scopes);
                found
            });
            match resolved {
                Some(expr) => expr,
                None => return r.fail("var slot out of range for enclosing let scope"),
            }
        };
        Some(Var { name, value, depth, slot })
    }
}

impl Var {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn bound_expression(&self) -> &Expr {
        &self.value
    }

    fn resolve_frame<'a>(&self, cx: &EvaluationContext<'a>) -> Option<&'a LetFrame<'a>> {
        let mut frame = cx.let_frame?;
        for _ in 0..self.depth {
            frame = frame.parent?;
        }
        Some(frame)
    }

    fn store(frame: &LetFrame<'_>, slot: usize, memo: MemoValue) {
        if let Some(cell) = frame.slots.get(slot) {
            let _ = cell.set(memo);
        }
    }

    pub(crate) fn evaluate(&self, cx: &EvaluationContext<'_>) -> EvaluationResult {
        let Some(frame) = self.resolve_frame(cx) else {
            return self.value.evaluate(cx);
        };
        let slot = self.slot as usize;
        if let Some(cached) = frame.slots.get(slot).and_then(OnceCell::get) {
            return cached.to_value();
        }
        let parent_cx = EvaluationContext { let_frame: frame.parent, ..*cx };
        let result = self.value.evaluate(&parent_cx);
        let memo = match &result {
            Ok(v) => MemoValue::from_value(v.clone()),
            Err(e) => MemoValue::Err(e.clone()),
        };
        Self::store(frame, slot, memo);
        result
    }

    pub(crate) fn eval_num(&self, cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        let Some(frame) = self.resolve_frame(cx) else {
            return self.value.eval_num(cx);
        };
        let slot = self.slot as usize;
        if let Some(cached) = frame.slots.get(slot).and_then(OnceCell::get) {
            return match cached {
                MemoValue::Num(n) => Ok(*n),
                MemoValue::Err(e) => Err(e.clone()),
                other => f64::from_value(other.to_value()?),
            };
        }
        if !self.value.has_type(&Type::Number) {
            return f64::from_value(self.evaluate(cx)?);
        }
        let parent_cx = EvaluationContext { let_frame: frame.parent, ..*cx };
        let result = self.value.eval_num(&parent_cx);
        let memo = match &result {
            Ok(n) => MemoValue::Num(*n),
            Err(e) => MemoValue::Err(e.clone()),
        };
        Self::store(frame, slot, memo);
        result
    }

    pub(crate) fn eval_bool(&self, cx: &EvaluationContext<'_>) -> EvalResult<bool> {
        let Some(frame) = self.resolve_frame(cx) else {
            return self.value.eval_bool(cx);
        };
        let slot = self.slot as usize;
        if let Some(cached) = frame.slots.get(slot).and_then(OnceCell::get) {
            return match cached {
                MemoValue::Bool(b) => Ok(*b),
                MemoValue::Err(e) => Err(e.clone()),
                other => bool::from_value(other.to_value()?),
            };
        }
        if !self.value.has_type(&Type::Boolean) {
            return bool::from_value(self.evaluate(cx)?);
        }
        let parent_cx = EvaluationContext { let_frame: frame.parent, ..*cx };
        let result = self.value.eval_bool(&parent_cx);
        let memo = match &result {
            Ok(b) => MemoValue::Bool(*b),
            Err(e) => MemoValue::Err(e.clone()),
        };
        Self::store(frame, slot, memo);
        result
    }

    pub(crate) fn eval_str<'e>(&'e self, cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        let Some(frame) = self.resolve_frame(cx) else {
            return self.value.eval_str(cx);
        };
        let slot = self.slot as usize;
        if let Some(cached) = frame.slots.get(slot).and_then(OnceCell::get) {
            return match cached {
                MemoValue::Str(s) => Ok(Cow::Owned(s.clone())),
                MemoValue::Err(e) => Err(e.clone()),
                other => Cow::from_value(other.to_value()?),
            };
        }
        if !self.value.has_type(&Type::String) {
            return Cow::from_value(self.evaluate(cx)?);
        }
        let parent_cx = EvaluationContext { let_frame: frame.parent, ..*cx };
        let result = self.value.eval_str(&parent_cx);
        let memo = match &result {
            Ok(s) => MemoValue::Str(s.as_ref().to_owned()),
            Err(e) => MemoValue::Err(e.clone()),
        };
        Self::store(frame, slot, memo);
        result
    }

    pub(crate) fn eval_color(&self, cx: &EvaluationContext<'_>) -> EvalResult<Color> {
        let Some(frame) = self.resolve_frame(cx) else {
            return self.value.eval_color(cx);
        };
        let slot = self.slot as usize;
        if let Some(cached) = frame.slots.get(slot).and_then(OnceCell::get) {
            return match cached {
                MemoValue::Color(c) => Ok(*c),
                MemoValue::Err(e) => Err(e.clone()),
                other => Color::from_value(other.to_value()?),
            };
        }
        if !self.value.has_type(&Type::Color) {
            return Color::from_value(self.evaluate(cx)?);
        }
        let parent_cx = EvaluationContext { let_frame: frame.parent, ..*cx };
        let result = self.value.eval_color(&parent_cx);
        let memo = match &result {
            Ok(c) => MemoValue::Color(*c),
            Err(e) => MemoValue::Err(e.clone()),
        };
        Self::store(frame, slot, memo);
        result
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        debug_assert!(value.is_array());

        let name = if value.array_length() == 2 { value.array_member(1).to_string() } else { None };
        let Some(name) = name else {
            ctx.error("'var' expression requires exactly one string literal argument.".to_owned());
            return None;
        };

        let Some(binding) = ctx.binding(&name) else {
            ctx.error_at(
                format!(
                    r#"Unknown variable "{name}". Make sure "{name}" has been bound in an enclosing "let" expression before using it."#
                ),
                1,
            );
            return None;
        };

        Some(Expr::new(Node::Var(Box::new(Var {
            name,
            value: binding.value,
            depth: binding.depth,
            slot: binding.slot,
        }))))
    }

    pub(crate) fn serialize(&self) -> FeatureValue {
        FeatureValue::Array(vec![FeatureValue::String("var".to_owned()), FeatureValue::String(self.name.clone())])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::expression::Dependency;
    use crate::expression::functions::{
        DynamicEvaluator, DynamicOverload, Functions, Params, register_builtin_functions,
    };
    use crate::tests::util::{StubGeometryTileFeature, property_map};

    #[derive(Debug)]
    struct CountingId(Arc<AtomicUsize>);

    impl DynamicEvaluator for CountingId {
        fn evaluate(&self, args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
            self.0.fetch_add(1, Ordering::Relaxed);
            args[0].evaluate(cx)
        }
    }

    struct FnCx(Arc<Functions>);
    impl mln_wire::Context for FnCx {
        fn provide<'a>(&'a mut self, request: &mut mln_wire::Request<'a>) {
            request.give::<Functions>(&self.0);
        }
    }

    fn counting_functions(counter: &Arc<AtomicUsize>) -> Arc<Functions> {
        let mut functions = Functions::new();
        register_builtin_functions(&mut functions).unwrap();
        functions
            .add_dynamic(
                "test:count",
                vec![DynamicOverload {
                    result: Type::Number,
                    params: Params::Fixed(vec![Type::Number]),
                    dependencies: Dependency::NONE,
                    eval: Arc::new(CountingId(Arc::clone(counter))),
                }],
            )
            .unwrap();
        Arc::new(functions)
    }

    fn parse(functions: &Arc<Functions>, json: &serde_json::Value) -> Expr {
        let mut ctx = ParsingContext::new(functions);
        ctx.parse_expression(&Convertible::from(json), None)
            .unwrap_or_else(|| panic!("parse failed: {}", ctx.combined_errors()))
    }

    #[test]
    fn unused_erroring_binding_is_not_evaluated() {
        let calls = Arc::new(AtomicUsize::new(0));
        let functions = counting_functions(&calls);
        let json = serde_json::json!([
            "let",
            "bad",
            ["test:count", ["number", ["get", "not_a_number"]]],
            "good",
            ["+", ["number", ["get", "x"]], 1],
            ["case", ["==", ["get", "x"], 5], ["var", "good"], ["var", "bad"]]
        ]);
        let expr = parse(&functions, &json);

        let ok_feat = StubGeometryTileFeature::new(property_map(&[
            ("x", FeatureValue::Double(5.0)),
            ("not_a_number", FeatureValue::String("oops".into())),
        ]));
        let cx = EvaluationContext::from_feature(Some(&ok_feat));
        assert_eq!(expr.eval_num(&cx), Ok(6.0));
        assert_eq!(expr.evaluate(&cx), Ok(Value::Number(6.0)));
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        let err_feat = StubGeometryTileFeature::new(property_map(&[
            ("x", FeatureValue::Double(1.0)),
            ("not_a_number", FeatureValue::String("oops".into())),
        ]));
        assert!(expr.eval_num(&EvaluationContext::from_feature(Some(&err_feat))).is_err());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn chained_let_evaluates_in_linear_time_not_exponential() {
        const DEPTH: usize = 25;
        let calls = Arc::new(AtomicUsize::new(0));
        let functions = counting_functions(&calls);

        // Depth-25 doubling chain: without memoization this evaluates the leaf 2^25 times.
        let mut body = serde_json::json!(["var", format!("x{DEPTH}")]);
        for i in (1..=DEPTH).rev() {
            let prev = format!("x{}", i - 1);
            let cur = format!("x{i}");
            body = serde_json::json!(["let", cur, ["+", ["var", prev], ["var", prev]], body]);
        }
        let json = serde_json::json!(["let", "x0", ["test:count", ["number", ["get", "base"]]], body]);
        let expr = parse(&functions, &json);

        let feat = StubGeometryTileFeature::new(property_map(&[("base", FeatureValue::Double(3.0))]));
        let cx = EvaluationContext::from_feature(Some(&feat));
        let expected = 3.0 * f64::from(1u32 << DEPTH);

        assert_eq!(expr.eval_num(&cx), Ok(expected));
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        calls.store(0, Ordering::Relaxed);
        assert_eq!(expr.evaluate(&cx), Ok(Value::Number(expected)));
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        // Wire roundtrip preserves lexical slot memoization.
        let mut w = Writer::new();
        expr.write(&mut w);
        let bytes = w.finish().unwrap();
        let mut wire_cx = FnCx(Arc::clone(&functions));
        let mut r = Reader::new(&bytes).with_context(&mut wire_cx);
        let decoded = Expr::read(&mut r).unwrap();
        assert_eq!(decoded, expr);

        calls.store(0, Ordering::Relaxed);
        assert_eq!(decoded.eval_num(&cx), Ok(expected));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn shadowed_and_nested_scopes_resolve_lexically_and_preserve_typed_paths() {
        let calls = Arc::new(AtomicUsize::new(0));
        let functions = counting_functions(&calls);

        // `b` is evaluated lazily inside the innermost `let` where `a` is shadowed;
        // `b` must still resolve the outer `a` (`x + 1`), not the inner `a` (`x + 100`).
        let json = serde_json::json!([
            "let",
            "z_unused",
            ["number", ["get", "missing"]],
            "a",
            ["test:count", ["+", ["number", ["get", "x"]], 1]],
            [
                "let",
                "b",
                ["*", ["var", "a"], 2],
                ["let", "a", ["+", ["number", ["get", "x"]], 100], ["+", ["var", "b"], ["var", "a"], ["var", "b"]]]
            ]
        ]);
        let expr = parse(&functions, &json);
        let feat = StubGeometryTileFeature::new(property_map(&[("x", FeatureValue::Double(4.0))]));
        let cx = EvaluationContext::from_feature(Some(&feat));
        // outer a = 5, b = 10, inner a = 104 => 10 + 104 + 10 = 124; outer a computed once.
        assert_eq!(expr.eval_num(&cx), Ok(124.0));
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        // Wire roundtrip preserves shadowed lexical depths and slots.
        let mut w = Writer::new();
        expr.write(&mut w);
        let bytes = w.finish().unwrap();
        let mut wire_cx = FnCx(Arc::clone(&functions));
        let mut r = Reader::new(&bytes).with_context(&mut wire_cx);
        let decoded = Expr::read(&mut r).unwrap();
        calls.store(0, Ordering::Relaxed);
        assert_eq!(decoded.eval_num(&cx), Ok(124.0));
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        // Typed bool, string, color, and dynamic Value bindings across coalesce.
        let builtins = Functions::with_builtins();
        let str_expr = parse(
            &builtins,
            &serde_json::json!([
                "let",
                "s",
                ["concat", ["string", ["get", "name"]], "!"],
                ["concat", ["var", "s"], ["var", "s"]]
            ]),
        );
        let bool_expr = parse(
            &builtins,
            &serde_json::json!(["let", "ok", ["==", ["get", "x"], 4], ["all", ["var", "ok"], ["var", "ok"]]]),
        );
        let color_expr = parse(
            &builtins,
            &serde_json::json!([
                "let",
                "c",
                ["to-color", ["get", "col"]],
                ["case", ["==", ["get", "x"], 4], ["var", "c"], ["var", "c"]]
            ]),
        );
        let dyn_expr = parse(
            &builtins,
            &serde_json::json!([
                "let",
                "v",
                ["get", "name"],
                ["case", ["==", ["typeof", ["var", "v"]], "number"], "num", ["string", ["var", "v"]]]
            ]),
        );
        let typed_feat = StubGeometryTileFeature::new(property_map(&[
            ("x", FeatureValue::Double(4.0)),
            ("name", FeatureValue::String("hi".into())),
            ("col", FeatureValue::String("#112233".into())),
        ]));
        let tcx = EvaluationContext::from_feature(Some(&typed_feat));
        assert_eq!(str_expr.eval_str(&tcx).as_deref(), Ok("hi!hi!"));
        assert_eq!(bool_expr.eval_bool(&tcx), Ok(true));
        assert_eq!(color_expr.eval_color(&tcx), Ok(Color::parse("#112233").unwrap()));
        assert_eq!(dyn_expr.evaluate(&tcx), Ok(Value::String("hi".into())));
    }
}
