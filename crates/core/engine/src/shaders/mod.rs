//! The engine's programs: its own ([`programs`]), the blocks they read
//! ([`ubo`]) and their text in each language, and every program it draws
//! with ([`PROGRAMS`]): those and the terrain's ([`terrain`]). A layer
//! type's programs are in its own module.

// Every built-in program has text in WGSL, MSL, HLSL, GLSL and GLSL ES. Each
// reads the vertex layouts and the blocks (`ubo`) that the renderer makes,
// and they all draw the same.
//
// The GLSL compiles with naga's GLSL front end:
// - The stages read what their programs declare (`mln_glsl`'s declarations)
//   by its names there.
// - A texture and its sampler are two bindings, `<name>_texture` and
//   `<name>_sampler`, combined where they are sampled.
// - Symbols read a quad's atlas origin and height offset as the vertex
//   attributes `tex_origin` and `height_offset`.
// - A fill extrusion wall reads its outline vertex and the next one as
//   instance attributes. The pulled walls and outlines have no vertex
//   inputs: they read the bucket's vertices from storage buffers in the
//   drawable set, by `gl_InstanceIndex` plus `gl_VertexIndex` / 4.
// - Atlas positions go through `atlas_pos`, and the pattern rectangles reach
//   the fragment stage flat.
// - On the globe, a symbol vertex stage puts a screen-aligned label whose
//   anchor is behind the horizon outside the clip volume, unless the label
//   is raised.
// - On the globe, points on the sphere are offsets from the tile's anchor,
//   which the projection matrix carries, so float32 keeps them exact close
//   in (`projectToSphere`).
// - What naga doesn't take is written another way: no precision qualifiers,
//   `int` for the `bool` members of buffers, no sampler parameters, and
//   `flat` on an integer output.
// - Clip space is y-up, as in OpenGL, Metal, D3D and naga's IR: no stage
//   flips Y; the SPIR-V back end does for Vulkan.
//
// The GLSL ES:
// - `atlas_pos` (the fragment prelude) places the samples of an atlas image,
//   in the pattern and symbol shaders, and the pattern rectangles and the
//   symbols' atlas origins reach the fragment shaders `flat`.
// - The symbol shaders read `a_tex_origin`, the atlas origin of a quad's
//   image, and `a_height_offset`, the symbol's `symbol-height-offset`.
// - On the globe, the symbol shaders drop a screen-aligned label whose anchor
//   is behind the horizon, unless the label is raised.
// - The fill extrusion shaders declare `gl_Position` invariant. Their vertex
//   shaders draw the roofs, and the instanced ones the walls: an instance of
//   a quad per outline vertex, as the WGSL does.
// - The instanced fill outline shaders draw an outline where the context
//   draws no 2 px lines: a quad per segment, two pixels wide as a wide line
//   is, with the line shaders' fragment shaders.
// - The fill, fill outline, fill extrusion and line pattern fragment shaders
//   set `precision highp float` on GL ES: overzoomed past a
//   source's maxzoom, their pattern positions outgrow a 16-bit mediump
//   float. The background pattern's positions are `highp` too: a mediump
//   float resolves a position across a tile to about 1/2000 of the tile, a
//   quarter of a pixel at any zoom, enough to sample a neighbouring texel.
// - The clipping mask program projects through the projection block as the
//   other shaders do, and has a globe variant.
// - On the globe, points on the sphere are offsets from the tile's anchor,
//   which the projection matrix carries, so float32 keeps them exact close
//   in (`projectToSphere`).
// - The terrain shaders apply the WGSL's height rule.

#[rustfmt::skip]
mod glsl;
mod hlsl;
#[rustfmt::skip]
mod msl;
pub mod programs;
pub mod ubo;
mod wgsl;

/// The terrain's programs and the blocks they read, which the terrain keeps
/// with its text, and its surface's prelude in each language, for a program
/// that reads the surface as the terrain's programs do: `ground_height!()`,
/// with `terrain_props!()` in GLSL, and the prelude as one text in WGSL. A
/// surface (`surface!`) covers its color with the fog of the paint
/// parameters, which its program reads in its fragment stage.
pub mod terrain {
    pub use crate::render::terrain::{programs, ubo};

    pub mod glsl {
        pub use crate::render::terrain::glsl::TERRAIN_DECLARATIONS;
        pub use crate::{
            terrain_glsl_ground_height as ground_height, terrain_glsl_surface as surface,
            terrain_glsl_terrain_props as terrain_props,
        };
    }

    /// HLSL terrain helpers.
    pub mod hlsl {
        pub use crate::render::terrain::hlsl::{GROUND_HEIGHT, SURFACE_LIGHTING, SURFACE_SLOPE, TERRAIN};
        pub use crate::terrain_hlsl_surface as surface;
    }

    pub mod msl {
        pub use crate::{terrain_msl_ground_height as ground_height, terrain_msl_surface as surface};
    }

    pub mod wgsl {
        pub use crate::render::terrain::wgsl::TERRAIN_PRELUDE;
        pub use crate::terrain_wgsl_surface as surface;
    }
}

use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::shaders::program::Program;

/// The programs the engine draws with: its own and the terrain's. Each
/// crate of layer types lists its own (in `mln_builtins`,
/// `mln_builtins::shaders::PROGRAMS`).
pub static PROGRAMS: &[&Program] = &[
    &programs::CLIPPING_MASK,
    #[cfg(feature = "globe")]
    &programs::GLOBE_DEPTH,
    #[cfg(feature = "sky")]
    &programs::SKY,
    #[cfg(feature = "sky")]
    &programs::ATMOSPHERE,
    &programs::LAYER_COMPOSITE,
    &programs::VIDEO_FRAME,
    #[cfg(feature = "terrain")]
    &crate::render::terrain::programs::TERRAIN,
    #[cfg(feature = "terrain")]
    &crate::render::terrain::programs::TERRAIN_DEPTH,
    #[cfg(feature = "shadows")]
    &crate::render::shadow::programs::GROUND_SHADOW,
];

const _: () = Program::assert_textures_fit(PROGRAMS);

/// The projection variants of a program: those that stand on terrain too,
/// for one that `stands`, a program of a layer type that stands on terrain
/// ([`OnTerrain::Stands`](crate::layer::OnTerrain::Stands)).
#[must_use]
pub fn projection_variants(stands: bool) -> &'static [ProjectionVariant] {
    const ALL: [ProjectionVariant; 4] = [
        ProjectionVariant::Mercator,
        ProjectionVariant::Globe,
        ProjectionVariant::Terrain,
        ProjectionVariant::GlobeTerrain,
    ];
    if stands { &ALL } else { &ALL[..2] }
}

/// Collects the deduplicated [`mln_gfx::gpu::ShaderKey`] set reachable by
/// `style` under `caps`, across `zooms` and `(globe, terrain, allow_shadows)`.
/// Uses each layer's real `Layer::shaders()` implementation plus the engine's
/// own pass shaders so a style compiler precompiles the exact runtime variants.
#[cfg(feature = "testing")]
#[expect(clippy::too_many_arguments, reason = "style compiler query parameters")]
#[must_use]
pub fn collect_style_shader_keys(
    style: &mln_style::Style,
    registry: &crate::Registry,
    caps: mln_gfx::gpu::Caps,
    zooms: &[f32],
    globe: bool,
    terrain: bool,
    allow_shadows: bool,
) -> Vec<mln_gfx::gpu::ShaderKey> {
    use mln_gfx::gpu::{ShaderKey, StencilClearMethod};
    use mln_style::hash::HashSet;
    use mln_style::property::transition::TransitionParameters;
    use mln_style::time::Instant;
    use mln_style::{PropertyEvaluationParameters, PropertyTransition};

    let mut gpu = crate::draw::fake_gpu::FakeGpu::default();
    gpu.set_caps(caps);
    let mut cx = crate::draw::context::Context::new(caps);
    let now = Instant::now();
    let trans = TransitionParameters {
        now: Some(now),
        transition: PropertyTransition { duration: Some(std::time::Duration::ZERO), delay: None },
        easing: None,
        global_state_change: None,
    };
    let mut raw: Vec<ShaderKey> = Vec::new();

    // Evaluate light to see if shadows / ground lighting can activate.
    let mut light = crate::render::light::RenderLight::new(std::sync::Arc::clone(style.light()));
    light.transition(&trans);
    let first_zoom = zooms.first().copied().unwrap_or(12.0);
    light.evaluate(&PropertyEvaluationParameters::new(f64::from(first_zoom)));
    let evaluated_light = light.evaluated();
    let ground_lighting = *evaluated_light.ground_lighting_mix.uniform() > 0.0;
    let light_shadows = allow_shadows
        && *evaluated_light.shadow_intensity.uniform() > 0.0
        && *evaluated_light.intensity.uniform() > 0.0;

    let env = crate::layer::render_layer::ShaderEnv { globe, terrain, shadows: light_shadows, ground_lighting };

    for layer in style.layers() {
        for &z in zooms {
            let Some(layer_type) = registry.layer_type(layer.style().type_name()) else {
                continue;
            };
            let Some(mut render_layer) = layer_type.create_render_layer(layer.style()) else {
                continue;
            };
            render_layer.transition(&trans);
            let mut params = PropertyEvaluationParameters::new(f64::from(z));
            params.global_state = Some(std::sync::Arc::clone(style.global_state()));
            render_layer.evaluate(&params);
            render_layer.add_shaders(crate::draw::Resources::new(&mut gpu, &mut cx), env, true, &mut raw);
        }
    }

    let uniforms = crate::draw::Uniforms::default();
    let frame_variant = if globe { ProjectionVariant::Globe } else { ProjectionVariant::Mercator };

    // Clipping mask: needed for stencil tile clipping or draw-based stencil clear.
    if caps.stencil_clear == StencilClearMethod::Draw || !caps.shader_tile_clip || globe {
        raw.push(cx.shader_key(&programs::CLIPPING_MASK, uniforms, ProjectionVariant::Mercator));
        if globe {
            raw.push(cx.shader_key(&programs::CLIPPING_MASK, uniforms, ProjectionVariant::Globe));
        }
    }
    #[cfg(feature = "globe")]
    if globe {
        raw.push(cx.shader_key(&programs::GLOBE_DEPTH, uniforms, ProjectionVariant::Globe));
    }
    #[cfg(feature = "sky")]
    if style.sky().is_some() {
        raw.push(cx.shader_key(&programs::SKY, uniforms, ProjectionVariant::Mercator));
        if globe {
            raw.push(cx.shader_key(&programs::ATMOSPHERE, uniforms, ProjectionVariant::Globe));
        }
    }
    #[cfg(feature = "terrain")]
    if terrain {
        raw.push(cx.shader_key(&crate::render::terrain::programs::TERRAIN, uniforms, frame_variant));
        raw.push(cx.shader_key(&crate::render::terrain::programs::TERRAIN_DEPTH, uniforms, frame_variant));
        if light_shadows || ground_lighting {
            let mut key = cx.shader_key(&crate::render::terrain::programs::TERRAIN, uniforms, frame_variant);
            #[cfg(feature = "shadows")]
            if light_shadows {
                key = key.with_define(
                    crate::render::terrain::programs::TERRAIN.define(crate::render::shadow::SHADOWS_DEFINE),
                );
            }
            if ground_lighting {
                key = key.with_define(
                    crate::render::terrain::programs::TERRAIN.define(crate::render::terrain::programs::LIGHTING_DEFINE),
                );
            }
            raw.push(key);
        }
    }
    #[cfg(feature = "shadows")]
    if light_shadows && !terrain {
        raw.push(cx.shader_key(&crate::render::shadow::programs::GROUND_SHADOW, uniforms, frame_variant));
    }
    if style.sources().iter().any(|s| s.info().name() == "video") {
        raw.push(cx.shader_key(&programs::VIDEO_FRAME, uniforms, frame_variant));
    }

    let mut seen = HashSet::default();
    raw.into_iter().filter(|k| seen.insert(mln_gfx::precompiled::variant_hash(k))).collect()
}
