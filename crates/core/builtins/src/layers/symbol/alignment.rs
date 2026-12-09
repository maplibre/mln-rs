//! How a label's glyphs or icon align with the map or the viewport.

use mln_style::layers::symbol_layer_properties::SymbolLayoutProperties;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::types::{AlignmentType, SymbolPlacementType, TextRotationAlignmentType};

/// The plane a label aligns with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, mln_wire::Wire)]
pub(crate) enum Plane {
    Map,
    Viewport,
}

/// How a label pitches and rotates, once `auto` is resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, mln_wire::Wire)]
pub(crate) struct LabelAlignment {
    pub(crate) pitch: Plane,
    pub(crate) rotation: Plane,
}

impl LabelAlignment {
    /// The alignment of the text of `layout`, whose `auto` alignments the
    /// layout resolved.
    #[must_use]
    pub(crate) fn text(layout: &SymbolLayoutProperties<PossiblyEvaluated>) -> Self {
        LabelAlignment {
            pitch: match *layout.text_pitch_alignment.uniform() {
                AlignmentType::Map => Plane::Map,
                AlignmentType::Viewport | AlignmentType::Auto => Plane::Viewport,
            },
            rotation: match *layout.text_rotation_alignment.uniform() {
                TextRotationAlignmentType::Map => Plane::Map,
                _ => Plane::Viewport,
            },
        }
    }

    /// The alignment of the icons of `layout` that rotate in `rotation`:
    /// they pitch as `icon-pitch-alignment` says, or where that is `auto`,
    /// as they rotate.
    #[must_use]
    pub(crate) fn icon(layout: &SymbolLayoutProperties<PossiblyEvaluated>, rotation: Plane) -> Self {
        let pitch = match *layout.icon_pitch_alignment.uniform() {
            AlignmentType::Map => Plane::Map,
            AlignmentType::Viewport => Plane::Viewport,
            AlignmentType::Auto => rotation,
        };
        LabelAlignment { pitch, rotation }
    }
}

/// The plane an icon whose `icon-rotation-alignment` is `alignment`, of a
/// layer placed as `placement`, rotates in: `auto` rotates the icons that
/// follow lines with the map.
#[must_use]
pub(crate) fn icon_rotation(alignment: AlignmentType, placement: SymbolPlacementType) -> Plane {
    match alignment {
        AlignmentType::Viewport => Plane::Viewport,
        AlignmentType::Auto if placement == SymbolPlacementType::Point => Plane::Viewport,
        AlignmentType::Map | AlignmentType::Auto => Plane::Map,
    }
}
