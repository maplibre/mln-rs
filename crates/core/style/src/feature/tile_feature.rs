use std::borrow::Cow;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::error::Error;
use crate::feature::{Identifier, PropertyMap, Value, ValueRef};
use crate::geometry::{FeatureType, Point};
use crate::types::HeightMode;

/// Normalized vector tile coordinates. Each geometry coordinate represents a
/// point in a bidimensional space, varying from -V...0...+V, where V is the
/// maximum extent applicable.
pub type GeometryCoordinate = Point<i16>;

pub type GeometryCoordinates = Vec<GeometryCoordinate>;

/// The heights of a geometry's points, of a source whose positions have them.
#[derive(Clone, Debug, PartialEq, mln_wire::Wire)]
pub struct Heights {
    /// What the heights are above; never [`HeightMode::None`].
    pub mode: HeightMode,
    /// In meters, numbered from 0 across the geometry's rings in order.
    pub meters: Vec<f32>,
}

/// The rings or lines of a feature's geometry, with the triangles of a
/// pre-tessellated polygon, and the heights of its points.
///
/// `Clone` keeps the triangles and the heights. `==` compares only the rings.
#[derive(Clone, Debug, Default)]
pub struct GeometryCollection {
    rings: Vec<GeometryCoordinates>,
    /// Behind one pointer, as few geometries have any. Clones share it, such as
    /// an overzoomed tile's copies of its ancestor's geometry.
    beside: Option<Arc<Beside>>,
}

/// What a geometry can have beside its rings.
#[derive(Clone, Debug, Default)]
struct Beside {
    /// The pre-tessellated triangles of an MLT polygon feature.
    triangles: Option<Arc<[u32]>>,
    heights: Option<Heights>,
}

impl GeometryCollection {
    #[must_use]
    pub const fn new() -> Self {
        GeometryCollection { rings: Vec::new(), beside: None }
    }

    /// The heights of the points of the rings; `None` where the source has
    /// none. Nothing checks that there are as many as points.
    #[must_use]
    pub fn heights(&self) -> Option<&Heights> {
        self.beside.as_ref()?.heights.as_ref()
    }

    /// Sets the [heights](Self::heights).
    pub fn set_heights(&mut self, heights: Heights) {
        Arc::make_mut(self.beside.get_or_insert_default()).heights = Some(heights);
    }

    /// The triangles of a pre-tessellated polygon: three indices per
    /// triangle into the vertices of the rings, numbered from 0 across the
    /// rings in order. Empty unless the tile carried triangles. Nothing
    /// checks that the indices are in range.
    #[must_use]
    pub fn triangles(&self) -> &[u32] {
        self.beside.as_ref().and_then(|beside| beside.triangles.as_deref()).unwrap_or(&[])
    }

    /// Sets the [triangles](Self::triangles).
    pub fn set_triangles(&mut self, triangles: Arc<[u32]>) {
        Arc::make_mut(self.beside.get_or_insert_default()).triangles = Some(triangles);
    }
}

impl PartialEq for GeometryCollection {
    fn eq(&self, other: &Self) -> bool {
        self.rings == other.rings
    }
}

impl From<Vec<GeometryCoordinates>> for GeometryCollection {
    fn from(rings: Vec<GeometryCoordinates>) -> Self {
        GeometryCollection { rings, beside: None }
    }
}

impl Deref for GeometryCollection {
    type Target = Vec<GeometryCoordinates>;
    fn deref(&self) -> &Self::Target {
        &self.rings
    }
}

impl DerefMut for GeometryCollection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.rings
    }
}

static EMPTY_PROPERTIES: PropertyMap = PropertyMap::new();
static EMPTY_GEOMETRIES: GeometryCollection = GeometryCollection::new();

/// A feature as expressions and buckets read it: a view of a tile's
/// feature (`mln_engine::tile::Feature`), or a feature made for evaluating an
/// expression. Reading a value never fails: a reader whose data can be
/// malformed checks it when it makes the view.
pub trait GeometryTileFeature {
    fn feature_type(&self) -> FeatureType;

    /// The value of the property `key`, borrowed from the feature; `None`
    /// for none or a null value.
    fn value_ref(&self, key: &str) -> Option<ValueRef<'_>>;

    /// [`value_ref`](Self::value_ref), owned.
    fn value(&self, key: &str) -> Option<Value> {
        self.value_ref(key).map(Value::from)
    }

    /// The feature's properties; empty by default. A view that decodes its
    /// properties on demand returns them owned.
    fn properties(&self) -> Cow<'_, PropertyMap> {
        Cow::Borrowed(&EMPTY_PROPERTIES)
    }

    /// The feature's id; [`Identifier::Null`] by default.
    fn id(&self) -> Identifier {
        Identifier::Null
    }

    /// The feature's geometries; empty by default. A view that decodes its
    /// geometry on demand returns it owned, and fails for a geometry it
    /// can't decode.
    fn geometries(&self) -> Result<Cow<'_, GeometryCollection>, Error> {
        Ok(Cow::Borrowed(&EMPTY_GEOMETRIES))
    }

    /// A polygon feature's geometries with each polygon whole, in the
    /// tile's units and past the tile's buffer, where the tile was cut
    /// through it from a larger area: what a layout lays out over a whole
    /// polygon, such as a roof, then comes out the same in each tile that
    /// holds a part of it. A polygon too large for a tile's coordinates is
    /// the tile's part of it, as in [`geometries`](Self::geometries).
    /// `None` by default: for a feature of another type, and for a tile
    /// that holds its features as its source gave them.
    fn whole_polygons(&self) -> Option<Cow<'_, GeometryCollection>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Feature;

    impl GeometryTileFeature for Feature {
        fn feature_type(&self) -> FeatureType {
            FeatureType::Point
        }
        fn value_ref(&self, _key: &str) -> Option<ValueRef<'_>> {
            None
        }
    }

    #[test]
    fn a_feature_has_no_properties_id_or_geometry_by_default() {
        assert!(Feature.properties().is_empty());
        assert_eq!(Feature.id(), Identifier::Null);
        assert!(Feature.geometries().unwrap().is_empty());
    }

    /// Clones keep the triangles, and equality ignores them.
    #[test]
    fn clones_keep_the_triangles_that_equality_ignores() {
        let mut c = GeometryCollection::from(vec![vec![Point::new(0, 0), Point::new(1, 0), Point::new(0, 1)]]);
        assert_eq!(c.triangles(), <&[u32]>::default());
        c.set_triangles(Arc::from([0, 1, 2]));
        assert_eq!(c.clone().triangles(), &[0, 1, 2]);
        assert_eq!(c, GeometryCollection::from(c.to_vec()));
    }
}
