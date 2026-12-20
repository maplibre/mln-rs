//! Rendered and source feature queries for [`SourceTiles`].

use mln_style::crs::WorldMapping;
use mln_style::hash::{HashMap, HashSet};
use mln_style::tile_id::CanonicalTileID;
use mln_style::{constants, sort};

use super::SourceTiles;
use crate::camera::VerticalPerspectiveProjection;
use crate::query::feature_index::map_aligned_padding_scale;
use crate::tile::{DataTileID, UnwrappedTileID};
use crate::tile_store::contents::{Contents, RenderedFeatureQuery};

impl SourceTiles {
    /// The features the source's rendered tiles draw in `query.screen`, screen
    /// points from the top left, traced past the globe's limb
    /// ([`query_screen_geometry`](crate::query::feature_index::query_screen_geometry)).
    /// With `query.ground`, the ground a frame drew of the terrain, a point finds
    /// features where its line of sight first meets the ground; else, and
    /// where it meets none, on the flat map at sea level. Every rendered
    /// tile is a candidate for layers that stand on the ground
    /// ([`QueryGround::standing`](crate::query::feature_index::QueryGround::standing)).
    /// For `volume` layers, which draw 3D geometry, the candidates are those
    /// that stand anywhere along the query's lines of sight
    /// ([`QueryRegion::geometry`](crate::query::feature_index::QueryRegion::geometry)).
    pub(crate) fn query_rendered_features(
        &self,
        query: &RenderedFeatureQuery<'_>,
        volume: bool,
    ) -> Result<crate::query::feature_index::QueryResults, mln_style::error::Error> {
        use crate::camera::tile_coordinate::TileCoordinate;

        let &RenderedFeatureQuery { screen: geometry, ground, view, layers, .. } = query;
        let feature_state = &self.info.feature_state;

        let mut result = crate::query::feature_index::QueryResults::default();
        if self.rendered.is_empty() || geometry.is_empty() {
            return Ok(result);
        }

        let globe = view.is_globe();
        let on_ground = |p: &crate::geo::ScreenCoordinate| {
            let ground = ground?;
            view.ground_at_pixel(p, ground.elevation)
        };
        let mut whole_tiles = ground.is_some_and(|ground| ground.standing);
        let to_world = |p: &crate::geo::ScreenCoordinate| match on_ground(p) {
            // On the main world, where the globe's sea-level points are.
            Some(hit) if globe => mln_style::geometry::Point::new(hit.world.x.rem_euclid(1.0), hit.world.y),
            Some(hit) => mln_style::geometry::Point::new(hit.world.x, hit.world.y),
            None => view.tile_at_pixel(p, 0).p,
        };
        let on_planet = |p: &crate::geo::ScreenCoordinate| {
            VerticalPerspectiveProjection::screen_coordinate_hits_globe(view, p, 0.0) || on_ground(p).is_some()
        };

        let mut query_geometry: Vec<mln_style::geometry::Point<f64>> = geometry.iter().map(to_world).collect();

        // The bounding box of points, of which the geometry has at least one.
        let envelope = |points: &mut dyn Iterator<Item = (f64, f64)>| {
            let (mut min, mut max) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
            for (x, y) in points {
                min = (f64::min(min.0, x), f64::min(min.1, y));
                max = (f64::max(max.0, x), f64::max(max.1, y));
            }
            (min, max)
        };

        if globe {
            // The globe has no world copies, so a box across the
            // antimeridian lands on the rest of the world, which shows when
            // its slightly shrunken corners fall outside it. It moves to the
            // copy west of the main world.
            let (mut screen_min, mut screen_max) = envelope(&mut geometry.iter().map(|p| (p.x, p.y)));
            let shrink = f64::min(screen_max.0 - screen_min.0, screen_max.1 - screen_min.1) * 0.001;
            screen_min.0 += shrink;
            screen_min.1 += shrink;
            screen_max.0 -= shrink;
            screen_max.1 -= shrink;
            let (bounds_min, bounds_max) = envelope(&mut query_geometry.iter().map(|p| (p.x, p.y)));
            // A corner past the planet stands for the nearest point on the
            // horizon, which tells nothing about the antimeridian: a check of
            // the corners alone would lose boxes that reach into space, such
            // as the whole view of a small globe. Such corners are left out,
            // and the box's center, when it is on the planet, decides by
            // longitude for them.
            let mut covered = true;
            let mut reaches_into_space = false;
            for corner in [
                crate::geo::ScreenCoordinate::new(screen_min.0, screen_min.1),
                crate::geo::ScreenCoordinate::new(screen_max.0, screen_min.1),
                crate::geo::ScreenCoordinate::new(screen_min.0, screen_max.1),
                crate::geo::ScreenCoordinate::new(screen_max.0, screen_max.1),
            ] {
                if !on_planet(&corner) {
                    reaches_into_space = true;
                    continue;
                }
                let c = to_world(&corner);
                covered =
                    covered && bounds_min.0 <= c.x && c.x <= bounds_max.0 && bounds_min.1 <= c.y && c.y <= bounds_max.1;
            }
            let center = crate::geo::ScreenCoordinate::new(
                f64::midpoint(screen_min.0, screen_max.0),
                f64::midpoint(screen_min.1, screen_max.1),
            );
            if reaches_into_space && on_planet(&center) {
                // The box's horizon points include the one due north or south
                // of the center, at its longitude: a center within rounding
                // of the box's edge is past it.
                const EDGE: f64 = 1e-9;
                let c = to_world(&center);
                covered = covered && bounds_min.0 + EDGE < c.x && c.x < bounds_max.0 - EDGE;
            }
            if !covered {
                for c in &mut query_geometry {
                    if c.x > 0.5 {
                        c.x -= 1.0;
                    }
                }
            }
        }

        // What a 3D layer draws in a line of sight stands between where the
        // view starts drawing at the near plane and either ground level or,
        // when content extends below ground, `min_content_elevation` along the
        // ray. On the globe, which draws no straight lines of sight to the
        // ground, every feature of a rendered tile is a candidate.
        if volume {
            let min_z = view.params().min_content_elevation;
            let mut endpoints = Vec::with_capacity(geometry.len() * (1 + usize::from(min_z < 0.0)));
            let mut all_valid = true;
            for p in geometry {
                let Some((near, far)) = view.line_of_sight(p) else {
                    all_valid = false;
                    break;
                };
                endpoints.push(mln_style::geometry::Point::new(near.x, near.y));
                if min_z < 0.0 {
                    let below = if far.z < min_z && near.z != far.z {
                        near.lerp(far, ((min_z - near.z) / (far.z - near.z)).clamp(0.0, 1.0))
                    } else {
                        far
                    };
                    endpoints.push(mln_style::geometry::Point::new(below.x, below.y));
                }
            }
            if all_valid {
                query_geometry.extend(endpoints);
            } else {
                whole_tiles = true;
            }
        }

        // The bounding box of the query.
        let (box_min, box_max) = envelope(&mut query_geometry.iter().map(|p| (p.x, p.y)));
        let box_min = mln_style::geometry::Point::new(box_min.0, box_min.1);
        let box_max = mln_style::geometry::Point::new(box_max.0, box_max.1);

        // Sorted by (z, y, x, wrap), so that a tile's world copies follow
        // one another.
        let mut sorted_tiles: Vec<(&UnwrappedTileID, &DataTileID)> =
            self.rendered.iter().map(|(id, entry)| (id, &entry.key)).collect();
        sorted_tiles.sort_by_key(|(id, _)| (id.canonical.z, id.canonical.y, id.canonical.x, id.wrap));

        let max_pitch_scale_factor = view.max_pitch_scale_factor() as f32;

        // A feature is returned once per tile, though a flat map renders the
        // tile in each world copy, and the globe tests it at three copies and
        // can render it at two wraps: track seen `(layer_id, feature_index)`
        // per canonical tile in O(1) whenever a canonical tile has multiple
        // copies to test.
        let mut found_by_tile: Vec<(&UnwrappedTileID, crate::query::feature_index::QueryResults)> = Vec::new();
        let mut seen_by_layer: HashMap<String, HashSet<usize>> = HashMap::default();
        let mut last_canonical: Option<CanonicalTileID> = None;
        let mut copy_found = crate::query::feature_index::QueryResults::default();

        for (i, &(id, key)) in sorted_tiles.iter().enumerate() {
            let Some(tile) = self.tile(key) else {
                continue;
            };
            let Some(contents) = tile.contents().and_then(Contents::geometry) else {
                continue;
            };
            if contents.result.feature_index.data().is_none()
                || !contents.result.feature_index.has_queried_layer(layers)
            {
                continue;
            }

            // 2 to the power of the zoom's distance above the tile's.
            let scale = (view.scale() / (1u64 << id.canonical.z) as f64) as f32;
            let padded_pixels = max_pitch_scale_factor * contents.query_padding(layers);
            let query_padding =
                f64::from(padded_pixels * constants::EXTENT as f32) / constants::TILE_SIZE_D / f64::from(scale)
                    * map_aligned_padding_scale(view, id);

            let same_as_prev = i > 0 && sorted_tiles[i - 1].0.canonical == id.canonical;
            let same_as_next = sorted_tiles.get(i + 1).is_some_and(|(next, _)| next.canonical == id.canonical);
            let multi_copy = globe || same_as_prev || same_as_next;

            if multi_copy && last_canonical != Some(id.canonical) {
                for seen in seen_by_layer.values_mut() {
                    seen.clear();
                }
                last_canonical = Some(id.canonical);
            }
            let mut tile_found = crate::query::feature_index::QueryResults::default();

            // The query geometry lies on the main world or, across the
            // antimeridian, west of it, and its padding reaches past either
            // side of it: a globe tile is tested at its copies west of, on and
            // east of the main world, so that a query just west of the
            // antimeridian finds the features just east of it.
            let globe_copies = [
                UnwrappedTileID::with_wrap(-1, id.canonical),
                UnwrappedTileID::with_wrap(0, id.canonical),
                UnwrappedTileID::with_wrap(1, id.canonical),
            ];
            let copies: &[UnwrappedTileID] = if globe { &globe_copies } else { std::slice::from_ref(id) };
            for copy in copies {
                let tile_space_bounds_min = TileCoordinate::to_geometry_coordinate(copy, &box_min);
                if !whole_tiles
                    && (f64::from(tile_space_bounds_min.x) - query_padding >= f64::from(constants::EXTENT)
                        || f64::from(tile_space_bounds_min.y) - query_padding >= f64::from(constants::EXTENT))
                {
                    continue;
                }

                let tile_space_bounds_max = TileCoordinate::to_geometry_coordinate(copy, &box_max);
                if !whole_tiles
                    && (f64::from(tile_space_bounds_max.x) + query_padding < 0.0
                        || f64::from(tile_space_bounds_max.y) + query_padding < 0.0)
                {
                    continue;
                }

                let tile_space_query_geometry: mln_style::feature::GeometryCoordinates =
                    query_geometry.iter().map(|c| TileCoordinate::to_geometry_coordinate(copy, c)).collect();

                let copy_id = copy.overscale_to(tile.id.overscaled_z);
                if multi_copy {
                    copy_found.clear();
                    contents.query_rendered_features(
                        &copy_id,
                        &mut copy_found,
                        &tile_space_query_geometry,
                        whole_tiles,
                        padded_pixels,
                        query,
                        feature_state,
                    )?;
                    for (layer_id, features) in copy_found.drain() {
                        let seen = match seen_by_layer.get_mut(layer_id.as_str()) {
                            Some(seen) => seen,
                            None => seen_by_layer.entry(layer_id.clone()).or_default(),
                        };
                        let mut kept = features
                            .into_iter()
                            .filter(|feature| feature.feature_index.is_none_or(|index| seen.insert(index)))
                            .peekable();
                        if kept.peek().is_some() {
                            tile_found.entry(layer_id).or_default().extend(kept);
                        }
                    }
                } else {
                    contents.query_rendered_features(
                        &copy_id,
                        &mut tile_found,
                        &tile_space_query_geometry,
                        whole_tiles,
                        padded_pixels,
                        query,
                        feature_state,
                    )?;
                }
            }
            if !tile_found.is_empty() {
                found_by_tile.push((id, tile_found));
            }
        }

        // A flat map returns the world copies' features west to east, by
        // (z, y, wrap, x).
        if !globe {
            sort::sort_by_key(&mut found_by_tile, |(id, _)| (id.canonical.z, id.canonical.y, id.wrap, id.canonical.x));
        }
        for (_, found) in found_by_tile {
            for (layer_id, features) in found {
                result.entry(layer_id).or_default().extend(features);
            }
        }

        Ok(result)
    }

    /// The features of the source's tiles that `options` select, in
    /// longitude/latitude as `world`, the map's mapping, gives them.
    pub(crate) fn query_source_features(
        &self,
        options: &crate::query::SourceQueryOptions,
        global_state: Option<&mln_style::expression::GlobalStateMap>,
        world: &WorldMapping,
    ) -> Result<Vec<crate::tile::feature::Feature>, mln_style::error::Error> {
        let mut result = Vec::new();
        for tile in self.cover() {
            if let Some(contents) = tile.contents().and_then(Contents::geometry) {
                contents.query_source_features(&tile.id, &mut result, options, global_state, world)?;
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use geo_types::{Geometry, LineString, Polygon};
    use mln_style::feature::{
        Feature as TileFeature, FeatureState, GeometryCollection, GeometryTileFeature, Identifier, PropertyMap, Value,
    };
    use mln_style::geometry::Point;
    use mln_style::layer::Layer as StyleLayer;
    use mln_style::size::Size;
    use mln_style::subdivision_granularity::SubdivisionGranularitySetting;

    use super::*;
    use crate::camera::transform::Transform;
    use crate::camera::{CameraOptions, ConstrainMode};
    use crate::geo::ScreenCoordinate;
    use crate::layer::tile_layout::{Dependencies, LayoutParams};
    use crate::map::MapMode;
    use crate::query::RenderedQueryOptions;
    use crate::query::feature_index::{FeatureIndexBuilder, Hit, QueryLayers, QueryRegion};
    use crate::source::{Cover, LoadContext, OriginUpdate, TileKind, TileOrigin};
    use crate::tile::TileData;
    use crate::tile_store::contents::{Answer, GeometryContents, LayoutBuckets, LayoutResult};
    use crate::tile_store::loading::Load;
    use crate::tile_store::pipeline::Pipeline;
    use crate::tile_store::source_tiles::Rendered;
    use crate::tile_store::store::SourceInfo;
    use crate::tile_store::tile::{Shown, Tile};
    use crate::worker::job::SourceKey;

    struct StubOrigin;

    impl TileOrigin for StubOrigin {
        type Tile = ();
        type Reply = ();

        fn kind(&self) -> TileKind {
            TileKind::Geometry
        }

        fn update(&mut self, _update: &mut OriginUpdate<'_, Self>) -> Option<Cover> {
            None
        }

        fn start(&mut self, _cx: &mut LoadContext<'_, '_, Self::Reply>) -> Self::Tile {}

        fn receive(&mut self, (): &mut (), (): (), _cx: &mut LoadContext<'_, '_, Self::Reply>) {}
    }

    struct QueryableFill;

    impl crate::layer::render_layer::Layer for QueryableFill {
        type Style = mln_style::layers::Fill;
        type Input =
            crate::layer::tile_input::Features<crate::tests::types::layers::TestLayout<mln_style::layers::Fill>>;
        type Tile = ();

        fn new(_values: &crate::layer::render_layer::LayerValues<Self::Style>) -> Self {
            QueryableFill
        }

        fn evaluate(
            &mut self,
            _cx: crate::layer::render_layer::EvaluateCx<'_, Self>,
        ) -> crate::layer::render_layer::Evaluation {
            crate::layer::render_layer::Evaluation::TRANSLUCENT
        }

        fn prepare(
            &mut self,
            _cx: &mut crate::layer::render_layer::PrepareCx<'_, '_, Self>,
            _tiles: &[crate::render::tile::FrameTile<'_, Self>],
            _out: &mut crate::draw::draws::Draws,
        ) {
        }

        fn hit(
            &self,
            _values: &crate::layer::render_layer::LayerValues<Self::Style>,
            _region: &QueryRegion<'_>,
            _feature: &dyn GeometryTileFeature,
            _geometry: &GeometryCollection,
            _feature_state: &FeatureState,
        ) -> Hit {
            Hit::InPlace
        }
    }

    fn make_source_tiles_with_tile(wraps: &[i16]) -> (SourceTiles, Arc<crate::Registry>) {
        let mut builder = crate::RegistryBuilder::new();
        mln_style::expression::functions::register_builtin_functions(builder.functions_mut()).unwrap();
        crate::register_builtin_projections(&mut builder).unwrap();
        crate::tests::types::register_source_types(&mut builder).unwrap();
        builder.add_layer_type::<QueryableFill>().unwrap();
        let registry = builder.build();

        let make_feature = |id: Identifier, kind: &str| {
            let mut props = PropertyMap::new();
            props.insert("kind".to_owned(), Value::String(kind.to_owned()));
            TileFeature {
                geometry: Some(Geometry::Polygon(Polygon::new(
                    LineString::from(vec![(100i16, 100), (4000, 100), (4000, 4000), (100, 4000), (100, 100)]),
                    vec![],
                ))),
                properties: Arc::new(props),
                id,
            }
        };
        // Feature 0 is unique; features 1 and 2 are distinct source features with
        // identical properties and geometry.
        let tile_data = TileData::Features(Arc::new(vec![
            make_feature(Identifier::Uint(1), "unique"),
            make_feature(Identifier::Null, "shared"),
            make_feature(Identifier::Null, "shared"),
        ]));

        let mut index_builder = FeatureIndexBuilder::new(Some(tile_data));
        index_builder.set_bucket_layer_ids("fill-layer", &["fill-layer".to_owned()]);
        let ring = vec![Point::new(100, 100), Point::new(4000, 100), Point::new(4000, 4000), Point::new(100, 4000)];
        for idx in 0..3 {
            index_builder.insert(&GeometryCollection::from(vec![ring.clone()]), idx, "", "fill-layer");
        }
        let feature_index = Arc::new(index_builder.finish());

        let contents = Contents::Geometry(Box::new(GeometryContents::new(
            LayoutResult::new(LayoutBuckets::default(), feature_index),
            Answer::default(),
            Dependencies::default(),
        )));

        let id = DataTileID::with_zxy(0, 0, 0, 0);
        let params = LayoutParams {
            mode: MapMode::Continuous,
            pixel_ratio: 1.0,
            subdivision_granularity: SubdivisionGranularitySetting::none(),
            first_load: true,
        };
        let mut tile = Tile::new(
            id,
            Load::new(),
            Pipeline::new(TileKind::Geometry, mln_style::tileset::RasterEncoding::Mapbox, 1, params),
        );
        tile.shown = Some(Shown { contents, feature_state_version: 0, answer_outdated: false });

        let mut source_tiles = SourceTiles::new(SourceInfo::new(SourceKey(1), "src".to_owned(), Box::new(StubOrigin)));
        source_tiles.insert(tile);
        for &wrap in wraps {
            source_tiles.rendered.insert(UnwrappedTileID::with_wrap(wrap, id.canonical), Rendered::ideal(id));
        }
        (source_tiles, registry)
    }

    #[test]
    fn multi_copy_deduplicates_features_across_world_copies_in_o1() {
        // Flat map with two wrapped copies (-1 and 0) of the same canonical tile.
        let (source_tiles, registry) = make_source_tiles_with_tile(&[-1, 0]);
        let style_layer = StyleLayer::new(registry.style(), "fill", "fill-layer", "src").unwrap();
        let render_layer = registry.layer_type("fill").unwrap().create_render_layer(style_layer.style()).unwrap();
        let mut layers = QueryLayers::default();
        layers.insert(render_layer.id(), &*render_layer);

        let mut transform = Transform::new(ConstrainMode::HeightOnly);
        transform.resize(Size::new(1024, 512)).unwrap();
        transform.jump_to(&CameraOptions { zoom: Some(0.0), ..Default::default() });
        let view = transform.view().clone();
        let proj_matrix = view.projection_matrix_with(view.near_z(), false);
        let options = RenderedQueryOptions::default();
        // Box spans both wrap -1 and wrap 0 on the 1024px wide viewport at z=0.
        let screen = [
            ScreenCoordinate::new(0.0, 0.0),
            ScreenCoordinate::new(1024.0, 0.0),
            ScreenCoordinate::new(1024.0, 512.0),
            ScreenCoordinate::new(0.0, 512.0),
        ];
        let query = RenderedFeatureQuery {
            screen: &screen,
            ground: None,
            view: &view,
            layers: &layers,
            options: &options,
            global_state: None,
            proj_matrix: &proj_matrix,
        };

        let results = source_tiles.query_rendered_features(&query, false).unwrap();
        let found = &results["fill-layer"];
        // All 3 distinct features appear once each (not duplicated across wraps
        // -1 and 0, and distinct features 1 & 2 with identical payload are both
        // preserved) in reverse insertion order.
        let indices: Vec<Option<usize>> = found.iter().map(|f| f.feature_index).collect();
        assert_eq!(indices, vec![Some(2), Some(1), Some(0)]);

        // Globe mode tests all 3 copies (-1, 0, 1) of a single canonical tile.
        let (globe_tiles, _) = make_source_tiles_with_tile(&[0]);
        let mut globe_transform = Transform::new(ConstrainMode::HeightOnly);
        globe_transform.resize(Size::new(512, 512)).unwrap();
        globe_transform.set_projection(crate::camera::ViewProjection::vertical_perspective());
        globe_transform.jump_to(&CameraOptions { zoom: Some(0.0), ..Default::default() });
        let globe_view = globe_transform.view().clone();
        assert!(globe_view.is_globe());
        let globe_proj = globe_view.projection_matrix_with(globe_view.near_z(), false);
        let globe_screen = [
            ScreenCoordinate::new(0.0, 0.0),
            ScreenCoordinate::new(512.0, 0.0),
            ScreenCoordinate::new(512.0, 512.0),
            ScreenCoordinate::new(0.0, 512.0),
        ];
        let globe_query = RenderedFeatureQuery {
            screen: &globe_screen,
            ground: None,
            view: &globe_view,
            layers: &layers,
            options: &options,
            global_state: None,
            proj_matrix: &globe_proj,
        };

        let globe_results = globe_tiles.query_rendered_features(&globe_query, true).unwrap();
        let globe_found = &globe_results["fill-layer"];
        let globe_indices: Vec<Option<usize>> = globe_found.iter().map(|f| f.feature_index).collect();
        assert_eq!(globe_indices, vec![Some(2), Some(1), Some(0)]);
    }
}
