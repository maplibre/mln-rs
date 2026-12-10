//! A shader or pipeline that the backend refuses to build fails each frame
//! that draws with it, without being built again; one that fails for lack
//! of memory is built again.

use std::sync::Arc;

use mln_gfx::gpu::GpuError;
use mln_style::size::Size;
use rstest::rstest;

use super::{TestRenderer, style_of, update_parameters};
use crate::camera::ConstrainMode;
use crate::camera::transform::Transform;
use crate::map::MapMode;
use crate::render::events::RendererEvent;
use crate::tests::fake_gpu::{Build, ShaderCall};

const SIZE: Size = Size::new(64, 64);

const STYLE: &str = r#"{"version": 8, "sources": {}, "layers": [{"id": "background", "type": "background", "paint": {"background-color": "white"}}]}"#;

const FRAMES: usize = 3;

fn refused() -> GpuError {
    GpuError::Invalid("the driver refused it".to_owned())
}

fn out_of_memory() -> GpuError {
    GpuError::OutOfMemory("the device ran out of memory".to_owned())
}

#[rstest]
#[case::refused_shader(Build::Shaders, refused(), false)]
#[case::refused_pipeline(Build::Pipelines, refused(), false)]
#[case::shader_out_of_memory(Build::Shaders, out_of_memory(), true)]
#[case::pipeline_out_of_memory(Build::Pipelines, out_of_memory(), true)]
fn a_failed_build_fails_each_frame_and_is_built_again_only_after_running_out_of_memory(
    #[case] failing: Build,
    #[case] error: GpuError,
    #[case] built_again: bool,
) {
    let style = Arc::new(style_of(STYLE));
    let mut renderer = TestRenderer::new(SIZE, &crate::tests::pool());
    renderer.gpu.fail_builds(failing, error);
    let mut transform = Transform::new(ConstrainMode::HeightOnly);
    transform.resize(SIZE).unwrap();
    for frame in 0..FRAMES {
        let parameters = update_parameters(Arc::clone(&style), transform.view().clone(), MapMode::Continuous);
        let events = renderer.frame(&Arc::new(parameters));
        let failed =
            events.iter().any(|event| matches!(event, RendererEvent::RenderFrameFinished { error: Some(_), .. }));
        assert!(failed, "frame {frame} didn't report the failed build");
    }
    let calls = renderer.gpu.shader_calls();
    let mut builds: Vec<&ShaderCall> = calls
        .iter()
        .filter(|call| match failing {
            Build::Shaders => matches!(call, ShaderCall::Prepare(_) | ShaderCall::Create(_)),
            Build::Pipelines => matches!(call, ShaderCall::PreparePipeline(_) | ShaderCall::CreatePipeline(_)),
        })
        .collect();
    assert!(!builds.is_empty(), "no frame built anything");
    let count = builds.len();
    builds.sort_by_key(|call| format!("{call:?}"));
    builds.dedup();
    assert_eq!(builds.len() < count, built_again, "{calls:#?}");
}
