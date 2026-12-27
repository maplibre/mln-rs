use crate::color::Color;
use crate::conversion::Convertible;
use crate::expression::formatted::{
    FontStack, Formatted, FormattedSection, K_FORMATTED_SECTION_FONT_SCALE, K_FORMATTED_SECTION_TEXT_COLOR,
    K_FORMATTED_SECTION_TEXT_FONT, K_FORMATTED_SECTION_TEXT_FONT_FEATURE_SETTINGS,
    K_FORMATTED_SECTION_TEXT_FONT_VARIATION_SETTINGS, K_FORMATTED_SECTION_TEXT_OVERRIDE_COLORS,
    K_FORMATTED_SECTION_VERTICAL_ALIGN,
};
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::value::{Value, from_expression_value, to_string};
use crate::expression::{EvaluationContext, EvaluationError, EvaluationResult, Expr, Node};
use crate::feature::{Value as FeatureValue, ValueObject};
use crate::font_face::{FontVariation, valid_font_tag};
use crate::types::VerticalAlign;

/// A section of a `format` expression: its content and options.
#[derive(Clone, PartialEq, mln_wire::Wire)]
pub struct FormatExpressionSection {
    /// Content can be expression that evaluates to String or Image.
    pub(crate) content: Expr,

    // Text related section options.
    pub(crate) font_scale: Option<Expr>,
    pub(crate) text_font: Option<Expr>,
    pub text_color: Option<Expr>,

    /// A string expression, for text and image sections.
    pub(crate) vertical_align: Option<Expr>,

    /// Experimental per-section OpenType variation axis overrides, sorted by tag.
    pub(crate) font_variations: Vec<([u8; 4], Expr)>,
    /// Experimental per-section OpenType feature overrides, sorted by tag.
    pub(crate) font_features: Vec<([u8; 4], Expr)>,
    /// Experimental per-section CPAL palette color overrides, sorted by index.
    pub override_colors: Vec<(u16, Expr)>,
}

impl FormatExpressionSection {
    #[must_use]
    pub fn new(content: Expr) -> Self {
        FormatExpressionSection {
            content,
            font_scale: None,
            text_font: None,
            text_color: None,
            vertical_align: None,
            font_variations: Vec::new(),
            font_features: Vec::new(),
            override_colors: Vec::new(),
        }
    }

    #[must_use]
    pub fn has_experimental_options(&self) -> bool {
        !self.font_variations.is_empty() || !self.font_features.is_empty() || !self.override_colors.is_empty()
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
    if vertical_align.has_type(&Type::String) {
        return Ok(vertical_align.eval_str(params)?.parse().ok());
    }
    Ok(match vertical_align.evaluate_ref(params)?.as_str() {
        Some(name) => name.parse().ok(),
        None => None,
    })
}

/// `["format", content, options, ...]`.
#[derive(Clone, PartialEq, mln_wire::Wire)]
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
            ctx.error("Expected at least one argument.".to_owned());
            return None;
        }

        if value.array_member(1).is_object() {
            ctx.error("First argument must be an image or text section.".to_owned());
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
                        ctx.error(format!(
                            "'vertical-align' must be one of: 'bottom', 'center', 'top' but found '{name}' instead."
                        ));
                        return None;
                    }
                    vertical_align = Some(ctx.parse(&option, 1, Some(Type::String), None)?);
                }

                let mut font_variations: Vec<([u8; 4], Expr)> = Vec::new();
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_TEXT_FONT_VARIATION_SETTINGS) {
                    if !option.is_object() {
                        ctx.error(format!(
                            "'{K_FORMATTED_SECTION_TEXT_FONT_VARIATION_SETTINGS}' must be an object mapping 4-character axis tags to numbers."
                        ));
                        return None;
                    }
                    let mut failed = false;
                    let _ = option.each_member(|key, member| {
                        let Ok(tag) = <[u8; 4]>::try_from(key.as_bytes()) else {
                            ctx.error(format!("'{key}' is not a valid 4-character OpenType tag."));
                            failed = true;
                            return None;
                        };
                        if !valid_font_tag(tag) {
                            ctx.error(format!("'{key}' is not a valid 4-character OpenType tag."));
                            failed = true;
                            return None;
                        }
                        if let Some(expr) = ctx.parse(member, 1, Some(Type::Number), None) {
                            font_variations.push((tag, expr));
                        } else {
                            failed = true;
                        }
                        None
                    });
                    if failed {
                        return None;
                    }
                    font_variations.sort_unstable_by_key(|(tag, _)| *tag);
                }

                let mut font_features: Vec<([u8; 4], Expr)> = Vec::new();
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_TEXT_FONT_FEATURE_SETTINGS) {
                    if !option.is_object() {
                        ctx.error(format!(
                            "'{K_FORMATTED_SECTION_TEXT_FONT_FEATURE_SETTINGS}' must be an object mapping 4-character feature tags to numbers."
                        ));
                        return None;
                    }
                    let mut failed = false;
                    let _ = option.each_member(|key, member| {
                        let Ok(tag) = <[u8; 4]>::try_from(key.as_bytes()) else {
                            ctx.error(format!("'{key}' is not a valid 4-character OpenType tag."));
                            failed = true;
                            return None;
                        };
                        if !valid_font_tag(tag) {
                            ctx.error(format!("'{key}' is not a valid 4-character OpenType tag."));
                            failed = true;
                            return None;
                        }
                        if let Some(expr) = ctx.parse(member, 1, Some(Type::Number), None) {
                            font_features.push((tag, expr));
                        } else {
                            failed = true;
                        }
                        None
                    });
                    if failed {
                        return None;
                    }
                    font_features.sort_unstable_by_key(|(tag, _)| *tag);
                }

                let mut override_colors: Vec<(u16, Expr)> = Vec::new();
                if let Some(option) = arg.object_member(K_FORMATTED_SECTION_TEXT_OVERRIDE_COLORS) {
                    if !option.is_object() {
                        ctx.error(format!(
                            "'{K_FORMATTED_SECTION_TEXT_OVERRIDE_COLORS}' must be an object mapping CPAL palette indices to colors."
                        ));
                        return None;
                    }
                    let mut failed = false;
                    let _ = option.each_member(|key, member| {
                        let Ok(index) = key.parse::<u16>() else {
                            ctx.error(format!("'{key}' is not a valid CPAL palette index."));
                            failed = true;
                            return None;
                        };
                        if index == u16::MAX {
                            ctx.error("palette index 65535 is controlled by 'text-color'.".to_owned());
                            failed = true;
                            return None;
                        }
                        if let Some(expr) = ctx.parse(member, 1, Some(Type::Color), None) {
                            override_colors.push((index, expr));
                        } else {
                            failed = true;
                        }
                        None
                    });
                    if failed {
                        return None;
                    }
                    if override_colors.len() > 4 {
                        ctx.error(format!(
                            "'{K_FORMATTED_SECTION_TEXT_OVERRIDE_COLORS}' supports at most 4 palette indices."
                        ));
                        return None;
                    }
                    override_colors.sort_unstable_by_key(|(idx, _)| *idx);
                }

                let Some(section) = sections.last_mut() else {
                    ctx.error("First argument must be an image or text section.".to_owned());
                    return None;
                };
                section.set_text_section_options(font_scale, text_font, text_color);
                section.vertical_align = vertical_align;
                section.font_variations = font_variations;
                section.font_features = font_features;
                section.override_colors = override_colors;
            } else {
                let Some(parsed_arg) = ctx.parse(&arg, 1, Some(Type::Value), None) else {
                    ctx.error("Cannot parse formatted section.".to_owned());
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

            let evaluated_font_scale = match &section.font_scale {
                Some(font_scale) if font_scale.has_type(&Type::Number) => Some(font_scale.eval_num(params)?),
                Some(font_scale) => {
                    let font_scale_result = font_scale.evaluate(params)?;
                    let Some(font_scale_value) = font_scale_result.as_number() else {
                        return Err(EvaluationError::type_mismatch(&Type::Number, &font_scale_result));
                    };
                    Some(font_scale_value)
                }
                None => None,
            };

            let mut evaluated_text_font: Option<FontStack> = None;
            if let Some(text_font) = &section.text_font {
                let text_font_result = text_font.evaluate_ref(params)?;
                let Some(text_font_value) = from_expression_value::<Vec<String>>(&text_font_result) else {
                    return Err(EvaluationError::new("Format text-font option must evaluate to an array of strings"));
                };
                evaluated_text_font = Some(text_font_value);
            }

            let evaluated_text_color = match &section.text_color {
                Some(text_color) if text_color.has_type(&Type::Color) => Some(text_color.eval_color(params)?),
                Some(text_color) => {
                    let text_color_result = text_color.evaluate_ref(params)?;
                    let Some(color) = from_expression_value::<Color>(&text_color_result) else {
                        return Err(EvaluationError::new("Format text-color option must evaluate to Color"));
                    };
                    Some(color)
                }
                None => None,
            };
            let mut evaluated_variations = Vec::with_capacity(section.font_variations.len());
            for (tag, expr) in &section.font_variations {
                let num = if expr.has_type(&Type::Number) {
                    expr.eval_num(params)?
                } else {
                    let value = expr.evaluate(params)?;
                    let Some(num) = value.as_number() else {
                        return Err(EvaluationError::type_mismatch(&Type::Number, &value));
                    };
                    num
                };
                if let Some(variation) = FontVariation::new(*tag, num as f32) {
                    evaluated_variations.push(variation);
                }
            }

            let mut evaluated_features = Vec::with_capacity(section.font_features.len());
            for (tag, expr) in &section.font_features {
                let num = if expr.has_type(&Type::Number) {
                    expr.eval_num(params)?
                } else {
                    let value = expr.evaluate(params)?;
                    let Some(num) = value.as_number() else {
                        return Err(EvaluationError::type_mismatch(&Type::Number, &value));
                    };
                    num
                };
                if num.is_finite() && num >= 0.0 {
                    evaluated_features.push((*tag, num.round().min(f64::from(u32::MAX)) as u32));
                }
            }

            let mut evaluated_override_colors = Vec::with_capacity(section.override_colors.len());
            for (index, expr) in &section.override_colors {
                let color = if expr.has_type(&Type::Color) {
                    expr.eval_color(params)?
                } else {
                    let value = expr.evaluate_ref(params)?;
                    let Some(color) = from_expression_value::<Color>(&value) else {
                        return Err(EvaluationError::new("Format text-override-colors entry must evaluate to Color"));
                    };
                    color
                };
                evaluated_override_colors.push((*index, color));
            }

            evaluated_sections.push(FormattedSection {
                vertical_align: evaluate_vertical_align(section.vertical_align.as_ref(), params)?,
                font_variations: evaluated_variations,
                font_features: evaluated_features,
                override_colors: evaluated_override_colors,
                ..FormattedSection::new(evaluated_text, evaluated_font_scale, evaluated_text_font, evaluated_text_color)
            });
        }
        Ok(Value::Formatted(Formatted::new(evaluated_sections)))
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        for section in &self.sections {
            visit(&section.content);
            if let Some(font_scale) = &section.font_scale {
                visit(font_scale);
            }
            if let Some(text_font) = &section.text_font {
                visit(text_font);
            }
            if let Some(text_color) = &section.text_color {
                visit(text_color);
            }
            if let Some(vertical_align) = &section.vertical_align {
                visit(vertical_align);
            }
            for (_, expr) in &section.font_variations {
                visit(expr);
            }
            for (_, expr) in &section.font_features {
                visit(expr);
            }
            for (_, expr) in &section.override_colors {
                visit(expr);
            }
        }
    }

    pub(crate) fn serialize(&self) -> FeatureValue {
        let mut serialized = vec![FeatureValue::String("format".to_owned())];
        for section in &self.sections {
            serialized.push(section.content.serialize());
            let mut options = ValueObject::new();
            if let Some(font_scale) = &section.font_scale {
                options.insert(K_FORMATTED_SECTION_FONT_SCALE.to_owned(), font_scale.serialize());
            }
            if let Some(text_font) = &section.text_font {
                options.insert(K_FORMATTED_SECTION_TEXT_FONT.to_owned(), text_font.serialize());
            }
            if let Some(text_color) = &section.text_color {
                options.insert(K_FORMATTED_SECTION_TEXT_COLOR.to_owned(), text_color.serialize());
            }
            if let Some(vertical_align) = &section.vertical_align {
                options.insert(K_FORMATTED_SECTION_VERTICAL_ALIGN.to_owned(), vertical_align.serialize());
            }
            if !section.font_variations.is_empty() {
                let mut map = ValueObject::new();
                for (tag, expr) in &section.font_variations {
                    if let Ok(key) = std::str::from_utf8(tag) {
                        map.insert(key.to_owned(), expr.serialize());
                    }
                }
                options.insert(K_FORMATTED_SECTION_TEXT_FONT_VARIATION_SETTINGS.to_owned(), FeatureValue::Object(map));
            }
            if !section.font_features.is_empty() {
                let mut map = ValueObject::new();
                for (tag, expr) in &section.font_features {
                    if let Ok(key) = std::str::from_utf8(tag) {
                        map.insert(key.to_owned(), expr.serialize());
                    }
                }
                options.insert(K_FORMATTED_SECTION_TEXT_FONT_FEATURE_SETTINGS.to_owned(), FeatureValue::Object(map));
            }
            if !section.override_colors.is_empty() {
                let mut map = ValueObject::new();
                for (index, expr) in &section.override_colors {
                    map.insert(index.to_string(), expr.serialize());
                }
                options.insert(K_FORMATTED_SECTION_TEXT_OVERRIDE_COLORS.to_owned(), FeatureValue::Object(map));
            }
            serialized.push(FeatureValue::Object(options));
        }
        FeatureValue::Array(serialized)
    }
}
