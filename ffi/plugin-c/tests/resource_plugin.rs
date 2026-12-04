//! End-to-end validation of a plugin layer's draw resources over the C Plugin
//! ABI (`mln_plugin` + `libmaplibre_native_c`): the file a feature names loads
//! through the map's file source, fetches secondary sub-resources, decodes
//! once on a worker (including host image decoding), reaches the tile's
//! resources, and its weak handle reports liveness until no tile draws with it.

mod common;

use std::sync::Arc;

use common::CMapHost;
use mln_plugin::{
    EvaluateCx, EvaluatedLayer, Evaluation, ImageAlpha, LayerDesc, LayerInput, LayerInstance, LayerPlugin,
    PropertyDesc, RenderPasses, ResourceBuilder, ResourceDecodeCx, ResourceUse, Result, TerrainMode, TileBuildCx,
    TileCx, TileGeometryBuilder, TileOrder, WeakResource,
};
use mln_plugin_c::RegistryBuilder;
use parking_lot::Mutex;

type SeenTileResource = (String, Vec<u8>, u32, u32);

#[derive(Default)]
struct Record {
    decoded: Mutex<Vec<(u32, String)>>,
    /// What each `create_tile_resources` saw of the tile's draw resource 0.
    tile_resources: Mutex<Vec<Option<SeenTileResource>>>,
    /// Weak handle downgraded from the loaded resource.
    weak: Mutex<Option<WeakResource>>,
}

struct ModelPlugin {
    record: Arc<Record>,
}

struct ModelInstance {
    record: Arc<Record>,
}

const PROPERTIES: &[PropertyDesc<'static>] = &[PropertyDesc::resource_kind("model", "", ResourceUse::DRAW, 3)];

impl LayerPlugin for ModelPlugin {
    type Instance = ModelInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: "org.maplibre.test-model-layer",
            input: LayerInput::GeometryTiles,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::Flat,
            is_volume: false,
            properties: PROPERTIES,
        }
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<ModelInstance> {
        Ok(ModelInstance { record: Arc::clone(&self.record) })
    }

    fn decode_resource(&self, cx: &ResourceDecodeCx<'_>, out: &mut ResourceBuilder<'_>) -> Result<()> {
        self.record.decoded.lock().push((cx.kind(), cx.url().to_owned()));
        let text = std::str::from_utf8(cx.bytes()).map_err(|_| mln_plugin::Error::invalid_argument("not UTF-8"))?;
        if let Some(sub_req) = text.strip_prefix("sub:") {
            let Some(sub_bytes) = cx.sub_resource(sub_req) else {
                out.need_resource(sub_req)?;
                return Ok(());
            };
            out.set_metadata(b"car+tex")?;
            out.add_buffer(b"verts")?;
            out.add_encoded_image(sub_bytes, ImageAlpha::Straight)?;
            return Ok(());
        }
        out.set_metadata(text.as_bytes())?;
        out.add_buffer(cx.bytes())?;
        Ok(())
    }

    fn build_tile_geometry(&self, cx: &mut TileBuildCx<'_>, _out: &mut TileGeometryBuilder<'_>) -> Result<()> {
        for feature in 0..cx.feature_count() {
            cx.load_feature(feature)?;
            cx.eval_draw_resource(0, 0, true)?;
        }
        Ok(())
    }
}

impl LayerInstance for ModelInstance {
    type TileResources = ();

    fn evaluate(&mut self, _cx: EvaluateCx<'_>) -> Evaluation {
        Evaluation::passes(RenderPasses::TRANSLUCENT)
    }

    fn create_tile_resources(&mut self, cx: &mut TileCx<'_>, _previous: Option<&mut ()>) -> Result<Option<()>> {
        let model = cx.resource(0).map(|resource| {
            *self.record.weak.lock() = Some(resource.downgrade());
            let meta = String::from_utf8(resource.metadata().to_vec()).unwrap();
            let buf = resource.buffer(0).unwrap_or(&[]).to_vec();
            let (w, h) = resource.image(0).map_or((0, 0), |img| (img.width, img.height));
            (meta, buf, w, h)
        });
        self.record.tile_resources.lock().push(model);
        Ok(Some(()))
    }
}

/// Minimal valid 1x1 RGBA8 PNG (red pixel `[255, 0, 0, 255]`).
const PNG_1X1_RED: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D,
    0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[test]
fn a_still_image_draws_with_the_file_a_feature_names_through_the_c_abi() {
    let assets = tempfile::tempdir().expect("tempdir");
    std::fs::write(assets.path().join("car.txt"), "sub:tex.png").expect("write primary asset");
    std::fs::write(assets.path().join("tex.png"), PNG_1X1_RED).expect("write sub-resource png");

    let record = Arc::new(Record::default());
    let mut builder = RegistryBuilder::new().expect("RegistryBuilder::new");
    builder.register_builtins().expect("register_builtins");
    builder.register_layer(ModelPlugin { record: Arc::clone(&record) }).expect("register_layer");
    let registry = builder.build().expect("build registry");

    let host = CMapHost::with_asset_path(&registry, 64, 64, assets.path().to_str().expect("UTF-8 path"));
    host.set_style_json(
        r#"{
  "version": 8,
  "center": [0, 0],
  "zoom": 0,
  "sources": {
    "points": {
      "type": "geojson",
      "data": {
        "type": "FeatureCollection",
        "features": [
          { "type": "Feature", "properties": { "model": "asset://car.txt" },
            "geometry": { "type": "Point", "coordinates": [0, 0] } },
          { "type": "Feature", "properties": { "model": "asset://car.txt" },
            "geometry": { "type": "Point", "coordinates": [10, 10] } }
        ]
      }
    }
  },
  "layers": [
    { "id": "models", "type": "org.maplibre.test-model-layer", "source": "points",
      "layout": { "model": ["get", "model"] } }
  ]
}"#,
    );

    // A still image waits for the primary and sub-resource, so its tile draws with them.
    host.render_still();
    // Two decode calls: discovery (needs tex.png) + completion.
    assert_eq!(
        *record.decoded.lock(),
        [(3, "asset://car.txt".to_owned()), (3, "asset://car.txt".to_owned())],
        "one decode pipeline for every feature and tile"
    );
    assert_eq!(record.tile_resources.lock().last(), Some(&Some(("car+tex".to_owned(), b"verts".to_vec(), 1, 1))));
    let weak = record.weak.lock().clone().expect("weak handle recorded");
    assert!(weak.is_alive(), "tiles still hold the model");

    // Without the source, no tile holds the model anymore, so `weak.is_alive()` turns false.
    host.set_style_json(r#"{ "version": 8, "sources": {}, "layers": [] }"#);
    host.render_still();
    assert!(!weak.is_alive(), "model released once no tile holds it");
}

#[derive(Default)]
struct LayoutRecord {
    decoded: Mutex<Vec<(u32, String)>>,
    layout_bytes: Mutex<Vec<Option<String>>>,
    draw_meta: Mutex<Vec<Option<String>>>,
}

struct LayoutPlugin {
    record: Arc<LayoutRecord>,
}

struct LayoutInstance {
    record: Arc<LayoutRecord>,
}

const LAYOUT_PROPERTIES: &[PropertyDesc<'static>] =
    &[PropertyDesc::resource_kind("model", "", ResourceUse::LAYOUT.union(ResourceUse::DRAW), 5)];

impl LayerPlugin for LayoutPlugin {
    type Instance = LayoutInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: "org.maplibre.test-layout-model-layer",
            input: LayerInput::GeometryTiles,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::Flat,
            is_volume: false,
            properties: LAYOUT_PROPERTIES,
        }
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<LayoutInstance> {
        Ok(LayoutInstance { record: Arc::clone(&self.record) })
    }

    fn decode_resource(&self, cx: &ResourceDecodeCx<'_>, out: &mut ResourceBuilder<'_>) -> Result<()> {
        self.record.decoded.lock().push((cx.kind(), cx.url().to_owned()));
        let text = std::str::from_utf8(cx.bytes()).map_err(|_| mln_plugin::Error::invalid_argument("not UTF-8"))?;
        out.set_layout(format!("lay:{text}").as_bytes())?;
        out.set_metadata(format!("drw:{text}").as_bytes())?;
        Ok(())
    }

    fn discovers_tile_resources(&self) -> bool {
        true
    }

    fn discover_tile_resources(&self, cx: &mut TileBuildCx<'_>) -> Result<()> {
        if cx.feature_count() > 0 {
            cx.request_layout_resource(6, "asset://extra.txt")?;
        }
        Ok(())
    }

    fn build_tile_geometry(&self, cx: &mut TileBuildCx<'_>, out: &mut TileGeometryBuilder<'_>) -> Result<()> {
        for feature in 0..cx.feature_count() {
            cx.load_feature(feature)?;
            cx.eval_draw_resource(0, 0, true)?;
            let main = cx.eval_layout_resource(0, 0, true)?.map(|r| String::from_utf8(r.bytes.to_vec()).unwrap());
            let extra =
                cx.get_layout_resource(6, "asset://extra.txt").map(|r| String::from_utf8(r.bytes.to_vec()).unwrap());
            let combined = match (main, extra) {
                (Some(a), Some(b)) => Some(format!("{a}+{b}")),
                _ => None,
            };
            self.record.layout_bytes.lock().push(combined.clone());
            if let Some(text) = combined {
                out.set_metadata(text.as_bytes())?;
            }
        }
        Ok(())
    }
}

impl LayerInstance for LayoutInstance {
    type TileResources = ();

    fn evaluate(&mut self, _cx: EvaluateCx<'_>) -> Evaluation {
        Evaluation::passes(RenderPasses::TRANSLUCENT)
    }

    fn create_tile_resources(&mut self, cx: &mut TileCx<'_>, _previous: Option<&mut ()>) -> Result<Option<()>> {
        let meta = cx.resource(0).map(|r| String::from_utf8(r.metadata().to_vec()).unwrap());
        self.record.draw_meta.lock().push(meta);
        Ok(Some(()))
    }
}

#[test]
fn layout_and_discovered_resources_cross_the_c_abi() {
    let assets = tempfile::tempdir().expect("tempdir");
    std::fs::write(assets.path().join("car.txt"), "car").expect("write car");
    std::fs::write(assets.path().join("extra.txt"), "wheel").expect("write extra");

    let record = Arc::new(LayoutRecord::default());
    let mut builder = RegistryBuilder::new().expect("RegistryBuilder::new");
    builder.register_builtins().expect("register_builtins");
    builder.register_layer(LayoutPlugin { record: Arc::clone(&record) }).expect("register_layer");
    let registry = builder.build().expect("build registry");

    let host = CMapHost::with_asset_path(&registry, 64, 64, assets.path().to_str().expect("UTF-8 path"));
    host.set_style_json(
        r#"{
  "version": 8,
  "center": [0, 0],
  "zoom": 0,
  "sources": {
    "points": {
      "type": "geojson",
      "data": {
        "type": "FeatureCollection",
        "features": [
          { "type": "Feature", "properties": { "model": "asset://car.txt" },
            "geometry": { "type": "Point", "coordinates": [0, 0] } }
        ]
      }
    }
  },
  "layers": [
    { "id": "models", "type": "org.maplibre.test-layout-model-layer", "source": "points",
      "layout": { "model": ["get", "model"] } }
  ]
}"#,
    );

    host.render_still();
    let decoded = record.decoded.lock().clone();
    assert!(decoded.contains(&(5, "asset://car.txt".to_owned())));
    assert!(decoded.contains(&(6, "asset://extra.txt".to_owned())));
    assert_eq!(record.layout_bytes.lock().last(), Some(&Some("lay:car+lay:wheel".to_owned())));
    assert_eq!(record.draw_meta.lock().last(), Some(&Some("drw:car".to_owned())));
}

#[derive(Default)]
struct PaintRecord {
    decoded: Mutex<Vec<(u32, String)>>,
    seen_paint: Mutex<Vec<Option<String>>>,
    seen_layer: Mutex<Vec<Option<String>>>,
}

struct PaintResourcePlugin {
    record: Arc<PaintRecord>,
}

struct PaintResourceInstance {
    record: Arc<PaintRecord>,
    computed_index: Option<u32>,
}

const PAINT_PROPERTIES: &[PropertyDesc<'static>] = &[PropertyDesc::paint_resource_kind("model", "", 21)];

impl LayerPlugin for PaintResourcePlugin {
    type Instance = PaintResourceInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: "org.maplibre.test-paint-resource-layer",
            input: LayerInput::Frame,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::Flat,
            is_volume: false,
            properties: PAINT_PROPERTIES,
        }
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<PaintResourceInstance> {
        Ok(PaintResourceInstance { record: Arc::clone(&self.record), computed_index: None })
    }

    fn decode_resource(&self, cx: &ResourceDecodeCx<'_>, out: &mut ResourceBuilder<'_>) -> Result<()> {
        self.record.decoded.lock().push((cx.kind(), cx.url().to_owned()));
        let text = std::str::from_utf8(cx.bytes()).map_err(|_| mln_plugin::Error::invalid_argument("not UTF-8"))?;
        out.set_metadata(format!("paint:{text}").as_bytes())?;
        Ok(())
    }
}

impl LayerInstance for PaintResourceInstance {
    type TileResources = ();

    fn evaluate(&mut self, _cx: EvaluateCx<'_>) -> Evaluation {
        Evaluation::passes(RenderPasses::TRANSLUCENT)
    }

    fn update(&mut self, cx: &mut mln_plugin::UpdateCx<'_>) {
        self.computed_index = cx.request_resource(22, "asset://halo.txt").expect("request_resource");
    }

    fn prepare(&mut self, cx: &mut mln_plugin::PrepareCx<'_, ()>, _out: &mut mln_plugin::Draws<'_>) {
        let paint = cx.paint_resource(0).map(|r| String::from_utf8(r.metadata().to_vec()).unwrap());
        let layer = self
            .computed_index
            .and_then(|idx| cx.layer_resource(idx))
            .map(|r| String::from_utf8(r.metadata().to_vec()).unwrap());
        self.record.seen_paint.lock().push(paint);
        self.record.seen_layer.lock().push(layer);
    }
}

#[test]
fn paint_and_computed_layer_resources_cross_the_c_abi() {
    let assets = tempfile::tempdir().expect("tempdir");
    std::fs::write(assets.path().join("puck.txt"), "puck").expect("write puck");
    std::fs::write(assets.path().join("halo.txt"), "halo").expect("write halo");

    let record = Arc::new(PaintRecord::default());
    let mut builder = RegistryBuilder::new().expect("RegistryBuilder::new");
    builder.register_builtins().expect("register_builtins");
    builder.register_layer(PaintResourcePlugin { record: Arc::clone(&record) }).expect("register_layer");
    let registry = builder.build().expect("build registry");

    let host = CMapHost::with_asset_path(&registry, 64, 64, assets.path().to_str().expect("UTF-8 path"));
    host.set_style_json(
        r#"{
  "version": 8,
  "center": [0, 0],
  "zoom": 0,
  "sources": {},
  "layers": [
    { "id": "puck", "type": "org.maplibre.test-paint-resource-layer",
      "paint": { "model": "asset://puck.txt" } }
  ]
}"#,
    );

    host.render_still();
    let decoded = record.decoded.lock().clone();
    assert!(decoded.contains(&(21, "asset://puck.txt".to_owned())));
    assert!(decoded.contains(&(22, "asset://halo.txt".to_owned())));
    assert_eq!(record.seen_paint.lock().last(), Some(&Some("paint:puck".to_owned())));
    assert_eq!(record.seen_layer.lock().last(), Some(&Some("paint:halo".to_owned())));
}
