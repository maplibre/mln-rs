use crate::conversion::Convertible;
use crate::expression::forms::literal::Literal;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::{self, Type};
use crate::expression::value::Value;
use crate::expression::{EvaluationContext, EvaluationResult, Expr, Node};

/// `["semiliteral", [...]]`: an array whose elements are expressions.
#[derive(Clone, PartialEq)]
pub(crate) struct Semiliteral {
    elements: Box<[Expr]>,
}

impl Semiliteral {
    pub(crate) fn elements(&self) -> &[Expr] {
        &self.elements
    }

    /// An array of the elements' count, of their type when they share one.
    pub(crate) fn ty(&self) -> Type {
        let item_type = self.elements.first().map_or(Type::Value, Expr::ty);
        let homogeneous = self.elements.iter().all(|element| element.ty() == item_type);
        type_::Array::with_n(if homogeneous { item_type } else { Type::Value }, Some(self.elements.len())).into()
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        if value.array_length() != 2 {
            ctx.error(crate::error::diag!(
                "invalid argument count",
                "'semiliteral' expression requires exactly one argument, but found {} instead.",
                value.array_length() - 1
            ));
            return None;
        }

        let array = value.array_member(1);
        if !array.is_array() {
            return Literal::parse(value, ctx);
        }

        let elements = ctx.parse_args(&array, 0, &Type::Value)?;
        Some(Expr::new(Node::Semiliteral(Semiliteral { elements: elements.into() })))
    }

    pub(crate) fn evaluate(&self, ctx: &EvaluationContext<'_>) -> EvaluationResult {
        let mut values = Vec::with_capacity(self.elements.len());
        for element in &self.elements {
            values.push(element.evaluate(ctx)?);
        }
        Ok(Value::Array(values))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expression::{Functions, evaluate_feature};
    use crate::feature::Feature;

    /// Elements that are neither expressions nor literals, and elements that
    /// don't make the type or the top-level zoom a property needs.
    #[test]
    fn invalid_elements_are_parse_errors() {
        for json in [r#"["semiliteral", [[1, 2]]]"#, r#"["semiliteral", [{}]]"#] {
            let document: serde_json::Value = serde_json::from_str(json).unwrap();
            let mut ctx = ParsingContext::new(&Functions::with_builtins());
            assert!(ctx.parse_expression(&Convertible::from(&document), None).is_none(), "{json}");
            assert!(ctx.has_errors(), "{json}");
        }
        for json in [r#"["semiliteral", [1]]"#, r#"["semiliteral", [["zoom"], 1]]"#] {
            let document: serde_json::Value = serde_json::from_str(json).unwrap();
            let mut ctx = ParsingContext::with_expected(&Functions::with_builtins(), Type::array_n(Type::Number, 2));
            assert!(ctx.parse_layer_property_expression(&Convertible::from(&document)).is_none(), "{json}");
        }
    }

    #[test]
    fn evaluation_fails_with_the_first_failing_element() {
        let document = serde_json::json!(["semiliteral", [["number", ["get", "x"]], ["error", "second"]]]);
        let expression = ParsingContext::new(&Functions::with_builtins())
            .parse_expression(&Convertible::from(&document), None)
            .unwrap();
        let error = evaluate_feature(&expression, Some(0.0), &Feature::<f64>::default(), None).unwrap_err();
        assert!(error.message().contains("number") && !error.message().contains("second"), "{}", error.message());
    }
}
