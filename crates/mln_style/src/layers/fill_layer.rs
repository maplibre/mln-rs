use crate::layer::{LayerStyle, LayerTypeInfo, SourceKind, StyleLayerType};
use crate::layers::fill_layer_properties::{self, FillLayoutProperties, FillPaintProperties};
use crate::property::table::{PropertyTable, PropertyVisitor};
use crate::property::value::PropertyValue;
use crate::types::LayerBlendType;

/// The `fill` layer type.
pub struct Fill;

impl StyleLayerType for Fill {
    const INFO: LayerTypeInfo = LayerTypeInfo { name: "fill", source: SourceKind::Geometry, from_json: true };
    const PROPERTIES: &'static PropertyTable = &fill_layer_properties::PROPERTIES;

    type LayoutProperties = FillLayoutProperties::Unevaluated;
    type PaintProperties = FillPaintProperties::Transitionable;
    type Extra = ();

    fn visit_property<V: PropertyVisitor<LayerStyle<Self>>>(slot: usize, visitor: V) -> Option<V::Output> {
        fill_layer_properties::visit(slot, visitor)
    }

    /// Tiles whose fills round their corners hold more geometry, so turning
    /// `fill-rounded-corner-distance` on or off lays them out again.
    fn paint_lays_out(a: &LayerStyle<Self>, b: &LayerStyle<Self>) -> bool {
        rounds_corners(a) != rounds_corners(b)
    }

    fn layer_blend(paint: &FillPaintProperties::PossiblyEvaluated) -> LayerBlendType {
        *paint.fill_layer_blend.uniform()
    }
}

/// Whether a fill layer may round its polygons' corners: whether its
/// `fill-rounded-corner-distance` is anything but undefined or 0.
#[must_use]
pub fn rounds_corners(style: &LayerStyle<Fill>) -> bool {
    match &style.paint.fill_rounded_corner_distance.value {
        PropertyValue::Undefined => false,
        PropertyValue::Constant(distance) => *distance > 0.0,
        PropertyValue::Expression(_) => true,
    }
}
