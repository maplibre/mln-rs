//! GPU particle effect layer plugins for `mln-rs`:
//!
//! - [`ParticlesPlugin`] (`org.maplibre.particles`): geometry-source particles
//!   emitted from point, line, and polygon features in screen, ground, or 3D
//!   world space, with data-driven `particle-density`, `particle-color`,
//!   `particle-size`, and `particle-blur`.
//! - [`ParticleVolumePlugin`] (`org.maplibre.particle-volume`): source-free
//!   camera-attached dual-octave world-locked 3D volume around the viewport.
//!
//! Both layer types share one stateless closed-form analytical particle model,
//! true GPU instancing, host-clock timing (`EvaluateCx::time_point_ns`) with
//! zero-repaint idle behavior, composable `particle-blur`, `particle-stretch`,
//! `particle-pitch-alignment`, and optional style sprite images
//! (`particle-image`), world copies, globe projection, and 3D terrain elevation
//! and occlusion.
//!
//! Built solely on [`mln_plugin`], [`register`] adds both layer types to an
//! in-process `mln_engine::RegistryBuilder` or a C Plugin ABI host
//! (`mln_plugin_c::RegistryBuilder`).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

#[rustfmt::skip]
mod glsl;
mod model;
#[rustfmt::skip]
mod msl;
mod particles;
mod program;
mod schema;
mod sprite;
mod tile;
mod volume;
#[rustfmt::skip]
mod wgsl;

use mln_plugin::{PluginRegistrar, Result};

pub use crate::particles::{PARTICLES_LAYER_TYPE, ParticlesInstance, ParticlesPlugin, ParticlesTileResources};
pub use crate::volume::{PARTICLE_VOLUME_LAYER_TYPE, ParticleVolumeInstance, ParticleVolumePlugin};

/// Registers both `org.maplibre.particles` and `org.maplibre.particle-volume`
/// on `registrar`.
pub fn register<R: PluginRegistrar>(registrar: &mut R) -> Result<()> {
    registrar.add_layer_plugin(ParticlesPlugin::new())?;
    registrar.add_layer_plugin(ParticleVolumePlugin::new())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use mln_engine::RegistryBuilder;
    use mln_style::property::evaluation::PropertyEvaluationParameters;

    use super::*;

    fn evaluate_layer(layer_type_name: &str, json: &str, animated_clock: bool) -> (bool, bool) {
        let mut builder = RegistryBuilder::new();
        mln_builtins::register_builtins(&mut builder).unwrap();
        register(&mut builder).unwrap();
        let registry = builder.build();
        let style = mln_style::Style::from_json(registry.style(), json).unwrap();
        let layer = style.layer("p").unwrap();
        let layer_type = registry.layer_type(layer_type_name).unwrap();
        let mut render_layer = layer_type.create_render_layer(layer.style()).unwrap();
        let mut params = PropertyEvaluationParameters::new(14.0);
        params.now = animated_clock.then(mln_style::time::Instant::now);
        render_layer.evaluate(&params);
        let has_passes = render_layer.base().passes() != mln_engine::draw::RenderPass::NONE;
        let needs_repaint = render_layer.needs_repaint();
        (has_passes, needs_repaint)
    }

    #[test]
    fn register_adds_both_particle_layer_types() {
        let mut builder = RegistryBuilder::new();
        register(&mut builder).unwrap();
        let registry = builder.build();
        assert!(registry.style().layer_type(PARTICLES_LAYER_TYPE).is_some());
        assert!(registry.style().layer_type(PARTICLE_VOLUME_LAYER_TYPE).is_some());
    }

    #[test]
    fn volume_idle_and_repaint_contract() {
        // Active animated volume in continuous mode requests repaints.
        let active = r#"{
            "version": 8,
            "sources": {},
            "layers": [{"id": "p", "type": "org.maplibre.particle-volume", "paint": {"particle-count": 64}}]
        }"#;
        let (passes, repaint) = evaluate_layer(PARTICLE_VOLUME_LAYER_TYPE, active, true);
        assert!(passes);
        assert!(repaint);

        // Static mode (no frame clock) renders without requesting repaints.
        let (passes, repaint) = evaluate_layer(PARTICLE_VOLUME_LAYER_TYPE, active, false);
        assert!(passes);
        assert!(!repaint);

        // Frozen simulation (`particle-time >= 0`) renders without requesting repaints.
        let frozen = r#"{
            "version": 8,
            "sources": {},
            "layers": [{"id": "p", "type": "org.maplibre.particle-volume", "paint": {"particle-count": 64, "particle-time": 1.5}}]
        }"#;
        let (passes, repaint) = evaluate_layer(PARTICLE_VOLUME_LAYER_TYPE, frozen, true);
        assert!(passes);
        assert!(!repaint);

        // Hidden volume (`particle-opacity: 0` or `particle-count: 0`) skips drawing and repaints.
        for hidden in [
            r#"{"version": 8, "sources": {}, "layers": [{"id": "p", "type": "org.maplibre.particle-volume", "paint": {"particle-opacity": 0}}]}"#,
            r#"{"version": 8, "sources": {}, "layers": [{"id": "p", "type": "org.maplibre.particle-volume", "paint": {"particle-count": 0}}]}"#,
        ] {
            let (passes, repaint) = evaluate_layer(PARTICLE_VOLUME_LAYER_TYPE, hidden, true);
            assert!(!passes);
            assert!(!repaint);
        }
    }

    #[test]
    fn particles_idle_and_repaint_contract() {
        let active = r#"{
            "version": 8,
            "sources": {"s": {"type": "geojson", "data": {"type": "FeatureCollection", "features": []}}},
            "layers": [{"id": "p", "type": "org.maplibre.particles", "source": "s"}]
        }"#;
        let (passes, repaint) = evaluate_layer(PARTICLES_LAYER_TYPE, active, true);
        assert!(passes);
        assert!(repaint);

        let hidden = r#"{
            "version": 8,
            "sources": {"s": {"type": "geojson", "data": {"type": "FeatureCollection", "features": []}}},
            "layers": [{"id": "p", "type": "org.maplibre.particles", "source": "s", "paint": {"particle-density": 0}}]
        }"#;
        let (passes, repaint) = evaluate_layer(PARTICLES_LAYER_TYPE, hidden, true);
        assert!(!passes);
        assert!(!repaint);
    }
}
