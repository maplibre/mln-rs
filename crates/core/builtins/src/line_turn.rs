//! Join geometry shared by line clipping and layout.

use glam::DVec2;

/// The longest miter vector that `line-offset` moves a join along, as a
/// multiple of the offset: the longest that the offset's bytes hold.
const MAX_OFFSET_MITER_LENGTH: f64 = 2.0;

/// The miter lengths over which `line-offset` eases from a join's miter
/// vector to its vertices' own normals. The bisector of a turn this sharp
/// points along the line rather than across it, so a join offset along it
/// would move forward past its neighbors instead of to the side.
const OFFSET_FALLBACK: (f64, f64) = (3.0, 8.0);

/// How a line turns at a vertex.
pub(crate) struct Turn {
    /// The normals of the segments before and after the vertex.
    pub(crate) prev_normal: DVec2,
    pub(crate) next_normal: DVec2,
    /// The normal that bisects them: zero where the line turns back on
    /// itself.
    pub(crate) join_normal: DVec2,
    #[cfg(feature = "layer-line")]
    pub(crate) cos_half_angle: f64,
    /// How much longer than the line is wide a miter join is.
    pub(crate) miter_length: f64,
}

impl Turn {
    pub(crate) fn new(prev_normal: DVec2, next_normal: DVec2) -> Turn {
        let join_normal = (prev_normal + next_normal).normalize_or_zero();
        let cos_half_angle = join_normal.dot(next_normal);
        let miter_length = if cos_half_angle == 0.0 { f64::INFINITY } else { 1.0 / cos_half_angle };
        Turn {
            prev_normal,
            next_normal,
            join_normal,
            #[cfg(feature = "layer-line")]
            cos_half_angle,
            miter_length,
        }
    }

    /// Change in the combined length of the two segments for a unit
    /// offset. The join moves along the incoming tangent and back
    /// along the outgoing one.
    pub(crate) fn offset_distance(&self) -> f64 {
        let incoming = -self.prev_normal.perp();
        let outgoing = -self.next_normal.perp();
        incoming.dot(self.offset(self.prev_normal)) - outgoing.dot(self.offset(self.next_normal))
    }

    #[cfg(feature = "layer-line")]
    pub(crate) fn turns_left(&self) -> bool {
        self.prev_normal.perp_dot(self.next_normal) > 0.0
    }

    /// The direction `line-offset` moves the left vertex at this turn whose
    /// own normal is `normal`. The two offset segments meet on the bisector,
    /// a miter length out, so every vertex of a join moves there, up to
    /// [`MAX_OFFSET_MITER_LENGTH`] and easing back to `normal` past
    /// [`OFFSET_FALLBACK`]. Where the line goes straight on, or ends, that's
    /// the segment's normal.
    pub(crate) fn offset(&self, normal: DVec2) -> DVec2 {
        if self.miter_length <= OFFSET_FALLBACK.0 {
            return self.miter_offset();
        }
        self.miter_offset().lerp(normal, self.offset_fallback())
    }

    pub(crate) fn miter_offset(&self) -> DVec2 {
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
    #[cfg(feature = "layer-line")]
    pub(crate) fn offset_near(&self, normal: DVec2) -> DVec2 {
        let miter = self.miter_offset();
        let max_along = (MAX_OFFSET_MITER_LENGTH * MAX_OFFSET_MITER_LENGTH - 1.0).sqrt();
        let along = (miter - normal * miter.dot(normal)).clamp_length_max(max_along);
        (normal + along).lerp(normal, self.offset_fallback())
    }
}
