//! The shaders the renderer compiles ahead of the draws: those its layers
//! add from their values (`Layer::shaders`), which the backend starts
//! compiling on the renderer's pool (`Gpu::prepare_shader`).

use std::sync::{Arc, mpsc};

use mln_gfx::gpu::{GpuError, PipelineKey, ShaderKey};
use mln_style::size::Size;

use super::{TestRenderer, sea_level_dem, still, style_of, update_parameters};
use crate::camera::transform::Transform;
use crate::camera::{CameraOptions, ConstrainMode, Elevation, ViewProjection};
use crate::exec::pool::Pool;
use crate::map::MapMode;
use crate::render::events::{RenderMode, RendererEvent, Repaint};
use crate::render::terrain::programs as terrain_programs;
use crate::render::update_parameters::UpdateParameters;
use crate::tests::fake_gpu::{Build, ShaderCall};

const SIZE: Size = Size::new(64, 64);

const STYLE: &str = r#"{"version": 8, "sources": {}, "layers": [{"id": "background", "type": "background", "paint": {"background-color": "white"}}]}"#;

const TERRAIN_STYLE: &str = r#"{
    "version": 8,
    "terrain": {"source": "dem"},
    "sources": {
        "dem": {"type": "raster-dem", "tiles": ["dem/{z}/{x}/{y}.png"], "tileSize": 256, "maxzoom": 10}
    },
    "layers": [
        {"id": "background", "type": "background", "paint": {"background-color": "white"}}
    ]
}"#;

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

/// On a prewarming backend, terrain shaders (`TERRAIN` and `TERRAIN_DEPTH`)
/// are prepared alongside layer shaders before any `create_shader` call.
#[test]
fn terrain_shaders_are_prepared_before_create_shader() {
    let style = Arc::new(style_of(TERRAIN_STYLE));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    for globe in [false, true] {
        let view = transform(globe).view().clone();
        renderer.frame(&Arc::new(update_parameters(Arc::clone(&style), view, MapMode::Continuous)));
        let calls = renderer.gpu.shader_calls();
        let terrain_created = calls
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    ShaderCall::Create(key)
                        if key.program().name == terrain_programs::TERRAIN.name
                            || key.program().name == terrain_programs::TERRAIN_DEPTH.name
                )
            })
            .count();
        assert!(terrain_created >= 2, "globe {globe}: expected terrain and terrain_depth creates");
        assert_eq!(made_unprepared(calls), Vec::<String>::new(), "globe {globe}: unprepared shader creates");
    }
}

/// On a prewarming backend, terrain recovers after a transient out-of-memory
/// shader failure and after `reduce_memory_use` clears a refused shader.
#[test]
fn terrain_recovers_after_shader_failure_on_prewarming_backend() {
    let style = Arc::new(style_of(TERRAIN_STYLE));
    let view = transform(false).view().clone();
    let params = Arc::new(update_parameters(Arc::clone(&style), view, MapMode::Continuous));

    // Transient OutOfMemory: first frame triggers immediate repaint to fall
    // back to flat, and the next frame recovers once memory is available.
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.fail_builds(Build::Shaders, GpuError::OutOfMemory("oom".to_owned()));
    let events = renderer.frame(&params);
    assert!(
        events.iter().any(|event| matches!(event, RendererEvent::RenderFrameFinished { repaint: Repaint::Now, .. })),
        "first failed terrain frame should request an immediate repaint"
    );
    assert!(renderer.renderer.terrain().failed());

    renderer.gpu.clear_build_failure();
    let events = renderer.frame(&params);
    assert!(
        events.iter().any(|event| matches!(event, RendererEvent::RenderFrameFinished { error: None, .. })),
        "terrain should recover after transient OutOfMemory"
    );
    assert!(!renderer.renderer.terrain().failed());
    assert!(renderer.renderer.terrain().cover().is_some());

    // Refused (Invalid) shader: stays failed without rebuilding until
    // `reduce_memory_use` forgets failed builds, then recovers.
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.fail_builds(Build::Shaders, GpuError::Invalid("refused".to_owned()));
    let events = renderer.frame(&params);
    assert!(
        events.iter().any(|event| matches!(event, RendererEvent::RenderFrameFinished { repaint: Repaint::Now, .. })),
        "first refused terrain frame should request an immediate repaint"
    );
    assert!(renderer.renderer.terrain().failed());

    renderer.gpu.clear_build_failure();
    let terrain_creates_before = renderer
        .gpu
        .shader_calls()
        .iter()
        .filter(|call| matches!(call, ShaderCall::Create(key) if key.program().name == terrain_programs::TERRAIN.name))
        .count();
    assert!(terrain_creates_before > 0, "expected terrain shader create attempt before refusal caching");
    renderer.frame(&params);
    assert!(renderer.renderer.terrain().failed(), "refused terrain shader stays cached as failed");
    assert!(renderer.renderer.terrain().cover().is_none(), "draws flat while terrain shader is refused");
    let terrain_creates_after = renderer
        .gpu
        .shader_calls()
        .iter()
        .filter(|call| matches!(call, ShaderCall::Create(key) if key.program().name == terrain_programs::TERRAIN.name))
        .count();
    assert_eq!(terrain_creates_after, terrain_creates_before, "cached refusal does not call create_shader again");

    renderer.renderer.reduce_memory_use(&mut renderer.gpu);
    let events = renderer.frame(&params);
    assert!(
        events.iter().any(|event| matches!(event, RendererEvent::RenderFrameFinished { error: None, .. })),
        "terrain should recover after reduce_memory_use clears refused shader"
    );
    assert!(!renderer.renderer.terrain().failed());
    assert!(renderer.renderer.terrain().cover().is_some());
}

/// On a prewarming backend that refuses terrain shaders, static and still
/// frames fall back to flat 2D rather than drawing a blank terrain frame.
#[test]
fn static_frame_falls_back_to_flat_when_terrain_shader_is_refused() {
    let pool = Pool::local();
    let mut renderer = TestRenderer::new(SIZE, &pool);
    let view = transform(false).view().clone();

    // Warm the background shader first so the flat fallback frame succeeds cleanly.
    let flat_style = Arc::new(style_of(STYLE));
    renderer.frame(&Arc::new(update_parameters(flat_style, view.clone(), MapMode::Continuous)));

    // Now refuse all new shader compilations (i.e. terrain shaders).
    renderer.gpu.fail_builds(Build::Shaders, GpuError::Invalid("terrain unsupported".to_owned()));

    let terrain_style = Arc::new(style_of(TERRAIN_STYLE));
    let mut params = UpdateParameters {
        file_source: Some(sea_level_dem()),
        still_image: Some(still(1)),
        ..update_parameters(Arc::clone(&terrain_style), view.clone(), MapMode::Static)
    };
    let mut elevation: Option<Arc<dyn Elevation>> = None;
    let mut finished = None;
    for _ in 0..20 {
        params.elevation = elevation.clone();
        let (rendered, events) = renderer.try_frame(&Arc::new(params.clone()));
        for event in events {
            match event {
                RendererEvent::TerrainElevation(ground) => elevation = ground,
                RendererEvent::RenderFrameFinished { mode, error, .. } => finished = Some((mode, error)),
                _ => {}
            }
        }
        if rendered {
            break;
        }
        pool.run_all();
    }
    assert_eq!(finished, Some((RenderMode::Full, None)), "static frame should complete flat without error");
    assert!(renderer.renderer.terrain().failed());
    assert!(renderer.renderer.terrain().cover().is_none(), "static frame fell back to flat");

    // Continuous mode with a still_image request falls back to flat in the same frame.
    let mut renderer = TestRenderer::new(SIZE, &pool);
    renderer.frame(&Arc::new(update_parameters(Arc::new(style_of(STYLE)), view.clone(), MapMode::Continuous)));
    renderer.gpu.fail_builds(Build::Shaders, GpuError::Invalid("terrain unsupported".to_owned()));
    let still_params = Arc::new(UpdateParameters {
        still_image: Some(still(1)),
        ..update_parameters(terrain_style, view, MapMode::Continuous)
    });
    let (rendered, events) = renderer.try_frame(&still_params);
    assert!(rendered);
    assert!(
        events.iter().any(|event| matches!(event, RendererEvent::RenderFrameFinished { error: None, .. })),
        "continuous still frame should fall back to flat in the same frame"
    );
    assert!(renderer.renderer.terrain().failed());
    assert!(renderer.renderer.terrain().cover().is_none());
}
