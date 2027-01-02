use std::collections::{BTreeMap, BTreeSet};

use glam::DVec2;
use mln_style::geometry::Point;
use mln_style::types::FillExtrusionRoofShapeType::{
    self, Cone, Dome, DoubleSaltbox, Gabled, Gambrel, HalfHipped, Hipped, Mansard, Onion, Pyramidal, QuadrupleSaltbox,
    Round, Saltbox, SideHalfHipped, SideHipped, Skillion,
};
use rstest::rstest;

use super::{Direction, Roof, build};
use crate::layers::tessellator::Tessellator;

const PITCHED: [FillExtrusionRoofShapeType; 16] = [
    Skillion,
    Gabled,
    Hipped,
    HalfHipped,
    Pyramidal,
    Mansard,
    Gambrel,
    Saltbox,
    Round,
    Dome,
    SideHipped,
    SideHalfHipped,
    DoubleSaltbox,
    QuadrupleSaltbox,
    Cone,
    Onion,
];

fn ring(points: &[(i16, i16)]) -> Vec<Point<i16>> {
    let mut ring: Vec<Point<i16>> = points.iter().map(|&(x, y)| Point::new(x, y)).collect();
    ring.extend(ring.first().copied());
    ring
}

fn rectangle(x: i16, y: i16, width: i16, depth: i16) -> Vec<Point<i16>> {
    ring(&[(x, y), (x + width, y), (x + width, y + depth), (x, y + depth)])
}

fn l_shape() -> Vec<Point<i16>> {
    ring(&[(100, 100), (300, 100), (300, 180), (180, 180), (180, 300), (100, 300)])
}

fn build_roof(polygon: &[Vec<Point<i16>>], shape: FillExtrusionRoofShapeType, direction: Direction) -> Option<Roof> {
    let mut out = Roof::default();
    build(polygon, shape, direction, &mut Tessellator::default(), &mut out)?;
    Some(out)
}

fn roof(polygon: &[Vec<Point<i16>>], shape: FillExtrusionRoofShapeType, facing: Option<DVec2>) -> Option<Roof> {
    build_roof(polygon, shape, facing.map_or(Direction::Along, Direction::Facing))
}

/// The vertices of `roof`'s outline, each with how far up the roof its wall
/// rises.
fn outline(roof: &Roof) -> Vec<Vec<(Point<i16>, f32)>> {
    roof.rings().map(|(ring, rises)| ring.iter().copied().zip(rises.iter().copied()).collect()).collect()
}

/// Signed projected area. The underside of an overhang cancels
/// the part of the upper surface beyond the walls.
fn area(roof: &Roof) -> f64 {
    let at = |i: u32| {
        let p = roof.vertices[i as usize].at;
        DVec2::new(f64::from(p.x), f64::from(p.y))
    };
    roof.triangles.iter().map(|&[a, b, c]| (at(c) - at(a)).perp_dot(at(b) - at(a)) / 2.0).sum()
}

/// Checks that `roof` closes the top of its polygon's walls: every edge of
/// its surface is shared by two of its triangles at the same heights, or by
/// one and the top of a wall, which the outline has. A triangle that stands
/// upright, which the surface has facing both ways, counts once.
fn assert_closed(roof: &Roof, label: &str) {
    type Corner = (i16, i16, i32);
    let corner = |at: Point<i16>, fraction: f32| -> Corner { (at.x, at.y, (fraction * 4096.0).round() as i32) };
    let mut edges: BTreeMap<(Corner, Corner), u32> = BTreeMap::new();
    let mut add = |a: Corner, b: Corner| {
        if a != b {
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    };
    let mut triangles = BTreeSet::new();
    for triangle in &roof.triangles {
        let mut corners = triangle.map(|i| {
            let vertex = roof.vertices[i as usize];
            corner(vertex.at, vertex.fraction)
        });
        corners.sort_unstable();
        if triangles.insert(corners) {
            for i in 0..3 {
                add(corners[i], corners[(i + 1) % 3]);
            }
        }
    }
    for ring in outline(roof) {
        for edge in ring.windows(2) {
            add(corner(edge[0].0, edge[0].1), corner(edge[1].0, edge[1].1));
        }
    }
    let open: Vec<_> = edges.into_iter().filter(|&(_, count)| count % 2 != 0).collect();
    assert!(open.is_empty(), "{label}: {} open edges, such as {:?}", open.len(), &open[..open.len().min(4)]);
}

#[rstest]
fn a_roof_closes_the_top_of_its_walls(
    #[values(
        Skillion,
        Gabled,
        Hipped,
        HalfHipped,
        Pyramidal,
        Mansard,
        Gambrel,
        Saltbox,
        Round,
        Dome,
        SideHipped,
        SideHalfHipped,
        DoubleSaltbox,
        QuadrupleSaltbox,
        Cone,
        Onion
    )]
    shape: FillExtrusionRoofShapeType,
    #[values(
        "rectangle",
        "odd rectangle",
        "l shape",
        "u shape",
        "courtyard",
        "two courtyards",
        "turned",
        "octagon",
        "small",
        "tiny"
    )]
    polygon: &str,
) {
    let rings = match polygon {
        "rectangle" => vec![rectangle(100, 100, 200, 120)],
        // Its ridge and its center are on half units.
        "odd rectangle" => vec![rectangle(7, 11, 201, 101)],
        "l shape" => vec![l_shape()],
        "u shape" => vec![ring(&[(0, 0), (300, 0), (300, 200), (220, 200), (220, 80), (80, 80), (80, 200), (0, 200)])],
        "courtyard" => vec![rectangle(100, 100, 300, 300), {
            let mut hole = rectangle(200, 200, 100, 100);
            hole.reverse();
            hole
        }],
        "two courtyards" => vec![
            rectangle(0, 0, 400, 200),
            {
                let mut hole = rectangle(40, 40, 100, 120);
                hole.reverse();
                hole
            },
            {
                let mut hole = rectangle(240, 50, 100, 110);
                hole.reverse();
                hole
            },
        ],
        "turned" => vec![ring(&[(100, 40), (260, 160), (200, 240), (40, 120)])],
        // Their steepest faces are narrower than a tile unit.
        "small" => vec![rectangle(100, 100, 20, 20)],
        "tiny" => vec![ring(&[(100, 100), (109, 101), (108, 108), (101, 107)])],
        _ => vec![ring(&[(60, 0), (140, 0), (200, 60), (200, 140), (140, 200), (60, 200), (0, 140), (0, 60)])],
    };
    let label = format!("{shape:?} over {polygon}");
    let facing = matches!(shape, SideHipped | SideHalfHipped).then_some(DVec2::X);
    let roof = roof(&rings, shape, facing).unwrap_or_else(|| panic!("{label}: no roof"));
    assert_closed(&roof, &label);
    // The projected area, counting the underside with its sign, matches the walls.
    let ring_area = |ring: &Vec<Point<i16>>| {
        let sum: i64 = ring
            .windows(2)
            .map(|e| i64::from(e[0].x) * i64::from(e[1].y) - i64::from(e[1].x) * i64::from(e[0].y))
            .sum();
        sum.abs() as f64 / 2.0
    };
    let polygon_area = ring_area(&rings[0]) - rings[1..].iter().map(ring_area).sum::<f64>();
    // Up to the whole tile units its vertices are on.
    let allowed = 0.02 * polygon_area + 4.0;
    assert!((area(&roof) - polygon_area).abs() <= allowed, "{label}: covers {} of {polygon_area}", area(&roof));
    assert!(roof.vertices.iter().all(|v| (0.0..=1.0).contains(&v.fraction) && v.gradient.is_finite()), "{label}");
    assert!(roof.vertices.iter().any(|v| v.fraction > 0.99), "{label}: no top");
    assert!(roof.run > 0.0);
}

#[rstest]
fn a_vertex_along_a_wall_is_under_the_roof_of_the_polygon_without_it(
    #[values(Gabled, Gambrel, Hipped, Mansard)] shape: FillExtrusionRoofShapeType,
) {
    // Along a gable and along the eaves.
    let added = [Point::new(300, 120), Point::new(180, 240)];
    let with_them =
        ring(&[(100, 100), (300, 100), (300, 120), (300, 180), (180, 180), (180, 240), (180, 300), (100, 300)]);
    // An L under a gabled roof has a gable at the end of each wing.
    let without = roof(&[l_shape()], shape, None).expect("a roof");
    let roof = roof(&[with_them], shape, None).expect("a roof");
    assert_closed(&roof, &format!("{shape:?}"));
    assert_eq!(roof.run, without.run);
    let mut walls = outline(&roof).remove(0);
    let rise = |vertex: Point<i16>| walls.iter().find(|&&(at, _)| at == vertex).map(|&(_, rise)| rise);
    // Halfway from the gable's foot to its top, which is the roof's: on a
    // gambrel's upper slope.
    let halfway = match shape {
        Gabled => 0.5,
        Gambrel => 0.7114,
        _ => 0.0,
    };
    assert!((rise(added[0]).expect("the vertex") - halfway).abs() < 1e-3, "{:?}", rise(added[0]));
    assert_eq!(rise(added[1]), Some(0.0));
    walls.retain(|(at, _)| !added.contains(at));
    assert_eq!(vec![walls], outline(&without));
}

#[test]
fn a_rectangle_with_a_vertex_along_a_wall_has_the_roof_of_the_rectangle() {
    // A square, whose skeleton has no ridge for a gable to end.
    let added = Point::new(130, 100);
    for shape in [Gabled, Gambrel, Hipped, Mansard] {
        let without = roof(&[rectangle(100, 100, 120, 120)], shape, None).expect("a roof");
        let roof =
            roof(&[ring(&[(100, 100), (130, 100), (220, 100), (220, 220), (100, 220)])], shape, None).expect("a roof");
        assert_eq!(roof.run, without.run, "{shape:?}");
        let mut walls = outline(&roof).remove(0);
        walls.retain(|&(at, _)| at != added);
        assert_eq!(vec![walls], outline(&without), "{shape:?}");
    }
}

#[test]
fn a_vertex_that_whole_tile_units_put_beside_a_wall_is_along_it() {
    // An L that isn't square to the tile, with a vertex 0.6 of a unit off
    // the wall at the end of a wing, a quarter of the way along.
    let turned = ring(&[(200, 100), (360, 220), (348, 237), (312, 284), (216, 212), (144, 308), (80, 260)]);
    let roof = roof(&[turned], Gabled, None).expect("a roof");
    assert_closed(&roof, "gabled");
    let walls = outline(&roof).remove(0);
    let rise = |x: i16, y: i16| walls.iter().find(|&&(at, _)| at == Point::new(x, y)).map(|&(_, rise)| rise);
    // The wall is a gable all the same, as the other wing's is.
    assert_eq!((rise(336, 252), rise(112, 284)), (Some(1.0), Some(1.0)));
    assert!((rise(348, 237).expect("the vertex") - 0.52).abs() < 0.02, "{:?}", rise(348, 237));
}

#[test]
fn copies_of_a_polygon_in_two_tiles_have_the_same_roof() {
    for shape in PITCHED {
        let here = roof(&[l_shape()], shape, None).expect("a roof");
        let moved: Vec<Point<i16>> = l_shape().iter().map(|p| Point::new(p.x - 8192, p.y + 4096)).collect();
        let there = roof(&[moved], shape, None).expect("a roof");
        assert_eq!(here.triangles, there.triangles, "{shape:?}");
        assert_eq!(here.run, there.run, "{shape:?}");
        assert_eq!(here.vertices.len(), there.vertices.len(), "{shape:?}");
        for (a, b) in here.vertices.iter().zip(&there.vertices) {
            assert_eq!((a.at.x - 8192, a.at.y + 4096), (b.at.x, b.at.y), "{shape:?}");
            assert_eq!((a.fraction, a.gradient), (b.fraction, b.gradient), "{shape:?}");
        }
    }
}

#[test]
fn a_polygon_no_roof_can_be_laid_out_over_is_flat() {
    for shape in PITCHED {
        assert_eq!(roof(&[], shape, None), None, "{shape:?} over nothing");
        assert_eq!(roof(&[Vec::new()], shape, None), None, "{shape:?} over an empty ring");
        assert_eq!(roof(&[ring(&[(0, 0), (10, 0)])], shape, None), None, "{shape:?} over a line");
        assert_eq!(roof(&[ring(&[(0, 0), (50, 0), (100, 0)])], shape, None), None, "{shape:?} over a flat ring");
    }
}

#[test]
fn a_polygon_that_crosses_itself_or_has_no_width_still_has_a_roof_or_none() {
    let polygons: [Vec<Vec<Point<i16>>>; 5] = [
        vec![ring(&[(0, 0), (100, 100), (100, 0), (0, 100)])],
        vec![ring(&[(0, 0), (200, 0), (200, 200), (0, 0), (10, 50), (50, 10)])],
        vec![rectangle(10, 10, 1, 1)],
        vec![rectangle(-30000, -30000, 500, 1)],
        vec![rectangle(i16::MIN, i16::MIN, i16::MAX, i16::MAX), rectangle(0, 0, 5, 5)],
    ];
    for polygon in &polygons {
        for shape in PITCHED {
            for facing in [None, Some(DVec2::X), Some(DVec2::new(0.6, -0.8))] {
                if let Some(roof) = roof(polygon, shape, facing) {
                    assert!(roof.triangles.iter().flatten().all(|&i| (i as usize) < roof.vertices.len()));
                    assert!(roof.vertices.iter().all(|v| v.fraction.is_finite() && v.gradient.is_finite()));
                }
            }
        }
    }
}

#[rstest]
fn along_follows_wings_while_across_uses_the_bounding_frame(
    #[values(Gabled, Gambrel)] shape: FillExtrusionRoofShapeType,
) {
    let polygon = [l_shape()];
    let along = build_roof(&polygon, shape, Direction::Along).expect("along");
    let across = build_roof(&polygon, shape, Direction::Across).expect("across");
    assert_closed(&along, &format!("{shape:?} along"));
    assert_closed(&across, &format!("{shape:?} across"));

    // Both wing ends of the L have gables under `along` (straight skeleton).
    let along_walls = outline(&along).remove(0);
    let rise = |walls: &[(Point<i16>, f32)], x: i16, y: i16| {
        walls.iter().find(|&&(at, _)| at == Point::new(x, y)).map(|&(_, rise)| rise)
    };
    assert_eq!((rise(&along_walls, 300, 140), rise(&along_walls, 140, 300)), (Some(1.0), Some(1.0)));

    // `across` lays out over the bounding frame perpendicular to the longest axis.
    let across_walls = outline(&across).remove(0);
    assert_ne!(across_walls, along_walls);
    assert_ne!(rise(&across_walls, 300, 140), Some(1.0));
}

#[rstest]
#[case::hip(SideHipped, Hipped)]
#[case::half_hip(SideHalfHipped, HalfHipped)]
fn a_hip_without_a_bearing_has_two_hipped_ends(
    #[case] side: FillExtrusionRoofShapeType,
    #[case] both: FillExtrusionRoofShapeType,
) {
    let polygon = [rectangle(0, 0, 240, 100)];
    for direction in [Direction::Along, Direction::Across] {
        let layout = |shape| build_roof(&polygon, shape, direction);
        assert_eq!(layout(side), layout(both));
    }
}

#[test]
fn non_directional_shapes_ignore_orientation_and_bearing() {
    for polygon in [vec![rectangle(100, 100, 200, 120)], vec![l_shape()]] {
        for shape in [Hipped, Mansard, Pyramidal, Dome, QuadrupleSaltbox, Cone, Onion] {
            let along = build_roof(&polygon, shape, Direction::Along);
            let across = build_roof(&polygon, shape, Direction::Across);
            assert_eq!(across, along, "{shape:?}");
            assert_eq!(roof(&polygon, shape, Some(DVec2::new(0.6, -0.8))), along, "{shape:?}");
        }
    }
}

#[rstest]
#[case::multi_hole_courtyard(
    &[
        (0.0, 0.0), (400.0, 0.0), (400.0, 200.0), (0.0, 200.0),
        (40.0, 40.0), (40.0, 160.0), (140.0, 160.0), (140.0, 40.0),
        (240.0, 40.0), (240.0, 160.0), (340.0, 160.0), (340.0, 40.0),
    ],
    &[4, 8, 12],
)]
#[case::u_shape(
    &[
        (0.0, 0.0), (300.0, 0.0), (300.0, 200.0), (220.0, 200.0),
        (220.0, 80.0), (80.0, 80.0), (80.0, 200.0), (0.0, 200.0),
    ],
    &[8],
)]
#[case::touching_courtyards(
    &[
        (0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0),
        (2.0, 2.0), (2.0, 8.0), (10.0, 5.0),
        (10.0, 5.0), (18.0, 8.0), (18.0, 2.0),
    ],
    &[4, 7, 10],
)]
#[case::pinched_ring(
    &[(9.0, 7.0), (17.0, 10.0), (3.0, 2.0), (0.0, 1.0), (3.0, 10.0), (3.0, 2.0)],
    &[6],
)]
fn wavefront_solver_builds_valid_polygons(#[case] coords: &[(f64, f64)], #[case] ring_ends: &[usize]) {
    use super::straight_skeleton::{SkeletonOut, WavefrontSolver};

    let pts: Vec<DVec2> = coords.iter().map(|&(x, y)| DVec2::new(x, y)).collect();
    let mut solver = WavefrontSolver::default();
    let mut out = SkeletonOut::default();
    assert!(solver.build(&pts, ring_ends, &mut out));
    assert!((0..out.face_count()).all(|k| out.face_vertices(k).is_some_and(|v| v.len() >= 3)));
}

#[rstest]
#[case::empty(&[], &[])]
#[case::too_few_vertices(&[(0.0, 0.0), (10.0, 0.0)], &[2])]
#[case::non_finite(&[(0.0, 0.0), (f64::NAN, 0.0), (5.0, 5.0)], &[3])]
#[case::collinear_zero_area(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)], &[3])]
#[case::self_crossing(
    &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (4.0, 10.0), (8.0, -2.0), (0.0, 10.0)],
    &[6],
)]
#[case::short_crossing_notch(
    &[
        (0.0, 0.0), (1000.0, 0.0), (1000.0, 1000.0), (0.0, 1000.0),
        (0.0, 500.001), (0.001, 500.001), (0.0005, 500.0015), (0.0005, 500.0005),
    ],
    &[8],
)]
#[case::crossing_touch_wedges(
    &[(0.0, 0.0), (10.0, 0.0), (5.0, 5.0), (4.0, 8.0), (6.0, 8.0), (5.0, 5.0)],
    &[6],
)]
#[case::hole_outside_outer_ring(
    &[
        (0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0),
        (120.0, 10.0), (140.0, 10.0), (140.0, 40.0), (120.0, 40.0),
    ],
    &[4, 8],
)]
#[case::nested_holes(
    &[
        (0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0),
        (20.0, 20.0), (20.0, 80.0), (80.0, 80.0), (80.0, 20.0),
        (40.0, 40.0), (40.0, 60.0), (60.0, 60.0), (60.0, 40.0),
    ],
    &[4, 8, 12],
)]
#[case::near_touching_sliver(
    &[
        (846.0, 3.652_000_000_000_000_4e-6),
        (848.0, 3.659e-6),
        (849.0, 3.661e-6),
        (863.0, 3.654e-6),
        (866.0, 3.669_000_000_000_000_4e-6),
        (856.0, 3.673_000_000_000_000_2e-6),
        (872.0, 3.672e-6),
        (846.0, 3.7e-6),
        (842.0, 3.689e-6),
        (835.0, 3.691_000_000_000_000_3e-6),
        (829.0, 3.690_000_000_000_000_2e-6),
        (817.0, 3.684_000_000_000_000_2e-6),
        (836.0, 3.666e-6),
    ],
    &[13],
)]
fn wavefront_solver_rejects_invalid_polygons(#[case] coords: &[(f64, f64)], #[case] ring_ends: &[usize]) {
    use super::straight_skeleton::{SkeletonOut, WavefrontSolver};

    let pts: Vec<DVec2> = coords.iter().map(|&(x, y)| DVec2::new(x, y)).collect();
    let mut solver = WavefrontSolver::default();
    let mut out = SkeletonOut::default();
    assert!(!solver.build(&pts, ring_ends, &mut out));
}

#[test]
fn touching_courtyards_keep_shared_corner_at_eaves() {
    let polygon = vec![
        rectangle(0, 0, 200, 100),
        ring(&[(20, 20), (20, 80), (100, 50)]),
        ring(&[(100, 50), (180, 80), (180, 20)]),
    ];
    let roof = roof(&polygon, Hipped, None).expect("touching courtyards should build a hipped roof");
    assert_closed(&roof, "touching courtyards hipped");
    let shared = Point::new(100, 50);
    assert!(
        roof.vertices.iter().any(|v| v.at == shared && v.fraction == 0.0),
        "shared courtyard corner must stay at eaves height",
    );
}

#[test]
fn consecutive_duplicate_on_shallow_bend_matches_deduplicated_hipped_roof() {
    let duplicated = vec![ring(&[(0, 0), (10, 1), (10, 1), (20, 1), (30, 0), (30, 20), (0, 20)])];
    let deduplicated = vec![ring(&[(0, 0), (10, 1), (20, 1), (30, 0), (30, 20), (0, 20)])];
    let dup_roof = roof(&duplicated, Hipped, None).expect("duplicated bend should build a hipped roof");
    let dedup_roof = roof(&deduplicated, Hipped, None).expect("deduplicated bend should build a hipped roof");
    assert_closed(&dup_roof, "duplicated bend hipped");
    assert!(outline(&dup_roof).into_iter().flatten().all(|(_, rise)| rise == 0.0));
    let unique = |r: &Roof| -> BTreeSet<(i16, i16, i32)> {
        r.vertices.iter().map(|v| (v.at.x, v.at.y, (v.fraction * 4096.0).round() as i32)).collect()
    };
    assert_eq!(unique(&dup_roof), unique(&dedup_roof));
    assert!((area(&dup_roof) - area(&dedup_roof)).abs() <= 1e-6);
}
