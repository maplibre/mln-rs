//! A plugin layer's `build_tile_geometry` over the C Plugin ABI: empty builds,
//! `MLN_STATUS_UNSUPPORTED`, and errors are isolated to the plugin layer so
//! other layers on the same tile still draw.

use std::sync::Arc;

use mln_plugin::{
    EvaluateCx, EvaluatedLayer, Evaluation, FeatureId, LayerDesc, LayerInput, LayerInstance, LayerPlugin, RenderPasses,
    Result, TileBuildCx, TileGeometryBuilder,
};
use parking_lot::Mutex;

use crate::common::{CMapHost, RegistryBuilder};

/// What a build of a tile's geometry returns.
type Build = fn(&mut TileBuildCx<'_>) -> Result<()>;

struct GeometryPlugin<F> {
    built: F,
}

struct GeometryInstance;

impl<F> LayerPlugin for GeometryPlugin<F>
where
    F: Fn(&mut TileBuildCx<'_>) -> Result<()> + Send + Sync + 'static,
{
    type Instance = GeometryInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc { name: "org.maplibre.test-geometry-layer", input: LayerInput::GeometryTiles, ..LayerDesc::default() }
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<GeometryInstance> {
        Ok(GeometryInstance)
    }

    fn build_tile_geometry(&self, cx: &mut TileBuildCx<'_>, _out: &mut TileGeometryBuilder<'_>) -> Result<()> {
        (self.built)(cx)
    }
}

impl LayerInstance for GeometryInstance {
    type TileResources = ();

    fn evaluate(&mut self, _cx: EvaluateCx<'_>) -> Evaluation {
        Evaluation::passes(RenderPasses::TRANSLUCENT)
    }
}

const STYLE: &str = r##"{
  "version": 8,
  "center": [0, 0],
  "zoom": 0,
  "sources": {
    "shapes": {
      "type": "geojson",
      "data": {
        "type": "Feature",
        "properties": {},
        "geometry": {
          "type": "Polygon",
          "coordinates": [[[-60, -60], [60, -60], [60, 60], [-60, 60], [-60, -60]]]
        }
      }
    }
  },
  "layers": [
    {
      "id": "built-in-fill",
      "type": "fill",
      "source": "shapes",
      "paint": { "fill-color": "#00ff00" }
    },
    {
      "id": "geometry",
      "type": "org.maplibre.test-geometry-layer",
      "source": "shapes"
    }
  ]
}"##;

#[test]
fn plugin_tile_geometry_empty_unsupported_and_error_do_not_blank_sibling_layers() {
    let cases: [Build; 3] = [
        |_| Ok(()),
        |_| Err(mln_plugin::Error::unsupported("build_tile_geometry not implemented")),
        |_| Err(mln_plugin::Error::invalid_state("plugin geometry failure")),
    ];
    for built in cases {
        let mut builder = RegistryBuilder::with_builtins().expect("RegistryBuilder::new");
        builder.register_layer(GeometryPlugin { built }).expect("register_layer");
        let registry = builder.build().expect("build registry");
        let host = CMapHost::new(&registry, 64, 64);
        host.set_style_json(STYLE);
        host.render_still();
        let center = host.read_image().pixel(32, 32);
        assert_eq!(center, [0, 255, 0, 255], "built-in sibling layer must still render on the tile");
    }
}

#[test]
fn revisiting_selected_features_preserves_their_ids_and_rings() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let results = Arc::clone(&seen);
    let mut builder = RegistryBuilder::with_builtins().unwrap();
    builder
        .register_layer(GeometryPlugin {
            built: move |cx: &mut TileBuildCx<'_>| {
                let mut samples = Vec::new();
                for index in [0, 2, 1, 299, 0, 299] {
                    let info = cx.load_feature(index)?;
                    let ring = cx.feature_ring(0).map(std::borrow::Cow::into_owned);
                    samples.push((info.id, ring, cx.feature_ring(1).is_some()));
                    cx.index_current_feature()?;
                }
                *results.lock() = samples;
                Ok(())
            },
        })
        .unwrap();
    let registry = builder.build().unwrap();
    let host = CMapHost::new(&registry, 64, 64);
    let mut style = mln_wire::json::parse_str(STYLE).unwrap();
    let features: Vec<mln_wire::json::Value> = (0..300)
        .map(|i| {
            mln_wire::json!({
                "type": "Feature",
                "id": i,
                "properties": {},
                "geometry": { "type": "Point", "coordinates": [f64::from(i - 150) / 5.0, 0] }
            })
        })
        .collect();
    if let Some(sources) = style.get_mut("sources")
        && let Some(shapes) = sources.get_mut("shapes")
        && let Some(obj) = shapes.as_object_mut()
    {
        obj.insert("data".to_owned(), mln_wire::json!({"type": "FeatureCollection", "features": features}));
    }
    host.set_style_json(&style.to_string());
    host.render_still();

    let samples = seen.lock();
    assert_eq!(samples.len(), 6);
    for ((id, ring, extra), expected) in samples.iter().zip([0, 2, 1, 299, 0, 299]) {
        assert_eq!(*id, Some(FeatureId::U64(expected)));
        assert_eq!(ring.as_ref().unwrap().len(), 1);
        assert!(!extra);
    }
    assert_ne!(samples[0].1, samples[3].1);
    assert_eq!(samples[0].1, samples[4].1);
    assert_eq!(samples[3].1, samples[5].1);
}
