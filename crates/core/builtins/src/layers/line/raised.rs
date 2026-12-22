//! Lines at the heights of their positions (a source's `heightMode`): what
//! their vertices keep of their heights, the heights those draw at in a frame,
//! and where a query meets them.

use glam::{DVec2, Vec2};
use mln_engine::draw::ground::{FrameGround, GroundHeights};
use mln_engine::draw::{RenderTile, Resources, VertexAttribute, VertexBinding};
use mln_engine::geo::intersection_tests::polygons_intersect;
use mln_engine::layer::{Hit, QueryRegion};
use mln_engine::tile::UnwrappedTileID;
use mln_gfx::AttributeDataType;
use mln_style::constants::EXTENT;
use mln_style::feature::{GeometryCollection, Heights};
use mln_style::geometry::Point;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::types::{AlignmentType, HeightMode, TranslateAnchorType};
use smallvec::SmallVec;

use crate::layers::line::bucket::LineBucket;
use crate::layers::line::mesh::{Place, distance};

/// What the CPU keeps of a raised line's vertex, to give it its height above
/// the ground that a frame draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct RaisedVertex {
    /// The point of the line that the vertex is at.
    pub(crate) at: RaisedPoint,
    /// Those that the line's segments there come from and go to, for a line
    /// aligned to the viewport, or `at` where it has none.
    pub(crate) before: RaisedPoint,
    pub(crate) after: RaisedPoint,
}

/// A point of a raised line.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct RaisedPoint {
    /// In tile units.
    pub(crate) at: [i16; 2],
    /// In meters, as the line's source has it.
    pub(crate) height: f32,
}

impl From<Place> for RaisedPoint {
    fn from(place: Place) -> RaisedPoint {
        RaisedPoint { at: [place.at.x, place.at.y], height: place.height }
    }
}

/// What a raised line's vertices read: the height in meters that the vertex
/// draws at, the points beside it, in tile units with the heights that they
/// draw at, and how many tile units a meter of those is along the line.
type DrawnVertex = [f32; 8];
const RAISED: VertexAttribute = VertexAttribute { name: "raised", format: AttributeDataType::Float4, offset: 0 };
const AFTER: VertexAttribute = VertexAttribute { name: "after", format: AttributeDataType::Float4, offset: 16 };

/// How many pieces across a tile a line above the ground is cut into, to
/// follow it: as many as the terrain's grid has cells there.
const PIECES_OVER_GROUND: u32 = 128;

/// How many pieces across a tile a line of `mode` is cut into, where the
/// projection bends lines cut into fewer than `granularity`.
pub(crate) fn pieces(mode: HeightMode, granularity: u32) -> u32 {
    if mode == HeightMode::Ground { PIECES_OVER_GROUND.max(granularity) } else { granularity }
}

/// The shortest piece, in tile units, that a cut leaves of a segment. A
/// shorter one's direction is off by its rounding to tile units.
const MIN_PIECE: f64 = 16.0;

/// The places that `line` passes, whose points are `heights` meters up, without
/// repeated ones; for a `closed` one, back to its first. With at least two
/// `pieces`, its segments are cut into pieces no longer than one of that many
/// across a tile, and where they cross the tile's edges, as the tiles beside it
/// cut them there.
pub(crate) fn places(line: &[Point<i16>], heights: &[f32], closed: bool, pieces: u32) -> Vec<Place> {
    let heights = heights.iter().copied().chain(std::iter::repeat(0.0));
    let mut points = line.iter().zip(heights).map(|(&at, height)| Place { at, height });
    let Some(first) = points.next() else { return Vec::new() };
    let opened = closed && line.last() != Some(&first.at);
    let mut places = vec![first];
    let mut from = first;
    for to in points.chain(opened.then_some(first)) {
        if to == from {
            continue;
        }
        if pieces >= 2 {
            cut(from, to, f64::from(EXTENT) / f64::from(pieces), &mut places);
        }
        places.push(to);
        from = to;
    }
    places
}

/// Adds to `places` where the segment from `from` to `to` crosses the tile's
/// edges, and the points that cut it evenly between those into pieces no
/// longer than `max_length`.
fn cut(from: Place, to: Place, max_length: f64, places: &mut Vec<Place>) {
    let length = distance(from.at, to.at);
    let extent = f64::from(EXTENT);
    let crossing = |a: i16, b: i16, edge: f64| (edge - f64::from(a)) / (f64::from(b) - f64::from(a));
    let mut crossings = [
        crossing(from.at.x, to.at.x, 0.0),
        crossing(from.at.x, to.at.x, extent),
        crossing(from.at.y, to.at.y, 0.0),
        crossing(from.at.y, to.at.y, extent),
    ];
    crossings.sort_by(f64::total_cmp);
    let min_piece = MIN_PIECE / length;
    let mut start = 0.0;
    let mut cut_to = |stop: f64, places: &mut Vec<Place>| {
        let count = ((stop - start) * length / max_length).ceil().max(1.0) as u32;
        for piece in 1..count {
            places.push(from.toward(to, start + (stop - start) * f64::from(piece) / f64::from(count)));
        }
        start = stop;
    };
    let mut last = 0.0;
    for stop in crossings {
        // Not where the segment runs along the edge, which never crosses it.
        if stop - last >= min_piece && 1.0 - stop >= min_piece {
            cut_to(stop, places);
            places.push(from.toward(to, stop));
            last = stop;
        }
    }
    cut_to(1.0, places);
}

/// The heights that a tile's raised lines draw at, which their mesh reads as
/// an attribute, and what they were made for.
#[derive(Default)]
pub(crate) struct DrawnHeights {
    /// How many times higher than in the source the heights are, of those
    /// that don't stand on the ground.
    exaggeration: Option<f32>,
    /// Those that do, with the ground they are above.
    grounded: GroundHeights,
}

impl DrawnHeights {
    /// The heights that the lines of `bucket`, in `tile`, draw at for a source
    /// of `mode`: those of the source, as many times higher over `ground` as
    /// its terrain is, so that a line keeps its place among the peaks; and in
    /// [`HeightMode::Ground`], from the ground up. Returns them where the mesh
    /// has to read others than before.
    pub(crate) fn update(
        &mut self,
        res: &mut Resources<'_>,
        bucket: &LineBucket,
        mode: HeightMode,
        ground: Option<&FrameGround>,
        tile: UnwrappedTileID,
    ) -> Option<VertexBinding> {
        let exaggeration = ground.map_or(1.0, FrameGround::exaggeration);
        // The lengths of lines count the source's heights.
        let units_per_meter = if exaggeration > 0.0 { bucket.units_per_meter / exaggeration } else { 0.0 };
        let buffer = if let Some(ground) = ground.filter(|_| mode == HeightMode::Ground) {
            if self.grounded.is_valid_for(ground, tile) {
                return None;
            }
            self.exaggeration = None;
            let vertices = bucket.raised.data();
            let bounds = bounds(&vertices);
            let mut sampler = ground.tile(tile).sampler(bounds);
            let heights =
                drawn(&vertices, units_per_meter, |point| sampler.height(point.at) + point.height * exaggeration);
            self.grounded.write_for(res, ground, tile, bounds, &heights)?
        } else {
            if self.exaggeration == Some(exaggeration) {
                return None;
            }
            self.exaggeration = Some(exaggeration);
            self.grounded = GroundHeights::default();
            res.vertices(&drawn(&bucket.raised.data(), units_per_meter, |point| point.height * exaggeration))
        };
        let attributes =
            if bucket.pitch_alignment() == AlignmentType::Viewport { vec![RAISED, AFTER] } else { vec![RAISED] };
        Some(VertexBinding::new(&buffer, size_of::<DrawnVertex>() as u32, attributes))
    }
}

/// What `vertices` read, each a [`DrawnVertex`], with the heights that
/// `height` gives their points, a meter of which is `units_per_meter` long.
fn drawn(vertices: &[RaisedVertex], units_per_meter: f32, mut height: impl FnMut(&RaisedPoint) -> f32) -> Vec<f32> {
    let mut drawn = Vec::with_capacity(vertices.len() * size_of::<DrawnVertex>() / size_of::<f32>());
    for RaisedVertex { at, before, after } in vertices {
        let at_height = height(at);
        drawn.push(at_height);
        for point in [before, after] {
            let height = if point == at { at_height } else { height(point) };
            drawn.extend([f32::from(point.at[0]), f32::from(point.at[1]), height]);
        }
        drawn.push(units_per_meter);
    }
    drawn
}

/// How a raised line draws, for a query.
pub(crate) struct RaisedLine {
    /// The width of the whole line, its gap included, in pixels.
    pub(crate) width: f32,
    pub(crate) offset: f32,
    pub(crate) translate: [f32; 2],
    pub(crate) translate_anchor: TranslateAnchorType,
    pub(crate) pitch_alignment: AlignmentType,
}

/// Where `region`'s query meets the lines of `geometry`, which are `heights`
/// up, are rings if `closed`, and draw as `line` says: where it meets the
/// ribbon of a segment in the view, without its joins and caps, of the part in
/// the region's tile, which draws no other. The hit is as far from the camera as
/// the point along the lines that shows nearest the query's middle, so that a
/// line and its casing are as far as each other, whatever their widths.
pub(crate) fn hit(
    region: &QueryRegion<'_>,
    geometry: &GeometryCollection,
    heights: &Heights,
    closed: bool,
    line: &RaisedLine,
) -> Hit {
    let view = region.view;
    let tile = region.tile_id.to_unwrapped();
    let granularity = if view.is_globe() {
        SubdivisionGranularitySetting::globe().line.granularity_for_zoom_level(tile.canonical.z)
    } else {
        1
    };
    let pieces = pieces(heights.mode, granularity);
    let translate = RenderTile::tile_unit_translation(&tile, line.translate, line.translate_anchor, view);
    let translate = Vec2::from_array(translate).as_dvec2();
    let faces_viewport = line.pitch_alignment == AlignmentType::Viewport;
    let exaggeration = region.ground.map_or(1.0, |ground| f64::from(ground.exaggeration()));
    let size = view.size();
    let view_size = DVec2::new(f64::from(size.width), f64::from(size.height));
    let query: SmallVec<[Vec2; 5]> =
        region.screen.iter().map(|p| Vec2::new(p.x as f32, (view_size.y - p.y) as f32)).collect();
    let middle = query.iter().sum::<Vec2>() / query.len().max(1) as f32;
    // Where the view shows a point, how far from the camera, and whether the
    // planet hides it.
    let show = |at: DVec2, elevation: f64| {
        let shown = region.projector.project_as_drawn(&Point::new(at.x, at.y), elevation);
        let at = (DVec2::new(shown.point.x, shown.point.y) + 1.0) * 0.5 * view_size;
        (at.as_vec2(), shown.signed_distance_from_camera, shown.occluded)
    };
    // What is nearer the camera than this is as good as behind it.
    let center_distance = view.camera_to_center_distance();
    let near = 0.01 * center_distance;

    let mut hit = false;
    // How far that point shows from the query's middle, and is from the camera.
    let mut nearest = (f32::INFINITY, 0.0);
    let mut first = 0;
    for points in geometry.iter() {
        let meters = heights.meters.get(first..first + points.len()).unwrap_or_default();
        first += points.len();
        for segment in places(points, meters, closed, pieces).windows(2) {
            // Aligned to the map, a line doesn't draw where it goes straight up.
            if !faces_viewport && segment[0].at == segment[1].at {
                continue;
            }
            let Some(places) = in_tile(segment[0], segment[1]) else { continue };
            let [from, to] = places.map(|place| DVec2::new(f64::from(place.at.x), f64::from(place.at.y)));
            let units = f64::from(region.pixels_to_tile_units)
                * region.projector.map_aligned_scale_at(&Point::new(from.x, from.y));
            // To the line's right, y down.
            let across = if faces_viewport { DVec2::ZERO } else { (to - from).normalize_or_zero().perp() * units };
            let offset = translate + across * f64::from(line.offset);
            let mut ends = [(from, places[0]), (to, places[1])].map(|(at, place)| {
                let ground = if heights.mode == HeightMode::Ground { region.ground_height(place.at) } else { 0.0 };
                (at + offset, ground + f64::from(place.height) * exaggeration)
            });
            // The part before the camera, whose distance grows evenly along
            // the segment.
            let distances = ends.map(|(at, elevation)| show(at, elevation).1);
            if distances[0].max(distances[1]) <= near {
                continue;
            }
            if let Some(behind) = distances.iter().position(|&distance| distance < near) {
                let ((at, elevation), other) = (ends[behind], ends[1 - behind]);
                let t = (near - distances[behind]) / (distances[1 - behind] - distances[behind]);
                ends[behind] = (at.lerp(other.0, t), elevation + (other.1 - elevation) * t);
            }
            let [(mut a, near_a, hidden_a), (mut b, near_b, hidden_b)] =
                ends.map(|(at, elevation)| show(at, elevation));
            if hidden_a || hidden_b {
                continue;
            }
            let ribbon = if faces_viewport {
                // To the line's right, y up, as far as a pixel of the map's
                // center is wide at each end.
                let right = -(b - a).try_normalize().unwrap_or(Vec2::X).perp();
                let [at_a, at_b] = [near_a, near_b].map(|near| right * (center_distance / near) as f32);
                (a, b) = (a + at_a * line.offset, b + at_b * line.offset);
                let half_width = line.width / 2.0;
                [a + at_a * half_width, b + at_b * half_width, b - at_b * half_width, a - at_a * half_width]
            } else {
                let [(from, low), (to, high)] = ends;
                let side = across * f64::from(line.width) / 2.0;
                [(from + side, low), (to + side, high), (to - side, high), (from - side, low)]
                    .map(|(at, elevation)| show(at, elevation).0)
            };
            hit |= polygons_intersect(&query, &ribbon);
            let t = ((middle - a).dot(b - a) / (b - a).length_squared().max(1e-6)).clamp(0.0, 1.0);
            let from_middle = middle.distance(a.lerp(b, t));
            if from_middle < nearest.0 {
                // The reciprocal of the distance grows evenly in the view.
                let t = f64::from(t);
                nearest = (from_middle, 1.0 / ((1.0 - t) / near_a + t / near_b));
            }
        }
    }
    if hit { Hit::At(nearest.1) } else { Hit::Miss }
}

/// The part of the segment from `from` to `to` that is in its tile, if any.
fn in_tile(from: Place, to: Place) -> Option<[Place; 2]> {
    let (mut start, mut end) = (0.0_f64, 1.0_f64);
    for (a, b) in [(from.at.x, to.at.x), (from.at.y, to.at.y)] {
        let (a, b, extent) = (f64::from(a), f64::from(b), f64::from(EXTENT));
        if a == b {
            if !(0.0..extent).contains(&a) {
                return None;
            }
            continue;
        }
        let (enters, leaves) = (-a / (b - a), (extent - a) / (b - a));
        start = start.max(enters.min(leaves));
        end = end.min(enters.max(leaves));
    }
    (start < end).then(|| [from.toward(to, start), from.toward(to, end)])
}

/// The bounds of the points of `vertices`.
fn bounds(vertices: &[RaisedVertex]) -> ([i16; 2], [i16; 2]) {
    let mut points = vertices.iter().flat_map(|vertex| [vertex.at.at, vertex.before.at, vertex.after.at]);
    let Some(first) = points.next() else { return ([0; 2], [0; 2]) };
    points.fold((first, first), |(min, max), at| {
        ([min[0].min(at[0]), min[1].min(at[1])], [max[0].max(at[0]), max[1].max(at[1])])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: i16, y: i16, height: f32) -> Place {
        Place { at: Point::new(x, y), height }
    }

    /// A place's x, y and height.
    type At = (i16, i16, f32);

    fn places_of(line: &[At], closed: bool, pieces: u32) -> Vec<At> {
        let points: Vec<_> = line.iter().map(|&(x, y, _)| Point::new(x, y)).collect();
        let heights: Vec<_> = line.iter().map(|&(.., height)| height).collect();
        places(&points, &heights, closed, pieces).iter().map(|p| (p.at.x, p.at.y, p.height)).collect()
    }

    /// A line keeps the points where only its height changes, and not repeated
    /// ones.
    #[test]
    fn a_line_passes_each_place_once() {
        let mast = [(5, 5, 0.0), (5, 5, 0.0), (5, 5, 20.0)];
        assert_eq!(places_of(&mast, false, 128), mast[1..]);
        assert_eq!(places_of(&mast[..2], false, 1), mast[..1]);
    }

    /// A ring goes back to its first point, whether or not it repeats it.
    #[test]
    fn a_ring_ends_where_it_starts() {
        let ring = [(0, 0, 1.0), (100, 0, 2.0), (100, 100, 3.0), (0, 0, 1.0)];
        assert_eq!(places_of(&ring[..3], true, 1), ring);
        assert_eq!(places_of(&ring, true, 1), ring);
    }

    /// Tiles beside each other cut a line where it crosses their edge, at the
    /// same height, so that both sample the ground there.
    #[test]
    fn neighbors_cut_a_line_at_their_edge() {
        let across = |x: i16| places_of(&[(x - 1000, 0, 0.0), (x + 1000, 100, 200.0)], false, 8);
        let (left, right) = (across(EXTENT as i16), across(0));
        assert!(left.contains(&(EXTENT as i16, 50, 100.0)), "{left:?}");
        assert!(right.contains(&(0, 50, 100.0)), "{right:?}");
        // Not so close to a point that the piece would lose its direction.
        let short = [(-3, 0, 0.0), (500, 0, 0.0)];
        assert_eq!(places_of(&short, false, 8), short);
    }

    #[test]
    fn a_segment_is_in_the_tile_between_its_edges() {
        let extent = EXTENT as i16;
        let (before, after) = (place(-100, 50, 0.0), place(100, 50, 20.0));
        assert_eq!(in_tile(before, after), Some([place(0, 50, 10.0), after]));
        assert_eq!(in_tile(before, place(-100, 50, 9.0)), None);
        assert_eq!(in_tile(place(extent, 0, 0.0), place(extent, 50, 0.0)), None);
        let mast = [place(5, 5, 0.0), place(5, 5, 20.0)];
        assert_eq!(in_tile(mast[0], mast[1]), Some(mast));
    }
}
