//! `["all", ...]` and `["any", ...]`, which [`Expr::eval_bool`] evaluates
//! with short-circuiting.

use crate::conversion::Convertible;
use crate::expression::Expr;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;

pub(crate) fn parse_all(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
    Some(Expr::all(ctx.parse_args(value, 1, &Type::Boolean)?))
}

pub(crate) fn parse_any(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
    Some(Expr::any(ctx.parse_args(value, 1, &Type::Boolean)?))
}
