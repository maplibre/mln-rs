use crate::conversion::Convertible;
use crate::expression::forms::length::char_byte_offset;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::value::{Value, to_string};
use crate::expression::{EvalResult, EvaluationContext, EvaluationError, Expr, Node};

/// `["index-of", keyword, input, from_index?]`.
#[derive(Clone, PartialEq)]
pub(crate) struct IndexOf {
    keyword: Expr,
    input: Expr,
    from_index: Option<Expr>,
}

impl IndexOf {
    fn evaluate_for_array_input(array: &[Value], keyword_value: &Value, from_index_value: usize) -> f64 {
        for (index, value) in array.iter().enumerate().skip(from_index_value) {
            if *value == *keyword_value {
                return index as f64;
            }
        }
        -1.0
    }

    fn evaluate_for_string_input(string: &str, keyword_value: &Value, from_index_value: usize) -> f64 {
        let owned;
        let keyword_str = match keyword_value {
            Value::String(s) => s.as_str(),
            Value::Null => "null",
            _ => {
                owned = to_string(keyword_value);
                owned.as_str()
            }
        };
        let from_index_byte_offset = char_byte_offset(string, from_index_value);
        let Some(byte_index) = string[from_index_byte_offset..].find(keyword_str).map(|i| i + from_index_byte_offset)
        else {
            return -1.0;
        };
        let prefix = &string[..byte_index];
        let index = prefix.chars().count();
        index as f64
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        debug_assert!(value.is_array());

        let length = value.array_length();
        if length != 3 && length != 4 {
            ctx.error_expected_args("2 or 3 arguments", length - 1);
            return None;
        }

        let keyword = ctx.parse(&value.array_member(1), 1, None, None);
        let input = ctx.parse(&value.array_member(2), 2, None, None);
        let (Some(keyword), Some(input)) = (keyword, input) else {
            return None;
        };

        let keyword_type = keyword.ty();
        if !matches!(keyword_type, Type::Boolean | Type::String | Type::Number | Type::Null | Type::Value) {
            ctx.error_expected_arg_type("first", "boolean, string, number or null", &keyword_type, false);
            return None;
        }

        let from_index =
            if length == 4 { Some(ctx.parse(&value.array_member(3), 3, Some(Type::Number), None)?) } else { None };

        Some(Expr::new(Node::IndexOf(Box::new(IndexOf { keyword, input, from_index }))))
    }

    pub(crate) fn eval_num(&self, params: &EvaluationContext<'_>) -> EvalResult<f64> {
        let evaluated_keyword = self.keyword.evaluate_ref(params);
        let evaluated_input = self.input.evaluate_ref(params);
        let evaluated_keyword = evaluated_keyword?;
        let evaluated_input = evaluated_input?;

        if !matches!(*evaluated_keyword, Value::Number(_) | Value::String(_) | Value::Bool(_) | Value::Null) {
            return Err(EvaluationError::expected_arg_type_of(
                "first",
                "boolean, string, number or null",
                &evaluated_keyword,
            ));
        }

        let from_index = match &self.from_index {
            Some(from_index) => from_index.eval_num(params)?.trunc(),
            None => 0.0,
        };

        // A NaN start index is 0. A negative one is 0 for a string, and counts
        // back from the end of an array.
        match &*evaluated_input {
            Value::String(s) => {
                Ok(Self::evaluate_for_string_input(s, &evaluated_keyword, from_index.max(0.0) as usize))
            }
            Value::Array(v) => {
                let from_index = if from_index < 0.0 { v.len() as f64 + from_index } else { from_index };
                Ok(Self::evaluate_for_array_input(v, &evaluated_keyword, from_index.max(0.0) as usize))
            }
            _ => Err(EvaluationError::expected_arg_type_of("second", "array or string", &evaluated_input)),
        }
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(&self.keyword);
        visit(&self.input);
        if let Some(from_index) = &self.from_index {
            visit(from_index);
        }
    }
}
