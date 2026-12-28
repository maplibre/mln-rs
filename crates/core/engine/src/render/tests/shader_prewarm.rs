//! The shaders the renderer compiles ahead of the draws: those its layers
//! add from their values (`Layer::shaders`), which the backend starts
//! compiling on the renderer's pool (`Gpu::prepare_shader`).

use std::sync::{Arc, mpsc};

use mln_gfx::Rgba;
use mln_gfx::gpu::{GpuError, PipelineKey, ShaderKey};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::types::TextureChannelDataType;
use mln_style::size::Size;
use mln_style::tile_id::CanonicalTileID;

use super::{TestRenderer, sea_level_dem, still, style_of, style_with_registry, update_parameters};
use crate::camera::transform::Transform;
use crate::camera::{CameraOptions, ConstrainMode, ViewProjection};
use crate::draw::draws::{Draw, Draws};
use crate::draw::objects::Mesh;
use crate::draw::target::Target;
use crate::draw::vertex_attribute::Uniforms;
use crate::exec::pool::Pool;
use crate::layer::render_layer::{Layer, LayerValues, OnTerrain, PrepareCx, UpdateCx};
use crate::layer::tile_input::NoTiles;
use crate::map::MapMode;
use crate::render::events::{RenderMode, RendererEvent, Repaint};
use crate::render::tile::FrameTile;
use crate::render::update_parameters::UpdateParameters;
use crate::tests::fake_gpu::{Build, ShaderCall};
use crate::tests::types::layers::{TEST, TestPropsUBO, square_of};
use crate::tile::OverscaledTileID;

const SIZE: Size = Size::new(64, 64);

const STYLE: &str = r#"{"version": 8, "sources": {}, "layers": [{"id": "background", "type": "background", "paint": {"background-color": "white"}}]}"#;

/// A transform of the tests' size, on the globe if `globe`.
fn transform(globe: bool) -> Transform {
    let mut transform = Transform::new(ConstrainMode::HeightOnly);
    transform.resize(SIZE).unwrap();
    if globe {
        transform.set_projection(ViewProjection::vertical_perspective());
        assert!(transform.view().is_globe());
    }
    transform
}

/// The keys that `calls` made without preparing them first.
fn made_unprepared(calls: &[ShaderCall]) -> Vec<String> {
    let mut unprepared = Vec::new();
    for (at, call) in calls.iter().enumerate() {
        if let ShaderCall::Create(key) = call
            && !calls[..at].contains(&ShaderCall::Prepare(key.clone()))
        {
            unprepared.push(format!("{} {:?}", key.program().name, key.define_values()));
        }
    }
    unprepared
}

/// The shaders the renderer prepares are those its frames draw with, each
/// prepared before a frame draws with it: not those of a layer outside its
/// zoom range, until a frame draws it, nor of a hidden layer.
#[test]
fn the_prepared_shaders_are_those_the_frames_draw() {
    const LAYERS: &str = r#"{"version": 8, "sources": {}, "layers": [
        {"id": "shown", "type": "background"},
        {"id": "closer", "type": "background", "minzoom": 10},
        {"id": "hidden", "type": "background", "layout": {"visibility": "none"}}
    ]}"#;
    let style = Arc::new(style_of(LAYERS));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    let mut transform = transform(false);
    let mut expected = vec!["shown"];
    for zoom in [2.0, 11.0] {
        transform.jump_to(&CameraOptions { zoom: Some(zoom), ..Default::default() });
        let view = transform.view().clone();
        renderer.frame(&Arc::new(update_parameters(Arc::clone(&style), view, MapMode::Continuous)));
        let calls = renderer.gpu.shader_calls();
        assert_eq!(made_unprepared(calls), Vec::<String>::new(), "zoom {zoom}");
        let keys = |prepared: bool| {
            let mut keys: Vec<&ShaderKey> = calls
                .iter()
                .filter_map(|call| match call {
                    ShaderCall::Prepare(key) if prepared => Some(key),
                    ShaderCall::Create(key) if !prepared => Some(key),
                    _ => None,
                })
                .collect();
            keys.sort_by(|a, b| a.define_values().cmp(&b.define_values()));
            keys.dedup();
            keys
        };
        let layers: Vec<String> = keys(true)
            .iter()
            .filter_map(|key| {
                key.define_values().into_iter().find_map(|(name, _)| name.strip_prefix("LAYER_").map(str::to_owned))
            })
            .collect();
        assert_eq!(layers, expected, "zoom {zoom}: the layers whose shaders were prepared");
        assert_eq!(keys(true), keys(false), "zoom {zoom}: the shaders prepared and those drawn");
        expected = vec!["closer", "shown"];
    }
}

/// The first frame's draws, and those of a frame in another projection,
/// make shaders the layers prepared before.
#[test]
fn draws_make_the_shaders_their_layers_prepared() {
    let style = Arc::new(style_of(STYLE));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    for globe in [false, true] {
        let view = transform(globe).view().clone();
        renderer.frame(&Arc::new(update_parameters(Arc::clone(&style), view, MapMode::Continuous)));
        let calls = renderer.gpu.shader_calls();
        assert!(calls.iter().any(|call| matches!(call, ShaderCall::Create(_))), "globe {globe}: no draw");
        assert_eq!(made_unprepared(calls), Vec::<String>::new(), "globe {globe}");
    }
}

/// A backend that compiles shaders only as they're made is asked to prepare
/// none: the renderer doesn't work out the keys of a style's shaders for it.
#[test]
fn a_backend_that_prepares_no_shaders_is_asked_for_none() {
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.prepare_no_shaders();
    let view = transform(false).view().clone();
    renderer.frame(&Arc::new(update_parameters(Arc::new(style_of(STYLE)), view, MapMode::Continuous)));
    let calls = renderer.gpu.shader_calls();
    assert!(calls.iter().any(|call| matches!(call, ShaderCall::Create(_))), "no draw");
    assert!(!calls.iter().any(|call| matches!(call, ShaderCall::Prepare(_))), "a shader prepared");
}

/// The compile jobs that the backend hands out run on the renderer's pool,
/// off the thread that draws.
#[test]
fn compile_jobs_run_on_the_renderers_pool() {
    let style = Arc::new(style_of(STYLE));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    let (jobs, ran) = mpsc::channel();
    renderer.gpu.send_jobs_to(jobs);
    let view = transform(false).view().clone();
    renderer.frame(&Arc::new(update_parameters(style, view, MapMode::Continuous)));
    let (_, thread) = ran.recv().expect("a job ran");
    assert_ne!(thread, std::thread::current().id());
}

/// A compile job that hasn't started when its renderer goes doesn't run:
/// nothing draws with its shader anymore.
#[test]
fn compile_jobs_left_by_a_renderer_dont_run() {
    let pool = Pool::local();
    let style = Arc::new(style_of(STYLE));
    let (jobs, ran) = mpsc::channel();
    {
        let mut renderer = TestRenderer::new(SIZE, &pool);
        renderer.gpu.send_jobs_to(jobs);
        let view = transform(false).view().clone();
        renderer.frame(&Arc::new(update_parameters(style, view, MapMode::Continuous)));
    }
    pool.run_all();
    assert!(ran.try_recv().is_err(), "a job of a renderer that went ran");
}

/// Losing the GPU context cancels compile jobs still queued on the pool.
#[test]
fn lose_context_cancels_queued_compile_jobs() {
    let pool = Pool::local();
    let style = Arc::new(style_of(STYLE));
    let (jobs, ran) = mpsc::channel();
    let mut renderer = TestRenderer::new(SIZE, &pool);
    renderer.gpu.send_jobs_to(jobs);
    let view = transform(false).view().clone();
    renderer.frame(&Arc::new(update_parameters(style, view, MapMode::Continuous)));
    renderer.renderer.lose_context();
    pool.run_all();
    assert!(ran.try_recv().is_err(), "a job queued before lose_context ran");
}

/// The pipelines a frame's draws make were prepared, and their compiles
/// run, before the frame's passes, as the draws draw: on Mercator, where 2D layers test depth, on
/// the globe, where they don't, and into the layer composite's texture, with
/// the composite's onto the frame.
#[test]
fn draws_make_the_pipelines_prepared_before_the_passes() {
    const COMPOSITED: &str = r#"{"version": 8, "sources": {}, "layers": [{"id": "background", "type": "background", "paint": {"background-color": "white", "background-opacity": 0.5}}]}"#;
    for (style, globe) in [(STYLE, false), (STYLE, true), (COMPOSITED, false)] {
        let style = Arc::new(style_of(style));
        let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
        let view = transform(globe).view().clone();
        renderer.frame(&Arc::new(update_parameters(Arc::clone(&style), view, MapMode::Continuous)));
        let calls = renderer.gpu.shader_calls();
        let made: Vec<&PipelineKey> = calls
            .iter()
            .enumerate()
            .filter_map(|(at, call)| match call {
                ShaderCall::CreatePipeline(key) if !calls[..at].contains(&ShaderCall::PreparePipeline(key.clone())) => {
                    Some(key)
                }
                _ => None,
            })
            .collect();
        assert!(calls.iter().any(|call| matches!(call, ShaderCall::CreatePipeline(_))), "globe {globe}: no draw");
        assert_eq!(made, Vec::<&PipelineKey>::new(), "globe {globe}: pipelines made unprepared");
        // Each prepared pipeline's job ran before the frame's first pass.
        let prepared = calls.iter().filter(|call| matches!(call, ShaderCall::PreparePipeline(_))).count();
        let ran = calls.iter().find_map(|call| match call {
            ShaderCall::BeginPass(ran) => Some(*ran),
            _ => None,
        });
        assert_eq!(ran, Some(prepared), "globe {globe}: the jobs that ran by the first pass");
    }
}

/// A backend that compiles pipelines only as they're made is asked to prepare
/// none: the renderer skips the pre-pass pipeline sweep for it.
#[test]
fn a_backend_that_prepares_no_pipelines_is_asked_for_none() {
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.prepare_no_pipelines();
    let view = transform(false).view().clone();
    renderer.frame(&Arc::new(update_parameters(Arc::new(style_of(STYLE)), view, MapMode::Continuous)));
    let calls = renderer.gpu.shader_calls();
    assert!(calls.iter().any(|call| matches!(call, ShaderCall::CreatePipeline(_))), "no draw");
    assert!(!calls.iter().any(|call| matches!(call, ShaderCall::PreparePipeline(_))), "a pipeline prepared");
}

fn frame_finished(events: &[RendererEvent]) -> (RenderMode, Repaint, i32, bool) {
    events
        .iter()
        .find_map(|event| match event {
            RendererEvent::RenderFrameFinished { mode, repaint, stats, error, .. } => {
                Some((*mode, *repaint, stats.num_draw_calls, error.is_some()))
            }
            _ => None,
        })
        .expect("RenderFrameFinished event")
}

#[test]
fn continuous_frame_defers_draws_while_shader_links_and_draws_once_ready() {
    let style = Arc::new(style_of(STYLE));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.defer_shaders(true);
    let params = Arc::new(update_parameters(style, transform(false).view().clone(), MapMode::Continuous));

    let (mode, repaint, draws, has_error) = frame_finished(&renderer.frame(&params));
    assert_eq!((mode, repaint, draws, has_error), (RenderMode::Partial, Repaint::Now, 0, false));
    assert_eq!(renderer.gpu.shaders_made(), 0);

    renderer.gpu.complete_shaders();
    let (mode, repaint, draws, has_error) = frame_finished(&renderer.frame(&params));
    assert_eq!((mode, repaint, has_error), (RenderMode::Full, Repaint::Idle, false));
    assert!(draws > 0);
    assert!(renderer.gpu.shaders_made() > 0);
}

#[test]
fn static_frame_compiles_pending_shaders_synchronously() {
    let style = Arc::new(style_of(STYLE));
    for (mode, still_image) in [(MapMode::Static, None), (MapMode::Continuous, Some(still(1)))] {
        let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
        renderer.gpu.defer_shaders(true);
        let params = Arc::new(UpdateParameters {
            still_image,
            ..update_parameters(Arc::clone(&style), transform(false).view().clone(), mode)
        });
        let (render_mode, repaint, draws, has_error) = frame_finished(&renderer.frame(&params));
        assert_eq!((render_mode, repaint, has_error), (RenderMode::Full, Repaint::Idle, false));
        assert!(draws > 0);
    }
}

#[test]
fn failed_deferred_shader_reports_error_once_ready() {
    let style = Arc::new(style_of(STYLE));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.defer_shaders(true);
    renderer.gpu.fail_builds(Build::Shaders, GpuError::Invalid("bad shader".to_owned()));
    let params = Arc::new(update_parameters(style, transform(false).view().clone(), MapMode::Continuous));

    let (mode, repaint, draws, has_error) = frame_finished(&renderer.frame(&params));
    assert_eq!((mode, repaint, draws, has_error), (RenderMode::Partial, Repaint::Now, 0, false));

    renderer.gpu.complete_shaders();
    let (_, _, _, has_error) = frame_finished(&renderer.frame(&params));
    assert!(has_error);
    let creates = renderer.gpu.shader_calls().iter().filter(|c| matches!(c, ShaderCall::Create(_))).count();
    assert_eq!(creates, 1);

    let (_, _, _, has_error) = frame_finished(&renderer.frame(&params));
    assert!(has_error);
    let creates_after = renderer.gpu.shader_calls().iter().filter(|c| matches!(c, ShaderCall::Create(_))).count();
    assert_eq!(creates_after, 1);
}

/// Draped layer with a cached per-tile render target (`TARGET_PREP`) sampled
/// by its drape pass (`DRAPE_DRAW`), used to verify neither is cached when the
/// target's shader is still compiling.
struct TargetDrapeLayer;

impl Layer for TargetDrapeLayer {
    type Style = mln_style::layers::Background;
    type Input = NoTiles;
    type Tile = (Target, Mesh, Mesh);
    const TERRAIN: OnTerrain = OnTerrain::Drapes;
    const PICKS_TILES: bool = true;

    fn new(_: &LayerValues<Self::Style>) -> Self {
        Self
    }

    fn update(&mut self, mut cx: UpdateCx<'_, '_, Self>, _: &[FrameTile<'_, Self>]) {
        cx.pick_tiles(vec![OverscaledTileID::new(0, 0, CanonicalTileID::new(0, 0, 0))]);
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, '_, Self>, _: &[FrameTile<'_, Self>], out: &mut Draws) {
        let tile = OverscaledTileID::new(0, 0, CanonicalTileID::new(0, 0, 0));
        let Some(entry) = cx.tiles.entry(&tile) else { return };
        let (target, prep, drape) = entry.value.get_or_insert_with(|| {
            let base = cx.res.shader_key(&TEST, Uniforms::default(), cx.base.projection_variant);
            let prep_key = base.clone().with_named_define("TARGET_PREP", "").unwrap();
            let drape_key = base.with_named_define("DRAPE_DRAW", "").unwrap();
            let target =
                cx.res.target(mln_gfx::Size::new(16, 16), TextureChannelDataType::UnsignedByte, Rgba::TRANSPARENT);
            (target, square_of(&mut cx.res, prep_key), square_of(&mut cx.res, drape_key))
        });
        let props = TestPropsUBO { color: [1.0; 4] };
        if !target.holds(&cx.res) {
            out.target(target).push_at(prep, tile, &ProjectionUBO::default(), Draw::DEFAULT, ());
            out.target(target).block(&props);
        }
        out.main().push_at(drape, tile, &ProjectionUBO::default(), Draw::DEFAULT, ());
        out.main().block(&props);
    }
}

#[test]
fn deferred_drape_target_shader_prevents_caching_target_and_drape() {
    const TERRAIN_STYLE: &str = r#"{
        "version": 8,
        "terrain": {"source": "dem"},
        "sources": {"dem": {"type": "raster-dem", "tiles": ["dem/{z}/{x}/{y}.png"], "tileSize": 256, "maxzoom": 10}},
        "layers": [{"id": "bg", "type": "background"}]
    }"#;
    let mut builder = crate::RegistryBuilder::new();
    mln_style::expression::functions::register_builtin_functions(builder.functions_mut()).unwrap();
    crate::register_builtin_projections(&mut builder).unwrap();
    crate::tests::types::register_source_types(&mut builder).unwrap();
    builder.add_layer_type::<TargetDrapeLayer>().unwrap();
    let registry = builder.build();

    let pool = Pool::local();
    let mut renderer = TestRenderer::with_registry(SIZE, Arc::clone(&registry), &pool);
    renderer.gpu.defer_shaders(true);
    let style = Arc::new(style_with_registry(&registry, TERRAIN_STYLE));
    let mut params = update_parameters(style, transform(false).view().clone(), MapMode::Continuous);
    params.file_source = Some(sea_level_dem());

    // Load DEM (including neighbor backfill) and settle terrain elevation while
    // both layer shaders stay deferred.
    let mut stable = 0;
    for _ in 0..10 {
        let events = renderer.frame(&Arc::new(params.clone()));
        let mut elevation_changed = false;
        for event in &events {
            if let RendererEvent::TerrainElevation(ground) = event {
                params.elevation = ground.clone();
                elevation_changed = true;
            }
        }
        pool.run_all();
        if !elevation_changed
            && params.elevation.is_some()
            && renderer.gpu.passes().iter().any(|(label, _)| label == "drape")
        {
            stable += 1;
            if stable >= 2 {
                break;
            }
        } else {
            stable = 0;
        }
    }
    assert!(renderer.renderer.terrain().cover().is_some());

    // Complete only DRAPE_DRAW; TARGET_PREP stays deferred so the drape pass
    // itself runs cleanly but must NOT cache either the target or the drape.
    renderer.gpu.complete_shaders_matching(|k| k.define_values().iter().any(|(name, _)| name == "DRAPE_DRAW"));
    let passes_before = renderer.gpu.passes().len();
    let (mode, repaint, _, has_error) = frame_finished(&renderer.frame(&Arc::new(params.clone())));
    assert_eq!((mode, repaint, has_error), (RenderMode::Partial, Repaint::Now, false));
    let new_passes: Vec<&str> = renderer.gpu.passes()[passes_before..].iter().map(|(l, _)| l.as_str()).collect();
    assert!(new_passes.contains(&"render target") && new_passes.contains(&"drape"));
    assert_eq!(renderer.renderer.terrain().drapes().drawn(), Vec::new());

    // Once TARGET_PREP completes, both target and drape render and cache.
    renderer.gpu.complete_shaders();
    let (mode, repaint, _, has_error) = frame_finished(&renderer.frame(&Arc::new(params.clone())));
    assert_eq!((mode, repaint, has_error), (RenderMode::Full, Repaint::Idle, false));
    assert_ne!(renderer.renderer.terrain().drapes().drawn(), Vec::new());

    // Steady-state frame reuses the cached target and drape without redrawing.
    let passes_before = renderer.gpu.passes().len();
    let (mode, repaint, _, has_error) = frame_finished(&renderer.frame(&Arc::new(params)));
    assert_eq!((mode, repaint, has_error), (RenderMode::Full, Repaint::Idle, false));
    assert_eq!(renderer.renderer.terrain().drapes().drawn(), Vec::new());
    let new_passes: Vec<&str> = renderer.gpu.passes()[passes_before..].iter().map(|(l, _)| l.as_str()).collect();
    assert!(!new_passes.contains(&"render target") && !new_passes.contains(&"drape"));
}
