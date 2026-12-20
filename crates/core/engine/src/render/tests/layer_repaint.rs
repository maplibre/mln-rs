//! Frame clock propagation to `Layer::evaluate` and `Layer::prepare`, and
//! continuous / scheduled layer repaint signaling (`Evaluation::repaint`).

use std::sync::Arc;
use std::time::Duration;

use mln_style::layer::{LayerStyle, LayerTypeInfo, NoProperties, SourceKind, StyleLayerType};
use mln_style::size::Size;
use mln_style::time::Instant;
use mln_style::types::VisibilityType;
use mln_style::{Edit, Layer as StyleLayer, Style};
use parking_lot::Mutex;

use super::{TestRenderer, update_parameters};
use crate::RegistryBuilder;
use crate::camera::transform::Transform;
use crate::camera::{CameraOptions, ConstrainMode};
use crate::draw::draws::Draws;
use crate::layer::{EvaluateCx, Evaluation, FrameTile, Layer, LayerValues, NoTiles, PrepareCx};
use crate::map::MapMode;
use crate::render::events::{RendererEvent, Repaint};
use crate::render::update_parameters::UpdateParameters;

/// What the test layer's `evaluate` returns next, based on the frame's time.
#[derive(Clone, Copy, Default)]
enum RepaintPlan {
    /// Default `Evaluation::TRANSLUCENT` with no repaint requested.
    #[default]
    Idle,
    /// Requests `Repaint::Now` while `time_point < until`, then stops.
    ContinuousUntil(Instant),
    /// Requests `Repaint::At(at)` while `time_point < at`, then stops.
    ScheduledAt(Instant),
    /// Always returns the given `Evaluation`.
    Fixed(Evaluation),
}

#[derive(Default)]
struct ProbeState {
    plan: RepaintPlan,
    evaluate_times: Vec<Option<Instant>>,
    prepare_times: Vec<Option<Instant>>,
}

#[derive(Clone, Default)]
struct ProbeHandle(Arc<Mutex<ProbeState>>);

struct ProbeStyle;

impl StyleLayerType for ProbeStyle {
    const INFO: LayerTypeInfo = LayerTypeInfo::borrowed("test.probe", SourceKind::None, false);

    type LayoutProperties = NoProperties;
    type PaintProperties = NoProperties;
    type Extra = ProbeHandle;
}

struct ProbeLayer {
    state: ProbeHandle,
}

impl Layer for ProbeLayer {
    type Style = ProbeStyle;
    type Input = NoTiles;
    type Tile = ();

    fn new(values: &LayerValues<Self::Style>) -> Self {
        ProbeLayer { state: values.style.extra.clone() }
    }

    fn evaluate(&mut self, cx: EvaluateCx<'_, Self>) -> Evaluation {
        let now = cx.time_point();
        let mut state = self.state.0.lock();
        state.evaluate_times.push(now);
        match state.plan {
            RepaintPlan::Idle => Evaluation::TRANSLUCENT,
            RepaintPlan::ContinuousUntil(until) => {
                let repaint = if now.is_some_and(|now| now < until) { Repaint::Now } else { Repaint::Idle };
                Evaluation { repaint, ..Evaluation::TRANSLUCENT }
            }
            RepaintPlan::ScheduledAt(at) => {
                let repaint = if now.is_some_and(|now| now < at) { Repaint::At(at) } else { Repaint::Idle };
                Evaluation { repaint, ..Evaluation::TRANSLUCENT }
            }
            RepaintPlan::Fixed(eval) => eval,
        }
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, '_, Self>, _tiles: &[FrameTile<'_, Self>], _out: &mut Draws) {
        assert_eq!(cx.frame.time_point, cx.frame.time_point());
        self.state.0.lock().prepare_times.push(cx.frame.time_point());
    }
}

/// A probe layer that opts into retaining prepared map draws across unchanged
/// frames (`RETAIN_DRAWS = true`).
struct RetainedProbeStyle;

impl StyleLayerType for RetainedProbeStyle {
    const INFO: LayerTypeInfo = LayerTypeInfo::borrowed("test.retained-probe", SourceKind::None, false);

    type LayoutProperties = NoProperties;
    type PaintProperties = NoProperties;
    type Extra = ProbeHandle;
}

struct RetainedProbeLayer {
    state: ProbeHandle,
}

impl Layer for RetainedProbeLayer {
    type Style = RetainedProbeStyle;
    type Input = NoTiles;
    type Tile = ();
    const RETAIN_DRAWS: bool = true;

    fn new(values: &LayerValues<Self::Style>) -> Self {
        RetainedProbeLayer { state: values.style.extra.clone() }
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, '_, Self>, _tiles: &[FrameTile<'_, Self>], _out: &mut Draws) {
        self.state.0.lock().prepare_times.push(cx.frame.time_point());
    }
}

/// A raster-tiled layer with `RETAIN_DRAWS = true` and a 300ms tile fade,
/// recording each `prepare` call's observed opacity (`fade.shown` or `1.0`).
struct FadingRasterStyle;

impl StyleLayerType for FadingRasterStyle {
    const INFO: LayerTypeInfo = LayerTypeInfo::borrowed("test.fading-raster", SourceKind::Raster, false);

    type LayoutProperties = NoProperties;
    type PaintProperties = NoProperties;
    type Extra = Arc<Mutex<Vec<f32>>>;
}

struct FadingRasterLayer {
    opacities: Arc<Mutex<Vec<f32>>>,
}

impl Layer for FadingRasterLayer {
    type Style = FadingRasterStyle;
    type Input = crate::layer::RasterTiles;
    type Tile = ();
    const RETAIN_DRAWS: bool = true;

    fn tile_fade(_values: &crate::layer::EvaluatedLayer<Self::Style>) -> Duration {
        Duration::from_millis(300)
    }

    fn new(values: &LayerValues<Self::Style>) -> Self {
        FadingRasterLayer { opacities: Arc::clone(&values.style.extra) }
    }

    fn tile(
        &mut self,
        _cx: &mut crate::layer::TileCx<'_, '_, Self>,
        _tile: FrameTile<'_, Self>,
        _data: crate::layer::TileData<'_, Self>,
        _previous: Option<Self::Tile>,
    ) -> Option<Self::Tile> {
        Some(())
    }

    fn prepare(&mut self, _cx: &mut PrepareCx<'_, '_, Self>, tiles: &[FrameTile<'_, Self>], _out: &mut Draws) {
        if let Some(tile) = tiles.first() {
            let opacity = tile.fade().map_or(1.0, |fade| fade.shown(Duration::from_millis(300)));
            self.opacities.lock().push(opacity);
        }
    }
}

/// A minimal layer that relies on the default `Layer::evaluate` implementation.
struct DefaultEvalStyle;

impl StyleLayerType for DefaultEvalStyle {
    const INFO: LayerTypeInfo = LayerTypeInfo::borrowed("test.default-eval", SourceKind::None, false);

    type LayoutProperties = NoProperties;
    type PaintProperties = NoProperties;
    type Extra = ();
}

struct DefaultEvalLayer;

impl Layer for DefaultEvalLayer {
    type Style = DefaultEvalStyle;
    type Input = NoTiles;
    type Tile = ();

    fn new(_values: &LayerValues<Self::Style>) -> Self {
        DefaultEvalLayer
    }
}

struct Harness {
    registry: Arc<crate::Registry>,
    renderer: TestRenderer,
    transform: Transform,
    style: Style,
}

impl Harness {
    fn new() -> Self {
        let mut builder = RegistryBuilder::new();
        mln_style::expression::functions::register_builtin_functions(builder.functions_mut()).unwrap();
        builder.add_layer_type::<ProbeLayer>().unwrap();
        builder.add_layer_type::<RetainedProbeLayer>().unwrap();
        builder.add_layer_type::<DefaultEvalLayer>().unwrap();
        let registry = builder.build();
        let renderer = TestRenderer::with_registry(Size::new(64, 64), Arc::clone(&registry), &crate::tests::pool());
        let mut transform = Transform::new(ConstrainMode::HeightOnly);
        transform.resize(Size::new(64, 64)).unwrap();
        let style = Style::new(Arc::clone(registry.style()));
        Harness { registry, renderer, transform, style }
    }

    fn add_probe(
        &mut self,
        id: &str,
        plan: RepaintPlan,
        visibility: VisibilityType,
        min_zoom: f64,
        max_zoom: f64,
    ) -> ProbeHandle {
        let handle = ProbeHandle(Arc::new(Mutex::new(ProbeState { plan, ..Default::default() })));
        let mut layer_style = LayerStyle::<ProbeStyle>::new(id.to_owned(), String::new());
        layer_style.extra = handle.clone();
        let mut layer = StyleLayer::from_style(Arc::new(layer_style), self.registry.style());
        layer.set_visibility(visibility);
        layer.set_min_zoom(min_zoom);
        layer.set_max_zoom(max_zoom);
        self.style.apply(Edit::AddLayer { layer, before: None }).unwrap();
        handle
    }

    fn set_visibility(&mut self, id: &str, visibility: VisibilityType) {
        let json = match visibility {
            VisibilityType::Visible => r#""visible""#,
            VisibilityType::None => r#""none""#,
        };
        self.style.set_layer_property_json(id, "visibility", json).unwrap();
    }

    fn frame(&mut self, mode: MapMode, time_point: Option<Instant>) -> Repaint {
        let parameters = UpdateParameters {
            time_point,
            fade_duration: Some(Duration::ZERO),
            ..update_parameters(Arc::new(self.style.clone()), self.transform.view().clone(), mode)
        };
        self.renderer
            .frame(&Arc::new(parameters))
            .into_iter()
            .find_map(|event| match event {
                RendererEvent::RenderFrameFinished { repaint, error, .. } => {
                    assert!(error.is_none(), "frame failed: {error:?}");
                    Some(repaint)
                }
                _ => None,
            })
            .expect("the frame's report")
    }
}

#[test]
fn custom_layer_receives_frame_time_point_in_evaluate_and_prepare() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let t1 = start + Duration::from_millis(16);
    let probe = harness.add_probe(
        "probe",
        RepaintPlan::ContinuousUntil(t1 + Duration::from_millis(16)),
        VisibilityType::Visible,
        0.0,
        24.0,
    );

    harness.frame(MapMode::Continuous, Some(start));
    harness.frame(MapMode::Continuous, Some(t1));
    // Static mode has no frame clock; the layer re-evaluates with `None`.
    assert_eq!(harness.frame(MapMode::Static, None), Repaint::Idle);

    let state = probe.0.lock();
    assert_eq!(state.evaluate_times, vec![Some(start), Some(t1), None]);
    assert_eq!(state.prepare_times, vec![Some(start), Some(t1), None]);
}

#[test]
fn continuous_needs_repaint_drives_frames_until_layer_stops() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let end = start + Duration::from_millis(100);
    let probe = harness.add_probe("anim", RepaintPlan::ContinuousUntil(end), VisibilityType::Visible, 0.0, 24.0);

    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Now);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start + Duration::from_millis(50))), Repaint::Now);
    assert_eq!(harness.frame(MapMode::Continuous, Some(end)), Repaint::Idle);

    // Once the layer stops asking for repaints, subsequent frames do not
    // re-evaluate it and the map remains idle.
    let eval_count_at_end = probe.0.lock().evaluate_times.len();
    assert_eq!(eval_count_at_end, 3);
    assert_eq!(harness.frame(MapMode::Continuous, Some(end + Duration::from_millis(50))), Repaint::Idle);
    assert_eq!(probe.0.lock().evaluate_times.len(), eval_count_at_end);
}

#[test]
fn scheduled_repaint_at_waits_until_deadline_then_reevaluates() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let due = start + Duration::from_millis(200);
    let probe = harness.add_probe("blink", RepaintPlan::ScheduledAt(due), VisibilityType::Visible, 0.0, 24.0);

    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::At(due));
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start)]);

    // An earlier frame before the deadline preserves the instant without
    // re-evaluating the layer.
    assert_eq!(harness.frame(MapMode::Continuous, Some(start + Duration::from_millis(50))), Repaint::At(due));
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start)]);

    // At the deadline, the layer re-evaluates and clears the instant.
    assert_eq!(harness.frame(MapMode::Continuous, Some(due)), Repaint::Idle);
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start), Some(due)]);

    // Subsequent frames stay idle.
    assert_eq!(harness.frame(MapMode::Continuous, Some(due + Duration::from_millis(50))), Repaint::Idle);
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start), Some(due)]);
}

#[test]
fn hidden_out_of_zoom_and_static_layers_do_not_request_repaints() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let due = start + Duration::from_millis(100);
    let always_repaint = Evaluation { repaint: Repaint::Now, ..Evaluation::TRANSLUCENT };
    let always_scheduled = Evaluation { repaint: Repaint::At(due), ..Evaluation::TRANSLUCENT };

    // Hidden layer does not request repaints until made visible.
    harness.add_probe("hidden", RepaintPlan::Fixed(always_repaint), VisibilityType::None, 0.0, 24.0);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);

    harness.set_visibility("hidden", VisibilityType::Visible);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Now);
    harness.set_visibility("hidden", VisibilityType::None);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);

    // Layer outside its zoom range does not request repaints until in range.
    let ranged = harness.add_probe("ranged", RepaintPlan::Fixed(always_scheduled), VisibilityType::Visible, 5.0, 24.0);
    harness.transform.jump_to(&CameraOptions { zoom: Some(2.0), ..Default::default() });
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);

    harness.transform.jump_to(&CameraOptions { zoom: Some(6.0), ..Default::default() });
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::At(due));

    // Static mode never requests repaints even for visible layers in range.
    harness.set_visibility("hidden", VisibilityType::Visible);
    assert_eq!(harness.frame(MapMode::Static, None), Repaint::Idle);
    assert!(ranged.0.lock().evaluate_times.last().is_some_and(Option::is_none));
}

#[test]
fn default_evaluation_leaves_idle_map_without_repaint() {
    let mut harness = Harness::new();
    let layer_style = LayerStyle::<DefaultEvalStyle>::new("idle".to_owned(), String::new());
    let layer = StyleLayer::from_style(Arc::new(layer_style), harness.registry.style());
    harness.style.apply(Edit::AddLayer { layer, before: None }).unwrap();

    let start = crate::tests::start_time();
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start + Duration::from_millis(16))), Repaint::Idle);
}

#[test]
fn retained_draws_skip_prepare_until_frame_or_layer_changes() {
    let mut harness = Harness::new();
    let handle = ProbeHandle::default();
    let mut layer_style = LayerStyle::<RetainedProbeStyle>::new("retained".to_owned(), String::new());
    layer_style.extra = handle.clone();
    let layer = StyleLayer::from_style(Arc::new(layer_style), harness.registry.style());
    harness.style.apply(Edit::AddLayer { layer, before: None }).unwrap();

    // First frame prepares the layer.
    let start = crate::tests::start_time();
    harness.frame(MapMode::Continuous, Some(start));
    assert_eq!(handle.0.lock().prepare_times.len(), 1);

    // Identical camera/style on a later tick skips prepare.
    let t1 = start + Duration::from_millis(16);
    harness.frame(MapMode::Continuous, Some(t1));
    assert_eq!(handle.0.lock().prepare_times.len(), 1);

    // Moving the camera invalidates retained draws and re-runs prepare.
    let t2 = start + Duration::from_millis(32);
    harness.transform.jump_to(&CameraOptions { zoom: Some(3.0), ..Default::default() });
    harness.frame(MapMode::Continuous, Some(t2));
    assert_eq!(handle.0.lock().prepare_times.len(), 2);

    // Staying at the new camera skips prepare again.
    let t3 = start + Duration::from_millis(48);
    harness.frame(MapMode::Continuous, Some(t3));
    assert_eq!(handle.0.lock().prepare_times.len(), 2);

    // Restyling the layer invalidates retained draws.
    let t4 = start + Duration::from_millis(64);
    harness.set_visibility("retained", VisibilityType::None);
    harness.frame(MapMode::Continuous, Some(t4));
    harness.set_visibility("retained", VisibilityType::Visible);
    harness.frame(MapMode::Continuous, Some(t4));
    assert_eq!(handle.0.lock().prepare_times.len(), 3);
}

#[test]
fn retained_raster_layer_reprepares_on_first_frame_after_tile_fade_expires() {
    use crate::storage::stub_file_source::{ResponseType, StubFileSource};
    use crate::storage::{FileSource, Response};

    let mut image = mln_style::bitmap::PremultipliedImage::new(Size::new(4, 4));
    image.data.fill(255);
    let png = Arc::new(crate::image::encode_png(&image));

    let mut builder = RegistryBuilder::new();
    mln_style::expression::functions::register_builtin_functions(builder.functions_mut()).unwrap();
    crate::tests::types::register_source_types(&mut builder).unwrap();
    builder.add_layer_type::<FadingRasterLayer>().unwrap();
    let registry = builder.build();

    let parsed = Style::from_json(
        registry.style(),
        r#"{"version": 8, "sources": {"raster": {"type": "raster", "tiles": ["raster/{z}/{x}/{y}.png"], "tileSize": 256}}, "layers": []}"#,
    )
    .unwrap();
    let mut style = Style::new(Arc::clone(registry.style()));
    for source in parsed.sources().iter() {
        style.apply(Edit::AddSource(crate::tests::ready(source.clone()))).unwrap();
    }

    let opacities = Arc::new(Mutex::new(Vec::new()));
    let mut layer_style = LayerStyle::<FadingRasterStyle>::new("fading".to_owned(), "raster".to_owned());
    layer_style.extra = Arc::clone(&opacities);
    let layer = StyleLayer::from_style(Arc::new(layer_style), registry.style());
    style.apply(Edit::AddLayer { layer, before: None }).unwrap();
    let style = Arc::new(style);

    let file_source = StubFileSource::new(ResponseType::Synchronous);
    file_source.set_global_response(move |_| Some(Response::ok(Arc::clone(&png))));
    let file_source: Arc<dyn FileSource> = Arc::new(file_source);
    let pool = crate::exec::pool::Pool::local();
    let mut renderer = TestRenderer::with_registry(Size::new(64, 64), registry, &pool);
    let mut transform = Transform::new(ConstrainMode::HeightOnly);
    transform.resize(Size::new(64, 64)).unwrap();

    let start = crate::tests::start_time();
    let mut draw_at = |time: Instant| {
        let parameters = UpdateParameters {
            time_point: Some(time),
            file_source: Some(Arc::clone(&file_source)),
            ..update_parameters(Arc::clone(&style), transform.view().clone(), MapMode::Continuous)
        };
        renderer.frame(&Arc::new(parameters));
    };

    // Drive frames at `start` until the raster tile finishes loading and begins its 300ms fade.
    for _ in 0..4 {
        draw_at(start);
        if !opacities.lock().is_empty() {
            break;
        }
        pool.run_all();
    }
    assert_eq!(*opacities.lock(), vec![0.0]);

    // Mid-fade re-prepares with partial opacity.
    draw_at(start + Duration::from_millis(150));
    assert_eq!(*opacities.lock(), vec![0.0, 0.5]);

    // First frame after fade expiry on the same camera must re-prepare with full opacity (1.0).
    draw_at(start + Duration::from_millis(400));
    assert_eq!(*opacities.lock(), vec![0.0, 0.5, 1.0]);

    // Subsequent identical frame retains the final full-opacity draws.
    draw_at(start + Duration::from_millis(500));
    assert_eq!(*opacities.lock(), vec![0.0, 0.5, 1.0]);
}

#[test]
fn camera_retained_layer_skips_prepare_on_pose_changes_and_invalidates_on_base_changes() {
    use mln_gfx::projection_variant::ProjectionVariant;
    use mln_gfx::shaders::program::{Program, ProgramBuffer, Stages};
    use mln_gfx::shaders::source::Sources;
    use mln_gfx::{AttributeDataType, ColorMode, CullFaceMode, DrawMode};
    use mln_style::geo::LatLng;
    use mln_style::tile_id::CanonicalTileID;

    use crate::draw::POS;
    use crate::draw::draws::{Draw, LayerFrame};
    use crate::draw::indexes::DrawIndexes;
    use crate::draw::objects::{DrawGeometry, Mesh, Textures};
    use crate::draw::projection::{TileTransform, tile_projection_ubo};
    use crate::draw::range::DrawRange;
    use crate::draw::vertex_attribute::{SharedAttribute, Uniforms, VertexAttributeArray};
    use crate::layer::UpdateCx;
    use crate::shaders::ubo::LayerCompositeUBO;
    use crate::tile::OverscaledTileID;

    static CAMERA_RETAINED_PROGRAM: Program = Program {
        name: "TestCameraRetainedProgram",
        buffers: &[ProgramBuffer::storage::<LayerCompositeUBO>("per_draw", Stages::Both)],
        paint_params: None,
        projection: mln_gfx::shaders::program::Projection::PerDraw,
        clip_layer_depth: false,
        attributes: &[POS],
        instance_attributes: &[],
        textures: &[],
        properties: &[],
        defines: &[],
        sources: Sources::NONE,
    };

    struct CameraRetainedStyle;

    impl StyleLayerType for CameraRetainedStyle {
        const INFO: LayerTypeInfo = LayerTypeInfo::borrowed("test.camera-retained", SourceKind::None, false);

        type LayoutProperties = NoProperties;
        type PaintProperties = NoProperties;
        type Extra = Arc<Mutex<usize>>;
    }

    struct CameraRetainedLayer {
        prepare_count: Arc<Mutex<usize>>,
        mesh: Option<Mesh>,
    }

    impl Layer for CameraRetainedLayer {
        type Style = CameraRetainedStyle;
        type Input = NoTiles;
        type Tile = ();
        const PICKS_TILES: bool = true;
        const RETAIN_DRAWS: bool = true;

        fn new(values: &LayerValues<Self::Style>) -> Self {
            CameraRetainedLayer { prepare_count: Arc::clone(&values.style.extra), mesh: None }
        }

        fn retained_tile_transform(
            &self,
            _values: &LayerValues<Self::Style>,
            _frame: &LayerFrame<'_>,
        ) -> Option<TileTransform> {
            Some(TileTransform::NONE)
        }

        fn update(&mut self, mut cx: UpdateCx<'_, '_, Self>, _tiles: &[FrameTile<'_, Self>]) {
            cx.pick_tiles([OverscaledTileID::new(0, 0, CanonicalTileID::new(0, 0, 0))]);
        }

        fn prepare(&mut self, cx: &mut PrepareCx<'_, '_, Self>, _tiles: &[FrameTile<'_, Self>], out: &mut Draws) {
            *self.prepare_count.lock() += 1;
            let mesh = self.mesh.get_or_insert_with(|| {
                let shader =
                    cx.res.shader_key(&CAMERA_RETAINED_PROGRAM, Uniforms::default(), ProjectionVariant::Mercator);
                let verts = cx.res.vertices(&[[0i16, 0], [1, 0], [0, 1]]);
                let mut attrs = VertexAttributeArray::new();
                attrs.set_shared("pos", SharedAttribute::new(verts, AttributeDataType::Short2, 0, 4));
                let geometry = DrawGeometry {
                    vertices: attrs,
                    vertex_count: 3,
                    mode: DrawMode::Triangles(),
                    indexes: DrawIndexes::new(vec![0, 1, 2]),
                    ranges: vec![DrawRange::indexes(0)],
                    instances: None,
                };
                Mesh::new(
                    cx.res.context,
                    shader,
                    ColorMode::alpha_blended(),
                    CullFaceMode::disabled(),
                    geometry,
                    Textures::default(),
                )
            });
            for &tile_id in cx.picked {
                let proj = tile_projection_ubo(&tile_id.to_unwrapped(), cx.frame, TileTransform::NONE);
                out.main().push_at(mesh, tile_id, &proj, Draw::DEFAULT, LayerCompositeUBO::default());
            }
        }
    }

    let mut builder = RegistryBuilder::new();
    mln_style::expression::functions::register_builtin_functions(builder.functions_mut()).unwrap();
    builder.add_layer_type::<CameraRetainedLayer>().unwrap();
    let registry = builder.build();
    let mut renderer = TestRenderer::with_registry(Size::new(64, 64), Arc::clone(&registry), &crate::tests::pool());
    let mut transform = Transform::new(ConstrainMode::HeightOnly);
    transform.set_limits(crate::camera::CameraLimits::fixed()).unwrap();
    transform.resize(Size::new(64, 64)).unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(2.0), ..Default::default() });

    let prepare_count = Arc::new(Mutex::new(0usize));
    let mut layer_style = LayerStyle::<CameraRetainedStyle>::new("cam-retained".to_owned(), String::new());
    layer_style.extra = Arc::clone(&prepare_count);
    let layer = StyleLayer::from_style(Arc::new(layer_style), registry.style());
    let mut style = Style::new(Arc::clone(registry.style()));
    style.apply(Edit::AddLayer { layer, before: None }).unwrap();
    let style = Arc::new(style);

    let start = crate::tests::start_time();
    let mut run_frame = |transform: &Transform, camera_moving: bool| {
        let parameters = UpdateParameters {
            time_point: Some(start),
            camera_moving,
            ..update_parameters(Arc::clone(&style), transform.view().clone(), MapMode::Continuous)
        };
        let events = renderer.frame(&Arc::new(parameters));
        for event in events {
            if let RendererEvent::RenderFrameFinished { error, .. } = event {
                assert!(error.is_none(), "frame failed: {error:?}");
            }
        }
    };

    // Initial frame runs prepare.
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 1);

    // Pure pan skips prepare.
    transform.jump_to(&CameraOptions { center: Some(LatLng::new(10.0, 20.0).unwrap()), ..Default::default() });
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 1);

    // Bearing rotation skips prepare.
    transform.jump_to(&CameraOptions { bearing: Some(45.0), ..Default::default() });
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 1);

    // Pitch crossing 0 (flat -> pitched) invalidates base and runs prepare.
    transform.jump_to(&CameraOptions { pitch: Some(30.0), ..Default::default() });
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 2);

    // Further pitch changes while remaining pitched skip prepare.
    transform.jump_to(&CameraOptions { pitch: Some(45.0), ..Default::default() });
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 2);

    // Pitch returning to 0 (pitched -> flat) invalidates base and runs prepare.
    transform.jump_to(&CameraOptions { pitch: Some(0.0), ..Default::default() });
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 3);

    // Zoom change invalidates base and runs prepare.
    transform.jump_to(&CameraOptions { zoom: Some(3.0), ..Default::default() });
    run_frame(&transform, false);
    assert_eq!(*prepare_count.lock(), 4);

    // camera_moving toggle invalidates base and runs prepare.
    run_frame(&transform, true);
    assert_eq!(*prepare_count.lock(), 5);

    // Viewport resize invalidates base and runs prepare.
    transform.resize(Size::new(128, 64)).unwrap();
    run_frame(&transform, true);
    assert_eq!(*prepare_count.lock(), 6);
}
