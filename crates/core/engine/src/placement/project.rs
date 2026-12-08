//! Shared collision-box projection helpers used by built-in symbol placement
//! and dynamic layer placement.

use glam::{DMat4, DVec2, DVec4, Vec2};
use mln_style::constants::EXTENT;
use mln_style::geometry::Point;

use super::index::CollisionIndex;
use crate::camera::{ProjectedTilePoint, TileProjector, View};

/// A box's edges in collision-grid coordinates: `[x1, y1, x2, y2]`.
pub type CollisionBoundaries = [f32; 4];

/// Minimum perspective ratio for placing a point item.
pub const PERSPECTIVE_RATIO_CUTOFF: f32 = 0.6;

/// An anchor projected into collision-grid coordinates with perspective metadata.
#[derive(Clone, Copy, Debug)]
pub struct ProjectedAnchor {
    pub point: Vec2,
    pub perspective_ratio: f32,
    pub signed_distance_from_camera: f32,
    pub occluded: bool,
}

/// The projected screen-space bounds of an oriented or pitched collision box.
#[derive(Clone, Copy, Debug)]
pub struct ProjectedBox {
    pub boundaries: CollisionBoundaries,
    pub all_points_occluded: bool,
}

/// Converts a projected tile point into collision-grid coordinates.
#[must_use]
pub fn to_viewport(index: &CollisionIndex, projected: &ProjectedTilePoint) -> ProjectedAnchor {
    let distance = projected.signed_distance_from_camera as f32;
    ProjectedAnchor {
        point: index.to_grid(projected.point.x, projected.point.y),
        perspective_ratio: 0.5 + 0.5 * index.view().camera_to_center_distance() as f32 / distance,
        signed_distance_from_camera: distance,
        occluded: projected.occluded,
    }
}

/// Projects a tile-unit anchor point at `elevation` into collision-grid coordinates.
#[must_use]
pub fn project_anchor(
    index: &CollisionIndex,
    projector: &TileProjector<'_>,
    point: Vec2,
    elevation: f32,
) -> ProjectedAnchor {
    to_viewport(index, &projector.project(&Point::new(f64::from(point.x), f64::from(point.y)), f64::from(elevation)))
}

/// The directions on screen that a pitched, unrotated label's east and south
/// axes take, as unit vectors, or zero where an axis is edge-on.
#[must_use]
pub fn tile_skew_vectors(view: &View) -> (DVec2, DVec2) {
    let cos_roll = view.roll().cos();
    let sin_roll = view.roll().sin();
    let cos_pitch = view.pitch().cos();
    let cos_bearing = (-view.angle()).cos();
    let sin_bearing = (-view.angle()).sin();
    let unit = |v: DVec2| if v.length() < 1.0e-9 { DVec2::ZERO } else { v / v.length() };
    let vec_south = unit(DVec2::new(
        -cos_bearing * cos_pitch * sin_roll - sin_bearing * cos_roll,
        -sin_bearing * cos_pitch * sin_roll + cos_bearing * cos_roll,
    ));
    let vec_east = unit(DVec2::new(
        cos_bearing * cos_pitch * cos_roll - sin_bearing * sin_roll,
        sin_bearing * cos_pitch * cos_roll + cos_bearing * sin_roll,
    ));
    (vec_east, vec_south)
}

/// Projects a tile's top-left and bottom-right corners into collision-grid coordinates.
#[must_use]
pub fn project_tile_boundaries(index: &CollisionIndex, pos_matrix: &DMat4) -> CollisionBoundaries {
    let project = |p: Vec2| {
        let v = *pos_matrix * DVec4::new(f64::from(p.x), f64::from(p.y), 0.0, 1.0);
        index.to_grid(v[0] / v[3], v[1] / v[3])
    };
    let tl = project(Vec2::ZERO);
    let br = project(Vec2::new(EXTENT as f32, EXTENT as f32));
    [tl.x, tl.y, br.x, br.y]
}

/// Computes whether axis-aligned `boundaries` cross the vertical (bit 1) or
/// horizontal (bit 0) borders of `tile_edges`, returning `(flags, min_section_length)`.
#[must_use]
pub fn tile_border_intersection(boundaries: &CollisionBoundaries, tile_edges: &CollisionBoundaries) -> (u8, i32) {
    let [x1, y1, x2, y2] = *boundaries;
    let [tx1, ty1, tx2, ty2] = *tile_edges;
    let min = |a: f32, b: f32| if b < a { b } else { a };

    let mut flags = 0u8;
    let mut min_len = 0i32;

    let mut vlen = min(tx1 - x1, x2 - tx1) as i32;
    if vlen <= 0 {
        vlen = min(tx2 - x1, x2 - tx2) as i32;
    }
    if vlen > 0 {
        flags |= 1 << 1;
        min_len = vlen;
    }

    let mut hlen = min(ty1 - y1, y2 - ty1) as i32;
    if hlen <= 0 {
        hlen = min(ty2 - y1, y2 - ty2) as i32;
    }
    if hlen > 0 {
        flags |= 1 << 0;
        min_len = if flags == 1 { hlen } else { min_len.min(hlen) };
    }

    (flags, min_len)
}

/// Projects a pitched or map-rotated collision box by sampling its outline at
/// eight points so it turns and foreshortens the way the label does.
#[expect(clippy::too_many_arguments, reason = "shared projection kernel for symbol and dynamic placement")]
#[must_use]
pub fn project_oriented_box(
    index: &CollisionIndex,
    projector: &TileProjector<'_>,
    anchor: Vec2,
    box_edges: [f32; 4],
    elevation: f32,
    projected_point: &ProjectedAnchor,
    distance_multiplier: f32,
    pitch_with_map: bool,
    rotate_with_map: bool,
    shift: Option<Vec2>,
) -> ProjectedBox {
    let mut vec_east = Vec2::new(1.0f32, 0.0);
    let mut vec_south = Vec2::new(0.0f32, 1.0);

    if rotate_with_map && !pitch_with_map {
        let east = project_anchor(index, projector, Vec2::new(anchor.x + 1.0, anchor.y), elevation);
        let dx = east.point.x - projected_point.point.x;
        let dy = east.point.y - projected_point.point.y;
        let angle = dy.atan2(dx);
        vec_east = Vec2::new(angle.cos(), angle.sin());
        vec_south = Vec2::new(-angle.sin(), angle.cos());
    } else if !rotate_with_map && pitch_with_map {
        let (east, south) = tile_skew_vectors(index.view());
        vec_east = east.as_vec2();
        vec_south = south.as_vec2();
    }

    let mut base_point = if pitch_with_map { anchor } else { projected_point.point };
    if let Some(shift) = shift {
        base_point += vec_east * (shift.x * distance_multiplier) + vec_south * (shift.y * distance_multiplier);
    }

    let x_min = box_edges[0] * distance_multiplier;
    let y_min = box_edges[1] * distance_multiplier;
    let x_max = box_edges[2] * distance_multiplier;
    let y_max = box_edges[3] * distance_multiplier;
    let x_half = f32::midpoint(x_min, x_max);
    let y_half = f32::midpoint(y_min, y_max);

    let offsets = [
        (x_min, y_min),
        (x_half, y_min),
        (x_max, y_min),
        (x_max, y_half),
        (x_max, y_max),
        (x_half, y_max),
        (x_min, y_max),
        (x_min, y_half),
    ];

    let mut any_visible = !pitch_with_map;
    let mut bounds: CollisionBoundaries = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (ox, oy) in offsets {
        let mut pt = base_point + vec_east * ox + vec_south * oy;
        if pitch_with_map {
            let projected = project_anchor(index, projector, pt, elevation);
            any_visible |= !projected.occluded;
            pt = projected.point;
        }
        bounds[0] = bounds[0].min(pt.x);
        bounds[1] = bounds[1].min(pt.y);
        bounds[2] = bounds[2].max(pt.x);
        bounds[3] = bounds[3].max(pt.y);
    }

    ProjectedBox { boundaries: bounds, all_points_occluded: !any_visible }
}
