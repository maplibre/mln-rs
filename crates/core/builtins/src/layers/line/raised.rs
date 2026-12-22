//! Lines at the heights of their positions (a source's `heightMode`): where
//! they climb, what their vertices keep of their heights, the heights those
//! draw at in a frame, and where a query meets them.

use glam::{DVec2, Vec2};
use mln_engine::camera::View;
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
use mln_style::types::{HeightMode, TranslateAnchorType};
use smallvec::{SmallVec, smallvec};

use crate::layers::line::bucket::LineBucket;
use crate::layers::line::mesh::{Place, climb_offset, distance};
use crate::layers::shown::{Shown, distance_to_face};
use crate::layers::tile_units_per_ground_meter;

/// What the CPU keeps of a raised line's vertex, to give it its height above
/// the ground that a frame draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct RaisedVertex {
    /// The point of the line that the vertex is at, in tile units.
    pub(crate) at: [i16; 2],
    /// The line's height there, in meters, as its source has it.
    pub(crate) height: f32,
    /// 1 for a vertex of a climb, which spreads across the view, and 0 for
    /// one that spreads across the line in the map's plane.
    pub(crate) faces_camera: f32,
}

/// The attribute that a raised line's vertices read: the height in meters
/// that the vertex draws at, and [`RaisedVertex::faces_camera`].
const HEIGHT: VertexAttribute = VertexAttribute { name: "height", format: AttributeDataType::Float2, offset: 0 };

/// How many pieces across a tile a line above the ground is cut into, to
/// follow it: as many as the terrain's grid has cells there.
const PIECES_OVER_GROUND: u32 = 128;

/// How many pieces across a tile a line of `mode` is cut into, where the
/// projection bends lines cut into fewer than `granularity`.
pub(crate) fn pieces(mode: HeightMode, granularity: u32) -> u32 {
    if mode == HeightMode::Ground { PIECES_OVER_GROUND.max(granularity) } else { granularity }
}

/// A segment that goes less than this far across for its rise is a climb,
/// within 10 degrees of straight up: a ribbon in the map's plane shows
/// nothing of it from the side, and rounding to tile units turns it any way.
const CLIMB: f64 = 0.176;

/// The shortest piece, in tile units, that a cut leaves of a segment. A
/// shorter one's direction is off by its rounding to tile units.
const MIN_PIECE: f64 = 16.0;

/// Consecutive segments of a raised line that all climb, or none does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub(crate) climbs: bool,
    pub(crate) places: Vec<Place>,
}

/// The runs of `line`, whose points are `heights` meters up, in a tile where
/// a meter is `units_per_meter` long, without repeated points; for a `closed`
/// one, back to its first point. With at least two `pieces`, the segments that
/// don't climb are cut into pieces no longer than one of that many across a
/// tile, and where they cross the tile's edges, as the tiles beside it cut them
/// there.
pub(crate) fn runs(line: &[Point<i16>], heights: &[f32], closed: bool, units_per_meter: f64, pieces: u32) -> Vec<Run> {
    let heights = heights.iter().copied().chain(std::iter::repeat(0.0));
    let mut places = line.iter().zip(heights).map(|(&at, height)| Place { at, height });
    let mut runs: Vec<Run> = Vec::new();
    let Some(first) = places.next() else { return runs };
    let mut from = first;
    let opened = closed && line.last() != Some(&first.at);
    for to in places.chain(opened.then_some(first)) {
        if to == from {
            continue;
        }
        let rise = f64::from((to.height - from.height).abs()) * units_per_meter;
        let climbs = distance(from.at, to.at) < CLIMB * rise;
        if runs.last().is_none_or(|run| run.climbs != climbs) {
            runs.push(Run { climbs, places: vec![from] });
        }
        if let Some(run) = runs.last_mut() {
            if !climbs && pieces >= 2 {
                cut(from, to, f64::from(EXTENT) / f64::from(pieces), &mut run.places);
            }
            run.places.push(to);
        }
        from = to;
    }
    runs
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
        let buffer = if let Some(ground) = ground.filter(|_| mode == HeightMode::Ground) {
            if self.grounded.is_valid_for(ground, tile) {
                return None;
            }
            self.exaggeration = None;
            let vertices = bucket.raised.data();
            let bounds = bounds(&vertices);
            let mut sampler = ground.tile(tile).sampler(bounds);
            let height =
                |vertex: &RaisedVertex| [sampler.height(vertex.at) + vertex.height * exaggeration, vertex.faces_camera];
            let heights: Vec<f32> = vertices.iter().flat_map(height).collect();
            self.grounded.write_for(res, ground, tile, bounds, &heights)?
        } else {
            if self.exaggeration == Some(exaggeration) {
                return None;
            }
            self.exaggeration = Some(exaggeration);
            self.grounded = GroundHeights::default();
            let height = |vertex: &RaisedVertex| [vertex.height * exaggeration, vertex.faces_camera];
            let heights: Vec<f32> = bucket.raised.data().iter().flat_map(height).collect();
            res.vertices(&heights)
        };
        Some(VertexBinding::new(&buffer, size_of::<[f32; 2]>() as u32, vec![HEIGHT]))
    }
}

/// The point under the camera of `view`, in the units of `tile`, in the world
/// copy nearest the tile on the globe, which has none.
pub(crate) fn camera_at(view: &View, tile: &UnwrappedTileID) -> DVec2 {
    let tiles = f64::from(tile.canonical.z).exp2();
    let center = DVec2::new(f64::from(tile.canonical.x) + 0.5, f64::from(tile.canonical.y) + 0.5) / tiles;
    let mut from_center = view.eye_position().truncate() - center - DVec2::new(f64::from(tile.wrap), 0.0);
    if view.is_globe() {
        from_center.x -= from_center.x.round();
    }
    (from_center * tiles + 0.5) * f64::from(EXTENT)
}

/// How a raised line draws, for a query.
pub(crate) struct RaisedLine {
    /// The width of the whole line, its gap included, in pixels.
    pub(crate) width: f32,
    pub(crate) offset: f32,
    pub(crate) translate: [f32; 2],
    pub(crate) translate_anchor: TranslateAnchorType,
}

/// Where `region`'s query meets the lines of `geometry`, which are `heights`
/// up, are rings if `closed`, and draw as `line` says: at the distance from
/// the camera of the nearest of their ribbons that it meets in the view, of the
/// part in the region's tile, which draws no other. As a query of lines on the
/// ground does, it finds the lines half their width past their ends and
/// corners.
pub(crate) fn hit(
    region: &QueryRegion<'_>,
    geometry: &GeometryCollection,
    heights: &Heights,
    closed: bool,
    line: &RaisedLine,
) -> Hit {
    let view = region.view;
    let tile = region.tile_id.to_unwrapped();
    let units_per_meter = tile_units_per_ground_meter(view.world(), &tile.canonical);
    let granularity = if view.is_globe() {
        SubdivisionGranularitySetting::globe().line.granularity_for_zoom_level(tile.canonical.z)
    } else {
        1
    };
    let pieces = pieces(heights.mode, granularity);
    let translate = RenderTile::tile_unit_translation(&tile, line.translate, line.translate_anchor, view);
    let translate = Vec2::from_array(translate).as_dvec2();
    let camera = camera_at(view, &tile);
    let exaggeration = region.ground.map_or(1.0, |ground| f64::from(ground.exaggeration()));
    let size = view.size();
    let view_size = DVec2::new(f64::from(size.width), f64::from(size.height));
    let query: SmallVec<[Vec2; 5]> =
        region.screen.iter().map(|p| Vec2::new(p.x as f32, (view_size.y - p.y) as f32)).collect();
    let project = |at: DVec2, elevation: f64| region.projector.project_as_drawn(&Point::new(at.x, at.y), elevation);
    // What is nearer the camera than this is as good as behind it.
    let near = 0.01 * view.camera_to_center_distance();

    let mut nearest = f64::INFINITY;
    let mut first = 0;
    for points in geometry.iter() {
        let meters = heights.meters.get(first..first + points.len()).unwrap_or_default();
        first += points.len();
        let runs = runs(points, meters, closed, units_per_meter, pieces);
        for (i, run) in runs.iter().enumerate() {
            for segment in run.places.windows(2) {
                let Some(places) = in_tile(segment[0], segment[1]) else { continue };
                let [from, to] = places.map(|place| DVec2::new(f64::from(place.at.x), f64::from(place.at.y)));
                let units = f64::from(region.pixels_to_tile_units)
                    * region.projector.map_aligned_scale_at(&Point::new(from.x, from.y));
                let along = (to - from).normalize_or_zero();
                let (across, offset) = if run.climbs {
                    ((from - camera).perp().try_normalize().unwrap_or(DVec2::X), climb_offset(&runs, i))
                } else {
                    (along.perp(), along.perp())
                };
                let half_width = f64::from(line.width) / 2.0 * units;
                // To the line's right, y down.
                let moved = translate + offset * f64::from(line.offset) * units;
                let past_end = if run.climbs { DVec2::ZERO } else { along * half_width };
                let elevation = |place: Place| {
                    let ground = if heights.mode == HeightMode::Ground { region.ground_height(place.at) } else { 0.0 };
                    ground + f64::from(place.height) * exaggeration
                };
                let elevations = places.map(elevation);
                // The point of the ribbon `t` of the way along, `side` of half
                // its width across, moved by `past`, if the view shows it.
                let show = |t: f64, side: f64, past: DVec2| {
                    let at = from.lerp(to, t) + moved + across * half_width * side + past;
                    let shown = project(at, elevations[0] + (elevations[1] - elevations[0]) * t);
                    let at = (DVec2::new(shown.point.x, shown.point.y) + 1.0) * 0.5 * view_size;
                    let distance = shown.signed_distance_from_camera;
                    (!shown.occluded && distance > near).then(|| Shown { at: at.as_vec2(), distance })
                };
                // The planet or the camera may hide some of the segment, whose
                // shown parts are then found by halves.
                let mut parts: SmallVec<[(f64, f64, u32); 16]> = smallvec![(0.0, 1.0, 0)];
                while let Some((start, end, halvings)) = parts.pop() {
                    let sides = [(start, 1.0), (end, 1.0), (end, -1.0), (start, -1.0)];
                    let corners = sides.map(|(t, side)| show(t, side, DVec2::ZERO));
                    let [Some(a), Some(b), Some(c), Some(d)] = corners else {
                        // Not where one side shows all along, which halving
                        // doesn't help.
                        let [a, b, c, d] = corners.map(|corner| corner.is_some());
                        if halvings < if a != b || c != d { MAX_HALVINGS } else { MIN_HALVINGS } {
                            let middle = f64::midpoint(start, end);
                            parts.push((start, middle, halvings + 1));
                            parts.push((middle, end, halvings + 1));
                        }
                        continue;
                    };
                    let ribbon = [a, b, c, d];
                    // A box meets a line as near as its middle is, however
                    // wide it is, for a line to be before its casing.
                    let [at_start, at_end] = [(a, d), (b, c)].map(|(a, b)| a.distance.midpoint(b.distance));
                    if polygons_intersect(&query, &ribbon.map(|corner| corner.at)) {
                        let distance = if query.len() == 1 { distance_to_face(&query, &ribbon) } else { f64::INFINITY };
                        nearest = nearest.min(if distance.is_finite() { distance } else { at_start.min(at_end) });
                    }
                    // Past the segment's ends, on the level that they are at.
                    let ends = [(0.0, start, -past_end, a, d, at_start), (1.0, end, past_end, b, c, at_end)];
                    for (t, at, past, left, right, distance) in ends {
                        if t == at
                            && past != DVec2::ZERO
                            && let (Some(past_left), Some(past_right)) = (show(t, 1.0, past), show(t, -1.0, past))
                            && polygons_intersect(&query, &[left.at, past_left.at, past_right.at, right.at])
                        {
                            nearest = nearest.min(distance);
                        }
                    }
                }
            }
        }
    }
    if nearest.is_finite() { Hit::At(nearest) } else { Hit::Miss }
}

/// How many times [`hit`] halves a segment that the view hides some of: at
/// least the first many, to find a part between hidden ends, and at most the
/// second, to near where a part ends.
const MIN_HALVINGS: u32 = 3;
const MAX_HALVINGS: u32 = 12;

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

/// The bounds of the points that `vertices` are at.
fn bounds(vertices: &[RaisedVertex]) -> ([i16; 2], [i16; 2]) {
    let Some(first) = vertices.first() else { return ([0; 2], [0; 2]) };
    vertices.iter().fold((first.at, first.at), |(min, max), RaisedVertex { at, .. }| {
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

    /// Whether each run of a line climbs, and its places, in a tile where a
    /// meter is two units long.
    fn runs_of(line: &[At], pieces: u32) -> Vec<(bool, Vec<At>)> {
        let points: Vec<_> = line.iter().map(|&(x, y, _)| Point::new(x, y)).collect();
        let heights: Vec<_> = line.iter().map(|&(.., height)| height).collect();
        let place = |p: &Place| (p.at.x, p.at.y, p.height);
        runs(&points, &heights, false, 2.0, pieces)
            .iter()
            .map(|run| (run.climbs, run.places.iter().map(place).collect()))
            .collect()
    }

    /// Where a line goes straight up, or nearly, is a run of its own between
    /// those that go across.
    #[test]
    fn a_line_splits_where_it_climbs() {
        let line = [(0, 0, 0.0), (100, 0, 10.0), (100, 0, 60.0), (101, 0, 90.0), (300, 0, 90.0)];
        let expected = [
            (false, vec![(0, 0, 0.0), (100, 0, 10.0)]),
            (true, vec![(100, 0, 10.0), (100, 0, 60.0), (101, 0, 90.0)]),
            (false, vec![(101, 0, 90.0), (300, 0, 90.0)]),
        ];
        assert_eq!(runs_of(&line, 1), expected);
        let mast = [(5, 5, 0.0), (5, 5, 20.0)];
        assert_eq!(runs_of(&mast, 128), [(true, mast.to_vec())]);
        // A repeated position isn't a segment.
        assert_eq!(runs_of(&[(5, 5, 1.0), (5, 5, 1.0)], 1), []);
    }

    /// A ring goes back to its first point, whether or not it repeats it.
    #[test]
    fn a_ring_ends_where_it_starts() {
        let ring = [(0, 0), (100, 0), (100, 100)].map(|(x, y)| Point::new(x, y));
        let closed = [place(0, 0, 1.0), place(100, 0, 2.0), place(100, 100, 3.0), place(0, 0, 1.0)];
        let expected = [Run { climbs: false, places: closed.to_vec() }];
        assert_eq!(runs(&ring, &[1.0, 2.0, 3.0], true, 1.0, 1), expected);
        let ring = closed.map(|place| place.at);
        assert_eq!(runs(&ring, &[1.0, 2.0, 3.0, 1.0], true, 1.0, 1), expected);
    }

    /// Tiles beside each other cut a line where it crosses their edge, at the
    /// same height, so that both sample the ground there.
    #[test]
    fn neighbors_cut_a_line_at_their_edge() {
        let across = |x: i16| runs_of(&[(x - 1000, 0, 0.0), (x + 1000, 100, 200.0)], 8);
        let (left, right) = (across(EXTENT as i16), across(0));
        assert!(left[0].1.contains(&(EXTENT as i16, 50, 100.0)), "{left:?}");
        assert!(right[0].1.contains(&(0, 50, 100.0)), "{right:?}");
        // Not so close to a point that the piece would lose its direction.
        let short = [(-3, 0, 0.0), (500, 0, 0.0)];
        assert_eq!(runs_of(&short, 8), [(false, short.to_vec())]);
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
