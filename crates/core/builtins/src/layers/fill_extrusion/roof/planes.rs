//! The roofs laid out over a frame: each is the lowest of a few planes
//! over the frame's rectangle, cut by the polygon's outline.

use std::f64::consts::PI;

use glam::DVec2;
use mln_style::geometry::Point;
use mln_style::types::FillExtrusionRoofShapeType;
use smallvec::SmallVec;

use super::{Direction, Footprint, Frame, Piece, Surface, Work, clip, crossing, local, radial, snap};
use crate::layers::tessellator::Tessellator;

/// How far up a half-hipped roof its gable ends rise before they hip.
const HALF_HIP: f64 = 0.5;

/// How far in from the eaves a gambrel's slope breaks, in half-widths, and
/// how far up the roof: with the roof as high as its half-width, the lower
/// slope is 60° and the upper 30°.
pub(super) const GAMBREL_INSET: f64 = 0.366;
pub(super) const GAMBREL_BREAK: f64 = 0.634;

/// The same of a mansard, in half-spans: a steeper lower slope under a
/// shallower top.
pub(super) const MANSARD_INSET: f64 = 0.3;
pub(super) const MANSARD_BREAK: f64 = 0.75;

/// Where a saltbox's ridge is, in half-widths from the middle toward the
/// short slope.
const SALTBOX_RIDGE: f64 = 1.0 / 3.0;

/// The sloped part of a flat-topped saltbox, as a fraction of the half-span.
pub(super) const SALTBOX_INSET: f64 = 0.5;

/// The planes a round roof's vault is made of.
const ROUND_PLANES: usize = 12;

/// How close to a line a point is on it, in fractions of the roof's height.
const ON_LINE: f64 = 1e-9;

/// A plane of a roof: how far up the roof it is at a point, `at` at the
/// origin and rising by `gradient` per unit.
#[derive(Clone, Copy, Debug)]
struct Plane {
    at: f64,
    gradient: DVec2,
}

impl Plane {
    fn fraction(&self, point: DVec2) -> f64 {
        self.at + self.gradient.dot(point)
    }

    /// The lines where the profile bends, from the eaves toward the apex.
    fn rings(self, profile: &radial::Profile) -> impl Iterator<Item = (DVec2, f64)> {
        profile.windows(3).map(move |steps| (self.gradient, steps[1].0 - self.at))
    }
}

/// The two planes that fall by `slope` per unit either way along `axis`
/// from a ridge `rise` above where they are `extent` from it.
fn falling(axis: DVec2, extent: f64, slope: f64, rise: f64) -> [Plane; 2] {
    let at = rise + slope * extent;
    [Plane { at, gradient: -axis * slope }, Plane { at, gradient: axis * slope }]
}

/// The planes of a roof of `shape` in a frame whose half sides are `half_u`
/// along the ridge and `half_v` across it, from its center, with x along the
/// ridge and y the way the main slope faces.
fn shape_planes(shape: FillExtrusionRoofShapeType, half_u: f64, half_v: f64) -> SmallVec<[Plane; ROUND_PLANES]> {
    use FillExtrusionRoofShapeType::{
        Cone, Dome, DoubleSaltbox, Flat, Gabled, Gambrel, HalfHipped, Hipped, Mansard, Onion, Pyramidal,
        QuadrupleSaltbox, Round, Saltbox, SideHalfHipped, SideHipped, Skillion,
    };
    let (along, across) = (DVec2::X, DVec2::Y);
    let span = half_u.min(half_v);
    let mut planes = SmallVec::new();
    match shape {
        Flat => {}
        // From the top over the back wall down to the wall it faces.
        Skillion => planes.push(Plane { at: 0.5, gradient: across * (-0.5 / half_v) }),
        Gabled => planes.extend(falling(across, half_v, 1.0 / half_v, 0.0)),
        // The same pitch on every side.
        Hipped => {
            planes.extend(falling(across, half_v, 1.0 / span, 0.0));
            planes.extend(falling(along, half_u, 1.0 / span, 0.0));
        }
        // On a radial roof these planes measure inset from the frame.
        // The profile gives the actual height at that inset.
        Pyramidal | Dome | Cone | Onion => {
            planes.extend(falling(across, half_v, 1.0 / half_v, 0.0));
            planes.extend(falling(along, half_u, 1.0 / half_u, 0.0));
        }
        // The hips rise from partway up the gables at the main slopes'
        // pitch. A frame too short for them to reach the ridge is as high
        // as they get.
        HalfHipped => {
            let top = (HALF_HIP + half_u / half_v).min(1.0);
            let sides = falling(across, half_v, 1.0 / half_v, 0.0);
            let hips = falling(along, half_u, 1.0 / half_v, HALF_HIP);
            planes.extend(
                sides.into_iter().chain(hips).map(|plane| Plane { at: plane.at / top, gradient: plane.gradient / top }),
            );
        }
        SideHipped | SideHalfHipped => {
            planes.extend(falling(across, half_v, 1.0 / half_v, 0.0));
            let rise = if shape == SideHalfHipped { HALF_HIP } else { 0.0 };
            // Keep the ridge at least halfway across a short frame.
            let slope = (1.0 / half_v).max((1.0 - rise) / half_u);
            planes.push(Plane { at: rise + slope * half_u, gradient: -along * slope });
        }
        Gambrel => {
            let inset = GAMBREL_INSET * half_v;
            planes.extend(falling(across, half_v, GAMBREL_BREAK / inset, 0.0));
            planes.extend(falling(across, half_v - inset, (1.0 - GAMBREL_BREAK) / (half_v - inset), GAMBREL_BREAK));
        }
        Mansard => {
            let inset = MANSARD_INSET * span;
            let (lower, upper) = (MANSARD_BREAK / inset, (1.0 - MANSARD_BREAK) / (span - inset));
            planes.extend(falling(across, half_v, lower, 0.0));
            planes.extend(falling(across, half_v - inset, upper, MANSARD_BREAK));
            planes.extend(falling(along, half_u, lower, 0.0));
            planes.extend(falling(along, half_u - inset, upper, MANSARD_BREAK));
        }
        // The long slope faces the roof's direction.
        Saltbox => {
            let ridge = -SALTBOX_RIDGE * half_v;
            planes.push(Plane { at: half_v / (half_v - ridge), gradient: across * (-1.0 / (half_v - ridge)) });
            planes.push(Plane { at: half_v / (half_v + ridge), gradient: across * (1.0 / (half_v + ridge)) });
        }
        DoubleSaltbox | QuadrupleSaltbox => {
            let run = if shape == DoubleSaltbox { half_v } else { span };
            let slope = 1.0 / (SALTBOX_INSET * run);
            planes.extend(falling(across, half_v, slope, 0.0));
            if shape == QuadrupleSaltbox {
                planes.extend(falling(along, half_u, slope, 0.0));
            }
            planes.push(Plane { at: 1.0, gradient: DVec2::ZERO });
        }
        // The chords of half an ellipse over the width.
        Round => planes.extend((0..ROUND_PLANES).map(|i| {
            let angle = |i: usize| PI * i as f64 / ROUND_PLANES as f64;
            let (from, to) = (angle(i), angle(i + 1));
            let slope = (to.sin() - from.sin()) / (half_v * (to.cos() - from.cos()));
            Plane { at: from.sin() - slope * half_v * from.cos(), gradient: across * slope }
        })),
    }
    planes
}

/// A face of a roof of planes: the part of the frame where one plane is the
/// lowest, which is convex.
struct Face {
    plane: Plane,
    /// The lines the face ends at, each where another plane is as low: the
    /// face is where `normal · p <= offset` for each.
    edges: SmallVec<[(DVec2, f64); 4]>,
}

/// A roof of planes over a frame.
struct Planes {
    planes: SmallVec<[Plane; ROUND_PLANES]>,
    faces: SmallVec<[Face; ROUND_PLANES]>,
    profile: Option<radial::Profile>,
}

impl Planes {
    /// The roof of `shape` over `frame`.
    fn new(shape: FillExtrusionRoofShapeType, frame: &Frame) -> Planes {
        use FillExtrusionRoofShapeType::{Cone, Dome, Onion};
        let profile = matches!(shape, Cone | Dome | Onion).then_some(radial::profile(shape));
        // From the frame's axes to the polygon's.
        let mut planes = shape_planes(shape, frame.half_u, frame.half_v);
        for plane in &mut planes {
            let gradient = frame.u * plane.gradient.x + frame.v * plane.gradient.y;
            *plane = Plane { at: plane.at - gradient.dot(frame.center), gradient };
        }
        // A little more than the frame, so that the polygon's vertices on
        // its sides are inside.
        let around = frame.corners(1.0);
        let faces = (0..planes.len()).filter_map(|k| {
            let plane = planes[k];
            // Where each other plane is as low as this one.
            let lines = (0..planes.len())
                .filter(|&j| j != k)
                .map(|j| (j, plane.gradient - planes[j].gradient, planes[j].at - plane.at));
            let mut region = Piece::from_slice(&around);
            for (j, normal, offset) in lines.clone() {
                if normal == DVec2::ZERO {
                    // A plane as low all over, which the first of the
                    // two is the face of, or lower.
                    if offset < 0.0 || (offset == 0.0 && j < k) {
                        return None;
                    }
                    continue;
                }
                region = clip(&region, normal, offset);
            }
            // The lines the face has a side on: the others pass it by.
            let edges = lines
                .filter(|&(_, normal, offset)| {
                    let on = |p: DVec2| (normal.dot(p) - offset).abs() <= ON_LINE;
                    normal != DVec2::ZERO
                        && (0..region.len()).any(|i| on(region[i]) && on(region[(i + 1) % region.len()]))
                })
                .map(|(_, normal, offset)| (normal, offset))
                .collect();
            (region.len() >= 3).then_some(Face { plane, edges })
        });
        let faces = faces.collect();
        Planes { planes, faces, profile }
    }

    /// How far up the roof it is at `point`.
    fn fraction(&self, point: DVec2) -> f64 {
        let depth = self.planes.iter().map(|plane| plane.fraction(point)).fold(f64::INFINITY, f64::min).clamp(0.0, 1.0);
        self.profile.as_ref().map_or(depth, |profile| radial::sample(profile, depth).0)
    }

    /// Adds to `stops` the points between `a` and `b` where the roof over
    /// the edge from one to the other bends at a face boundary or profile ring.
    fn bends(&self, a: DVec2, b: DVec2, stops: &mut Vec<DVec2>) {
        for face in &self.faces {
            // The part of the edge in the face, and the lines it ends at.
            let (mut from, mut to) = (0.0, 1.0);
            let (mut enters, mut leaves) = (None, None);
            for &(normal, offset) in &face.edges {
                let (at_a, at_b) = (normal.dot(a) - offset, normal.dot(b) - offset);
                if at_a <= 0.0 && at_b <= 0.0 {
                    continue;
                }
                if at_a >= 0.0 && at_b >= 0.0 {
                    to = -1.0;
                    break;
                }
                let t = at_a / (at_a - at_b);
                if at_a > 0.0 && t > from {
                    (from, enters) = (t, Some((normal, offset)));
                } else if at_a < 0.0 && t < to {
                    (to, leaves) = (t, Some((normal, offset)));
                }
            }
            if from < to {
                stops.extend(
                    [enters, leaves].into_iter().flatten().map(|(normal, offset)| crossing(a, b, normal, offset)),
                );
                if let Some(profile) = &self.profile {
                    for (normal, offset) in face.plane.rings(profile) {
                        let (at_a, at_b) = (normal.dot(a) - offset, normal.dot(b) - offset);
                        if at_a == at_b {
                            continue;
                        }
                        let t = at_a / (at_a - at_b);
                        if from < t && t < to {
                            stops.push(crossing(a, b, normal, offset));
                        }
                    }
                }
            }
        }
    }
}

/// The horizontal distance over which the roof rises to its top.
fn run(shape: FillExtrusionRoofShapeType, frame: &Frame) -> f64 {
    use FillExtrusionRoofShapeType::{
        DoubleSaltbox, Gabled, Gambrel, HalfHipped, QuadrupleSaltbox, Round, Saltbox, SideHalfHipped, SideHipped,
        Skillion,
    };
    match shape {
        Skillion => 2.0 * frame.half_v,
        Gabled | HalfHipped | SideHipped | SideHalfHipped | Gambrel | Saltbox | Round => frame.half_v,
        DoubleSaltbox => SALTBOX_INSET * frame.half_v,
        QuadrupleSaltbox => SALTBOX_INSET * frame.half_span(),
        _ => frame.half_span(),
    }
}

/// Builds the roof of `shape` over `footprint`, laid out over its frame,
/// oriented by `direction`, into `surface`. `false` for a
/// polygon without a frame.
pub(super) fn build(
    footprint: &Footprint<'_>,
    shape: FillExtrusionRoofShapeType,
    direction: Direction,
    frame: Option<Frame>,
    surface: &mut Surface<'_>,
    work: &mut Work,
    tessellator: &mut Tessellator,
) -> bool {
    let Some(frame) = frame.or_else(|| Frame::of(footprint.outer(), direction, &mut work.hull, &mut work.sorted))
    else {
        return false;
    };
    let roof = Planes::new(shape, &frame);
    if roof.faces.is_empty() {
        return false;
    }

    // Each triangle of the polygon, cut into the faces it lies in.
    work.tessellated.clear();
    work.tessellated.extend(footprint.points.iter().map(|p| Point::new(p.x, p.y)));
    work.triangulate(footprint.ring_ends, tessellator);
    for face in &roof.faces {
        surface.start_face();
        for triangle in &work.triangles {
            let mut piece = Piece::from_slice(&triangle.map(|i| footprint.points[i as usize]));
            for &(normal, offset) in &face.edges {
                piece = clip(&piece, normal, offset);
            }
            if piece.is_empty() {
                continue;
            }
            if let Some(steps) = &roof.profile {
                let vertex = |&p: &DVec2| {
                    let depth = face.plane.fraction(p);
                    let (height, slope) = radial::sample(steps, depth);
                    // Interpolate the gradients of the two corner spokes
                    // across this side of the shrinking rectangle.
                    let d = frame.center - p;
                    let u = frame.u / frame.half_u;
                    let v = frame.v / frame.half_v;
                    let gradient = if depth < 1.0 - ON_LINE {
                        (u * d.dot(u) + v * d.dot(v)) / (2.0 * (1.0 - depth))
                    } else {
                        face.plane.gradient
                    };
                    (p, height, gradient * slope)
                };
                // Clip to the side once, then split only at rings this piece crosses.
                for (normal, offset) in face.plane.rings(steps) {
                    if piece.iter().all(|&p| normal.dot(p) >= offset) {
                        continue;
                    }
                    if piece.iter().all(|&p| normal.dot(p) <= offset) {
                        break;
                    }
                    let band = clip(&piece, normal, offset);
                    surface.polygon(band.iter().map(vertex));
                    piece = clip(&piece, -normal, -offset);
                }
                surface.polygon(piece.iter().map(vertex));
                continue;
            }
            surface.polygon(piece.iter().map(|&p| {
                let depth = face.plane.fraction(p);
                // Light the vault with the ellipse's tangent on both sides
                // of each join. At the vertical eaves use the first chord.
                let gradient = if shape == FillExtrusionRoofShapeType::Round {
                    let y = (p - frame.center).dot(frame.v) / frame.half_v;
                    let z = (1.0 - y * y).max(0.0).sqrt().max((PI / (2 * ROUND_PLANES) as f64).tan());
                    frame.v * (-y / (frame.half_v * z))
                } else {
                    face.plane.gradient
                };
                (p, depth, gradient)
            }));
        }
    }

    // The walls rise to the roof, with a vertex wherever it bends over them:
    // also where a bend is at the same whole tile unit as the vertex before
    // it, higher up, as the surface is there.
    let (outline, rises) = (&mut surface.roof.outline, &mut surface.roof.rises);
    outline.resize_with(footprint.polygon.len(), Vec::new);
    for (vertices, ring) in outline.iter_mut().zip(footprint.polygon) {
        vertices.clear();
        for (i, &vertex) in ring.iter().enumerate() {
            let a = local(vertex, footprint.origin);
            vertices.push(vertex);
            rises.push(roof.fraction(a) as f32);
            let Some(&next) = ring.get(i + 1) else { continue };
            let b = local(next, footprint.origin);
            let next_rise = roof.fraction(b) as f32;
            work.stops.clear();
            roof.bends(a, b, &mut work.stops);
            work.stops.sort_unstable_by(|p, q| p.distance_squared(a).total_cmp(&q.distance_squared(a)));
            for &stop in &work.stops {
                let (at, rise) = (snap(stop, footprint.origin), roof.fraction(stop) as f32);
                let last = vertices.last().copied().zip(rises.last().copied());
                if last != Some((at, rise)) && (at, rise) != (next, next_rise) {
                    vertices.push(at);
                    rises.push(rise);
                }
            }
        }
    }
    // The roof's top is the highest it gets over the polygon, which the
    // outline may cut below the frame's: with the same slopes, over a
    // shorter run.
    let roof = &mut *surface.roof;
    let top = roof.vertices.iter().map(|vertex| vertex.fraction).fold(0.0, f32::max);
    if top <= 0.0 {
        return false;
    }
    if top < 1.0 {
        for vertex in &mut roof.vertices {
            vertex.fraction = (vertex.fraction / top).min(1.0);
            vertex.gradient /= top;
        }
        for rise in &mut roof.rises {
            *rise = (*rise / top).min(1.0);
        }
    }
    roof.run = run(shape, &frame) * f64::from(top);
    true
}
