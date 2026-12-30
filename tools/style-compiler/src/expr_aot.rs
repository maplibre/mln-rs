//! Ahead-of-time MapLibre expression & filter compiler.
//!
//! Compiles parsed, type-checked [`Expr`] trees into compact, zero-allocation
//! Rust functions + static [`mln_style::expression::compiled::CompiledExpr`]
//! metadata entries. Deduplicates structurally identical expressions so shared
//! filters and zoom curves emit a single Rust function.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mln_style::Style;
use mln_style::expression::compiled::{
    CompiledId, ZoomCurveInfo, collect_expressions_during, extract_zoom_curve, with_write_rewriter,
};
use mln_style::expression::{
    Expr, Type, Value, collect_global_state_refs, collect_host_function_refs, feature_property_keys,
};
use mln_style::feature::Value as Fv;
use mln_style::hash::HashMap;

/// Result of AOT-compiling all expressions in a [`Style`].
pub struct AotBundle {
    /// Generated `src/compiled_exprs.rs` source code.
    pub rust_source: String,
    /// Binary `style.mlnwire` with all compiled `Expr`s rewritten to `Node::Compiled(id)`.
    pub wire_bytes: Vec<u8>,
    /// Total unique expressions found in the style.
    pub total_unique: usize,
    /// Number successfully compiled to native Rust functions.
    pub compiled_count: usize,
    /// Number that fell back to the AST interpreter (empty when 100% compiled!).
    pub fallback_ops: Vec<String>,
}

/// Output Rust representation target for recursive expression lowering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetTy {
    Bool,
    Num,
    Str,
    Color,
    Val,
}

fn target_of(ty: &Type) -> TargetTy {
    match ty {
        Type::Boolean => TargetTy::Bool,
        Type::Number => TargetTy::Num,
        Type::String => TargetTy::Str,
        Type::Color => TargetTy::Color,
        _ => TargetTy::Val,
    }
}

fn as_num(v: &Fv) -> Option<f64> {
    match v {
        Fv::Double(n) => Some(*n),
        Fv::Int(n) => Some(*n as f64),
        Fv::Uint(n) => Some(*n as f64),
        _ => None,
    }
}

fn rust_f64(n: f64) -> String {
    if n.is_nan() {
        "f64::NAN".to_owned()
    } else if n.is_infinite() {
        if n.is_sign_positive() { "f64::INFINITY".to_owned() } else { "f64::NEG_INFINITY".to_owned() }
    } else {
        let s = format!("{n:?}");
        if s.contains('.') || s.contains('e') || s.contains('E') { s } else { format!("{s}.0") }
    }
}

fn rust_f32(n: f32) -> String {
    let s = format!("{n:?}");
    if s.contains('.') || s.contains('e') || s.contains('E') { format!("{s}_f32") } else { format!("{s}.0_f32") }
}

fn rust_str(s: &str) -> String {
    format!("{s:?}")
}

fn emit_type_expr(ty: &Type) -> String {
    match ty {
        Type::Null => "Type::Null".to_owned(),
        Type::Number => "Type::Number".to_owned(),
        Type::Boolean => "Type::Boolean".to_owned(),
        Type::String => "Type::String".to_owned(),
        Type::Color => "Type::Color".to_owned(),
        Type::NumberArray => "Type::NumberArray".to_owned(),
        Type::ColorArray => "Type::ColorArray".to_owned(),
        Type::Object => "Type::Object".to_owned(),
        Type::Value => "Type::Value".to_owned(),
        Type::Formatted => "Type::Formatted".to_owned(),
        Type::Image => "Type::Image".to_owned(),
        Type::Padding => "Type::Padding".to_owned(),
        Type::ProjectionDefinition => "Type::ProjectionDefinition".to_owned(),
        Type::VariableAnchorOffsetCollection => "Type::VariableAnchorOffsetCollection".to_owned(),
        Type::Collator => "Type::Collator".to_owned(),
        Type::Error => "Type::Error".to_owned(),
        Type::Array(arr) => match arr.n {
            Some(n) => format!("Type::array_n({}, {n})", emit_type_expr(&arr.item_type)),
            None => format!("Type::array({})", emit_type_expr(&arr.item_type)),
        },
    }
}

fn emit_value_literal(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::Null => "Value::Null".to_owned(),
        Value::Bool(b) => format!("Value::Bool({b})"),
        Value::Number(n) => format!("Value::Number({})", rust_f64(*n)),
        Value::String(s) => format!("Value::String({}.to_owned())", rust_str(s)),
        Value::Color(c) => {
            let [r, g, b, a] = c.straight_rgba();
            format!("Value::Color(Color::rgba({}, {}, {}, {}))", rust_f32(r), rust_f32(g), rust_f32(b), rust_f32(a))
        }
        Value::Image(img) => {
            format!("Value::Image(mln_style::expression::Image::new({}.to_owned()))", rust_str(img.id()))
        }
        Value::Formatted(f) => {
            let mut parts = Vec::with_capacity(f.sections.len());
            for sec in &f.sections {
                if let Some(img) = &sec.image {
                    parts.push(format!(
                        "FormattedSection::from_image(mln_style::expression::Image::new({}.to_owned()))",
                        rust_str(img.id())
                    ));
                } else {
                    parts.push(format!(
                        "FormattedSection::new({}.to_owned(), None, None, None)",
                        rust_str(&sec.text)
                    ));
                }
            }
            format!("Value::Formatted(Formatted::new(vec![{}]))", parts.join(", "))
        }
        Value::Array(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(emit_value_literal(item)?);
            }
            format!("Value::Array(vec![{}])", parts.join(", "))
        }
        _ => return Err(format!("unsupported Value literal: {v:?}")),
    })
}

fn emit_fv_literal_as_value(v: &Fv) -> Result<String, String> {
    Ok(match v {
        Fv::Null => "Value::Null".to_owned(),
        Fv::Bool(b) => format!("Value::Bool({b})"),
        Fv::Double(n) => format!("Value::Number({})", rust_f64(*n)),
        Fv::Int(n) => format!("Value::Number({})", rust_f64(*n as f64)),
        Fv::Uint(n) => format!("Value::Number({})", rust_f64(*n as f64)),
        Fv::String(s) => format!("Value::String({}.to_owned())", rust_str(s)),
        Fv::Array(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(emit_fv_literal_as_value(item)?);
            }
            format!("Value::Array(vec![{}])", parts.join(", "))
        }
        _ => return Err(format!("unsupported literal fv: {v:?}")),
    })
}

/// Checks if a serialized expression is `["rgba", r, g, b, a]` (or `["rgb", r, g, b]`) with numeric literals.
fn parse_const_color(v: &Fv) -> Option<[f32; 4]> {
    let Fv::Array(items) = v else { return None };
    let Fv::String(op) = items.first()? else { return None };
    if op == "rgba" && items.len() == 5 {
        let r = (as_num(&items[1])? / 255.0) as f32;
        let g = (as_num(&items[2])? / 255.0) as f32;
        let b = (as_num(&items[3])? / 255.0) as f32;
        let a = as_num(&items[4])? as f32;
        return Some([r, g, b, a]);
    }
    if op == "rgb" && items.len() == 4 {
        let r = (as_num(&items[1])? / 255.0) as f32;
        let g = (as_num(&items[2])? / 255.0) as f32;
        let b = (as_num(&items[3])? / 255.0) as f32;
        return Some([r, g, b, 1.0]);
    }
    None
}

/// Detects `["get", "literal_key"]` (optionally wrapped in a type assertion `["string"|"number"|"boolean", ...]`).
fn unwrap_get_key(v: &Fv) -> Option<&str> {
    let Fv::Array(items) = v else { return None };
    let Fv::String(op) = items.first()? else { return None };
    if op == "get" && items.len() == 2 {
        if let Fv::String(key) = &items[1] {
            return Some(key.as_str());
        }
    }
    if matches!(op.as_str(), "string" | "number" | "boolean") && items.len() == 2 {
        return unwrap_get_key(&items[1]);
    }
    None
}

/// Compiles a serialized expression into a Rust expression evaluating to:
/// - `TargetTy::Bool`  -> `EvalResult<bool>`
/// - `TargetTy::Num`   -> `EvalResult<f64>`
/// - `TargetTy::Str`   -> `EvalResult<Cow<'static, str>>`
/// - `TargetTy::Color` -> `EvalResult<Color>`
/// - `TargetTy::Val`   -> `EvaluationResult` (`EvalResult<Value>`)
fn lower(v: &Fv, target: TargetTy) -> Result<String, String> {
    // Direct scalar literals.
    match v {
        Fv::Null => {
            return match target {
                TargetTy::Val => Ok("Ok(Value::Null)".to_owned()),
                _ => Err("null for non-Val target".to_owned()),
            };
        }
        Fv::Bool(b) => {
            return Ok(match target {
                TargetTy::Bool => format!("Ok({b})"),
                TargetTy::Val => format!("Ok(Value::Bool({b}))"),
                _ => return Err("bool literal type mismatch".to_owned()),
            });
        }
        Fv::Double(_) | Fv::Int(_) | Fv::Uint(_) => {
            let n = as_num(v).ok_or("bad number")?;
            return Ok(match target {
                TargetTy::Num => format!("Ok({})", rust_f64(n)),
                TargetTy::Val => format!("Ok(Value::Number({}))", rust_f64(n)),
                _ => return Err("num literal type mismatch".to_owned()),
            });
        }
        Fv::String(s) => {
            return Ok(match target {
                TargetTy::Str => format!("Ok(Cow::Borrowed({}))", rust_str(s)),
                TargetTy::Val => format!("Ok(Value::String({}.to_owned()))", rust_str(s)),
                _ => return Err(format!("string literal for {target:?}")),
            });
        }
        Fv::Object(_) => return Err("object literal unsupported".to_owned()),
        Fv::Array(_) => {}
    }

    let Fv::Array(items) = v else { unreachable!() };
    let Some(Fv::String(op)) = items.first() else {
        return Err("non-string operator".to_owned());
    };

    // Constant color literal `["rgba", ...]` / `["rgb", ...]`.
    if let Some([r, g, b, a]) = parse_const_color(v) {
        let c = format!("Color::rgba({}, {}, {}, {})", rust_f32(r), rust_f32(g), rust_f32(b), rust_f32(a));
        return Ok(match target {
            TargetTy::Color => format!("Ok({c})"),
            TargetTy::Val => format!("Ok(Value::Color({c}))"),
            _ => return Err(format!("color for {target:?}")),
        });
    }

    match op.as_str() {
        "literal" if items.len() == 2 => {
            let val_expr = emit_fv_literal_as_value(&items[1])?;
            wrap_from_val(&format!("Ok({val_expr})"), target)
        }
        "zoom" if items.len() == 1 => {
            let expr = "Ok(rt::zoom(cx))";
            wrap_from_num(expr, target)
        }
        "geometry-type" if items.len() == 1 => {
            let expr = "Ok(Cow::Borrowed(rt::geom_type(cx)))";
            wrap_from_str(expr, target)
        }
        "has" if items.len() == 2 => {
            let Fv::String(key) = &items[1] else {
                return Err("non-literal has key".to_owned());
            };
            wrap_from_bool(&format!("Ok(rt::has_prop(cx, {}))", rust_str(key)), target)
        }
        "get" if items.len() == 2 => {
            let Fv::String(key) = &items[1] else {
                return Err("non-literal get key".to_owned());
            };
            let k = rust_str(key);
            match target {
                TargetTy::Val => Ok(format!("Ok(rt::prop_val(cx, {k}))")),
                TargetTy::Str => Ok(format!(
                    "rt::prop_str(cx, {k}).map(|s| Cow::<str>::Owned(s.to_owned())).ok_or_else(|| rt::eval_err(\"expected string\"))"
                )),
                TargetTy::Num => Ok(format!(
                    "rt::prop_num(cx, {k}).ok_or_else(|| rt::eval_err(\"expected number\"))"
                )),
                TargetTy::Bool => Ok(format!(
                    "rt::prop_bool(cx, {k}).ok_or_else(|| rt::eval_err(\"expected boolean\"))"
                )),
                TargetTy::Color => Err("get directly to Color".to_owned()),
            }
        }
        "!" if items.len() == 2 => {
            let inner = lower(&items[1], TargetTy::Bool)?;
            wrap_from_bool(&format!("Ok(!({inner}?))"), target)
        }
        "all" => {
            let mut parts = Vec::with_capacity(items.len().saturating_sub(1));
            for child in &items[1..] {
                parts.push(format!("({})?", lower(child, TargetTy::Bool)?));
            }
            let body = if parts.is_empty() { "true".to_owned() } else { parts.join(" && ") };
            wrap_from_bool(&format!("Ok({body})"), target)
        }
        "any" => {
            let mut parts = Vec::with_capacity(items.len().saturating_sub(1));
            for child in &items[1..] {
                parts.push(format!("({})?", lower(child, TargetTy::Bool)?));
            }
            let body = if parts.is_empty() { "false".to_owned() } else { parts.join(" || ") };
            wrap_from_bool(&format!("Ok({body})"), target)
        }
        "==" | "!=" | "<" | "<=" | ">" | ">=" if items.len() == 3 => {
            let cmp = lower_comparison(op, &items[1], &items[2])?;
            wrap_from_bool(&cmp, target)
        }
        "typeof" if items.len() == 2 => {
            let inner = lower(&items[1], TargetTy::Val)?;
            wrap_from_str(&format!("Ok(Cow::Borrowed(rt::typeof_val(&({inner}?))))"), target)
        }
        "to-string" if items.len() == 2 => {
            if let Some(key) = unwrap_get_key(&items[1]) {
                let k = rust_str(key);
                return wrap_from_str(&format!("Ok(rt::prop_to_string(cx, {k}))"), target);
            }
            let inner = lower(&items[1], TargetTy::Val)?;
            wrap_from_str(&format!("Ok(Cow::<str>::Owned(rt::to_string_val(&({inner}?))))"), target)
        }
        "to-number" if items.len() >= 2 => {
            let mut arms = Vec::new();
            for arg in &items[1..] {
                let val = lower(arg, TargetTy::Val)?;
                arms.push(format!(
                    "{{ let __r: EvalResult<Value> = {val}; if let Ok(__v) = __r {{ if let Some(__n) = rt::to_number_val(&__v) {{ return Ok(__n); }} }} }}"
                ));
            }
            let body = format!("(|| -> EvalResult<f64> {{ {} Err(rt::eval_err(\"to-number failed\")) }})()", arms.join(" "));
            wrap_from_num(&body, target)
        }
        "to-boolean" if items.len() == 2 => {
            let inner = lower(&items[1], TargetTy::Val)?;
            wrap_from_bool(&format!("Ok(rt::to_boolean_val(&({inner}?)))"), target)
        }
        "string" | "number" | "boolean" if items.len() >= 2 => {
            // Assertion form: tries each argument in order, returning first matching type.
            let assert_target = match op.as_str() {
                "string" => TargetTy::Str,
                "number" => TargetTy::Num,
                _ => TargetTy::Bool,
            };
            if items.len() == 2 {
                let inner = lower(&items[1], assert_target)?;
                return convert_target(&inner, assert_target, target);
            }
            let ret_ty = rust_target_ty(assert_target);
            let mut body = String::new();
            for arg in &items[1..] {
                let a = lower(arg, assert_target)?;
                let _ = write!(body, "{{ let __r: EvalResult<{ret_ty}> = {a}; if let Ok(__v) = __r {{ return Ok(__v); }} }} ");
            }
            let block = format!("(|| -> EvalResult<{ret_ty}> {{ {body} Err(rt::eval_err(\"type assertion failed\")) }})()");
            convert_target(&block, assert_target, target)
        }
        "array" if items.len() >= 2 => {
            let last = items.last().ok_or("empty array assertion")?;
            let inner = lower(last, TargetTy::Val)?;
            wrap_from_val(&inner, target)
        }
        "concat" => {
            let mut stmts = String::from("{ let mut s = String::new(); ");
            for arg in &items[1..] {
                match arg {
                    Fv::String(lit) => {
                        let _ = write!(stmts, "s.push_str({}); ", rust_str(lit));
                    }
                    _ => {
                        if let Some(key) = unwrap_get_key(arg) {
                            let _ = write!(stmts, "s.push_str(&rt::prop_to_string(cx, {})); ", rust_str(key));
                        } else {
                            let val_expr = lower(arg, TargetTy::Val)?;
                            let _ = write!(stmts, "s.push_str(&rt::to_string_val(&({val_expr}?))); ");
                        }
                    }
                }
            }
            stmts.push_str("Ok(Cow::<str>::Owned(s)) }");
            wrap_from_str(&stmts, target)
        }
        "coalesce" if items.len() >= 2 => {
            let ret_ty = rust_target_ty(target);
            let mut body = String::new();
            for arg in &items[1..] {
                match target {
                    TargetTy::Val => {
                        let a = lower(arg, TargetTy::Val)?;
                        let _ = write!(
                            body,
                            "{{ let __v = ({a})?; if !matches!(__v, Value::Null) {{ return Ok(__v); }} }} "
                        );
                    }
                    _ => {
                        let a = lower(arg, target)?;
                        let _ = write!(body, "{{ let __r: EvalResult<{ret_ty}> = {a}; if let Ok(__v) = __r {{ return Ok(__v); }} }} ");
                    }
                }
            }
            let fallback = match target {
                TargetTy::Val => "Ok(Value::Null)",
                _ => "Err(rt::eval_err(\"coalesce failed\"))",
            };
            Ok(format!("(|| -> EvalResult<{ret_ty}> {{ {body} {fallback} }})()"))
        }
        "format" if items.len() >= 2 => lower_format(&items[1..], target),
        "image" if items.len() == 2 => {
            if target != TargetTy::Val {
                return Err(format!("image for non-Val target {target:?}"));
            }
            let inner = lower(&items[1], TargetTy::Val)?;
            Ok(format!(
                "{{ let __id = match ({inner})? {{ Value::String(__s) => __s, __o => rt::to_string_val(&__o) }}; Ok(rt::eval_image(cx, __id)) }}"
            ))
        }
        "in" if items.len() == 3 => lower_in(&items[1], &items[2], target),
        "length" if items.len() == 2 => lower_length(&items[1], target),
        "case" if items.len() >= 4 && items.len() % 2 == 0 => {
            let mut code = String::new();
            let mut i = 1;
            while i + 1 < items.len() - 1 {
                let cond = lower(&items[i], TargetTy::Bool)?;
                let out = lower(&items[i + 1], target)?;
                if i == 1 {
                    let _ = write!(code, "if ({cond})? {{ {out} }}");
                } else {
                    let _ = write!(code, " else if ({cond})? {{ {out} }}");
                }
                i += 2;
            }
            let fallback = lower(items.last().ok_or("case fallback")?, target)?;
            let _ = write!(code, " else {{ {fallback} }}");
            Ok(format!("({code})"))
        }
        "match" if items.len() >= 5 && items.len() % 2 == 1 => lower_match(items, target),
        "step" if items.len() >= 5 && items.len() % 2 == 1 => lower_step(items, target),
        "interpolate" if items.len() >= 5 && items.len() % 2 == 1 => lower_interpolate(items, target),
        "+" | "*" | "-" | "/" | "%" | "^" | "min" | "max" => lower_math(op, &items[1..], target),
        "abs" | "floor" | "ceil" | "round" | "sqrt" if items.len() == 2 => {
            let a = lower(&items[1], TargetTy::Num)?;
            let call = match op.as_str() {
                "abs" => format!("(({a})?).abs()"),
                "floor" => format!("(({a})?).floor()"),
                "ceil" => format!("(({a})?).ceil()"),
                "round" => format!("(({a})?).round()"),
                "sqrt" => format!("(({a})?).sqrt()"),
                _ => unreachable!(),
            };
            wrap_from_num(&format!("Ok({call})"), target)
        }
        "upcase" if items.len() == 2 => {
            let a = lower(&items[1], TargetTy::Str)?;
            wrap_from_str(&format!("Ok(Cow::<str>::Owned(({a})?.to_uppercase()))"), target)
        }
        "downcase" if items.len() == 2 => {
            let a = lower(&items[1], TargetTy::Str)?;
            wrap_from_str(&format!("Ok(Cow::<str>::Owned(({a})?.to_lowercase()))"), target)
        }
        _ => Err(format!("unsupported op: {op}")),
    }
}

fn lower_comparison(op: &str, lhs: &Fv, rhs: &Fv) -> Result<String, String> {
    // Fast paths for `["get", key]` compared against a scalar literal (most common in filters!).
    if let Some(key) = unwrap_get_key(lhs) {
        let k = rust_str(key);
        match (op, rhs) {
            ("==", Fv::String(s)) => return Ok(format!("Ok(rt::prop_eq_str(cx, {k}, {}))", rust_str(s))),
            ("!=", Fv::String(s)) => return Ok(format!("Ok(!rt::prop_eq_str(cx, {k}, {}))", rust_str(s))),
            ("==", Fv::Bool(b)) => return Ok(format!("Ok(rt::prop_eq_bool(cx, {k}, {b}))")),
            ("!=", Fv::Bool(b)) => return Ok(format!("Ok(!rt::prop_eq_bool(cx, {k}, {b}))")),
            ("==", Fv::Double(_) | Fv::Int(_) | Fv::Uint(_)) => {
                let n = as_num(rhs).ok_or("bad num")?;
                return Ok(format!("Ok(rt::prop_eq_num(cx, {k}, {}))", rust_f64(n)));
            }
            ("!=", Fv::Double(_) | Fv::Int(_) | Fv::Uint(_)) => {
                let n = as_num(rhs).ok_or("bad num")?;
                return Ok(format!("Ok(!rt::prop_eq_num(cx, {k}, {}))", rust_f64(n)));
            }
            ("<", Fv::Double(_) | Fv::Int(_) | Fv::Uint(_)) => {
                let n = as_num(rhs).ok_or("bad num")?;
                return Ok(format!("Ok(rt::prop_lt_num(cx, {k}, {}))", rust_f64(n)));
            }
            ("<=", Fv::Double(_) | Fv::Int(_) | Fv::Uint(_)) => {
                let n = as_num(rhs).ok_or("bad num")?;
                return Ok(format!("Ok(rt::prop_le_num(cx, {k}, {}))", rust_f64(n)));
            }
            (">", Fv::Double(_) | Fv::Int(_) | Fv::Uint(_)) => {
                let n = as_num(rhs).ok_or("bad num")?;
                return Ok(format!("Ok(rt::prop_gt_num(cx, {k}, {}))", rust_f64(n)));
            }
            (">=", Fv::Double(_) | Fv::Int(_) | Fv::Uint(_)) => {
                let n = as_num(rhs).ok_or("bad num")?;
                return Ok(format!("Ok(rt::prop_ge_num(cx, {k}, {}))", rust_f64(n)));
            }
            _ => {}
        }
    }
    // Fast path for `["geometry-type"] == "LineString"` etc.
    if let Fv::Array(a) = lhs
        && a.len() == 1
        && matches!(a.first(), Some(Fv::String(s)) if s == "geometry-type")
        && let Fv::String(lit) = rhs
    {
        if op == "==" {
            return Ok(format!("Ok(rt::geom_type(cx) == {})", rust_str(lit)));
        }
        if op == "!=" {
            return Ok(format!("Ok(rt::geom_type(cx) != {})", rust_str(lit)));
        }
    }

    // General comparison on Value.
    let l = lower(lhs, TargetTy::Val)?;
    let r = lower(rhs, TargetTy::Val)?;
    Ok(match op {
        "==" => format!("Ok(rt::eq_val(&({l}?), &({r}?)))"),
        "!=" => format!("Ok(!rt::eq_val(&({l}?), &({r}?)))"),
        "<" => format!("Ok(rt::cmp_val(&({l}?), &({r}?)) == Some(std::cmp::Ordering::Less))"),
        "<=" => format!("Ok(matches!(rt::cmp_val(&({l}?), &({r}?)), Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)))"),
        ">" => format!("Ok(rt::cmp_val(&({l}?), &({r}?)) == Some(std::cmp::Ordering::Greater))"),
        ">=" => format!("Ok(matches!(rt::cmp_val(&({l}?), &({r}?)), Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)))"),
        _ => return Err(format!("unknown cmp op {op}")),
    })
}

fn lower_match(items: &[Fv], target: TargetTy) -> Result<String, String> {
    let input = &items[1];
    // Collect (labels, output_expr) branches.
    let mut is_all_str = true;
    let mut is_all_int = true;
    let mut branches: Vec<(Vec<&Fv>, &Fv)> = Vec::new();
    let mut i = 2;
    while i + 1 < items.len() {
        let lbl = &items[i];
        let out = &items[i + 1];
        let lbls: Vec<&Fv> = match lbl {
            Fv::Array(arr) => arr.iter().collect(),
            single => vec![single],
        };
        for l in &lbls {
            if !matches!(l, Fv::String(_)) {
                is_all_str = false;
            }
            if !matches!(l, Fv::Int(_) | Fv::Uint(_)) && !matches!(l, Fv::Double(d) if d.fract() == 0.0) {
                is_all_int = false;
            }
        }
        branches.push((lbls, out));
        i += 2;
    }
    let fallback = lower(items.last().ok_or("match fallback")?, target)?;

    if is_all_str {
        // Fast string match: avoid Value allocation when input is `["get", k]` or `["geometry-type"]`!
        let scrutinee = if let Some(key) = unwrap_get_key(input) {
            format!("rt::prop_str(cx, {})", rust_str(key))
        } else if matches!(input, Fv::Array(a) if a.len() == 1 && matches!(a.first(), Some(Fv::String(s)) if s == "geometry-type"))
        {
            "Some(rt::geom_type(cx))".to_owned()
        } else {
            let s = lower(input, TargetTy::Str)?;
            return {
                let mut code = format!("match ({s}).ok().as_deref() {{ ");
                for (lbls, out) in branches {
                    let pats: Vec<String> = lbls
                        .iter()
                        .map(|l| match l {
                            Fv::String(st) => format!("Some({})", rust_str(st)),
                            _ => unreachable!(),
                        })
                        .collect();
                    let out_code = lower(out, target)?;
                    let _ = write!(code, "{} => {out_code}, ", pats.join(" | "));
                }
                let _ = write!(code, "_ => {fallback} }}");
                Ok(code)
            };
        };
        let mut code = format!("match {scrutinee} {{ ");
        for (lbls, out) in branches {
            let pats: Vec<String> = lbls
                .iter()
                .map(|l| match l {
                    Fv::String(st) => format!("Some({})", rust_str(st)),
                    _ => unreachable!(),
                })
                .collect();
            let out_code = lower(out, target)?;
            let _ = write!(code, "{} => {out_code}, ", pats.join(" | "));
        }
        let _ = write!(code, "_ => {fallback} }}");
        return Ok(code);
    }

    if is_all_int {
        let scrutinee = if let Some(key) = unwrap_get_key(input) {
            format!("rt::prop_num(cx, {}).and_then(|n| (n.fract() == 0.0).then_some(n as i64))", rust_str(key))
        } else {
            let n = lower(input, TargetTy::Num)?;
            format!("({n}).ok().and_then(|n| (n.fract() == 0.0).then_some(n as i64))")
        };
        let mut code = format!("match {scrutinee} {{ ");
        for (lbls, out) in branches {
            let pats: Vec<String> = lbls
                .iter()
                .map(|l| format!("Some({}_i64)", as_num(l).unwrap_or(0.0) as i64))
                .collect();
            let out_code = lower(out, target)?;
            let _ = write!(code, "{} => {out_code}, ", pats.join(" | "));
        }
        let _ = write!(code, "_ => {fallback} }}");
        return Ok(code);
    }

    Err("match with mixed/non-string/non-int labels".to_owned())
}

fn lower_step(items: &[Fv], target: TargetTy) -> Result<String, String> {
    let input = lower(&items[1], TargetTy::Num)?;
    let default_out = lower(&items[2], target)?;
    let mut code = format!("{{ let __in = ({input})?; ");
    let mut i = 3;
    let mut stops: Vec<(f64, String)> = Vec::new();
    while i + 1 < items.len() {
        let k = as_num(&items[i]).ok_or("step stop key not number")?;
        let out = lower(&items[i + 1], target)?;
        stops.push((k, out));
        i += 2;
    }
    let _ = write!(code, "if __in < {} {{ {default_out} }}", rust_f64(stops[0].0));
    for idx in 0..stops.len() {
        if idx + 1 < stops.len() {
            let _ = write!(code, " else if __in < {} {{ {} }}", rust_f64(stops[idx + 1].0), stops[idx].1);
        } else {
            let _ = write!(code, " else {{ {} }}", stops[idx].1);
        }
    }
    code.push_str(" }");
    Ok(code)
}

fn lower_interpolate(items: &[Fv], target: TargetTy) -> Result<String, String> {
    // items[1] is `["linear"]` or `["exponential", base]`.
    let Fv::Array(interp_spec) = &items[1] else {
        return Err("interpolate spec not array".to_owned());
    };
    let Fv::String(kind) = interp_spec.first().ok_or("empty interp spec")? else {
        return Err("interp kind not string".to_owned());
    };
    let base = match kind.as_str() {
        "linear" => 1.0_f64,
        "exponential" => as_num(interp_spec.get(1).ok_or("missing base")?).ok_or("bad base")?,
        other => return Err(format!("unsupported interpolator: {other}")),
    };
    let input = lower(&items[2], TargetTy::Num)?;

    let mut stops: Vec<(f64, &Fv)> = Vec::new();
    let mut i = 3;
    while i + 1 < items.len() {
        let k = as_num(&items[i]).ok_or("interp stop not number")?;
        stops.push((k, &items[i + 1]));
        i += 2;
    }

    // Fast path 1: all outputs are constant numbers -> `rt::interp_num(in, base, &[(k, v), ...])`!
    if matches!(target, TargetTy::Num | TargetTy::Val) && stops.iter().all(|(_, o)| as_num(o).is_some()) {
        let pairs: Vec<String> = stops
            .iter()
            .map(|(k, o)| format!("({}, {})", rust_f64(*k), rust_f64(as_num(o).unwrap_or(0.0))))
            .collect();
        let call = format!("Ok(rt::interp_num(({input})?, {}, &[{}]))", rust_f64(base), pairs.join(", "));
        return wrap_from_num(&call, target);
    }

    // Fast path 2: all outputs are constant colors -> `rt::interp_color(in, base, &[(k, Color::rgba(...)), ...])`!
    if matches!(target, TargetTy::Color | TargetTy::Val) && stops.iter().all(|(_, o)| parse_const_color(o).is_some()) {
        let pairs: Vec<String> = stops
            .iter()
            .map(|(k, o)| {
                let [r, g, b, a] = parse_const_color(o).unwrap_or([0.0; 4]);
                format!(
                    "({}, Color::rgba({}, {}, {}, {}))",
                    rust_f64(*k),
                    rust_f32(r),
                    rust_f32(g),
                    rust_f32(b),
                    rust_f32(a)
                )
            })
            .collect();
        let call = format!("Ok(rt::interp_color(({input})?, {}, &[{}]))", rust_f64(base), pairs.join(", "));
        return wrap_from_color(&call, target);
    }

    // General path: dynamic outputs (e.g., composite zoom+feature `fill-extrusion-height`)!
    if matches!(target, TargetTy::Num | TargetTy::Val) {
        let mut lowered = Vec::with_capacity(stops.len());
        for (k, o) in &stops {
            lowered.push((*k, lower(o, TargetTy::Num)?));
        }
        let mut code = format!("{{ let __in = ({input})?; ");
        let _ = write!(code, "if __in <= {} {{ {} }}", rust_f64(lowered[0].0), lowered[0].1);
        for idx in 0..lowered.len() - 1 {
            let (k0, ref e0) = lowered[idx];
            let (k1, ref e1) = lowered[idx + 1];
            let _ = write!(
                code,
                " else if __in < {} {{ let __v0 = ({e0})?; let __v1 = ({e1})?; let __t = mln_style::expression::compiled::rt::interp_num(__in, {}, &[({}, 0.0), ({}, 1.0)]); Ok(__v0 + (__v1 - __v0) * __t) }}",
                rust_f64(k1),
                rust_f64(base),
                rust_f64(k0),
                rust_f64(k1),
            );
        }
        let last_e = &lowered[lowered.len() - 1].1;
        let _ = write!(code, " else {{ {last_e} }} }}");
        return wrap_from_num(&code, target);
    }

    Err(format!("unsupported interpolate for target {target:?}"))
}

fn lower_math(op: &str, args: &[Fv], target: TargetTy) -> Result<String, String> {
    let mut lowered = Vec::with_capacity(args.len());
    for a in args {
        lowered.push(format!("({})?", lower(a, TargetTy::Num)?));
    }
    let expr = match (op, lowered.len()) {
        ("+", _) => lowered.join(" + "),
        ("*", _) => lowered.join(" * "),
        ("-", 1) => format!("-({})", lowered[0]),
        ("-", 2) => format!("({}) - ({})", lowered[0], lowered[1]),
        ("/", 2) => format!("({}) / ({})", lowered[0], lowered[1]),
        ("%", 2) => format!("({}) % ({})", lowered[0], lowered[1]),
        ("^", 2) => format!("({}).powf({})", lowered[0], lowered[1]),
        ("min", _) if !lowered.is_empty() => {
            lowered.into_iter().reduce(|a, b| format!("({a}).min({b})")).unwrap_or_default()
        }
        ("max", _) if !lowered.is_empty() => {
            lowered.into_iter().reduce(|a, b| format!("({a}).max({b})")).unwrap_or_default()
        }
        _ => return Err(format!("unsupported math {op}/{}", lowered.len())),
    };
    wrap_from_num(&format!("Ok({expr})"), target)
}

fn lower_format(args: &[Fv], target: TargetTy) -> Result<String, String> {
    if target != TargetTy::Val {
        return Err(format!("format for non-Val target {target:?}"));
    }
    let mut code = String::from("{ let mut __secs: Vec<FormattedSection> = Vec::new(); ");
    let mut i = 0;
    while i < args.len() {
        let content = &args[i];
        i += 1;
        let opts = if i < args.len()
            && let Fv::Object(obj) = &args[i]
        {
            i += 1;
            Some(obj)
        } else {
            None
        };

        let valign_code = if let Some(va) = opts.and_then(|o| o.get("vertical-align")) {
            let va_str = lower(va, TargetTy::Str)?;
            format!("({va_str})?.parse().ok()")
        } else {
            "None".to_owned()
        };

        let font_scale_code = if let Some(fs) = opts.and_then(|o| o.get("font-scale")) {
            let e = lower(fs, TargetTy::Num)?;
            format!("Some(({e})?)")
        } else {
            "None".to_owned()
        };
        let text_font_code = if let Some(tf) = opts.and_then(|o| o.get("text-font")) {
            let e = lower(tf, TargetTy::Val)?;
            format!(
                "Some(mln_style::expression::from_expression_value::<Vec<String>>(&({e})?).ok_or_else(|| rt::eval_err(\"bad text-font\"))?)"
            )
        } else {
            "None".to_owned()
        };
        let text_color_code = if let Some(tc) = opts.and_then(|o| o.get("text-color")) {
            let e = lower(tc, TargetTy::Color)?;
            format!("Some(({e})?)")
        } else {
            "None".to_owned()
        };
        if opts.and_then(|o| o.get("org.maplibre.mlnrs:text-override-colors")).is_some() {
            return Err("format text-override-colors unsupported".to_owned());
        }

        if let Fv::String(lit) = content {
            let _ = write!(
                code,
                "__secs.push(FormattedSection {{ vertical_align: {valign_code}, ..FormattedSection::new({}.to_owned(), {font_scale_code}, {text_font_code}, {text_color_code}) }}); ",
                rust_str(lit),
            );
        } else {
            let val_code = lower(content, TargetTy::Val)?;
            let _ = write!(
                code,
                "match ({val_code})? {{ \
                   Value::Image(__img) => {{ if !__img.id().is_empty() {{ __secs.push(FormattedSection {{ vertical_align: {valign_code}, ..FormattedSection::from_image(__img) }}); }} }} \
                   __v => {{ let __text = match __v {{ Value::String(__s) => __s, __o => rt::to_string_val(&__o) }}; __secs.push(FormattedSection {{ vertical_align: {valign_code}, ..FormattedSection::new(__text, {font_scale_code}, {text_font_code}, {text_color_code}) }}); }} \
                 }} "
            );
        }
    }
    code.push_str("Ok(Value::Formatted(Formatted::new(__secs))) }");
    Ok(code)
}

fn lower_in(needle: &Fv, haystack: &Fv, target: TargetTy) -> Result<String, String> {
    // Fast path: `["in", ["get", key], ["literal", ["a", "b", ...]]]`
    if let Some(key) = unwrap_get_key(needle)
        && let Fv::Array(h) = haystack
        && h.len() == 2
        && matches!(h.first(), Some(Fv::String(op)) if op == "literal")
        && let Fv::Array(elems) = &h[1]
        && elems.iter().all(|e| matches!(e, Fv::String(_)))
    {
        let pats: Vec<String> = elems
            .iter()
            .map(|e| match e {
                Fv::String(s) => format!("Some({})", rust_str(s)),
                _ => unreachable!(),
            })
            .collect();
        let body = if pats.is_empty() {
            "Ok(false)".to_owned()
        } else {
            format!("Ok(matches!(rt::prop_str(cx, {}), {}))", rust_str(key), pats.join(" | "))
        };
        return wrap_from_bool(&body, target);
    }
    let n = lower(needle, TargetTy::Val)?;
    let h = lower(haystack, TargetTy::Val)?;
    let body = format!(
        "{{ let __n = ({n})?; match ({h})? {{ \
           Value::Array(__arr) => Ok(__arr.iter().any(|__x| rt::eq_val(__x, &__n))), \
           Value::String(__s) => match __n {{ Value::String(__sub) => Ok(__s.contains(__sub.as_str())), _ => Ok(false) }}, \
           _ => Err(rt::eval_err(\"in expects array or string\")), \
         }} }}"
    );
    wrap_from_bool(&body, target)
}

fn lower_length(arg: &Fv, target: TargetTy) -> Result<String, String> {
    let v = lower(arg, TargetTy::Val)?;
    let body = format!(
        "match ({v})? {{ \
           Value::String(__s) => Ok(__s.chars().count() as f64), \
           Value::Array(__a) => Ok(__a.len() as f64), \
           Value::NumberArray(__a) => Ok(__a.len() as f64), \
           Value::ColorArray(__a) => Ok(__a.len() as f64), \
           _ => Err(rt::eval_err(\"length expects string or array\")), \
         }}"
    );
    wrap_from_num(&body, target)
}

fn rust_target_ty(t: TargetTy) -> &'static str {
    match t {
        TargetTy::Bool => "bool",
        TargetTy::Num => "f64",
        TargetTy::Str => "Cow<'static, str>",
        TargetTy::Color => "Color",
        TargetTy::Val => "Value",
    }
}

fn wrap_from_bool(expr: &str, target: TargetTy) -> Result<String, String> {
    match target {
        TargetTy::Bool => Ok(expr.to_owned()),
        TargetTy::Val => Ok(format!("({expr}).map(Value::Bool)")),
        _ => Err(format!("cannot convert bool to {target:?}")),
    }
}

fn wrap_from_num(expr: &str, target: TargetTy) -> Result<String, String> {
    match target {
        TargetTy::Num => Ok(expr.to_owned()),
        TargetTy::Val => Ok(format!("({expr}).map(Value::Number)")),
        _ => Err(format!("cannot convert num to {target:?}")),
    }
}

fn wrap_from_str(expr: &str, target: TargetTy) -> Result<String, String> {
    match target {
        TargetTy::Str => Ok(expr.to_owned()),
        TargetTy::Val => Ok(format!("({expr}).map(|s| Value::String(s.into_owned()))")),
        _ => Err(format!("cannot convert str to {target:?}")),
    }
}

fn wrap_from_color(expr: &str, target: TargetTy) -> Result<String, String> {
    match target {
        TargetTy::Color => Ok(expr.to_owned()),
        TargetTy::Val => Ok(format!("({expr}).map(Value::Color)")),
        _ => Err(format!("cannot convert color to {target:?}")),
    }
}

fn wrap_from_val(expr: &str, target: TargetTy) -> Result<String, String> {
    match target {
        TargetTy::Val => Ok(expr.to_owned()),
        TargetTy::Bool => Ok(format!(
            "match ({expr})? {{ Value::Bool(b) => Ok(b), _ => Err(rt::eval_err(\"expected bool\")) }}"
        )),
        TargetTy::Num => Ok(format!(
            "match ({expr})? {{ Value::Number(n) => Ok(n), _ => Err(rt::eval_err(\"expected number\")) }}"
        )),
        TargetTy::Str => Ok(format!(
            "match ({expr})? {{ Value::String(s) => Ok(Cow::<str>::Owned(s)), _ => Err(rt::eval_err(\"expected string\")) }}"
        )),
        TargetTy::Color => Ok(format!(
            "match ({expr})? {{ Value::Color(c) => Ok(c), _ => Err(rt::eval_err(\"expected color\")) }}"
        )),
    }
}

fn convert_target(expr: &str, from: TargetTy, to: TargetTy) -> Result<String, String> {
    if from == to {
        return Ok(expr.to_owned());
    }
    match from {
        TargetTy::Bool => wrap_from_bool(expr, to),
        TargetTy::Num => wrap_from_num(expr, to),
        TargetTy::Str => wrap_from_str(expr, to),
        TargetTy::Color => wrap_from_color(expr, to),
        TargetTy::Val => wrap_from_val(expr, to),
    }
}

fn emit_zoom_curve(expr: &Expr) -> String {
    match extract_zoom_curve(expr) {
        ZoomCurveInfo::None => "CompiledZoomCurve::None".to_owned(),
        ZoomCurveInfo::Step(s) => {
            let stops: Vec<String> = s.into_iter().map(rust_f64).collect();
            format!("CompiledZoomCurve::Step(&[{}])", stops.join(", "))
        }
        ZoomCurveInfo::Exponential { base, stops } => {
            let s: Vec<String> = stops.into_iter().map(rust_f64).collect();
            format!("CompiledZoomCurve::Exponential {{ base: {}, stops: &[{}] }}", rust_f64(base), s.join(", "))
        }
        ZoomCurveInfo::CubicBezier { control: [x1, y1, x2, y2], stops } => {
            let s: Vec<String> = stops.into_iter().map(rust_f64).collect();
            format!(
                "CompiledZoomCurve::CubicBezier {{ control: [{}, {}, {}, {}], stops: &[{}] }}",
                rust_f64(x1),
                rust_f64(y1),
                rust_f64(x2),
                rust_f64(y2),
                s.join(", ")
            )
        }
    }
}

/// Compiles every top-level [`Expr`] in `style` to native Rust functions and
/// emits both `compiled_exprs.rs` and the rewritten `style.mlnwire` bytes.
pub fn compile_style_expressions(style: &Style) -> Result<AotBundle, String> {
    let collected = collect_expressions_during(|| {
        let _ = style.to_wire();
    });

    // Deduplicate structurally identical expressions (by serialized JSON + Type)
    // so repeated filters/curves emit only ONE Rust function!
    let mut key_to_id: BTreeMap<(String, String), CompiledId> = BTreeMap::new();
    let mut ptr_to_id: HashMap<usize, CompiledId> = HashMap::default();
    let mut compiled_fns = String::new();
    let mut table_entries = String::new();
    let mut fallback_ops = Vec::new();
    let mut next_id = 0u32;

    let mut seen_ptrs = std::collections::HashSet::new();
    let mut total_unique = 0usize;

    for (ptr, expr) in collected {
        if !seen_ptrs.insert(ptr) {
            continue;
        }
        total_unique += 1;

        let serialized = expr.serialize();
        let ty = expr.ty();
        let dedup_key = (format!("{serialized:?}"), format!("{ty:?}"));
        if let Some(&existing) = key_to_id.get(&dedup_key) {
            ptr_to_id.insert(ptr, existing);
            continue;
        }

        let target = target_of(&ty);
        let lowered = match lower(&serialized, target) {
            Ok(code) => code,
            Err(reason) => {
                fallback_ops.push(format!("{reason} (op={})", expr.operator()));
                continue;
            }
        };

        let id = next_id;
        next_id += 1;
        key_to_id.insert(dedup_key, CompiledId(id));
        ptr_to_id.insert(ptr, CompiledId(id));

        // Emit typed fn + value wrapper fn.
        match target {
            TargetTy::Bool => {
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_bool(cx: &EvaluationContext<'_>) -> EvalResult<bool> {{ {lowered} }}"
                );
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_val(cx: &EvaluationContext<'_>) -> EvaluationResult {{ e{id}_bool(cx).map(Value::Bool) }}"
                );
            }
            TargetTy::Num => {
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_num(cx: &EvaluationContext<'_>) -> EvalResult<f64> {{ {lowered} }}"
                );
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_val(cx: &EvaluationContext<'_>) -> EvaluationResult {{ e{id}_num(cx).map(Value::Number) }}"
                );
            }
            TargetTy::Str => {
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_str(cx: &EvaluationContext<'_>) -> EvalResult<Cow<'static, str>> {{ {lowered} }}"
                );
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_val(cx: &EvaluationContext<'_>) -> EvaluationResult {{ e{id}_str(cx).map(|s| Value::String(s.into_owned())) }}"
                );
            }
            TargetTy::Color => {
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_color(cx: &EvaluationContext<'_>) -> EvalResult<Color> {{ {lowered} }}"
                );
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_val(cx: &EvaluationContext<'_>) -> EvaluationResult {{ e{id}_color(cx).map(Value::Color) }}"
                );
            }
            TargetTy::Val => {
                let body = match ty {
                    Type::Image => format!("({lowered}).map(rt::to_image_val)"),
                    Type::Formatted => format!("({lowered}).map(rt::to_formatted_val)"),
                    _ => lowered,
                };
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_val(cx: &EvaluationContext<'_>) -> EvaluationResult {{ {body} }}"
                );
            }
        }

        // Static metadata: property_keys, zoom_curve, possible_outputs, global_state_refs, host_function_refs.
        let prop_keys_code = match feature_property_keys(&expr) {
            Some(ks) => {
                let lits: Vec<String> = ks.iter().map(|s| rust_str(s)).collect();
                format!("Some(&[{}])", lits.join(", "))
            }
            None => "None".to_owned(),
        };
        let zoom_curve_code = emit_zoom_curve(&expr);

        let mut gs_refs = mln_style::collections::VecSet::new();
        collect_global_state_refs(&expr, &mut gs_refs);
        let gs_code: Vec<String> = gs_refs.iter().map(|s| rust_str(s)).collect();

        let mut hf_refs = mln_style::collections::VecSet::new();
        collect_host_function_refs(&expr, &mut hf_refs);
        let hf_code: Vec<String> = hf_refs.iter().map(|s| rust_str(s)).collect();

        // Emit static `possible_outputs` fn when all outputs are statically known (critical for `text-font` font_stacks!).
        let possible = expr.possible_outputs();
        let possible_fn_code = if !possible.is_empty() && possible.iter().all(Option::is_some) {
            let mut items = Vec::with_capacity(possible.len());
            let mut ok = true;
            for item in &possible {
                if let Some(val) = item {
                    match emit_value_literal(val) {
                        Ok(s) => items.push(format!("Some({s})")),
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                }
            }
            if ok {
                let _ = writeln!(
                    compiled_fns,
                    "fn e{id}_outs() -> Vec<Option<Value>> {{ vec![{}] }}",
                    items.join(", ")
                );
                format!("Some(e{id}_outs)")
            } else {
                "None".to_owned()
            }
        } else {
            "None".to_owned()
        };

        let _ = writeln!(compiled_fns, "fn e{id}_ty() -> Type {{ {} }}", emit_type_expr(&ty));

        let eval_bool = if target == TargetTy::Bool { format!("Some(e{id}_bool)") } else { "None".to_owned() };
        let eval_num = if target == TargetTy::Num { format!("Some(e{id}_num)") } else { "None".to_owned() };
        let eval_str = if target == TargetTy::Str { format!("Some(e{id}_str)") } else { "None".to_owned() };
        let eval_color = if target == TargetTy::Color { format!("Some(e{id}_color)") } else { "None".to_owned() };

        let _ = writeln!(
            table_entries,
            "    CompiledExpr {{ id: {id}, ty: e{id}_ty, deps: Dependency({}), eval_value: e{id}_val, eval_bool: {eval_bool}, eval_num: {eval_num}, eval_str: {eval_str}, eval_color: {eval_color}, property_keys: {prop_keys_code}, zoom_curve: {zoom_curve_code}, possible_outputs: {possible_fn_code}, global_state_refs: &[{}], host_function_refs: &[{}] }},",
            expr.dependencies().0,
            gs_code.join(", "),
            hf_code.join(", "),
        );
    }

    let compiled_count = ptr_to_id.len();
    let wire_bytes = with_write_rewriter(ptr_to_id, || style.to_wire())
        .map_err(|e| format!("failed to write compiled wire style: {e}"))?;

    let mut rust_source = String::new();
    rust_source.push_str(
        "// Generated by mln-stylec. Do not edit by hand.\n\
         #![allow(unused_imports, unused_variables, clippy::all, clippy::pedantic)]\n\n\
         use std::borrow::Cow;\n\
         use mln_style::color::Color;\n\
         use mln_style::expression::compiled::{CompiledExpr, CompiledZoomCurve, rt};\n\
         use mln_style::expression::{Dependency, EvalResult, EvaluationContext, EvaluationResult, Formatted, FormattedSection, Type, Value};\n\n",
    );
    rust_source.push_str(&compiled_fns);
    rust_source.push_str("\npub static COMPILED_EXPRS: &[CompiledExpr] = &[\n");
    rust_source.push_str(&table_entries);
    rust_source.push_str("];\n");

    Ok(AotBundle { rust_source, wire_bytes, total_unique, compiled_count, fallback_ops })
}
