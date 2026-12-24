//! Line meshes: a strip of triangles along a line, whose vertices hold the
//! directions to extrude and offset them in, so that the line shaders draw
//! one mesh at any line width, gap width and offset.

use glam::DVec2;
use mln_engine::draw::ground::FrameGround;
use mln_style::constants::{EXTENT, TILE_SIZE_D};
use mln_style::geometry::Point;
use mln_style::types::{HeightMode, LineCapType, LineJoinType};

use crate::layers::segments::{Indexed, VertexBuffer, doubled};
use crate::layers::subdivision::grid_crossings;

/// Whether a vertex is rounded or sharp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VertexRound {
    Sharp,
    Round,
}

impl From<VertexRound> for bool {
    fn from(r: VertexRound) -> bool {
        matches!(r, VertexRound::Round)
    }
}

/// Which side of the line a vertex is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VertexSide {
    Left,
    Right,
}

impl From<VertexSide> for bool {
    fn from(s: VertexSide) -> bool {
        matches!(s, VertexSide::Right)
    }
}

/// A vertex of a line mesh: its position, doubled, with the round and up
/// flags in the low bits, then its extrusion and distance along the line,
/// and the direction `line-offset` moves it in. The last two bytes pad the
/// vertex to the 4-byte stride that vertex buffers take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct LineLayoutVertex {
    pub(crate) a1: [i16; 2],
    pub(crate) a2: [u8; 4],
    pub(crate) a3: [i8; 2],
    padding: [u8; 2],
}

mln_engine::vertex_attributes!(LineLayoutVertex {
    a1 => "pos_normal": Short2,
    a2 => "data": UByte4,
    a3 => "offset_normal": Byte2,
});

impl LineLayoutVertex {
    /// The vertex at `at` that the shader moves by `extrude` times half the
    /// line's width, and by `offset` times its offset. `round` marks a round
    /// cap or join, and `side` distinguishes the two vertices at this point.
    /// `distance` is in the buffer's units, [`LINE_DISTANCE_SCALE`] of the
    /// distance along the line.
    fn new(at: Point<i16>, extrude: DVec2, offset: DVec2, round: VertexRound, side: VertexSide, distance: u32) -> Self {
        // In units of 1/63.
        let scale = |v: f64| (v * 63.0).round().clamp(-128.0, 127.0);
        let byte = |v: f64| (scale(v) + 128.0) as u8;
        LineLayoutVertex {
            a1: [doubled(at.x) | i16::from(bool::from(round)), doubled(at.y) | i16::from(bool::from(side))],
            // The distance's low 6 bits above two unused ones, then its high
            // 8 bits.
            a2: [byte(extrude.x), byte(extrude.y), ((distance & 0x3F) << 2) as u8, (distance >> 6) as u8],
            a3: [scale(offset.x) as i8, scale(offset.y) as i8],
            padding: [0; 2],
        }
    }
}

/// A vertex of a clipped line's mesh, for `line-gradient`: how far along
/// the clipped line it is, from 0 at its start to 1 at its end, and the row
/// of the tile's color ramp that covers the clipped line's part of the whole
/// line.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct LineProgressVertex {
    pub(crate) a1: [f32; 2],
}

mln_engine::vertex_attributes!(LineProgressVertex {
    a1 => "progress": Float2,
});

/// The distance along a line is stored in this fraction of tile units,
/// trading precision for range.
const LINE_DISTANCE_SCALE: f64 = 0.5;

/// The longest distance along a line, in tile units, that fits the buffer's
/// 14 bits.
const MAX_LINE_DISTANCE: f64 = (1 << 14) as f64 / LINE_DISTANCE_SCALE;

/// A corner whose half angle has a cosine under this, cos(37.5°), tilts a
/// dash pattern visibly, since its inner and outer edges have the same
/// distance along the line. Points [`SHARP_CORNER_OFFSET`] on either side
/// of it confine the tilt to that stretch.
const COS_HALF_SHARP_CORNER: f64 = 0.793_353_340_291_235_2;

/// How far from a sharp corner, in pixels, the points that confine its tilt
/// are.
const SHARP_CORNER_OFFSET: f64 = 15.0;

/// The angle each pie slice of a fake round join spans.
const DEGREES_PER_SLICE: f64 = 20.0;

/// The longest miter vector that `line-offset` moves a join along, as a
/// multiple of the offset: the longest that the offset's bytes hold.
const MAX_OFFSET_MITER_LENGTH: f64 = 2.0;

/// The miter lengths over which `line-offset` eases from a join's miter
/// vector to its vertices' own normals. The bisector of a turn this sharp
/// points along the line rather than across it, so a join offset along it
/// would move forward past its neighbors instead of to the side.
const OFFSET_FALLBACK: (f64, f64) = (3.0, 8.0);

/// How a line is meshed: the shape of its joins and caps, from its layout
/// properties.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LineOptions {
    /// Whether the line is a polygon's ring, which ends where it starts and
    /// has a join there instead of caps.
    pub(crate) closed: bool,
    pub(crate) join: LineJoinType,
    pub(crate) cap: LineCapType,
    pub(crate) miter_limit: f32,
    pub(crate) round_limit: f32,
    /// How many times the tile is magnified past its data's zoom.
    pub(crate) overscaling: u32,
    /// The part of the whole line that this one is. Distances along it are
    /// then fractions of the whole line rather than tile units, and its
    /// vertices also have [`LineProgressVertex`]es, which `line-gradient`
    /// reads.
    pub(crate) clip: Option<LineClip>,
}

impl Default for LineOptions {
    fn default() -> Self {
        LineOptions {
            closed: false,
            join: LineJoinType::Miter,
            cap: LineCapType::Butt,
            miter_limit: 2.0,
            round_limit: 1.05,
            overscaling: 1,
            clip: None,
        }
    }
}

/// The part of a whole line that a clipped line is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineClip {
    /// Where the clipped line starts and ends, as fractions of the whole
    /// line's length.
    pub(crate) start: f64,
    pub(crate) end: f64,
    /// The row of the tile's color ramp that covers `start` to `end`.
    pub(crate) row: u32,
}

/// A line position in tile coordinates and meters. Raised meshes keep
/// one per map vertex or viewport corner to sample the terrain.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Position {
    pub(crate) xy: [i16; 2],
    pub(crate) z: f32,
}

impl Position {
    fn new(p: Point<i16>, z: f32) -> Self {
        Self { xy: [p.x, p.y], z }
    }

    fn point(self) -> Point<i16> {
        Point::new(self.xy[0], self.xy[1])
    }

    fn map(self) -> DVec2 {
        DVec2::from_array(self.xy.map(f64::from))
    }

    fn distance(self, to: Self, units_per_meter: f64) -> f64 {
        let rise = (f64::from(to.z) - f64::from(self.z)) * units_per_meter;
        (self.map().distance_squared(to.map()) + rise * rise).sqrt()
    }

    fn interpolate(self, to: Self, t: f64) -> Self {
        let xy = self.map() + ((to.map() - self.map()) * t).round();
        let z = f64::from(self.z) * (1.0 - t) + f64::from(to.z) * t;
        Self { xy: [xy.x as i16, xy.y as i16], z: z as f32 }
    }

    fn normal(self, to: Self) -> Option<DVec2> {
        (to.map() - self.map()).try_normalize().map(DVec2::perp)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Center {
    at: Position,
    grid: bool,
}

impl Center {
    fn source(at: Position) -> Self {
        Self { at, grid: false }
    }
}

/// Terrain toggles trigger a new layout. Only ground offsets need the terrain grid.
pub(crate) fn pieces(mode: HeightMode, granularity: u32, terrain: bool) -> u32 {
    if terrain && mode == HeightMode::Ground { granularity.max(FrameGround::MESH_SIZE) } else { granularity }
}

/// Subdivides at the same grid as a flat line. A segment with no
/// horizontal length can still carry a change in height.
fn raised_positions(out: &mut Vec<Center>, line: &[Point<i16>], meters: &[f32], granularity: u32, closed: bool) {
    let mut positions = line.iter().zip(meters).map(|(&p, &z)| Position::new(p, z));
    let Some(first) = positions.next() else { return };
    out.push(Center::source(first));
    let cell_size = (f64::from(EXTENT) / f64::from(granularity.max(1))).floor().max(1.0);
    let mut start = first;
    for end in positions.chain(closed.then_some(first)) {
        if granularity >= 2 {
            grid_crossings(start.point(), end.point(), cell_size, |t, xy| {
                let xy = [xy.x as i16, xy.y as i16];
                // A grid corner can round both crossings to one position.
                if xy != end.xy && out.last().is_none_or(|p| p.at.xy != xy) {
                    out.push(Center { at: Position { xy, z: start.interpolate(end, t).z }, grid: true });
                }
            });
        }
        if end != start {
            out.push(Center::source(end));
        }
        start = end;
    }
}

/// A viewport corner shares a height sample with all the vertices up to
/// `end` (exclusive), including any pair that resets the dash distance.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ViewportCorner {
    pub(super) points: [Position; 3],
    pub(super) end: u32,
}

/// Static inputs for a join formed in screen space. Only the three heights
/// need updating when the terrain changes.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ViewportVertex {
    pub(super) pos_normal: [i16; 2],
    // Distance, minimum cosine, cap direction + 1, fraction along the join.
    pub(super) join: [u16; 4],
    neighbors: [i16; 4],
    lengths: [f32; 2],
}

mln_engine::vertex_attributes!(ViewportVertex {
    pos_normal => "pos_normal": Short2,
    join => "join_data": UShort4,
    neighbors => "neighbors": Short4,
    lengths => "lengths": Float2,
});

pub(super) struct Elevation<'a> {
    pub(super) meters: &'a [f32],
    pub(super) units_per_meter: f64,
    pub(super) granularity: u32,
}

pub(super) enum Output<'a> {
    Map { vertices: &'a mut Vec<LineLayoutVertex>, positions: Option<&'a mut Vec<Position>> },
    Viewport { vertices: &'a mut Vec<ViewportVertex>, corners: &'a mut Vec<ViewportCorner> },
}

#[derive(Default)]
pub(crate) struct LineScratch {
    points: Vec<Center>,
    pub(super) triangles: Vec<[u32; 3]>,
}

/// Adds the mesh of `line` to `output`, and packs its triangles for drawing
/// when requested. Queries use the strip indices in `scratch` directly.
/// A clipped line also adds a [`LineProgressVertex`] for each vertex to
/// `progress`. A line of fewer than two distinct points, or a ring of fewer
/// than three, adds nothing.
/// Returns the length in tile units for the color ramp of a clipped line.
pub(super) fn add_line(
    output: Output<'_>,
    progress: &mut Vec<LineProgressVertex>,
    triangles: Option<&mut Indexed<'_>>,
    scratch: &mut LineScratch,
    line: &[Point<i16>],
    options: &LineOptions,
    elevation: Option<Elevation<'_>>,
) -> f64 {
    scratch.triangles.clear();
    let points = &mut scratch.points;
    points.clear();
    let units_per_meter = if let Some(elevation) = elevation {
        raised_positions(points, line, elevation.meters, elevation.granularity, options.closed);
        elevation.units_per_meter
    } else {
        points.extend(line.iter().map(|&p| Center::source(Position::new(p, 0.0))));
        points.dedup();
        0.0
    };
    if options.closed && points.first() != points.last() {
        points.push(points[0]);
    }
    if points.len() < if options.closed { 4 } else { 2 } {
        return 0.0;
    }

    let clip = options
        .clip
        .map(|clip| Clip { clip, length: points.windows(2).map(|s| s[0].at.distance(s[1].at, units_per_meter)).sum() });
    let progress = clip.is_some().then_some(progress);
    let strip = Strip { triangles: &mut scratch.triangles, last: [None; 2], distance: 0.0, units_per_meter, clip };
    match output {
        Output::Map { vertices, positions } => {
            let first = vertices.len();
            let mut map = Builder { buffers: MapBuffers { vertices, positions, progress }, first, strip };
            map.add_line(points, options);
            if let Some(indexes) = triangles {
                indexes.add(&mut map.buffers, first, map.strip.triangles.iter().copied());
            }
        }
        Output::Viewport { vertices, corners } => {
            let first = vertices.len();
            let start = corners.len();
            let mut viewport = Builder {
                buffers: ViewportBuffers { vertices, corners, progress, first, corner_ids: Vec::new() },
                first,
                strip,
            };
            viewport.add_line(points, options);
            if let Some(indexes) = triangles {
                // Only oversized strips need random access to a vertex's corner.
                if viewport.buffers.vertices.len() - first > crate::layers::segments::MAX_SEGMENT_VERTICES {
                    for (i, corner) in viewport.buffers.corners.iter().enumerate().skip(start) {
                        viewport.buffers.corner_ids.resize(corner.end as usize - first, i as u32);
                    }
                }
                indexes.add(&mut viewport.buffers, first, viewport.strip.triangles.iter().copied());
            }
        }
    }
    clip.map_or(0.0, |clip| clip.length)
}

/// The part of the whole line a line is; see [`LineOptions::clip`].
#[derive(Clone, Copy)]
struct Clip {
    clip: LineClip,
    /// The line's length in tile units.
    length: f64,
}

/// How a line turns at a vertex.
struct Turn {
    /// The normals of the segments before and after the vertex.
    prev_normal: DVec2,
    next_normal: DVec2,
    /// The normal that bisects them: zero where the line turns back on
    /// itself.
    join_normal: DVec2,
    cos_half_angle: f64,
    /// How much longer than the line is wide a miter join is.
    miter_length: f64,
}

impl Turn {
    fn new(prev_normal: DVec2, next_normal: DVec2) -> Turn {
        let join_normal = (prev_normal + next_normal).normalize_or_zero();
        let cos_half_angle = join_normal.dot(next_normal);
        let miter_length = if cos_half_angle == 0.0 { f64::INFINITY } else { 1.0 / cos_half_angle };
        Turn { prev_normal, next_normal, join_normal, cos_half_angle, miter_length }
    }

    fn turns_left(&self) -> bool {
        self.prev_normal.perp_dot(self.next_normal) > 0.0
    }

    /// The direction `line-offset` moves the left vertex at this turn whose
    /// own normal is `normal`. The two offset segments meet on the bisector,
    /// a miter length out, so every vertex of a join moves there, up to
    /// [`MAX_OFFSET_MITER_LENGTH`] and easing back to `normal` past
    /// [`OFFSET_FALLBACK`]. Where the line goes straight on, or ends, that's
    /// the segment's normal.
    fn offset(&self, normal: DVec2) -> DVec2 {
        if self.miter_length <= OFFSET_FALLBACK.0 {
            return self.miter_offset();
        }
        self.miter_offset().lerp(normal, self.offset_fallback())
    }

    fn miter_offset(&self) -> DVec2 {
        self.join_normal * self.miter_length.min(MAX_OFFSET_MITER_LENGTH)
    }

    /// How far, from 0 to 1, [`OFFSET_FALLBACK`] eases this turn's offsets
    /// back to their vertices' normals.
    fn offset_fallback(&self) -> f64 {
        let (start, end) = OFFSET_FALLBACK;
        ((self.miter_length - start) / (end - start)).clamp(0.0, 1.0)
    }

    /// The direction `line-offset` moves the left vertex near this turn on
    /// the segment of `normal`, which [`Turn::offset`] would otherwise move
    /// past it, folding the line back on itself where it turns: across the
    /// segment by one offset, as any vertex of the segment, and along it as
    /// far as the join moves, up to what the offset's bytes hold.
    fn offset_near(&self, normal: DVec2) -> DVec2 {
        let miter = self.miter_offset();
        let max_along = (MAX_OFFSET_MITER_LENGTH * MAX_OFFSET_MITER_LENGTH - 1.0).sqrt();
        let along = (miter - normal * miter.dot(normal)).clamp_length_max(max_along);
        (normal + along).lerp(normal, self.offset_fallback())
    }
}

/// What a vertex of a line draws: a join of the segments on either side of
/// it, or a cap where the line ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Corner {
    Miter,
    /// A triangle that fills the gap on the outside of the turn.
    Bevel,
    /// A bevel too long for the extrusion's range, drawn across the corner
    /// instead.
    FlipBevel,
    /// A bevel of several triangles, which looks round at the widths lines
    /// are drawn at.
    FakeRound,
    /// A join or cap whose ends the fragment shader rounds.
    Round,
    Butt,
    Square,
}

impl Corner {
    /// The corner of a vertex where the line turns by `turn`: a join if
    /// `join`, and a cap otherwise.
    fn new(options: &LineOptions, join: bool, turn: &Turn) -> Corner {
        if !join {
            return match options.cap {
                LineCapType::Butt => Corner::Butt,
                LineCapType::Square => Corner::Square,
                LineCapType::Round => Corner::Round,
            };
        }
        let miter_length = turn.miter_length;
        let miter_limit = match options.join {
            LineJoinType::Round if miter_length >= f64::from(options.round_limit) => {
                return if miter_length <= 2.0 { Corner::FakeRound } else { Corner::Round };
            }
            LineJoinType::Bevel => 1.05,
            _ => f64::from(options.miter_limit),
        };
        if miter_length <= miter_limit {
            Corner::Miter
        } else if miter_length <= 2.0 {
            Corner::Bevel
        } else {
            // The extrusion reaches 128 / 63, about 2, times the width.
            Corner::FlipBevel
        }
    }
}

struct MapBuffers<'a> {
    vertices: &'a mut Vec<LineLayoutVertex>,
    positions: Option<&'a mut Vec<Position>>,
    progress: Option<&'a mut Vec<LineProgressVertex>>,
}

impl VertexBuffer for MapBuffers<'_> {
    fn len(&self) -> usize {
        self.vertices.len()
    }

    fn push_copy(&mut self, source: usize) {
        self.vertices.push_copy(source);
        if let Some(progress) = &mut self.progress {
            progress.push_copy(source);
        }
        if let Some(positions) = &mut self.positions {
            positions.push_copy(source);
        }
    }
}

struct ViewportBuffers<'a> {
    vertices: &'a mut Vec<ViewportVertex>,
    corners: &'a mut Vec<ViewportCorner>,
    progress: Option<&'a mut Vec<LineProgressVertex>>,
    first: usize,
    corner_ids: Vec<u32>,
}

impl VertexBuffer for ViewportBuffers<'_> {
    fn len(&self) -> usize {
        self.vertices.len()
    }

    fn push_copy(&mut self, source: usize) {
        self.vertices.push_copy(source);
        if let Some(progress) = &mut self.progress {
            progress.push_copy(source);
        }
        let points = self.corners[self.corner_ids[source - self.first] as usize].points;
        self.corners.push(ViewportCorner { points, end: self.vertices.len() as u32 });
    }
}

struct Builder<'a, B> {
    buffers: B,
    first: usize,
    strip: Strip<'a>,
}

/// Geometry-independent triangle and distance state of one line.
struct Strip<'a> {
    units_per_meter: f64,
    triangles: &'a mut Vec<[u32; 3]>,
    last: [Option<u32>; 2],
    distance: f64,
    clip: Option<Clip>,
}

impl Strip<'_> {
    fn vertex(&mut self, index: u32, progress: &mut Option<&mut Vec<LineProgressVertex>>) -> u32 {
        if let [Some(a), Some(b)] = self.last {
            self.triangles.push([a, b, index]);
        }
        let distance = match self.clip {
            // The fraction of the whole line, in the buffer's range.
            Some(Clip { clip, length }) => {
                let fraction = if length > 0.0 { self.distance / length } else { 0.0 };
                if let Some(progress) = progress {
                    progress.push(LineProgressVertex { a1: [fraction as f32, clip.row as f32] });
                }
                (fraction * (clip.end - clip.start) + clip.start) * (MAX_LINE_DISTANCE - 1.0)
            }
            None => self.distance,
        };
        (distance * LINE_DISTANCE_SCALE) as u32
    }

    fn reset(&mut self) -> bool {
        if self.clip.is_none() && self.distance > MAX_LINE_DISTANCE / 2.0 {
            self.distance = 0.0;
            true
        } else {
            false
        }
    }
}

impl<B> Builder<'_, B> {
    /// Advance along a segment, emitting pairs where the distance starts
    /// over before it exceeds the range of the dash attribute.
    fn advance(&mut self, mut from: Position, to: Position, mut emit: impl FnMut(&mut Self, [Position; 3])) {
        let mut length = from.distance(to, self.strip.units_per_meter);
        while self.strip.clip.is_none() && self.strip.distance + length >= MAX_LINE_DISTANCE {
            // Just past half the range, where the next pair starts it over.
            let step = (MAX_LINE_DISTANCE / 2.0 - self.strip.distance + 1.0).max(1.0);
            let reset = from.interpolate(to, step / length);
            // Bound the work even if a source gives astronomical heights,
            // or the step is smaller than one unit of height precision.
            if length > 128.0 * MAX_LINE_DISTANCE || reset == from {
                length %= MAX_LINE_DISTANCE - self.strip.distance;
                break;
            }
            self.strip.distance += from.distance(reset, self.strip.units_per_meter);
            emit(self, [from, reset, to]);
            from = reset;
            length = from.distance(to, self.strip.units_per_meter);
        }
        self.strip.distance += length;
    }
}

impl Builder<'_, ViewportBuffers<'_>> {
    fn add_line(&mut self, points: &[Center], options: &LineOptions) {
        // The shader fans these pairs across a round join.
        const ROUND_JOIN: u32 = 6;
        let n = points.len();
        let closed = options.closed;
        let (pairs, miter_limit) = match options.join {
            LineJoinType::Miter => (2, f64::from(options.miter_limit)),
            LineJoinType::Round => (ROUND_JOIN, f64::from(options.round_limit)),
            LineJoinType::Bevel => (2, 1.05),
        };
        // An outer miter fits when cos(half angle) >= 1/limit. Use 65534
        // so the default 2 is exact and reserve 65535 for limits below 1.
        let threshold = if miter_limit < 1.0 { u16::MAX } else { (65534.0 / miter_limit).round() as u16 };
        for (i, center) in points.iter().enumerate() {
            let at = center.at;
            let before = i.checked_sub(1).or(closed.then(|| n - 2)).map(|i| points[i].at);
            let after = points.get(i + 1).or(closed.then(|| &points[1])).map(|p| p.at);
            if i > 0 {
                self.advance(points[i - 1].at, at, |builder, points| {
                    builder.corner(points, threshold, 1, LineCapType::Butt);
                });
            }
            // A grid sample can bend on terrain or the globe. Reserve the
            // fine round fan for authored turns.
            let count = if center.grid && pairs == ROUND_JOIN { 3 } else { pairs };
            self.corner([before.unwrap_or(at), at, after.unwrap_or(at)], threshold, count, options.cap);
        }
    }

    fn corner(&mut self, points: [Position; 3], threshold: u16, pairs: u32, cap: LineCapType) {
        let [a, at, b] = points;
        let lengths = [a, b].map(|p| at.distance(p, self.strip.units_per_meter) as f32);
        let first = self.strip.last[1].is_none();
        let mut pair = |along: u16, turn: u16, round: bool| {
            loop {
                for side in [0, 1] {
                    let index = (self.buffers.vertices.len() - self.first) as u32;
                    let distance = self.strip.vertex(index, &mut self.buffers.progress);
                    self.buffers.vertices.push(ViewportVertex {
                        pos_normal: [doubled(at.xy[0]) | i16::from(round), doubled(at.xy[1]) | side],
                        join: [distance as u16, threshold, along, turn],
                        neighbors: [a.xy[0], a.xy[1], b.xy[0], b.xy[1]],
                        lengths,
                    });
                    self.strip.last = [self.strip.last[1], Some(index)];
                }
                if !self.strip.reset() {
                    break;
                }
            }
        };
        if a == at || b == at {
            let round = cap == LineCapType::Round;
            if a == at && cap != LineCapType::Butt {
                pair(0, 0, round);
            }
            pair(1, 0, false);
            if b == at && cap != LineCapType::Butt {
                pair(2, 0, round);
            }
        } else {
            // A ring starts with the outgoing pair. The closing corner
            // emits the full fan at the end of the strip.
            let start = if first { pairs - 1 } else { 0 };
            for i in start..pairs {
                let turn = (f64::from(i) * 63.0 / f64::from((pairs - 1).max(1))).round() as u16;
                pair(1, turn, false);
            }
        }
        self.buffers.corners.push(ViewportCorner { points, end: self.buffers.vertices.len() as u32 });
    }
}

impl Builder<'_, MapBuffers<'_>> {
    fn map_segment(&mut self, from: Position, to: Position, normal: DVec2) {
        self.advance(from, to, |builder, [_, reset, _]| {
            builder.add_pair(reset, normal, normal, 0.0, 0.0, VertexRound::Sharp);
        });
    }

    /// Adds the vertices of `points`, which have no repeated point and
    /// repeat the first at the end of a ring.
    fn add_line(&mut self, points: &[Center], options: &LineOptions) {
        let n = points.len();
        let closed = options.closed;
        let sharp_corner_offset = match options.overscaling.max(1) {
            overscaling @ ..=16 => SHARP_CORNER_OFFSET * f64::from(EXTENT) / (TILE_SIZE_D * f64::from(overscaling)),
            _ => 0.0,
        };

        // A ring's first point follows the one before its last, which is
        // the first again. An open line goes straight on past its ends.
        let mut prev = closed.then(|| points[n - 2].at);
        // Vertical runs borrow their incoming width direction, or the
        // outgoing one at the start. A wholly vertical line has no map
        // direction, so give it an east-west width.
        let mut normals = points.windows(2).filter_map(|pair| pair[0].at.normal(pair[1].at));
        let mut prev_normal = if closed { normals.next_back() } else { normals.next() }.unwrap_or(DVec2::X);
        for (i, &Center { at, .. }) in points.iter().enumerate() {
            let next = points.get(i + 1).map(|p| p.at).or_else(|| closed.then(|| points[1].at));
            let next_normal = next.and_then(|next| at.normal(next)).unwrap_or(prev_normal);
            let turn = Turn::new(prev_normal, next_normal);
            let join = prev.is_some() && next.is_some();
            let corner = Corner::new(options, join, &turn);
            // Past 16× overscaling a sharp corner gets no points around it,
            // which would land on the corner, offset apart from it.
            let sharp = join && turn.cos_half_angle < COS_HALF_SHARP_CORNER && sharp_corner_offset > 0.0;

            if let Some(mut from) = prev {
                // A ring's first corner leaves this to its last.
                if sharp
                    && i > 0
                    && let length = from.map().distance(at.map())
                    && length > 2.0 * sharp_corner_offset
                {
                    let before = at.interpolate(from, sharp_corner_offset / length);
                    self.map_segment(from, before, prev_normal);
                    self.add_pair(before, prev_normal, turn.offset_near(prev_normal), 0.0, 0.0, VertexRound::Sharp);
                    from = before;
                }
                if i == 0 {
                    // A ring's first corner starts as far along as its
                    // closing edge, which its last corner draws, in the
                    // range the distance's bits hold.
                    self.strip.distance =
                        (self.strip.distance + from.distance(at, self.strip.units_per_meter)) % MAX_LINE_DISTANCE;
                } else {
                    self.map_segment(from, at, prev_normal);
                }
            }

            self.add_corner(corner, at, i > 0, next.is_some(), &turn);
            prev = Some(at);

            if let Some(next) = next
                && sharp
                // A ring's last corner leaves this to its first.
                && i + 1 < n
                && let length = at.map().distance(next.map())
                && length > 2.0 * sharp_corner_offset
            {
                let after = at.interpolate(next, sharp_corner_offset / length);
                self.map_segment(at, after, next_normal);
                self.add_pair(after, next_normal, turn.offset_near(next_normal), 0.0, 0.0, VertexRound::Sharp);
                prev = Some(after);
            }
            prev_normal = next_normal;
        }
    }

    /// Adds the vertices of `corner` at `at`: those that end the segment
    /// before it, if `ends`, and those that start the one after it, if
    /// `starts`.
    fn add_corner(&mut self, corner: Corner, at: Position, ends: bool, starts: bool, turn: &Turn) {
        let Turn { prev_normal, next_normal, join_normal, miter_length, .. } = *turn;
        match corner {
            Corner::Miter => {
                let normal = join_normal * miter_length;
                self.add_pair(at, normal, turn.offset(normal), 0.0, 0.0, VertexRound::Sharp);
            }
            Corner::FlipBevel => {
                let normal = if miter_length > 100.0 {
                    // The segments are almost parallel.
                    -next_normal
                } else {
                    let direction = if turn.turns_left() { -1.0 } else { 1.0 };
                    let bevel_length =
                        miter_length * (prev_normal + next_normal).length() / (prev_normal - next_normal).length();
                    join_normal.perp() * bevel_length * direction
                };
                self.add_pair(at, normal, turn.offset(normal), 0.0, 0.0, VertexRound::Sharp);
                self.add_pair(at, -normal, turn.offset(-normal), 0.0, 0.0, VertexRound::Sharp);
            }
            Corner::Bevel | Corner::FakeRound => {
                let turns_left = turn.turns_left();
                let offset = -(miter_length * miter_length - 1.0).sqrt();
                let (left, right) = if turns_left { (offset, 0.0) } else { (0.0, offset) };
                if ends {
                    self.add_pair(at, prev_normal, turn.offset(prev_normal), left, right, VertexRound::Sharp);
                }
                if corner == Corner::FakeRound {
                    self.add_pie_slices(at, turn);
                }
                self.add_pair(at, next_normal, turn.offset(next_normal), -left, -right, VertexRound::Sharp);
            }
            Corner::Butt | Corner::Square | Corner::Round => {
                let round = if corner == Corner::Round { VertexRound::Round } else { VertexRound::Sharp };
                let end = if corner == Corner::Butt { 0.0 } else { 1.0 };
                if ends {
                    let offset = turn.offset(prev_normal);
                    if round == VertexRound::Round {
                        self.add_pair(at, prev_normal, offset, 0.0, 0.0, VertexRound::Sharp);
                    }
                    self.add_pair(at, prev_normal, offset, end, end, round);
                    if end != 0.0 {
                        // The cap ends this strip.
                        self.strip.last = [None; 2];
                    }
                }
                if starts {
                    let offset = turn.offset(next_normal);
                    self.add_pair(at, next_normal, offset, -end, -end, round);
                    if round == VertexRound::Round {
                        self.add_pair(at, next_normal, offset, 0.0, 0.0, VertexRound::Sharp);
                    }
                }
            }
        }
    }

    /// Fills the outside of a turn with pie slices of about
    /// [`DEGREES_PER_SLICE`] each.
    fn add_pie_slices(&mut self, at: Position, turn: &Turn) {
        let approx_angle = 2.0 * (2.0 - 2.0 * turn.cos_half_angle).sqrt();
        let slices = (approx_angle.to_degrees() / DEGREES_PER_SLICE).round() as u32;
        let cos_angle = turn.prev_normal.dot(turn.next_normal);
        let turns_left = turn.turns_left();
        let (side, sign) = if turns_left { (VertexSide::Right, -1.0) } else { (VertexSide::Left, 1.0) };
        // A fake round join is never sharp enough to ease its offset back.
        let offset = turn.miter_offset() * sign;
        for m in 1..slices {
            let mut t = f64::from(m) / f64::from(slices);
            if t != 0.5 {
                // An approximation of spherical interpolation, from
                // https://observablehq.com/@mourner/approximating-geometric-slerp
                let t2 = t - 0.5;
                let a = 1.0904 + cos_angle * (-3.2452 + cos_angle * (3.55645 - cos_angle * 1.43519));
                let b = 0.848_013 + cos_angle * (-1.06021 + cos_angle * 0.215_638);
                t += t * t2 * (t - 1.0) * (a * t2 * t2 + b);
            }
            let normal = turn.prev_normal.lerp(turn.next_normal, t).normalize();
            let slice = self.push(at, normal * sign, offset, VertexRound::Sharp, side);
            // Each slice fans out from the vertex on the inside of the turn.
            self.strip.last[usize::from(turns_left)] = Some(slice);
        }
    }

    /// Adds a vertex on each side of the line at `at`, extruded along
    /// `normal`, and moved back along the line by `end_left` and `end_right`
    /// times the extrusion: forward for a negative one. `line-offset` moves
    /// the left vertex along `offset` and the right one along its opposite.
    fn add_pair(
        &mut self,
        at: Position,
        normal: DVec2,
        offset: DVec2,
        end_left: f64,
        end_right: f64,
        round: VertexRound,
    ) {
        let along = normal.perp();
        for (extrude, offset, side) in [
            (normal - along * end_left, offset, VertexSide::Left),
            (-normal - along * end_right, -offset, VertexSide::Right),
        ] {
            let vertex = self.push(at, extrude, offset, round, side);
            self.strip.last = [self.strip.last[1], Some(vertex)];
        }

        if self.strip.reset() {
            self.add_pair(at, normal, offset, end_left, end_right, round);
        }
    }

    fn push(&mut self, at: Position, extrude: DVec2, offset: DVec2, round: VertexRound, side: VertexSide) -> u32 {
        let index = (self.buffers.vertices.len() - self.first) as u32;
        let distance = self.strip.vertex(index, &mut self.buffers.progress);
        self.buffers.vertices.push(LineLayoutVertex::new(at.point(), extrude, offset, round, side, distance));
        if let Some(positions) = &mut self.buffers.positions {
            positions.push(at);
        }
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdivision_interpolates_z_at_tile_edges_and_keeps_climbs() {
        let mut positions = Vec::new();
        let line = [Point::new(-10, 20), Point::new(10, 20), Point::new(10, 20)];
        raised_positions(&mut positions, &line, &[-5.0, 15.0, 60.0], 2, false);
        assert_eq!(
            positions.iter().map(|p| p.at).collect::<Vec<_>>(),
            [
                Position::new(line[0], -5.0),
                Position::new(Point::new(0, 20), 5.0),
                Position::new(line[1], 15.0),
                Position::new(line[2], 60.0),
            ]
        );
    }

    #[test]
    fn a_vertical_run_contributes_to_progress_in_ground_units() {
        let line = [Point::new(0, 0), Point::new(0, 0), Point::new(6, 0)];
        let mut positions = Vec::new();
        let mut progress = Vec::new();
        let mut triangles = Indexed { indexes: &mut Vec::new(), segments: &mut Vec::new() };
        let options = LineOptions { clip: Some(LineClip { start: 0.1, end: 0.9, row: 2 }), ..LineOptions::default() };
        let elevation = Elevation { meters: &[-1.0, 2.0, 2.0], units_per_meter: 2.0, granularity: 1 };
        let length = add_line(
            Output::Map { vertices: &mut Vec::new(), positions: Some(&mut positions) },
            &mut progress,
            Some(&mut triangles),
            &mut LineScratch::default(),
            &line,
            &options,
            Some(elevation),
        );
        assert_eq!(length, 12.0);
        assert!(positions.iter().zip(&progress).any(|(p, v)| *p == Position::new(line[1], 2.0) && v.a1 == [0.5, 2.0]));
    }

    #[test]
    fn distance_resets_keep_a_climbs_height_and_bound_work_for_extreme_z() {
        let line = [Point::new(0, 0); 2];
        for top in [80_000.0, f32::MAX] {
            let mut positions = Vec::new();
            let mut triangles = Indexed { indexes: &mut Vec::new(), segments: &mut Vec::new() };
            let elevation = Elevation { meters: &[0.0, top], units_per_meter: 1.0, granularity: 1 };
            add_line(
                Output::Map { vertices: &mut Vec::new(), positions: Some(&mut positions) },
                &mut Vec::new(),
                Some(&mut triangles),
                &mut LineScratch::default(),
                &line,
                &LineOptions::default(),
                Some(elevation),
            );
            assert!(positions.len() < 1000);
            assert_eq!(positions.first().unwrap().z, 0.0);
            assert_eq!(positions.last().unwrap().z, top);
            if top == 80_000.0 {
                assert!(positions.iter().any(|p| p.z > 0.0 && p.z < top));
            }
        }
    }

    /// Where the shader moves the vertices of `line` on `side` for an offset
    /// of `offset` tile units, in the order the mesh adds them.
    fn offset_vertices(line: &[Point<i16>], offset: f64, side: VertexSide) -> Vec<DVec2> {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut triangles = Indexed { indexes: &mut indexes, segments: &mut segments };
        let options = LineOptions::default();
        add_line(
            Output::Map { vertices: &mut vertices, positions: None },
            &mut Vec::new(),
            Some(&mut triangles),
            &mut LineScratch::default(),
            line,
            &options,
            None,
        );
        // The right vertices' offsets are the opposite of the left ones'.
        let sign = if side == VertexSide::Left { 1.0 } else { -1.0 };
        vertices
            .iter()
            .filter(|v| (v.a1[1] & 1 == 1) == bool::from(side))
            .map(|v| {
                let at = DVec2::new(f64::from(v.a1[0] >> 1), f64::from(v.a1[1] >> 1));
                at + DVec2::new(f64::from(v.a3[0]), f64::from(v.a3[1])) / 63.0 * offset * sign
            })
            .collect()
    }

    #[rstest::rstest]
    #[case::map(false)]
    #[case::viewport(true)]
    fn a_clipped_line_too_large_for_a_segment_keeps_its_heights_and_progress(#[case] viewport: bool) {
        // A line of 64,000 points out along y = 0 and back along y = 1000,
        // two vertices each: more than a segment draws, so later segments
        // draw copies of its vertices.
        let out = (-16_000..16_000).map(|x| Point::new(x, 0));
        let back = (-16_000..16_000).rev().map(|x| Point::new(x, 1000));
        let line: Vec<_> = out.chain(back).collect();
        let (mut vertices, mut progress, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut triangles = Indexed { indexes: &mut indexes, segments: &mut segments };
        let options = LineOptions { clip: Some(LineClip { start: 0.25, end: 0.5, row: 5 }), ..LineOptions::default() };
        let mut positions = Vec::new();
        let meters: Vec<_> = line.iter().map(|p| f32::from(p.x) + f32::from(p.y)).collect();
        let (mut facing, mut corners) = (Vec::new(), Vec::new());
        let output = if viewport {
            Output::Viewport { vertices: &mut facing, corners: &mut corners }
        } else {
            Output::Map { vertices: &mut vertices, positions: Some(&mut positions) }
        };
        let elevation = Elevation { meters: &meters, units_per_meter: 1.0, granularity: 1 };
        add_line(
            output,
            &mut progress,
            Some(&mut triangles),
            &mut LineScratch::default(),
            &line,
            &options,
            Some(elevation),
        );
        assert!(segments.len() > 1);
        let vertices: Vec<_> = if viewport {
            for corner in corners {
                let [a, at, b] = corner.points;
                for vertex in &facing[positions.len()..corner.end as usize] {
                    assert_eq!(vertex.neighbors, [a.xy[0], a.xy[1], b.xy[0], b.xy[1]]);
                }
                positions.resize(corner.end as usize, at);
                for p in [a, b] {
                    assert_eq!(p.z, f32::from(p.xy[0]) + f32::from(p.xy[1]));
                }
            }
            facing.iter().map(|v| v.pos_normal).collect()
        } else {
            vertices.iter().map(|v| v.a1).collect()
        };
        assert_eq!(positions.len(), vertices.len());
        for (vertex, point) in vertices.iter().zip(positions) {
            let [x, y] = vertex.map(|v| v >> 1);
            assert_eq!(point, Position { xy: [x, y], z: f32::from(x) + f32::from(y) });
        }

        // How far along the line a point of it is.
        let distance = |x: f64, y: f64| match y {
            0.0 => x + 16_000.0,
            1000.0 => 31_999.0 + 1000.0 + (15_999.0 - x),
            _ => 31_999.0 + y,
        };
        assert_eq!(progress.len(), vertices.len());
        for (vertex, progress) in vertices.iter().zip(&progress) {
            let (x, y) = (f64::from(vertex[0] >> 1), f64::from(vertex[1] >> 1));
            let [along, row] = progress.a1;
            assert!((f64::from(along) - distance(x, y) / 64_998.0).abs() < 1e-6, "{x} {y} {along}");
            assert_eq!(row, 5.0);
        }
    }

    /// A segment longer than what the distance's bits hold past where it
    /// starts over gets vertices along it where it does: each vertex holds
    /// the distance along the line from the last one where it started over.
    /// A ring's long closing edge gets them once, where its last corner
    /// draws it, and the ring's mesh starts at its first point.
    #[test]
    fn the_distance_along_a_line_starts_over_before_it_wraps() {
        let open = vec![(-8384, 0), (8000, 0), (16_383, 14_520)];
        let ring = vec![(-8192, -8192), (-8192, 16_383), (16_383, 16_383), (-8192, -8192)];
        for (points, closed) in [(open, false), (ring, true)] {
            let line: Vec<_> = points.iter().map(|&(x, y)| Point::new(x, y)).collect();
            let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
            let mut triangles = Indexed { indexes: &mut indexes, segments: &mut segments };
            let options = LineOptions { closed, ..LineOptions::default() };
            add_line(
                Output::Map { vertices: &mut vertices, positions: None },
                &mut Vec::new(),
                Some(&mut triangles),
                &mut LineScratch::default(),
                &line,
                &options,
                None,
            );

            let mut left = vertices.iter().filter(|v| v.a1[1] & 1 == 1).map(|v| {
                let at = DVec2::new(f64::from(v.a1[0] >> 1), f64::from(v.a1[1] >> 1));
                let packed = u32::from(v.a2[2] >> 2) | u32::from(v.a2[3]) << 6;
                (at, f64::from(packed) / LINE_DISTANCE_SCALE)
            });
            let point = |(x, y): (i16, i16)| DVec2::new(f64::from(x), f64::from(y));
            let mut last = left.next().expect("a vertex");
            assert_eq!(last.0, point(points[0]), "{points:?}");
            let mut starts_over = 0;
            for (at, distance) in left {
                if distance == 0.0 {
                    starts_over += usize::from(at == last.0);
                } else {
                    let expected = last.1 + at.distance(last.0);
                    let off = (distance - expected).abs();
                    assert!(off <= 1.0 / LINE_DISTANCE_SCALE, "{distance} at {at}, not {expected}, in {points:?}");
                }
                last = (at, distance);
            }
            assert_eq!(last.0, point(points[points.len() - 1]), "{points:?}");
            assert!(starts_over >= 2, "{starts_over} in {points:?}");
        }
    }

    #[test]
    fn an_offset_line_turns_where_its_offset_segments_meet() {
        // A right angle: its sharp corner adds a vertex 240 units before and
        // after it, which an offset of 512 moves past the corner on the
        // inside of the turn unless they move along the line with it.
        let line = [Point::new(0, 0), Point::new(1000, 0), Point::new(1000, 1000)];
        let expected = [(0.0, 512.0), (248.0, 512.0), (488.0, 512.0), (488.0, 752.0), (488.0, 1000.0)];
        for side in [VertexSide::Left, VertexSide::Right] {
            let vertices = offset_vertices(&line, 512.0, side);
            assert_eq!(vertices, expected.map(|(x, y)| DVec2::new(x, y)), "{side:?}");
        }
    }
}
