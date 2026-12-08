use crate::color::Color;
use crate::conversion::Convertible;
use crate::expression::formatted::{
    FontStack, Formatted, FormattedSection, K_FORMATTED_SECTION_FONT_SCALE, K_FORMATTED_SECTION_TEXT_COLOR,
    K_FORMATTED_SECTION_TEXT_FONT, K_FORMATTED_SECTION_VERTICAL_ALIGN,
};
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::value::{Value, from_expression_value, to_string};
use crate::expression::{EvaluationContext, EvaluationError, EvaluationResult, Expr, Node};
use crate::feature::Value as FeatureValue;
use crate::types::VerticalAlign;

/// A section of a `format` expression: its content and options.
#[derive(Clone, PartialEq)]
pub struct FormatExpressionSection {
    /// Content can be expression that evaluates to String or Image.
    pub(crate) content: Expr,

    // Text related section options.
    pub(crate) font_scale: Option<Expr>,
    pub(crate) text_font: Option<Expr>,
    pub text_color: Option<Expr>,

    /// A string expression, for text and image sections.
    pub(crate) vertical_align: Option<Expr>,
}

impl FormatExpressionSection {
    #[must_use]
    pub fn new(content: Expr) -> Self {
        FormatExpressionSection { content, font_scale: None, text_font: None, text_color: None, vertical_align: None }
    }

    pub fn set_text_section_options(
        &mut self,
        font_scale: Option<Expr>,
        text_font: Option<Expr>,
        text_color: Option<Expr>,
    ) {
        if let Some(font_scale) = font_scale {
            self.font_scale = Some(font_scale);
        }
        if let Some(text_font) = text_font {
            self.text_font = Some(text_font);
        }
        if let Some(text_color) = text_color {
            self.text_color = Some(text_color);
        }
    }
}

/// Evaluates a section's `vertical-align` option. A name that isn't one of
/// the options aligns to the bottom, as when the option is missing.
fn evaluate_vertical_align(
    vertical_align: Option<&Expr>,
    params: &EvaluationContext<'_>,
) -> Result<Option<VerticalAlign>, EvaluationError> {
    let Some(vertical_align) = vertical_align else {
        return Ok(None);
    };
    #[cfg(not(target_arch = "wasm32"))]
    if vertical_align.has_type(&Type::String) {
        return Ok(vertical_align.eval_str(params)?.parse().ok());
    }
    Ok(match vertical_align.evaluate_ref(params)?.as_str() {
        Some(name) => name.parse().ok(),
        None => None,
    })
}

/// `["format", content, options, ...]`.
#[derive(Clone, PartialEq)]
pub struct FormatExpression {
    sections: Vec<FormatExpressionSection>,
}

impl FormatExpression {
    #[must_use]
    pub fn new_expr(sections: Vec<FormatExpressionSection>) -> Expr {
        Expr::new(Node::Format(Box::new(FormatExpression { sections })))
    }

    #[must_use]
    pub fn sections(&self) -> &[FormatExpressionSection] {
        &self.sections
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        let args_length = value.array_length();
        if args_length < 2 {
            ctx.error_str(crate::error::diag_str!("invalid format", "Expected at least one argument."));
            return None;
        }

        if value.array_member(1).is_object() {
            ctx.error_str(crate::error::diag_str!(
                "invalid format",
                "First argument must be an image or text section."
            ));
            return None;
        }

        let mut sections: Vec<FormatExpressionSection> = Vec::new();
        let mut next_token_may_be_object = false;
        for i in 1..args_length {
            let arg = value.array_member(i);

            if next_token_may_be_object && arg.is_object() {
                next_token_may_be_object = false;

                let mut font_scale = None;
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_FONT_SCALE) {
                    font_scale = Some(ctx.parse(&option, 1, Some(Type::Number), None)?);
                }

                let mut text_font = None;
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_TEXT_FONT) {
                    text_font = Some(ctx.parse(&option, 1, Some(Type::array(Type::String)), None)?);
                }

                let mut text_color = None;
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_TEXT_COLOR) {
                    text_color = Some(ctx.parse(&option, 1, Some(Type::Color), None)?);
                }

                let mut vertical_align = None;
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_VERTICAL_ALIGN) {
                    if let Some(name) = option.to_string()
                        && name.parse::<VerticalAlign>().is_err()
                    {
                        ctx.error(crate::error::diag!(
                            "invalid format",
                            "'vertical-align' must be one of: 'bottom', 'center', 'top' but found '{name}' instead."
                        ));
                        return None;
                    }
                    vertical_align = Some(ctx.parse(&option, 1, Some(Type::String), None)?);
                }

                let Some(section) = sections.last_mut() else {
                    ctx.error_str(crate::error::diag_str!(
                        "invalid format",
                        "First argument must be an image or text section."
                    ));
                    return None;
                };
                section.set_text_section_options(font_scale, text_font, text_color);
                section.vertical_align = vertical_align;
            } else {
                let Some(parsed_arg) = ctx.parse(&arg, 1, Some(Type::Value), None) else {
                    ctx.error_str(crate::error::diag_str!("invalid format", "Cannot parse formatted section."));
                    return None;
                };

                next_token_may_be_object = true;
                sections.push(FormatExpressionSection::new(parsed_arg));
            }
        }

        Some(FormatExpression::new_expr(sections))
    }

    pub(crate) fn evaluate(&self, params: &EvaluationContext<'_>) -> EvaluationResult {
        let mut evaluated_sections = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            #[cfg(not(target_arch = "wasm32"))]
            let evaluated_text = if section.content.has_type(&Type::String) {
                section.content.eval_str(params)?.into_owned()
            } else {
                match section.content.evaluate(params)? {
                    Value::Image(image) => {
                        // Omit sections with empty image ids.
                        if !image.id().is_empty() {
                            evaluated_sections.push(FormattedSection {
                                vertical_align: evaluate_vertical_align(section.vertical_align.as_ref(), params)?,
                                ..FormattedSection::from_image(image)
                            });
                        }
                        // Image sections take no text options.
                        continue;
                    }
                    Value::String(s) => s,
                    other => to_string(&other),
                }
            };
            #[cfg(target_arch = "wasm32")]
            let evaluated_text = match section.content.evaluate(params)? {
                Value::Image(image) => {
                    if !image.id().is_empty() {
                        evaluated_sections.push(FormattedSection {
                            vertical_align: evaluate_vertical_align(section.vertical_align.as_ref(), params)?,
                            ..FormattedSection::from_image(image)
                        });
                    }
                    continue;
                }
                Value::String(s) => s,
                other => to_string(&other),
            };

            let evaluated_font_scale = match &section.font_scale {
                Some(font_scale) => Some(font_scale.eval_num(params)?),
                None => None,
            };

            let mut evaluated_text_font: Option<FontStack> = None;
            if let Some(text_font) = &section.text_font {
                let text_font_result = text_font.evaluate_ref(params)?;
                let Some(text_font_value) = from_expression_value::<Vec<String>>(&text_font_result) else {
                    return Err(EvaluationError::new(crate::error::diag_str!(
                        "type error",
                        "Format text-font option must evaluate to an array of strings"
                    )));
                };
                evaluated_text_font = Some(text_font_value);
            }

            let evaluated_text_color = match &section.text_color {
                #[cfg(not(target_arch = "wasm32"))]
                Some(text_color) if text_color.has_type(&Type::Color) => Some(text_color.eval_color(params)?),
                Some(text_color) => {
                    let text_color_result = text_color.evaluate_ref(params)?;
                    let Some(color) = from_expression_value::<Color>(&text_color_result) else {
                        return Err(EvaluationError::new(crate::error::diag_str!(
                            "type error",
                            "Format text-color option must evaluate to Color"
                        )));
                    };
                    Some(color)
                }
                None => None,
            };
            evaluated_sections.push(FormattedSection {
                vertical_align: evaluate_vertical_align(section.vertical_align.as_ref(), params)?,
                ..FormattedSection::new(evaluated_text, evaluated_font_scale, evaluated_text_font, evaluated_text_color)
            });
        }
        Ok(Value::Formatted(Formatted::new(evaluated_sections)))
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        for section in &self.sections {
            visit(&section.content);
            for expr in [&section.font_scale, &section.text_font, &section.text_color, &section.vertical_align]
                .into_iter()
                .flatten()
            {
                visit(expr);
            }
        }
    }

    pub(crate) fn serialize_args(&self, serialized: &mut Vec<FeatureValue>) {
        for section in &self.sections {
            serialized.push(section.content.serialize());
            serialized.push(crate::expression::node::serialize_options(&[
                (K_FORMATTED_SECTION_FONT_SCALE, section.font_scale.as_ref()),
                (K_FORMATTED_SECTION_TEXT_FONT, section.text_font.as_ref()),
                (K_FORMATTED_SECTION_TEXT_COLOR, section.text_color.as_ref()),
                (K_FORMATTED_SECTION_VERTICAL_ALIGN, section.vertical_align.as_ref()),
            ]));
        }
    }
}
