//! The features that tiles are cut from: GeoJSON features put in the unit
//! square, and the pieces that cutting leaves of them.

use std::sync::Arc;

use geo_types::Coord;
use mln_style::feature::{Identifier, PropertyMap};
#[cfg(not(target_family = "wasm"))]
use smallvec::SmallVec;

/// The x axis, for the functions generic over an axis.
pub(super) const X: usize = 0;
/// The y axis.
pub(super) const Y: usize = 1;

/// A projected point, and how much it matters to its line's shape.
#[derive(Clone, Copy, Debug)]
pub(super) struct Vertex {
    pub(super) x: f64,
    pub(super) y: f64,
    /// The squared distance that simplifying the line through this point
    /// would move it by: a tile keeps the points that matter more than its
    /// squared tolerance. Ends of lines and points that cutting adds have 1,
    /// more than any tolerance.
    pub(super) importance: f64,
}

impl Vertex {
    pub(super) fn new(x: f64, y: f64, importance: f64) -> Self {
        Vertex { x, y, importance }
    }

    /// The coordinate on `axis`.
    #[inline]
    pub(super) fn get(self, axis: usize) -> f64 {
        if axis == X { self.x } else { self.y }
    }

    pub(super) fn same_position(self, other: Vertex) -> bool {
        self.x == other.x && self.y == other.y
    }
}

/// A line, or a piece of one that cutting left.
#[derive(Clone, Debug, Default)]
pub(super) struct Line {
    pub(super) points: Vec<Vertex>,
    /// The length of the whole line.
    pub(super) length: f64,
    /// How far along the whole line this piece starts and ends. Cutting
    /// tracks them only with line metrics.
    pub(super) start: f64,
    pub(super) end: f64,
}

/// A polygon's ring, or what cutting left of one.
#[derive(Clone, Debug, Default)]
pub(super) struct Ring {
    pub(super) points: Vec<Vertex>,
    /// The area of the whole ring.
    pub(super) area: f64,
}

/// A geometry's parts, held inline when there's one on native, and as a plain
/// `Vec` on Wasm to avoid monomorphizing `SmallVec` per geometry part type.
#[cfg(not(target_family = "wasm"))]
pub(super) type Parts<T> = SmallVec<[T; 1]>;
#[cfg(target_family = "wasm")]
pub(super) type Parts<T> = Vec<T>;

pub(super) fn single_part<T>(item: T) -> Parts<T> {
    #[cfg(not(target_family = "wasm"))]
    {
        smallvec::smallvec![item]
    }
    #[cfg(target_family = "wasm")]
    {
        vec![item]
    }
}

pub(super) fn parts_into_vec<T>(parts: Parts<T>) -> Vec<T> {
    #[cfg(not(target_family = "wasm"))]
    {
        parts.into_vec()
    }
    #[cfg(target_family = "wasm")]
    {
        parts
    }
}

/// A feature's geometry: one or more points, lines or polygons. A polygon is
/// its rings, the outer one first.
#[derive(Clone, Debug)]
pub(super) enum Geometry {
    Points(Parts<Vertex>),
    Lines(Parts<Line>),
    Polygons(Parts<Vec<Ring>>),
}

impl Geometry {
    fn bounds_and_count(&self) -> (Bbox, u32) {
        let mut bbox = Bbox::EMPTY;
        let mut num_points = 0u32;
        let mut add = |pts: &[Vertex]| {
            for v in pts {
                bbox.min.x = bbox.min.x.min(v.x);
                bbox.min.y = bbox.min.y.min(v.y);
                bbox.max.x = bbox.max.x.max(v.x);
                bbox.max.y = bbox.max.y.max(v.y);
                num_points += 1;
            }
        };
        match self {
            Geometry::Points(points) => add(points),
            Geometry::Lines(lines) => {
                for line in lines {
                    add(&line.points);
                }
            }
            Geometry::Polygons(polygons) => {
                for rings in polygons {
                    for ring in rings {
                        add(&ring.points);
                    }
                }
            }
        }
        (bbox, num_points)
    }

    fn shift_x(&mut self, dx: f64) {
        let shift = |pts: &mut [Vertex]| {
            for v in pts {
                v.x += dx;
            }
        };
        match self {
            Geometry::Points(points) => shift(points),
            Geometry::Lines(lines) => {
                for line in lines {
                    shift(&mut line.points);
                }
            }
            Geometry::Polygons(polygons) => {
                for rings in polygons {
                    for ring in rings {
                        shift(&mut ring.points);
                    }
                }
            }
        }
    }
}

/// A box that bounds features. The empty box bounds nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bbox {
    pub(super) min: Coord,
    pub(super) max: Coord,
}

impl Bbox {
    pub(super) const EMPTY: Bbox = Bbox {
        min: Coord { x: f64::INFINITY, y: f64::INFINITY },
        max: Coord { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY },
    };

    pub(super) fn extend(&mut self, other: Bbox) {
        self.min.x = self.min.x.min(other.min.x);
        self.min.y = self.min.y.min(other.min.y);
        self.max.x = self.max.x.max(other.max.x);
        self.max.y = self.max.y.max(other.max.y);
    }

    /// The range on `axis`.
    #[inline]
    pub(super) fn range(self, axis: usize) -> (f64, f64) {
        if axis == X { (self.min.x, self.max.x) } else { (self.min.y, self.max.y) }
    }
}

/// A feature with at least one point.
#[derive(Clone, Debug)]
pub(super) struct Feature {
    pub(super) geometry: Geometry,
    pub(super) properties: Arc<PropertyMap>,
    pub(super) id: Identifier,
    pub(super) bbox: Bbox,
    pub(super) num_points: u32,
}

impl Feature {
    /// The feature of `geometry`, or `None` if it has no points.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn new(geometry: Geometry, properties: Arc<PropertyMap>, id: Identifier) -> Option<Self> {
        let (bbox, num_points) = geometry.bounds_and_count();
        (num_points > 0).then_some(Feature { geometry, properties, id, bbox, num_points })
    }

    /// Moves the feature by `dx` along the x axis.
    pub(super) fn shift_x(&mut self, dx: f64) {
        self.geometry.shift_x(dx);
        self.bbox.min.x += dx;
        self.bbox.max.x += dx;
    }
}
