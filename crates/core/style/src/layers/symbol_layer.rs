// The format section overrides: the checks of where a symbol layer's
// properties take one, and `set_overrides`, which installs
// `format-section-override` in its paint properties (`text-color` and
// `text-override-color-{0..3}`).

use std::sync::Arc;

use crate::collections::VecSet;
use crate::constants::{LAST_RESORT_ALPHABETIC_FONT, LAST_RESORT_PAN_UNICODE_FONT};
use crate::expression::forms::format::FormatExpressionSection;
use crate::expression::forms::format_section_override::{FormatSectionOverride, OverrideDefault};
use crate::expression::value::from_expression_value;
use crate::expression::{Dependency, Expr, Formatted, FormattedSection, GlobalStateMap, Type};
use crate::layer::{FontStack, LayerStyle, LayerTypeInfo, SourceKind, StyleLayerType};
use crate::layers::symbol_layer_properties::{SymbolLayoutProperties, SymbolPaintProperties};
use crate::log_target;
use crate::property::evaluated::Evaluated;
use crate::property::expression::PropertyExpression;
use crate::property::set::OverridableSection;
use crate::property::stage::{PossiblyEvaluated, Transitionable, Transitioning, Unevaluated};
use crate::property::value::{PropertyValue, StyleValue as _};

/// The `symbol` layer type.
pub struct Symbol;

impl StyleLayerType for Symbol {
    const REPAINT_ROWS: bool = true;
    const INFO: LayerTypeInfo = LayerTypeInfo::borrowed("symbol", SourceKind::Geometry, true);
    const FILTER_READS_CAMERA: bool = true;

    type LayoutProperties = SymbolLayoutProperties<Unevaluated>;
    type PaintProperties = SymbolPaintProperties<Transitionable>;
    type Extra = ();

    fn has_section_overrides(style: &LayerStyle<Self>) -> bool {
        SymbolLayerPaintPropertyOverrides::has_overrides(&style.layout.text_field)
    }

    fn content_elevation(style: &LayerStyle<Self>) -> Option<&PropertyValue<f32>> {
        Some(&style.layout.symbol_height_offset)
    }

    fn collision_groups(style: &LayerStyle<Self>) -> Option<&PropertyValue<Vec<String>>> {
        Some(&style.layout.symbol_collision_groups)
    }

    fn populate_font_stack(style: &LayerStyle<Self>, font_stack: &mut VecSet<FontStack>) {
        if style.layout.text_field.is_undefined() {
            return;
        }

        match &style.layout.text_font {
            PropertyValue::Undefined => {
                font_stack
                    .insert(vec![LAST_RESORT_ALPHABETIC_FONT.to_owned(), LAST_RESORT_PAN_UNICODE_FONT.to_owned()]);
            }
            PropertyValue::Constant(constant) => {
                font_stack.insert(constant.clone());
            }
            PropertyValue::Expression(function) => {
                for value in function.possible_outputs() {
                    if let Some(value) = value {
                        font_stack.insert(value);
                    } else {
                        tracing::warn!(
                            target: log_target::PARSE_STYLE,
                            layer_id = %style.id,
                            "Layer has an invalid value for text-font and will not render text. Output \
                             values must be contained as literals within the expression."
                        );
                        break;
                    }
                }
            }
        }
    }
}

/// The alternatives of a `PropertyValue<Formatted>` or an
/// `Evaluated<Formatted>` that `has_override` reads.
pub enum FormattedValue<'a> {
    Undefined,
    Constant(&'a Formatted),
    Expression(&'a PropertyExpression<Formatted>),
}

pub trait AsFormattedValue {
    fn as_formatted_value(&self) -> FormattedValue<'_>;
}

impl AsFormattedValue for PropertyValue<Formatted> {
    fn as_formatted_value(&self) -> FormattedValue<'_> {
        match self {
            PropertyValue::Undefined => FormattedValue::Undefined,
            PropertyValue::Constant(c) => FormattedValue::Constant(c),
            PropertyValue::Expression(e) => FormattedValue::Expression(e),
        }
    }
}

impl AsFormattedValue for Evaluated<Formatted> {
    fn as_formatted_value(&self) -> FormattedValue<'_> {
        match self {
            Evaluated::Constant(c) => FormattedValue::Constant(c),
            Evaluated::CrossFaded(faded) => FormattedValue::Constant(&faded.to),
            Evaluated::PerFeature { expression, .. } => FormattedValue::Expression(expression),
            Evaluated::Transition(transition) => transition.to.as_formatted_value(),
        }
    }
}

/// The format section overrides of the symbol paint properties (`text-color`
/// and `org.maplibre.mlnrs:text-override-colors`).
pub struct SymbolLayerPaintPropertyOverrides;

impl SymbolLayerPaintPropertyOverrides {
    /// Whether a section of `formatted` overrides a property, as the property's
    /// `has_override` for each section type tells.
    fn has_override(
        formatted: &dyn AsFormattedValue,
        section_has_override: fn(&FormattedSection) -> bool,
        expression_section_has_override: fn(&FormatExpressionSection) -> bool,
    ) -> bool {
        let check_literal = |literal: &Formatted| -> bool {
            for section in &literal.sections {
                if section_has_override(section) {
                    return true;
                }
            }
            false
        };

        match formatted.as_formatted_value() {
            FormattedValue::Constant(literal) => check_literal(literal),
            FormattedValue::Expression(property) => {
                fn check_expression<'a>(
                    e: &'a Expr,
                    found: &mut bool,
                    check_literal: &dyn Fn(&Formatted) -> bool,
                    expression_section_has_override: fn(&FormatExpressionSection) -> bool,
                ) {
                    if *found {
                        return;
                    }

                    if let Some(literal) = e.literal_value()
                        && e.ty() == Type::Formatted
                    {
                        let formatted_value = from_expression_value::<Formatted>(literal);
                        if let Some(formatted_value) = formatted_value
                            && check_literal(&formatted_value)
                        {
                            *found = true;
                        }
                    } else if let Some(format_expr) = e.as_format() {
                        for section in format_expr.sections() {
                            if expression_section_has_override(section) {
                                *found = true;
                                break;
                            }
                        }
                    } else {
                        e.each_child(&mut |child| {
                            check_expression(child, found, check_literal, expression_section_has_override);
                        });
                    }
                }

                let mut expression_has_overrides = false;
                check_expression(
                    property.expression(),
                    &mut expression_has_overrides,
                    &check_literal,
                    expression_section_has_override,
                );
                expression_has_overrides
            }
            FormattedValue::Undefined => false,
        }
    }

    /// Whether `formatted` overrides `text-color` in any section.
    pub fn has_text_color_overrides(formatted: &dyn AsFormattedValue) -> bool {
        Self::has_override(formatted, FormattedSection::has_text_color, FormatExpressionSection::has_text_color)
    }

    /// Whether `formatted` overrides `org.maplibre.mlnrs:text-override-colors` in any section.
    pub fn has_override_colors(formatted: &dyn AsFormattedValue) -> bool {
        Self::has_override(formatted, |s| !s.override_colors.is_empty(), |s| !s.override_colors.is_empty())
    }

    /// Whether `formatted` uses any experimental format section options
    /// (`text-font-variation-settings`, `text-font-feature-settings`, or
    /// `text-override-colors`).
    pub fn has_experimental_format_options(formatted: &dyn AsFormattedValue) -> bool {
        Self::has_override(
            formatted,
            |s| !s.font_variations.is_empty() || !s.font_features.is_empty() || !s.override_colors.is_empty(),
            FormatExpressionSection::has_experimental_options,
        )
    }

    /// Sorted, deduplicated CPAL palette indices overridden by any section of `formatted`.
    pub fn override_color_indices(formatted: &dyn AsFormattedValue) -> Vec<u16> {
        let mut indices = Vec::new();
        let collect_literal = |literal: &Formatted, out: &mut Vec<u16>| {
            for section in &literal.sections {
                out.extend(section.override_colors.iter().map(|&(idx, _)| idx));
            }
        };
        match formatted.as_formatted_value() {
            FormattedValue::Constant(literal) => collect_literal(literal, &mut indices),
            FormattedValue::Expression(property) => {
                fn walk(e: &Expr, out: &mut Vec<u16>) {
                    if let Some(literal) = e.literal_value()
                        && e.ty() == Type::Formatted
                    {
                        if let Some(formatted) = from_expression_value::<Formatted>(literal) {
                            for section in &formatted.sections {
                                out.extend(section.override_colors.iter().map(|&(idx, _)| idx));
                            }
                        }
                    } else if let Some(format_expr) = e.as_format() {
                        for section in format_expr.sections() {
                            out.extend(section.override_colors.iter().map(|&(idx, _)| idx));
                        }
                    } else {
                        e.each_child(&mut |child| walk(child, out));
                    }
                }
                walk(property.expression(), &mut indices);
            }
            FormattedValue::Undefined => {}
        }
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    /// Whether `formatted` overrides any overridable paint property (`text-color`
    /// or `text-override-colors`).
    pub fn has_overrides(formatted: &dyn AsFormattedValue) -> bool {
        Self::has_text_color_overrides(formatted) || Self::has_override_colors(formatted)
    }
}

/// A `format-section-override` of the color property `property_name`, whose
/// value is `default_value` where no section overrides it.
pub(crate) fn format_section_override(default_value: Evaluated<crate::color::Color>, property_name: String) -> Expr {
    let default_value = match default_value {
        Evaluated::Transition(transition) => return format_section_override(transition.to, property_name),
        Evaluated::Constant(color) => OverrideDefault::Constant(color),
        Evaluated::CrossFaded(faded) => OverrideDefault::Constant(faded.to),
        Evaluated::PerFeature { expression, .. } => OverrideDefault::Expression {
            expression: Arc::clone(expression.shared_expression()),
            captured_global_state: expression.captured_global_state().cloned(),
        },
    };
    FormatSectionOverride::new_expr(default_value, property_name)
}

pub fn set_overrides(
    overrides: &SymbolLayoutProperties<Unevaluated>,
    overridable: &mut SymbolPaintProperties<PossiblyEvaluated>,
    transitioning: &SymbolPaintProperties<Transitioning>,
    global_state: Option<&Arc<GlobalStateMap>>,
) {
    const MAX_SLOTS: usize = 4;

    if SymbolLayerPaintPropertyOverrides::has_text_color_overrides(&overrides.text_field) {
        let value = &mut overridable.text_color;
        // Wrapping a folded constant would drop the GlobalState dependency from
        // the wrapper and exempt the bucket from relayout tracking.
        retain_global_state_if_folded(
            value,
            transitioning.text_color.value(),
            global_state,
            SymbolPaintProperties::default_text_color(),
        );
        *value = overridden_color(std::mem::take(value), "text-color", SymbolPaintProperties::default_text_color());
    }

    let section_indices = SymbolLayerPaintPropertyOverrides::override_color_indices(&overrides.text_field);
    if section_indices.is_empty() {
        return;
    }

    let layer_indices = *overridable.text_override_color_indices.uniform();
    let old_evals = [
        std::mem::take(&mut overridable.text_override_color_0),
        std::mem::take(&mut overridable.text_override_color_1),
        std::mem::take(&mut overridable.text_override_color_2),
        std::mem::take(&mut overridable.text_override_color_3),
    ];
    let trans_vals = [
        transitioning.text_override_color_0.value(),
        transitioning.text_override_color_1.value(),
        transitioning.text_override_color_2.value(),
        transitioning.text_override_color_3.value(),
    ];

    let mut merged_indices: Vec<u16> = layer_indices
        .iter()
        .copied()
        .filter(|&i| i >= 0.0 && i <= f32::from(u16::MAX - 1))
        .map(|i| i as u16)
        .chain(section_indices.iter().copied())
        .collect();
    merged_indices.sort_unstable();
    merged_indices.dedup();
    merged_indices.truncate(MAX_SLOTS);

    let mut new_indices = [-1.0_f32; MAX_SLOTS];
    let mut old_evals = old_evals.map(Some);
    let mut new_evals: [Evaluated<crate::color::Color>; MAX_SLOTS] =
        std::array::from_fn(|_| Evaluated::Constant(crate::color::Color::NONE));

    for (slot, &cpal_idx) in merged_indices.iter().enumerate() {
        new_indices[slot] = f32::from(cpal_idx);
        let mut value = if let Some(old_slot) = layer_indices.iter().position(|&i| i >= 0.0 && (i as u16) == cpal_idx) {
            let mut v = old_evals[old_slot].take().unwrap_or(Evaluated::Constant(crate::color::Color::NONE));
            retain_global_state_if_folded(&mut v, trans_vals[old_slot], global_state, crate::color::Color::NONE);
            v
        } else {
            Evaluated::Constant(crate::color::Color::NONE)
        };
        if section_indices.binary_search(&cpal_idx).is_ok() {
            let key = crate::expression::formatted::format_section_override_color_key(cpal_idx);
            value = overridden_color(value, &key, crate::color::Color::NONE);
        }
        new_evals[slot] = value;
    }

    let [e0, e1, e2, e3] = new_evals;
    overridable.text_override_color_indices = Evaluated::Constant(new_indices);
    overridable.text_override_color_0 = e0;
    overridable.text_override_color_1 = e1;
    overridable.text_override_color_2 = e2;
    overridable.text_override_color_3 = e3;
}

fn retain_global_state_if_folded(
    value: &mut Evaluated<crate::color::Color>,
    transitioning_value: &PropertyValue<crate::color::Color>,
    global_state: Option<&Arc<GlobalStateMap>>,
    default: crate::color::Color,
) {
    if value.is_constant()
        && let Some(expression) = transitioning_value.as_expression()
        && transitioning_value.dependencies().intersects(Dependency::GLOBAL_STATE)
    {
        let mut retained = expression.clone();
        retained.capture_global_state(global_state.cloned());
        *value = Evaluated::PerFeature { expression: retained, default };
    }
}

/// `value`, a color property, with the sections' overrides of `property_name`;
/// of a transition, each side's.
fn overridden_color(
    value: Evaluated<crate::color::Color>,
    property_name: &str,
    default: crate::color::Color,
) -> Evaluated<crate::color::Color> {
    if let Evaluated::Transition(transition) = value {
        let crate::property::evaluated::Transition { from, to, progress, zoom } = *transition;
        let (from, to) = (overridden_color(from, property_name, default), overridden_color(to, property_name, default));
        return Evaluated::Transition(Box::new(crate::property::evaluated::Transition { from, to, progress, zoom }));
    }
    let override_ = format_section_override(value, property_name.to_owned());
    Evaluated::PerFeature { expression: PropertyExpression::new(Arc::new(override_)), default }
}
