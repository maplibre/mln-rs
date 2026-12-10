use mln_engine::layer::binders::LayerBinders;
use mln_style::constants::EXTENT;
use mln_style::feature::{GeometryCollection, GeometryCoordinates};
use mln_style::geometry::Point;
use mln_style::layers::fill_extrusion_layer_properties::FillExtrusionLayoutProperties;
use mln_style::property::evaluated::Evaluated;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::tile_id::CanonicalTileID;
use mln_style::types::FillExtrusionRoofShapeType::{self, Dome, Flat};

use super::{FillExtrusionBucket, RoofStyle, shared_wall_normals};
use crate::layers::fill_extrusion::rings::is_boundary_edge;
use crate::layers::segments::MAX_SEGMENT_VERTICES;
use crate::layers::subdivision::subdivide_polygon;
use crate::layers::tessellator::Tessellator;
use crate::layers::test_support::{collection, square};

/// `EXTENT` as a tile coordinate.
const E: i16 = EXTENT as i16;

#[test]
fn walls_by_clip_lines_keep_their_own_normals() {
    // The edge from (-64, 100) to (-64, 0) is a clip line, and the ring goes
    // on almost straight from it.
    let ring = [(-64, 100), (-64, 0), (-60, -100), (-56, -200)].map(|(x, y)| Point::new(x, y));
    let shared = shared_wall_normals(&ring, |a, b| a != b && !is_boundary_edge(a, b));
    assert_eq!(shared[1], None);
    assert!(shared[2].is_some());
}

#[test]
fn a_polygon_rounded_off_the_tile_adds_nothing() {
    // Only the corner at (0, 100) is on the tile, and rounding cuts it off.
    let triangle = collection(&[&[(0, 100), (-10, 90), (-10, 110), (0, 100)]]);
    let layout = FillExtrusionLayoutProperties::<PossiblyEvaluated> {
        fill_extrusion_rounded_corner_distance: Evaluated::Constant(100.0),
        ..Default::default()
    };
    let mut bucket = FillExtrusionBucket::new(layout, LayerBinders::default(), SubdivisionGranularitySetting::none());
    bucket.add_geometry(
        &triangle,
        &CanonicalTileID::new(16, 32768, 32768),
        &RoofStyle::FLAT,
        &mut Tessellator::default(),
    );
    assert!(!bucket.has_data());
}

/// Extrudes `polygon` on the globe tile `tile`, and checks that every
/// segment has something to draw, stays within its 16-bit indexes and keeps
/// to its own vertices.
fn extrude_on_the_globe(polygon: &GeometryCollection, tile: &CanonicalTileID) -> FillExtrusionBucket {
    let mut bucket = FillExtrusionBucket::new(
        FillExtrusionLayoutProperties::<PossiblyEvaluated>::default(),
        LayerBinders::default(),
        SubdivisionGranularitySetting::globe(),
    );
    bucket.add_geometry(polygon, tile, &RoofStyle::FLAT, &mut Tessellator::default());
    let mut segments_end = 0;
    let triangles = bucket.triangles.data();
    for segment in &bucket.triangle_segments {
        assert!(segment.vertex_length <= MAX_SEGMENT_VERTICES);
        assert!(segment.index_length > 0);
        assert!(segment.vertex_offset >= segments_end);
        let indexes = &triangles[segment.index_offset..segment.index_offset + segment.index_length];
        assert!(indexes.iter().all(|&i| usize::from(i) < segment.vertex_length));
        segments_end = segment.vertex_offset + segment.vertex_length;
    }
    drop(triangles);
    assert!(segments_end <= bucket.vertices.len());
    bucket
}

/// A ring with a fine zigzag along two of its sides: about 9,600 vertices on
/// a tile, whatever the granularity.
fn fine_zigzag() -> GeometryCollection {
    let mut ring = GeometryCoordinates::new();
    for x in 0..E {
        ring.push(Point::new(x, if x % 2 == 0 { 0 } else { 2 }));
    }
    for y in (0..E).step_by(6) {
        ring.push(Point::new(if y % 12 == 0 { E } else { E - 2 }, y));
    }
    ring.extend([Point::new(E, E), Point::new(0, E), Point::new(0, 0)]);
    GeometryCollection::from(vec![ring])
}

/// The granularity the roof was subdivided at, found from the triangles
/// drawn last; 0 when there is none.
fn roof_granularity(bucket: &FillExtrusionBucket, polygon: &GeometryCollection, tile: &CanonicalTileID) -> u32 {
    let (vertices, triangles) = (bucket.vertices.data(), bucket.triangles.data());
    let drawn: Vec<[i16; 2]> = bucket
        .triangle_segments
        .iter()
        .flat_map(|segment| {
            triangles[segment.index_offset..segment.index_offset + segment.index_length]
                .iter()
                .map(|&i| vertices[segment.vertex_offset + usize::from(i)].a1)
        })
        .collect();
    let mut granularity = SubdivisionGranularitySetting::globe().fill.granularity_for_zoom_level(tile.z);
    while granularity >= 1 {
        let roof = subdivide_polygon(polygon, tile, granularity, false, &mut Tessellator::default());
        let corners: Vec<[i16; 2]> =
            roof.triangles.iter().flatten().map(|&i| roof.vertices[i as usize]).map(|v| [v.x, v.y]).collect();
        if drawn.ends_with(&corners) {
            return granularity;
        }
        granularity /= 2;
    }
    0
}

#[test]
fn a_roof_counts_its_vertices_once() {
    // A tile-sized roof at zoom 0 has 16,899 vertices: too many to count five
    // times over, few enough to fit once.
    let tile = CanonicalTileID::new(0, 0, 0);
    let polygon = square(0, 0, E, E);
    assert_eq!(128, roof_granularity(&extrude_on_the_globe(&polygon, &tile), &polygon, &tile));
}

#[test]
fn a_roof_beside_long_walls_keeps_its_granularity() {
    // The zigzag makes a ring of 9,644 vertices, which only the walls draw,
    // and a roof of 42,372 at the zoom's granularity, which the walls don't
    // coarsen or split.
    let polygon = fine_zigzag();
    let tile = CanonicalTileID::new(4, 5, 5);
    let bucket = extrude_on_the_globe(&polygon, &tile);
    let roof = subdivide_polygon(&polygon, &tile, 8, false, &mut Tessellator::default());
    let [segment] = bucket.triangle_segments.as_slice() else { panic!("one segment") };
    assert_eq!(roof.triangles.len() * 3, segment.index_length);
    assert_eq!(8, roof_granularity(&bucket, &polygon, &tile));
}

#[test]
fn small_roofs_on_the_globe_share_a_segment() {
    // A dense block of buildings: each roof is a few dozen vertices after
    // its outline, so all of them fit in one segment, one draw.
    let mut bucket = FillExtrusionBucket::new(
        FillExtrusionLayoutProperties::<PossiblyEvaluated>::default(),
        LayerBinders::default(),
        SubdivisionGranularitySetting::globe(),
    );
    let tile = CanonicalTileID::new(14, 4824, 6156);
    let mut tessellator = Tessellator::default();
    for i in 0..400 {
        let (x, y) = ((i % 20) * 200, (i / 20) * 200);
        bucket.add_geometry(&square(x, y, x + 150, y + 150), &tile, &RoofStyle::FLAT, &mut tessellator);
    }
    assert!(bucket.vertices.len() <= MAX_SEGMENT_VERTICES);
    assert_eq!(1, bucket.triangle_segments.len());
}

#[test]
fn a_roof_beyond_the_index_limit_keeps_its_granularity() {
    // At zoom 1 the zigzag's roof needs more vertices than a 16-bit index
    // space holds, so it is spread over several segments rather than
    // coarsened.
    let polygon = fine_zigzag();
    let tile = CanonicalTileID::new(1, 0, 0);
    let roof = subdivide_polygon(&polygon, &tile, 64, false, &mut Tessellator::default());
    assert!(roof.vertices.len() > MAX_SEGMENT_VERTICES);
    let bucket = extrude_on_the_globe(&polygon, &tile);
    assert!(bucket.triangle_segments.len() >= 2);
    assert_eq!(64, roof_granularity(&bucket, &polygon, &tile));
}

/// A bucket's elevation is its tallest extrusion's height, whether the height
/// differs by feature or only by zoom.
#[rstest::rstest]
#[case::by_feature(serde_json::json!(["get", "height"]), 30.0)]
#[case::by_zoom(serde_json::json!(["interpolate", ["linear"], ["zoom"], 0, 12, 10, 112]), 12.0)]
fn a_buckets_elevation_is_its_tallest_extrusions_height(#[case] height: serde_json::Value, #[case] expected: f32) {
    use std::sync::Arc;

    use mln_engine::bench::TileLayout;
    use mln_engine::layer::bucket::Bucket as _;
    use mln_engine::tile::TileData;
    use mln_style::Style;
    use mln_style::feature::{Feature, Identifier, PropertyMap, Value};

    let style = serde_json::json!({
        "version": 8,
        "sources": {"source": {"type": "vector", "tiles": ["tiles"]}},
        "layers": [{
            "id": "extrusion", "type": "fill-extrusion", "source": "source",
            "paint": {"fill-extrusion-height": height}
        }],
    });
    let registry = crate::registry();
    let style = Style::from_json(registry.style(), &style.to_string()).expect("the style");
    let features = [10.0, 30.0, 20.0]
        .into_iter()
        .enumerate()
        .map(|(i, height)| {
            let x = 1000 * i as i16;
            Feature {
                geometry: Some(geo_types::Geometry::Polygon(geo_types::Polygon::new(
                    geo_types::LineString::from(vec![(x, 0), (x + 500, 0), (x + 500, 500), (x, 500), (x, 0)]),
                    vec![],
                ))),
                properties: Arc::new(PropertyMap::from_iter([("height".to_owned(), Value::Double(height))])),
                id: Identifier::Null,
            }
        })
        .collect();
    let data = TileData::Features(Arc::new(features));
    let layout = TileLayout::new(&registry, &style, "source", |_| true, (0, 0, 0), &data, |_| None).expect("a layout");
    let laid_out = layout.run(data).expect("the layout's buckets");
    assert_eq!(laid_out.bucket::<FillExtrusionBucket>("extrusion").unwrap().max_elevation(), expected);
}

/// A bucket's minimum elevation tracks each layer's negative data-driven base
/// and height, ignoring constants (which are read from live layer evaluation).
#[test]
fn a_buckets_min_elevation_tracks_negative_data_driven_values_per_layer() {
    use std::sync::Arc;

    use mln_engine::bench::TileLayout;
    use mln_engine::layer::bucket::Bucket as _;
    use mln_engine::tile::TileData;
    use mln_style::Style;
    use mln_style::feature::{Feature, Identifier, PropertyMap, Value};

    let style = serde_json::json!({
        "version": 8,
        "sources": {"source": {"type": "vector", "tiles": ["tiles"]}},
        "layers": [
            {
                "id": "ground", "type": "fill-extrusion", "source": "source",
                "paint": {"fill-extrusion-base": -50, "fill-extrusion-height": 10}
            },
            {
                "id": "underground", "type": "fill-extrusion", "source": "source",
                "paint": {
                    "fill-extrusion-base": ["get", "base"],
                    "fill-extrusion-height": ["get", "height"]
                }
            }
        ],
    });
    let registry = crate::registry();
    let style = Style::from_json(registry.style(), &style.to_string()).expect("the style");
    let features = [(-10.0, -4.0), (-30.0, -20.0), (0.0, 12.0)]
        .into_iter()
        .enumerate()
        .map(|(i, (base, height))| {
            let x = 1000 * i as i16;
            Feature {
                geometry: Some(geo_types::Geometry::Polygon(geo_types::Polygon::new(
                    geo_types::LineString::from(vec![(x, 0), (x + 500, 0), (x + 500, 500), (x, 500), (x, 0)]),
                    vec![],
                ))),
                properties: Arc::new(PropertyMap::from_iter([
                    ("base".to_owned(), Value::Double(base)),
                    ("height".to_owned(), Value::Double(height)),
                ])),
                id: Identifier::Null,
            }
        })
        .collect();
    let data = TileData::Features(Arc::new(features));
    let layout = TileLayout::new(&registry, &style, "source", |_| true, (0, 0, 0), &data, |_| None).expect("a layout");
    let laid_out = layout.run(data).expect("the layout's buckets");
    let bucket = laid_out.bucket::<FillExtrusionBucket>("underground").unwrap();
    assert_eq!(bucket.min_elevation("ground"), 0.0);
    assert_eq!(bucket.min_elevation("underground"), -30.0);
}

/// A bucket of the polygons `polygons`, each under a roof of `shape`.
fn roofed(polygons: &[GeometryCollection], shape: FillExtrusionRoofShapeType) -> FillExtrusionBucket {
    let mut bucket = FillExtrusionBucket::new(
        FillExtrusionLayoutProperties::<PossiblyEvaluated>::default(),
        LayerBinders::default(),
        SubdivisionGranularitySetting::none(),
    );
    let (tile, mut tessellator) = (CanonicalTileID::new(14, 4824, 6156), Tessellator::default());
    for polygon in polygons {
        bucket.add_geometry(polygon, &tile, &RoofStyle { shape, ..RoofStyle::FLAT }, &mut tessellator);
    }
    bucket
}

// The draws of a bucket whose roofs are all flat read no roof vertices: it
// is the bucket of a layer without roof shapes.
#[test]
fn a_bucket_of_flat_roofs_has_no_roof_vertices() {
    let bucket = roofed(&[square(0, 0, 150, 150), square(200, 0, 350, 150)], Flat);
    assert!(bucket.has_data());
    assert!(!bucket.has_pitched_roofs());
    assert!(bucket.roofs.is_empty());
}

// A roof with more vertices than a segment's indexes address is flat rather
// than spread over several segments.
#[test]
fn a_roof_too_large_for_a_segment_is_flat() {
    // A dome over a ring of 4,500 vertices rises in steps of as many each.
    let ring: GeometryCoordinates = (0..4500)
        .map(|i| {
            let angle = std::f64::consts::TAU * f64::from(i) / 4500.0;
            Point::new((4096.0 + 4000.0 * angle.cos()) as i16, (4096.0 + 4000.0 * angle.sin()) as i16)
        })
        .collect();
    let mut ring = ring;
    ring.push(ring[0]);
    let bucket = roofed(&[GeometryCollection::from(vec![ring])], Dome);
    assert!(bucket.has_data());
    assert!(!bucket.has_pitched_roofs());
}
