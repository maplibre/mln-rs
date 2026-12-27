use std::borrow::Cow;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use mln_wire::{Reader, Wire, Writer};

use crate::error::Error;
use crate::feature::{Identifier, PropertyMap, Value, ValueRef};
use crate::geometry::{FeatureType, Point};
use crate::range::Range;
use crate::types::HeightMode;

/// Normalized vector tile coordinates. Each geometry coordinate represents a
/// point in a bidimensional space, varying from -V...0...+V, where V is the
/// maximum extent applicable.
pub type GeometryCoordinate = Point<i16>;

pub type GeometryCoordinates = Vec<GeometryCoordinate>;

/// Distances along a clipped line before simplification and rounding.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct LineDistances {
    /// Distances from the start of the whole line, in tile units.
    pub start: f64,
    pub end: f64,
    /// Change in distance up to the start of this piece per unit of
    /// lateral offset, from the turns in the preceding pieces.
    pub offset: f64,
}

/// Z coordinates in meters, in the order of the points across all rings,
/// including repeated points at the ends of closed rings.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct Heights {
    pub mode: HeightMode,
    pub meters: Vec<f32>,
}

impl Heights {
    /// Includes the positions' Z coordinates in the range in meters.
    pub fn extend_range(&self, range: &mut Range<f32>) {
        for &z in &self.meters {
            range.min = range.min.min(z);
            range.max = range.max.max(z);
        }
    }
}

/// A feature's lines or rings in tile coordinates. Equality compares their
/// positions, including heights, and ignores any tessellation. Mutable access
/// to the rings drops the heights, whose indices would no longer be valid.
#[derive(Clone, Debug, Default)]
pub struct GeometryCollection {
    rings: Vec<GeometryCoordinates>,
    heights: Option<Arc<Heights>>,
    /// The pre-tessellated triangles of an MLT polygon feature.
    triangles: Option<Arc<[u32]>>,
}

impl GeometryCollection {
    #[must_use]
    pub const fn new() -> Self {
        Self { rings: Vec::new(), heights: None, triangles: None }
    }

    /// The geometry's heights, if its positions carry Z.
    #[must_use]
    pub fn heights(&self) -> Option<&Heights> {
        self.heights.as_deref()
    }

    /// Attaches the heights, failing unless there is one per point.
    pub fn set_heights(&mut self, heights: Arc<Heights>) -> Result<(), Error> {
        if heights.meters.len() != self.rings.iter().map(Vec::len).sum::<usize>() {
            return Err(Error::invalid_argument("expected one height per geometry point"));
        }
        self.heights = Some(heights);
        Ok(())
    }

    /// The triangles of a pre-tessellated polygon: three indices per
    /// triangle into the vertices of the rings, numbered from 0 across the
    /// rings in order. Empty unless the tile carried triangles. Nothing
    /// checks that the indices are in range.
    #[must_use]
    pub fn triangles(&self) -> &[u32] {
        self.triangles.as_deref().unwrap_or(&[])
    }

    /// Sets the [triangles](Self::triangles).
    pub fn set_triangles(&mut self, triangles: Arc<[u32]>) {
        self.triangles = Some(triangles);
    }
}

impl PartialEq for GeometryCollection {
    fn eq(&self, other: &Self) -> bool {
        self.rings == other.rings && self.heights == other.heights
    }
}

impl From<Vec<GeometryCoordinates>> for GeometryCollection {
    fn from(rings: Vec<GeometryCoordinates>) -> Self {
        Self { rings, ..Self::new() }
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
        self.heights = None;
        &mut self.rings
    }
}

impl Wire for GeometryCollection {
    fn write(&self, w: &mut Writer<'_>) {
        self.rings.write(w);
        self.heights.write(w);
        mln_wire::write_seq(w, self.triangles());
    }

    fn read(r: &mut Reader<'_>) -> Option<Self> {
        let mut geometry = Self::from(Vec::read(r)?);
        if let Some(heights) = Option::read(r)?
            && geometry.set_heights(heights).is_err()
        {
            return r.fail("invalid geometry heights");
        }
        let triangles = Vec::<u32>::read(r)?;
        if !triangles.is_empty() {
            geometry.set_triangles(triangles.into());
        }
        Some(geometry)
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

    /// The distances in tile units from the start of the source line
    /// to the ends of this piece, before simplifying and rounding it.
    /// Absent for whole lines and sources without distance information.
    fn line_distances(&self) -> Option<LineDistances> {
        None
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

    #[test]
    fn heights_correspond_to_the_points_across_rings() {
        let mut geometry =
            GeometryCollection::from(vec![vec![Point::new(1, 2), Point::new(1, 2)], vec![Point::new(3, 4)]]);
        let flat = geometry.clone();
        let heights = |meters| Arc::new(Heights { mode: HeightMode::Absolute, meters });
        assert!(geometry.set_heights(heights(vec![0.0, 1.0])).is_err());
        geometry.set_heights(heights(vec![-1.0, 1.0, 2.0])).unwrap();
        assert_ne!(geometry, flat);
        let copy = geometry.clone();
        geometry[0].reverse();
        assert_eq!(geometry, flat);
        assert_eq!(copy.heights().unwrap().meters, [-1.0, 1.0, 2.0]);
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
