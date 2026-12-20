// A tile's features borrow their layer, and a symbol layout lives across
// worker messages while it waits for glyphs and images. A SymbolFeature keeps
// only the layout state (`geometry`, shaped text, icon, sort key) and its
// `index` in the source layer; properties and original geometry are read lazily
// from the tile's `TileLayer` during `build`.

use mln_engine::text::TaggedString;
use mln_style::expression::image::Image;
use mln_style::feature::GeometryCollection;
use mln_style::geometry::FeatureType;

/// What laying out a label that font faces shape vertically takes.
#[derive(Clone, Debug)]
pub(crate) enum VerticalText {
    /// Before font faces shape it: which of its characters stand upright.
    Upright(Vec<bool>),
    /// Once they did: the label laid out vertically, its font sections split
    /// into runs that stand upright, shaped top to bottom, and runs that
    /// don't.
    Shaped(TaggedString),
}

#[derive(Clone, Debug)]
pub(crate) struct SymbolFeature {
    feature_type: FeatureType,
    /// The geometry to lay out, which `merge_lines` merges.
    geometry: GeometryCollection,
    pub(crate) formatted_text: Option<TaggedString>,
    /// What laying out `formatted_text` vertically takes, for a label that
    /// font faces shape and that may be laid out vertically.
    pub(crate) vertical_text: Option<Box<VerticalText>>,
    pub(crate) icon: Option<Image>,
    pub(crate) sort_key: f32,
    pub(crate) index: usize,
    /// Whether [`Self::geometry`] is in an overzoomed ancestor tile's units
    /// (from [`Uncut`](mln_engine::tile::Uncut)) rather than this tile's units.
    pub(crate) in_ancestor_units: bool,
}

impl SymbolFeature {
    /// A layout feature of `feature_type`, whose geometry is `geometry`.
    pub(crate) fn new(feature_type: FeatureType, geometry: GeometryCollection) -> Self {
        SymbolFeature {
            feature_type,
            geometry,
            formatted_text: None,
            vertical_text: None,
            icon: None,
            sort_key: 0.0,
            index: 0,
            in_ancestor_units: false,
        }
    }

    pub(crate) fn feature_type(&self) -> FeatureType {
        self.feature_type
    }

    /// The geometry to lay out.
    pub(crate) fn geometry(&self) -> &GeometryCollection {
        &self.geometry
    }

    /// The geometry to lay out, to change.
    pub(crate) fn geometry_mut(&mut self) -> &mut GeometryCollection {
        &mut self.geometry
    }
}
