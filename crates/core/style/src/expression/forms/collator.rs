use crate::conversion::Convertible;
use crate::expression::locale::collator::Collator;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::value::Value;
use crate::expression::{EvaluationContext, EvaluationError, EvaluationResult, Expr, Node};
use crate::feature::Value as FeatureValue;
use crate::once::OnceCell;

/// `["collator", options]`. Collators count as feature-dependent, so the
/// parser never folds one into a literal; one whose options are literals is
/// made on its first evaluation and kept.
#[derive(Clone)]
pub(crate) struct CollatorExpression {
    case_sensitive: Expr,
    diacritic_sensitive: Expr,
    locale: Option<Expr>,
    /// The collator of literal options, once made.
    constant: Option<OnceCell<EvaluationResult>>,
}

impl PartialEq for CollatorExpression {
    fn eq(&self, other: &Self) -> bool {
        self.case_sensitive == other.case_sensitive
            && self.diacritic_sensitive == other.diacritic_sensitive
            && self.locale == other.locale
    }
}

impl CollatorExpression {
    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        if value.array_length() != 2 {
            ctx.error_str("Expected one argument.");
            return None;
        }

        let options = value.array_member(1);
        if !options.is_object() {
            ctx.error_str("Collator options argument must be an object.");
            return None;
        }

        let case_sensitive = match options.object_member("case-sensitive") {
            Some(option) => ctx.parse(&option, 1, Some(Type::Boolean), None)?,
            None => Expr::literal(Value::Bool(false)),
        };

        let diacritic_sensitive = match options.object_member("diacritic-sensitive") {
            Some(option) => ctx.parse(&option, 1, Some(Type::Boolean), None)?,
            None => Expr::literal(Value::Bool(false)),
        };

        let mut locale = None;
        if let Some(option) = options.object_member("locale") {
            locale = Some(ctx.parse(&option, 1, Some(Type::String), None)?);
        }

        let constant = case_sensitive.literal_value().is_some()
            && diacritic_sensitive.literal_value().is_some()
            && locale.as_ref().is_none_or(|locale| locale.literal_value().is_some());
        Some(Expr::new(Node::Collator(Box::new(CollatorExpression {
            case_sensitive,
            diacritic_sensitive,
            locale,
            constant: constant.then(OnceCell::new),
        }))))
    }

    pub(crate) fn evaluate(&self, params: &EvaluationContext<'_>) -> EvaluationResult {
        match &self.constant {
            Some(constant) => constant.get_or_init(|| self.make(params)).clone(),
            None => self.make(params),
        }
    }

    fn make(&self, params: &EvaluationContext<'_>) -> EvaluationResult {
        let case_sensitive = self.case_sensitive.eval_bool(params)?;
        let diacritic_sensitive = self.diacritic_sensitive.eval_bool(params)?;
        let locale = match &self.locale {
            Some(locale) => Some(locale.eval_str(params)?),
            None => None,
        };
        Collator::new(case_sensitive, diacritic_sensitive, locale.as_deref())
            .map(Value::Collator)
            .map_err(EvaluationError::new)
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(&self.case_sensitive);
        visit(&self.diacritic_sensitive);
        if let Some(locale) = &self.locale {
            visit(locale);
        }
    }

    pub(crate) fn serialize_args(&self, serialized: &mut Vec<FeatureValue>) {
        serialized.push(crate::expression::node::serialize_options(&[
            ("case-sensitive", Some(&self.case_sensitive)),
            ("diacritic-sensitive", Some(&self.diacritic_sensitive)),
            ("locale", self.locale.as_ref()),
        ]));
    }
}
