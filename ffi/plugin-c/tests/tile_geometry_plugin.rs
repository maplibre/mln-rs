//! A plugin layer's `build_tile_geometry` over the C Plugin ABI: what the
//! host makes of a tile with no geometry and of a failed build.

mod common;

use common::{CMapHost, RegistryBuilder};
use mln_plugin::{
    EvaluateCx, EvaluatedLayer, Evaluation, LayerDesc, LayerInput, LayerInstance, LayerPlugin, RenderPasses, Result,
    TileBuildCx, TileGeometryBuilder,
};
use mln_plugin_c::abi::raw::{STATUS_NATIVE_ERROR, STATUS_OK, Status};

/// What a build of a tile's geometry returns.
type Build = fn() -> Result<()>;

struct GeometryPlugin {
    built: Build,
}

struct GeometryInstance;

impl LayerPlugin for GeometryPlugin {
    type Instance = GeometryInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc { name: "org.maplibre.test-geometry-layer", input: LayerInput::GeometryTiles, ..LayerDesc::default() }
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<GeometryInstance> {
        Ok(GeometryInstance)
    }

    fn build_tile_geometry(&self, _cx: &mut TileBuildCx<'_>, _out: &mut TileGeometryBuilder<'_>) -> Result<()> {
        (self.built)()
    }
}

impl LayerInstance for GeometryInstance {
    type TileResources = ();

    fn evaluate(&mut self, _cx: EvaluateCx<'_>) -> Evaluation {
        Evaluation::passes(RenderPasses::TRANSLUCENT)
    }
}

const STYLE: &str = r#"{
  "version": 8,
  "center": [0, 0],
  "zoom": 0,
  "sources": {
    "points": {
      "type": "geojson",
      "data": { "type": "Feature", "properties": {}, "geometry": { "type": "Point", "coordinates": [0, 0] } }
    }
  },
  "layers": [{ "id": "geometry", "type": "org.maplibre.test-geometry-layer", "source": "points" }]
}"#;

#[test]
fn a_tile_without_geometry_renders_and_a_failed_build_fails_it() {
    let cases: [(Build, Status, &str); 2] = [
        (|| Ok(()), STATUS_OK, ""),
        (
            || Err(mln_plugin::Error::unsupported("a host call is unsupported")),
            STATUS_NATIVE_ERROR,
            "build_tile_geometry failed: a host call is unsupported",
        ),
    ];
    for (built, expected, reason) in cases {
        let mut builder = RegistryBuilder::new().expect("RegistryBuilder::new");
        builder.register_builtins().expect("register_builtins");
        builder.register_layer(GeometryPlugin { built }).expect("register_layer");
        let registry = builder.build().expect("build registry");
        let host = CMapHost::new(&registry, 64, 64);
        host.set_style_json(STYLE);
        let (status, message) = host.try_render_still();
        assert_eq!(status, expected, "{message}");
        assert!(message.contains(reason), "{message}");
    }
}
