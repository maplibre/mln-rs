//! What a layer draws in 3D as the view shows it, for its queries.

use glam::Vec2;

/// A point as the view shows it: in pixels from the view's bottom left, and
/// how far from the camera.
#[derive(Clone, Copy)]
pub(crate) struct Shown {
    pub(crate) at: Vec2,
    pub(crate) distance: f64,
}

/// How far from the camera `query` meets the flat `face`: for a point, where
/// its line of sight meets the face's plane, through the first corners that
/// span it; for a polygon, the face's nearest corner. Infinite for a face
/// with no span.
pub(crate) fn distance_to_face(query: &[Vec2], face: &[Shown]) -> f64 {
    let [point] = query else {
        return face.iter().map(|p| p.distance).fold(f64::INFINITY, f64::min);
    };
    let Some((a, rest)) = face.split_first() else {
        return f64::INFINITY;
    };
    let Some(i) = rest.iter().position(|b| b.at != a.at) else {
        return f64::INFINITY;
    };
    let b = rest[i];
    // The inverse of the distance runs linearly across the view.
    let (p, ab) = (point.as_dvec2() - a.at.as_dvec2(), b.at.as_dvec2() - a.at.as_dvec2());
    for c in &rest[i + 1..] {
        let ac = c.at.as_dvec2() - a.at.as_dvec2();
        let (ab_ab, ab_ac, ac_ac) = (ab.dot(ab), ab.dot(ac), ac.dot(ac));
        let denominator = ab_ab * ac_ac - ab_ac * ab_ac;
        let v = (ac_ac * p.dot(ab) - ab_ac * p.dot(ac)) / denominator;
        let w = (ab_ab * p.dot(ac) - ab_ac * p.dot(ab)) / denominator;
        let u = 1.0 - v - w;
        let inverse = u / a.distance + v / b.distance + w / c.distance;
        let distance = 1.0 / inverse;
        if distance.is_finite() && distance > 0.0 {
            return distance;
        }
    }
    f64::INFINITY
}
