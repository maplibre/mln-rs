use glam::Vec2;
use mln_engine::query::IndexedSubfeature;
use mln_engine::text::PositionedIcon;
use mln_engine::text::glyph::Shaping;
use mln_style::feature::GeometryCoordinate;
use mln_style::math::deg2radf;
use mln_style::padding::Padding;

use crate::layers::symbol::anchor::{Anchor, segments, vertex_behind};
use crate::layers::symbol::pool::PoolRange;

#[derive(Clone, Copy, Debug, PartialEq, mln_wire::Wire)]
pub(crate) struct CollisionBox {
    /// the box is centered around the anchor point
    pub(crate) anchor: Vec2,

    // distances to the edges from the anchor
    pub(crate) x1: f32,
    pub(crate) y1: f32,
    pub(crate) x2: f32,
    pub(crate) y2: f32,

    pub(crate) signed_distance_from_anchor: f32,
}

impl CollisionBox {
    #[must_use]
    pub(crate) fn new(anchor: Vec2, x1: f32, y1: f32, x2: f32, y2: f32, signed_distance_from_anchor: f32) -> Self {
        CollisionBox { anchor, x1, y1, x2, y2, signed_distance_from_anchor }
    }
}

/// How a feature's collision shapes are represented.
#[derive(Clone, Copy, Debug, PartialEq, mln_wire::Wire)]
pub(crate) enum LineCollision {
    /// Not along a line: `boxes` holds a single box around the anchor.
    None,
    /// Pre-built circles along the line in `boxes`, for a label centred on
    /// its anchor with no line offset, whose unflipped and flipped spans
    /// match.
    Prebuilt,
    /// Circles built at placement time along the label's projected glyph
    /// path, each with this `radius` in tile units. Used when the label is
    /// off-centre along its line or has a line offset, so its span depends
    /// on the view's flip or offset path.
    AlongPath { radius: f32 },
}

#[derive(Clone, Debug, mln_wire::Wire)]
pub(crate) struct CollisionFeature {
    /// The feature's boxes, in its bucket's `SymbolInstancePools`.
    pub(crate) boxes: PoolRange,
    pub(crate) indexed_feature: IndexedSubfeature,
    pub(crate) line_collision: LineCollision,
}

impl CollisionFeature {
    #[must_use]
    pub(crate) fn along_line(&self) -> bool {
        self.line_collision != LineCollision::None
    }
}

/// How a label's shaped box is sized and placed as its collision box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoxLayout {
    /// Tile units per shaping unit.
    pub(crate) scale: f32,
    /// The padding around the scaled box, in tile units.
    pub(crate) padding: Padding,
    /// The label's rotation in degrees. A rotated label at a point collides
    /// as its rotated box's envelope.
    pub(crate) rotate: f32,
}

/// The line a label follows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AlongLine<'a> {
    pub(crate) line: &'a [GeometryCoordinate],
    /// The tile's overscaling, which adds collision circles beyond the
    /// label's ends for the labels that grow as a pitched map shows them
    /// farther away.
    pub(crate) overscaling: f32,
    /// `text-offset` / `text-radial-offset`, in `ONE_EM` units.
    pub(crate) offset: [f32; 2],
}

impl CollisionFeature {
    /// The collision feature of shaped text: a box around `anchor`, or
    /// circles along the line for text that follows one.
    #[must_use]
    pub(crate) fn new_text(
        anchor: &Anchor,
        shaped_text: &Shaping,
        along_line: Option<AlongLine<'_>>,
        layout: &BoxLayout,
        indexed_feature: &IndexedSubfeature,
        pool: &mut Vec<CollisionBox>,
    ) -> Self {
        let bounds = shaped_text.bounds;
        let label = LabelBox::new(bounds.left, bounds.top, bounds.right, bounds.bottom)
            .map(|label| label.scaled(layout.scale).padded(&layout.padding));
        Self::new(anchor, label, along_line, layout, indexed_feature, pool)
    }

    /// The collision feature of a shaped icon: a box around `anchor`, also
    /// for icons that follow a line or the map's rotation, on the grounds
    /// that most icons are close enough to square. An icon fitted to its text
    /// collides with its fitted size.
    #[must_use]
    pub(crate) fn new_icon(
        anchor: &Anchor,
        shaped_icon: Option<&PositionedIcon>,
        layout: &BoxLayout,
        indexed_feature: &IndexedSubfeature,
        pool: &mut Vec<CollisionBox>,
    ) -> Self {
        let label = shaped_icon.and_then(|shaped_icon| {
            let bounds = shaped_icon.text_fit_bounds();
            let collision_padding = shaped_icon.collision_padding;
            let scale = layout.scale;
            LabelBox::new(bounds.left, bounds.top, bounds.right, bounds.bottom).map(|label| {
                label.scaled(scale).padded(&layout.padding).padded(&Padding::new(
                    collision_padding.top * scale,
                    collision_padding.right * scale,
                    collision_padding.bottom * scale,
                    collision_padding.left * scale,
                ))
            })
        });
        Self::new(anchor, label, None, layout, indexed_feature, pool)
    }

    fn new(
        anchor: &Anchor,
        label: Option<LabelBox>,
        along_line: Option<AlongLine<'_>>,
        layout: &BoxLayout,
        indexed_feature: &IndexedSubfeature,
        pool: &mut Vec<CollisionBox>,
    ) -> Self {
        let (boxes, line_collision) = match (label, along_line) {
            (None, Some(_)) => (PoolRange::at_end(pool), LineCollision::Prebuilt),
            (None, None) => (PoolRange::at_end(pool), LineCollision::None),
            (Some(label), Some(along_line)) => {
                let size = label.max - label.min;
                if size.y > 0.0 {
                    let diameter = size.y.max(10.0 * layout.scale);
                    let centered = along_line.offset == [0.0, 0.0] && (label.min.x + label.max.x).abs() <= 1e-3;
                    if centered {
                        let start = pool.len();
                        push_line_circles(along_line, anchor, size.x, diameter, pool);
                        (PoolRange::new(start, pool.len()), LineCollision::Prebuilt)
                    } else {
                        (PoolRange::at_end(pool), LineCollision::AlongPath { radius: diameter / 2.0 })
                    }
                } else {
                    (PoolRange::at_end(pool), LineCollision::Prebuilt)
                }
            }
            (Some(label), None) => {
                let label = if layout.rotate == 0.0 { label } else { label.rotated_envelope(deg2radf(layout.rotate)) };
                let start = pool.len();
                pool.push(CollisionBox::new(anchor.point, label.min.x, label.min.y, label.max.x, label.max.y, 0.0));
                (PoolRange::new(start, pool.len()), LineCollision::None)
            }
        };
        CollisionFeature { boxes, indexed_feature: indexed_feature.clone(), line_collision }
    }
}

/// A label's box, relative to its anchor.
#[derive(Clone, Copy, Debug)]
struct LabelBox {
    min: Vec2,
    max: Vec2,
}

impl LabelBox {
    /// The box with these edges, or `None` for a label without one, whose
    /// edges are all 0.
    fn new(left: f32, top: f32, right: f32, bottom: f32) -> Option<Self> {
        let label = LabelBox { min: Vec2::new(left, top), max: Vec2::new(right, bottom) };
        (label.min != Vec2::ZERO || label.max != Vec2::ZERO).then_some(label)
    }

    fn scaled(self, scale: f32) -> Self {
        LabelBox { min: self.min * scale, max: self.max * scale }
    }

    fn padded(self, padding: &Padding) -> Self {
        LabelBox {
            min: self.min - Vec2::new(padding.left, padding.top),
            max: self.max + Vec2::new(padding.right, padding.bottom),
        }
    }

    /// The axis-aligned envelope of the box turned by `angle` radians.
    fn rotated_envelope(self, angle: f32) -> Self {
        let rotation = Vec2::from_angle(angle);
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for corner in [self.min, Vec2::new(self.max.x, self.min.y), Vec2::new(self.min.x, self.max.y), self.max] {
            let r = rotation.rotate(corner);
            min = min.min(r);
            max = max.max(r);
        }
        LabelBox { min, max }
    }
}

/// Pushes the collision circles, as square boxes of `diameter`, of a label of
/// `length` along the line at `anchor`. The circles cover the label and,
/// spaced out more and more, some of the line beyond each end, to collide
/// labels that grow as a pitched map shows them farther away. None if the
/// line doesn't reach back to the label's start.
fn push_line_circles(
    along_line: AlongLine<'_>,
    anchor: &Anchor,
    length: f32,
    diameter: f32,
    out: &mut Vec<CollisionBox>,
) {
    let AlongLine { line, overscaling, .. } = along_line;
    let radius = diameter / 2.0;
    let label_circles = ((length / radius).floor() as i32).max(1);
    // Overscaled tiles get more padding circles, slowly, to keep their cost
    // down.
    let padding_circles = (label_circles as f32 * (1.0 + 0.4 * overscaling.log2()) / 2.0).floor() as i32;

    // The circles' centers, as distances along the line from the anchor. The
    // label's circles are `radius` apart, from one whose edge is on the
    // label's start; the padding circles are twice as far apart.
    let first_center = -length / 2.0 + radius;

    // Walk back far enough for the padding circles over an eighth of the
    // label's length before its start.
    let segment = anchor.segment.unwrap_or(0);
    let (start, behind) = vertex_behind(line, anchor.point, segment, length / 2.0 + length / 8.0 - radius);
    let line_start = -behind;

    if line_start > first_center {
        return;
    }
    let mut segments = segments(&line[start..]);
    let Some((mut a, mut b)) = segments.next() else {
        return;
    };
    let mut segment_start = line_start;
    let mut segment_length = a.distance(b);
    for i in -padding_circles..label_circles + padding_circles {
        let offset = i as f32 * radius;
        let mut center = first_center + offset;
        if offset < 0.0 {
            center += offset;
        }
        if offset > length {
            center += offset - length;
        }
        if center < line_start {
            continue;
        }
        while segment_start + segment_length < center {
            segment_start += segment_length;
            let Some(next) = segments.next() else {
                return;
            };
            (a, b) = next;
            segment_length = a.distance(b);
        }
        let point = a + (b - a) * ((center - segment_start) / segment_length);
        // Use a circle within a radius of the anchor even for a label
        // without length. Scale the others' distances a bit for some
        // conservative padding in choosing which circles to use.
        let signed_distance = if center.abs() < radius { 0.0 } else { center * 0.8 };
        out.push(CollisionBox::new(point, -radius, -radius, radius, radius, signed_distance));
    }
}

#[cfg(test)]
fn line_circles(along_line: AlongLine<'_>, anchor: &Anchor, length: f32, diameter: f32) -> Vec<CollisionBox> {
    let mut out = Vec::new();
    push_line_circles(along_line, anchor, length, diameter, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use mln_style::geometry::Point;

    use super::*;

    #[test]
    fn line_circles_cover_the_label_and_space_out_beyond_it() {
        let line = [Point::new(0, 0), Point::new(100, 0)];
        let anchor = Anchor::new(50.0, 0.0, 0.0, Some(0));
        let circles = line_circles(AlongLine { line: &line, overscaling: 1.0, offset: [0.0; 2] }, &anchor, 20.0, 10.0);

        let centers: Vec<_> = circles.iter().map(|circle| circle.anchor.x.round()).collect();
        assert_eq!(centers, [25.0, 35.0, 45.0, 50.0, 55.0, 60.0, 65.0, 75.0]);
        let distances: Vec<_> = circles.iter().map(|circle| circle.signed_distance_from_anchor).collect();
        assert_eq!(distances, [-20.0, -12.0, -4.0, 0.0, 4.0, 8.0, 12.0, 20.0]);
        assert!(circles.iter().all(|circle| (circle.x1, circle.y1, circle.x2, circle.y2) == (-5.0, -5.0, 5.0, 5.0)));
    }

    #[test]
    fn line_circles_stop_at_the_line_ends() {
        let line = [Point::new(0, 0), Point::new(58, 0)];
        let anchor = Anchor::new(50.0, 0.0, 0.0, Some(0));
        let circles = line_circles(AlongLine { line: &line, overscaling: 1.0, offset: [0.0; 2] }, &anchor, 20.0, 10.0);
        assert_eq!(
            circles.into_iter().map(|circle| circle.anchor.x.round()).collect::<Vec<_>>(),
            [25.0, 35.0, 45.0, 50.0, 55.0]
        );

        // The circles reach back only to the first vertex an eighth of the
        // label's length before its start.
        let line = [Point::new(0, 0), Point::new(40, 0), Point::new(100, 0)];
        let anchor = Anchor::new(50.0, 0.0, 0.0, Some(1));
        let circles = line_circles(AlongLine { line: &line, overscaling: 1.0, offset: [0.0; 2] }, &anchor, 20.0, 10.0);
        assert_eq!(
            circles.into_iter().map(|circle| circle.anchor.x.round()).collect::<Vec<_>>(),
            [45.0, 50.0, 55.0, 60.0, 65.0, 75.0]
        );

        // Not even the label reaches back to the line's start.
        let anchor = Anchor::new(4.0, 0.0, 0.0, Some(0));
        assert_eq!(
            line_circles(AlongLine { line: &line, overscaling: 1.0, offset: [0.0; 2] }, &anchor, 20.0, 10.0).len(),
            0
        );
    }

    #[test]
    fn off_centre_or_offset_line_labels_use_along_path_collision() {
        use std::sync::Arc;

        use mln_engine::placement::Overlap;
        use mln_engine::text::glyph::Bounds;

        let line = [Point::new(0, 0), Point::new(100, 0)];
        let layout = BoxLayout { scale: 1.0, padding: Padding::uniform(2.0), rotate: 0.0 };
        let indexed = IndexedSubfeature {
            index: 0,
            source_layer_name: Arc::from(""),
            bucket_leader_id: Arc::from(""),
            sort_index: 0,
            bucket_instance_id: 0,
            collision_group_id: 0,
            overlap_mode: Overlap::Never,
            stands_at: None,
        };
        let shaping = |left: f32, right: f32| Shaping {
            bounds: Bounds { left, top: -12.0, right, bottom: 12.0 },
            ..Shaping::default()
        };

        let cases = [
            ("centred un-offset", Anchor::new(50.0, 0.0, 0.0, Some(0)), -20.0, 20.0, [0.0, 0.0], false),
            ("left-anchored", Anchor::new(50.0, 0.0, 0.0, Some(0)), 0.0, 40.0, [0.0, 0.0], true),
            ("right-anchored", Anchor::new(50.0, 0.0, 0.0, Some(0)), -40.0, 0.0, [0.0, 0.0], true),
            ("x-offset", Anchor::new(50.0, 0.0, 0.0, Some(0)), -10.0, 30.0, [10.0, 0.0], true),
            ("y-offset", Anchor::new(50.0, 0.0, 0.0, Some(0)), -20.0, 20.0, [0.0, 12.0], true),
            // Left-anchored shifted back by half-length cancels bounds.left + bounds.right,
            // but line_offset.x does not mirror on flip so it still needs AlongPath.
            ("cancelling x-offset", Anchor::new(50.0, 0.0, 0.0, Some(0)), -20.0, 20.0, [-20.0, 0.0], true),
            // Anchor right at line start: Prebuilt would emit 0 circles, AlongPath still keeps its radius.
            ("left-anchored at line start", Anchor::new(0.0, 0.0, 0.0, Some(0)), 0.0, 40.0, [0.0, 0.0], true),
        ];

        for (case, anchor, left, right, offset, expect_along_path) in cases {
            let mut pool = Vec::new();
            let feature = CollisionFeature::new_text(
                &anchor,
                &shaping(left, right),
                Some(AlongLine { line: &line, overscaling: 1.0, offset }),
                &layout,
                &indexed,
                &mut pool,
            );
            if expect_along_path {
                assert_eq!(feature.line_collision, LineCollision::AlongPath { radius: 14.0 }, "{case}");
                assert!(pool.is_empty(), "{case}: AlongPath should not populate pre-built boxes");
            } else {
                assert_eq!(feature.line_collision, LineCollision::Prebuilt, "{case}");
                assert!(!pool.is_empty(), "{case}: Prebuilt should populate pre-built boxes");
            }
        }
    }
}
