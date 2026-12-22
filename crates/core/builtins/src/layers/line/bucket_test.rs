use std::sync::Arc;

use mln_engine::layer::binders::{LayerBinders, PopulateContext};
use mln_engine::layer::{Bucket as _, BucketGeometry, EvaluatedLayer, Upload, bucket_indexes};
use mln_engine::text::atlas::ImagePositions;
use mln_engine::tile::OverscaledTileID;
use mln_style::conversion::{Convertible, Error as ConversionError};
use mln_style::crs::WorldMapping;
use mln_style::feature::{Heights, Value};
use mln_style::geometry::FeatureType;
use mln_style::layer::{LayerStyle, convert_layer};
use mln_style::layers::Line;
use mln_style::layers::line_layer_properties::{LineLayoutProperties, LinePaintProperties};
use mln_style::property::evaluated::Evaluated;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::tile_id::CanonicalTileID;
use mln_style::types::HeightMode;

use super::LineBucket;
use crate::layers::line::raised::{RaisedPoint, RaisedVertex};
use crate::layers::tessellator::Tessellator;
use crate::layers::test_support::{TestFeature, collection, with_resources};

/// A line bucket of a tile at zoom 10 with each line of `features`.
fn line_bucket(features: &[(FeatureType, &[(i16, i16)])]) -> LineBucket {
    let tile = OverscaledTileID::new(10, 0, CanonicalTileID::new(10, 0, 0));
    let layout = LineLayoutProperties::<PossiblyEvaluated>::default();
    let mut bucket = LineBucket::new(layout, LayerBinders::default(), tile, SubdivisionGranularitySetting::none());
    for &(kind, line) in features {
        let geometry = collection(&[line]);
        add_feature(&mut bucket, &TestFeature::new(kind, &geometry));
    }
    bucket
}

fn add_feature(bucket: &mut LineBucket, feature: &TestFeature) {
    let canonical = CanonicalTileID::new(0, 0, 0);
    let world = WorldMapping::default();
    bucket.add_geometry(&feature.geometry, feature, &canonical, &world, &mut Tessellator::default());
}

#[test]
fn a_line_bucket_with_a_clipped_line_has_progress_for_every_vertex() {
    let (half, other_half) = (Some((0.0, 0.5)), Some((0.5, 1.0)));
    // The parts of their whole lines that the features' lines are, from and
    // to a fraction of its length, and the rows of the ramp they make.
    let cases = [
        (&[None, None][..], &[][..]),
        (&[None, half], &[(0.0, 0.5)]),
        (&[half, None], &[(0.0, 0.5)]),
        // Lines of the same part of a whole line share a row.
        (&[half, half, other_half], &[(0.0, 0.5), (0.5, 1.0)]),
        // A part that ends before it starts isn't one.
        (&[Some((0.5, 0.0))], &[]),
    ];
    for (clips, rows) in cases {
        let tile = OverscaledTileID::new(10, 0, CanonicalTileID::new(10, 0, 0));
        let layout = LineLayoutProperties::<PossiblyEvaluated>::default();
        let mut bucket = LineBucket::new(layout, LayerBinders::default(), tile, SubdivisionGranularitySetting::none());
        for clip in clips {
            let mut feature = TestFeature::new(FeatureType::LineString, &collection(&[&[(0, 0), (100, 0)]]));
            if let Some((start, end)) = *clip {
                feature.properties.insert("mapbox_clip_start".to_owned(), Value::Double(start));
                feature.properties.insert("mapbox_clip_end".to_owned(), Value::Double(end));
            }
            add_feature(&mut bucket, &feature);
        }
        assert_eq!(bucket.clips, rows, "{clips:?}");
        let progress = if rows.is_empty() { 0 } else { bucket.vertices.len() };
        assert_eq!(bucket.progress.len(), progress, "{clips:?}");
    }
}

/// The points of a line, and their heights if it has them.
type RaisedLine<'a> = (&'a [(i16, i16)], Option<&'a [f32]>);

/// A line bucket of `lines`, one feature each, with their heights in `mode`.
fn raised_bucket(mode: HeightMode, lines: &[RaisedLine<'_>]) -> LineBucket {
    let mut bucket = line_bucket(&[]);
    for &(line, meters) in lines {
        let mut geometry = collection(&[line]);
        if let Some(meters) = meters {
            geometry.set_heights(Heights { mode, meters: meters.to_vec() });
        }
        add_feature(&mut bucket, &TestFeature::new(FeatureType::LineString, &geometry));
    }
    bucket
}

/// Each vertex of lines with heights keeps the height where it is.
#[test]
fn raised_lines_have_a_height_for_every_vertex() {
    let level: &[(i16, i16)] = &[(0, 0), (4000, 0)];
    let bent: &[(i16, i16)] = &[(0, 0), (4000, 0), (4000, 900)];
    let lines: [RaisedLine<'_>; 2] = [(level, Some(&[0.0, 5.0])), (bent, Some(&[10.0, 20.0, 900_000.0]))];
    let bucket = raised_bucket(HeightMode::Absolute, &lines);
    let raised = bucket.raised.data();
    assert_eq!(raised.len(), bucket.vertices.len());
    for RaisedVertex { at: RaisedPoint { at, height }, .. } in raised.iter() {
        // Along the way, as around the sharp corner, it is between the ends'.
        let along = f32::from(at[0]) / 4000.0;
        let expected = if at[1] == 0 {
            [5.0 * along, 10.0 + 10.0 * along]
        } else {
            [20.0 + 899_980.0 * f32::from(at[1]) / 900.0; 2]
        };
        assert!(
            expected.iter().any(|expected| (height - expected).abs() < 0.01 * expected.max(1.0)),
            "{at:?} {height}"
        );
    }
    // Lines without heights keep none.
    assert!(raised_bucket(HeightMode::Absolute, &[(level, None)]).raised.is_empty());
}

#[test]
fn a_line_bucket_skips_lines_too_short_to_draw() {
    assert!(!line_bucket(&[(FeatureType::Point, &[(0, 0)])]).has_data());
    assert!(!line_bucket(&[(FeatureType::LineString, &[(0, 0)])]).has_data());
    assert!(!line_bucket(&[(FeatureType::Polygon, &[(0, 0), (1, 1)])]).has_data());
    assert!(line_bucket(&[(FeatureType::LineString, &[(0, 0), (1, 1)])]).has_data());
}

#[test]
fn line_draws_build_from_the_counts_of_freed_indexes() {
    let mut bucket = line_bucket(&[(FeatureType::LineString, &[(0, 0), (100, 100), (200, 0)])]);
    let index_count = bucket.triangles.len();
    with_resources(|res| {
        let mut geometry = BucketGeometry::default();
        bucket.upload(&mut Upload::geometry(&mut geometry, res));

        // Moving the indexes frees the bucket's CPU vector while keeping its
        // count so a layer rebuilding its draws shares the stored handle.
        assert!(bucket.triangles.is_moved() && bucket.triangles.data().is_empty());
        assert_eq!(bucket.triangles.len(), index_count);
        let triangles = bucket_indexes(&geometry, &bucket.triangles).expect("moved");
        assert_eq!(bucket_indexes(&geometry, &bucket.triangles), Some(triangles));
    });
}

/// The values of a line layer whose `line-offset` is its features' `offset`.
fn layer_offset_by_feature() -> Arc<EvaluatedLayer<Line>> {
    let json = serde_json::json!({
        "type": "line", "id": "line", "source": "s", "paint": {"line-offset": ["get", "offset"]},
    });
    let mut error = ConversionError::default();
    let layer = convert_layer(crate::registry().style(), &Convertible::from(&json), &mut error)
        .unwrap_or_else(|| panic!("{}", error.message));
    let style = LayerStyle::<Line>::recover_ref(&**layer.style()).expect("a line layer");
    let evaluated = LinePaintProperties::<PossiblyEvaluated> {
        line_offset: Evaluated::PerFeature {
            expression: style.paint.line_offset.value.as_expression().expect("an expression").clone(),
            default: LinePaintProperties::default_line_offset(),
        },
        ..LinePaintProperties::<PossiblyEvaluated>::default()
    };
    Arc::new(EvaluatedLayer::<Line>::with_paint(
        LayerStyle::recover(layer.style()).unwrap(),
        evaluated,
        crate::registry().layer_type("line").expect("the line layer type"),
    ))
}

#[test]
fn a_query_reaches_the_lines_offset_farthest_either_way() {
    let layer = layer_offset_by_feature();
    let tile = OverscaledTileID::new(10, 0, CanonicalTileID::new(10, 0, 0));
    let layout = LineLayoutProperties::<PossiblyEvaluated>::default();
    let binders = LayerBinders::new(&[Arc::clone(&layer)], 10.0);
    let mut bucket = LineBucket::new(layout, binders, tile, SubdivisionGranularitySetting::none());
    let (canonical, world, positions) =
        (CanonicalTileID::new(0, 0, 0), WorldMapping::default(), ImagePositions::default());
    for (index, offset) in [-10.0, 2.0].into_iter().enumerate() {
        let mut feature = TestFeature::new(FeatureType::LineString, &collection(&[&[(0, 0), (100, 0)]]));
        feature.properties.insert("offset".to_owned(), Value::Double(offset));
        add_feature(&mut bucket, &feature);
        bucket.paint_property_binders.populate(
            PopulateContext {
                feature: &feature,
                length: bucket.vertices.len(),
                index,
                pattern_positions: &positions,
                pattern_dependencies: None,
                canonical: &canonical,
                world: &world,
                formatted_section: &mln_style::expression::Value::Null,
            },
            None,
        );
    }
    // These values have no width or translation: the radius is the offset's.
    assert_eq!(bucket.query_radius(&layer), 10.0);
}
