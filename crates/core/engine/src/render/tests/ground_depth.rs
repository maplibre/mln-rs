//! Terrain depth is only needed for occlusion or visible screen-space fog.

use std::sync::Arc;

use mln_gfx::frame::FrameTarget;
use mln_gfx::offscreen_target::OffscreenTarget;
use mln_style::size::Size;
use rstest::rstest;

use super::{TestRenderer, draw_whole_map, sea_level_dem, style_of, update_parameters};
use crate::camera::transform::Transform;
use crate::camera::{CameraLimits, CameraOptions, ConstrainMode};
use crate::exec::pool::Pool;
use crate::map::MapMode;
use crate::render::update_parameters::UpdateParameters;

fn draws_ground_depth(layer_type: &str, pitch: f64) -> bool {
    let style = format!(
        r#"{{
            "version": 8,
            "terrain": {{"source": "dem"}},
            "sky": {{"fog-ground-blend": 0}},
            "sources": {{
                "dem": {{"type": "raster-dem", "tiles": ["dem/{{z}}/{{x}}/{{y}}.png"], "tileSize": 256, "maxzoom": 10}},
                "point": {{"type": "geojson", "data": {{"type": "Point", "coordinates": [0, 0]}}}}
            }},
            "layers": [{{"id": "points", "type": "{layer_type}", "source": "point"}}]
        }}"#
    );
    let mut transform = Transform::new(ConstrainMode::HeightOnly);
    transform.set_limits(CameraLimits::widest()).unwrap();
    transform.resize(Size::new(256, 256)).unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(10.0), pitch: Some(pitch), ..Default::default() });
    let pool = Pool::local();
    let mut renderer = TestRenderer::new(Size::new(256, 256), &pool);
    let parameters = UpdateParameters {
        file_source: Some(sea_level_dem()),
        ..update_parameters(Arc::new(style_of(&style)), transform.view().clone(), MapMode::Continuous)
    };
    draw_whole_map(&mut renderer, &pool, parameters);
    renderer.gpu.passes().iter().any(|(label, _)| label == "ground depth")
}

#[rstest]
#[case::occlusion_without_fog("circle", 30.0, true)]
#[case::heatmap_with_fog("heatmap", 75.0, true)]
#[case::heatmap_without_fog("heatmap", 30.0, false)]
fn draw_ground_depth_only_when_needed(#[case] layer_type: &str, #[case] pitch: f64, #[case] draws: bool) {
    assert_eq!(draws_ground_depth(layer_type, pitch), draws);
}

#[test]
fn static_ground_depth_skips_stationary_repaint_and_invalidates_on_view_or_failed_submit() {
    let style = r#"{
        "version": 8,
        "terrain": {"source": "dem"},
        "sources": {
            "dem": {"type": "raster-dem", "tiles": ["dem/{z}/{x}/{y}.png"], "tileSize": 256, "maxzoom": 10},
            "point": {"type": "geojson", "data": {"type": "Point", "coordinates": [0, 0]}}
        },
        "layers": [{"id": "points", "type": "circle", "source": "point"}]
    }"#;
    let mut transform = Transform::new(ConstrainMode::HeightOnly);
    transform.set_limits(CameraLimits::widest()).unwrap();
    transform.resize(Size::new(256, 256)).unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(10.0), pitch: Some(30.0), ..Default::default() });
    let pool = Pool::local();
    let mut renderer = TestRenderer::new(Size::new(256, 256), &pool);
    let parameters = UpdateParameters {
        file_source: Some(sea_level_dem()),
        ..update_parameters(Arc::new(style_of(style)), transform.view().clone(), MapMode::Continuous)
    };
    draw_whole_map(&mut renderer, &pool, parameters.clone());

    let ground_passes =
        |renderer: &TestRenderer| renderer.gpu.passes().iter().filter(|(label, _)| label == "ground depth").count();
    let after_load = ground_passes(&renderer);
    assert!(after_load >= 1);

    // Stationary repaint with the same view and elevation skips the ground depth pass.
    let mut stationary = parameters;
    stationary.elevation =
        renderer.renderer.terrain().ground().cloned().map(|e| -> Arc<dyn crate::camera::Elevation> { e });
    renderer.frame(&Arc::new(stationary.clone()));
    assert_eq!(ground_passes(&renderer), after_load);

    // Moving the camera invalidates the cache and re-renders ground depth once.
    transform.jump_to(&CameraOptions { zoom: Some(10.0), pitch: Some(40.0), ..Default::default() });
    let moved = UpdateParameters { view: transform.view().clone(), ..stationary };
    renderer.frame(&Arc::new(moved.clone()));
    assert_eq!(ground_passes(&renderer), after_load + 1);
    renderer.frame(&Arc::new(moved.clone()));
    assert_eq!(ground_passes(&renderer), after_load + 1);

    // A failed submission invalidates the cached texture for the next frame.
    let frame = renderer.renderer.update(&mut renderer.gpu, &Arc::new(moved.clone())).expect("frame");
    let mut target = OffscreenTarget::new(mln_gfx::Size::new(256, 256));
    let image = target.begin_frame(&mut renderer.gpu).expect("image");
    let drawn = renderer.renderer.render(&mut renderer.gpu, &image, frame);
    let _ = target.end_frame(&mut renderer.gpu);
    renderer.renderer.finish_frame(&mut renderer.gpu, drawn, Err(mln_gfx::Error::failed("submit failed")));
    target.tear_down(&mut renderer.gpu);

    renderer.frame(&Arc::new(moved));
    assert_eq!(ground_passes(&renderer), after_load + 2);
}
