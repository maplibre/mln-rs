//! The `org.maplibre.particle-volume` layer plugin (`LayerInput::Frame`).

use mln_plugin::{
    Alignment, AttributeFormat, Color, ColorMode, CullFaceMode, DrawMode, DrawOptions, DrawRange, Draws, Error,
    EvaluateCx, EvaluatedLayer, Evaluation, Host, LayerDesc, LayerInput, LayerInstance, LayerPlugin, Mesh, MeshDesc,
    PrepareCx, Program, ProjectionVariant, RenderPasses, Resources, Result, TerrainMode, TileOrder, TileTransform,
    Vec2, VertexAttribute, VertexBinding, VertexBuffer,
};

use crate::model::{volume_frame_basis, volume_instance_count};
use crate::program::{ParticlePropsUbo, VolumeDrawUbo, create_volume_program};
use crate::schema::{
    MAX_VOLUME_COUNT, SLOT_COLOR, SLOT_COLOR_END, SLOT_IMAGE, SLOT_OPACITY, SLOT_SIZE, SLOT_SIZE_CLAMP, SLOT_TIME,
    SLOT_VOLUME_CENTER_THINNING, SLOT_VOLUME_COUNT, SharedProps, VOLUME_PROPERTIES,
};
use crate::sprite::{QUAD_CORNERS, SpriteCache, UnitQuad};

/// Style layer type name for [`ParticleVolumePlugin`].
pub const PARTICLE_VOLUME_LAYER_TYPE: &str = "org.maplibre.particle-volume";

/// Layer plugin for `org.maplibre.particle-volume` (camera-attached 3D
/// dual-octave world-locked particle volume around the viewport).
#[derive(Debug, Default)]
pub struct ParticleVolumePlugin {
    program: Option<Program>,
    sprite_slot: u32,
    ground_depth_slot: u32,
}

impl ParticleVolumePlugin {
    /// Creates an uninitialized `org.maplibre.particle-volume` plugin ready to
    /// register.
    #[must_use]
    pub const fn new() -> Self {
        Self { program: None, sprite_slot: 0, ground_depth_slot: 1 }
    }
}

/// Per-layer render-thread instance for [`ParticleVolumePlugin`].
pub struct ParticleVolumeInstance {
    program: Program,
    sprite_slot: u32,
    ground_depth_slot: u32,
    quad: UnitQuad,
    slots_buffer: Option<(u32, VertexBuffer)>,
    mesh: Option<(ProjectionVariant, u32, Mesh)>,
    sprites: SpriteCache,
}

impl ParticleVolumeInstance {
    fn ensure_mesh(
        &mut self,
        res: &mut Resources<'_>,
        variant: ProjectionVariant,
        instance_count: u32,
    ) -> Result<&Mesh> {
        let cap = self.slots_buffer.as_ref().map_or(0, |(c, _)| *c);
        if instance_count > cap {
            let new_cap = instance_count.next_power_of_two().max(64);
            let slots: Vec<f32> = (0..new_cap).map(|i| i as f32).collect();
            let vb = res.create_vertices(bytemuck::cast_slice(&slots), slots.len(), size_of::<f32>() as u32)?;
            self.slots_buffer = Some((new_cap, vb));
            self.mesh = None;
        }
        let needs_new = !matches!(&self.mesh, Some((v, n, _)) if *v == variant && *n == instance_count);
        if needs_new {
            let (quad_vb, quad_ib) = self.quad.get_or_init(res)?;
            let Some((_, slots_vb)) = &self.slots_buffer else {
                return Err(Error::invalid_state("volume slots buffer not initialized"));
            };
            let v_attrs = [VertexAttribute::new("corner", AttributeFormat::Short2, 0)];
            let v_bindings = [VertexBinding {
                buffer: quad_vb,
                stride: size_of::<[i16; 2]>() as u32,
                first_vertex: 0,
                attributes: &v_attrs,
            }];
            let i_attrs = [VertexAttribute::new("slot", AttributeFormat::Float, 0)];
            let i_bindings = [VertexBinding {
                buffer: slots_vb,
                stride: size_of::<f32>() as u32,
                first_vertex: 0,
                attributes: &i_attrs,
            }];
            let range = DrawRange { first_index: 0, index_count: 6, base_vertex: 0, first_instance: 0, instance_count };
            let mesh = res.create_mesh(&MeshDesc {
                program: &self.program,
                projection_variant: variant,
                extra_defines: &[],
                paint_attributes: None,
                color_mode: ColorMode::AlphaBlended,
                cull_face_mode: CullFaceMode::DISABLED,
                draw_mode: DrawMode::Triangles,
                vertex_bindings: &v_bindings,
                vertex_count: QUAD_CORNERS.len(),
                instance_bindings: &i_bindings,
                indexes: quad_ib,
                ranges: &[range],
                textures: &[],
            })?;
            self.mesh = Some((variant, instance_count, mesh));
        }
        match &self.mesh {
            Some((_, _, mesh)) => Ok(mesh),
            None => Err(Error::invalid_state("volume mesh not initialized")),
        }
    }
}

fn volume_is_visible(evaluated: EvaluatedLayer<'_>) -> bool {
    let opacity = evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0);
    let count = evaluated.paint_f32(SLOT_VOLUME_COUNT).unwrap_or(256.0);
    let color_a = evaluated.paint_color(SLOT_COLOR).unwrap_or(Color::WHITE).a;
    let color_end_a = evaluated.paint_color(SLOT_COLOR_END).unwrap_or(Color::TRANSPARENT).a;
    let size = evaluated.paint_vec2(SLOT_SIZE).unwrap_or(Vec2::new(6.0, 10.0));
    let clamp = evaluated.paint_vec2(SLOT_SIZE_CLAMP).unwrap_or(Vec2::new(0.5, 128.0));
    opacity > 0.0
        && count > 0.0
        && (color_a > 0.0 || color_end_a > 0.0)
        && (size.x > 0.0 || size.y > 0.0)
        && clamp.y > 0.0
}

impl LayerPlugin for ParticleVolumePlugin {
    type Instance = ParticleVolumeInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: PARTICLE_VOLUME_LAYER_TYPE,
            input: LayerInput::Frame,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::StandsHidingBehindGround,
            is_volume: false,
            properties: VOLUME_PROPERTIES,
            reports_content_elevation: false,
            reads_style_images: true,
            participates_in_placement: false,
        }
    }

    fn init(&mut self, host: &Host<'_>) -> Result<()> {
        let program = create_volume_program(host)?;
        self.sprite_slot = program.texture_slot("sprite_tex")?;
        self.ground_depth_slot = program.texture_slot("ground_depth")?;
        self.program = Some(program);
        Ok(())
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<Self::Instance> {
        let program = self
            .program
            .clone()
            .ok_or_else(|| Error::invalid_state("ParticleVolumePlugin::init must run before create_instance"))?;
        Ok(ParticleVolumeInstance {
            program,
            sprite_slot: self.sprite_slot,
            ground_depth_slot: self.ground_depth_slot,
            quad: UnitQuad::default(),
            slots_buffer: None,
            mesh: None,
            sprites: SpriteCache::default(),
        })
    }
}

impl LayerInstance for ParticleVolumeInstance {
    type TileResources = ();

    fn evaluate(&mut self, cx: EvaluateCx<'_>) -> Evaluation {
        let evaluated = cx.evaluated();
        if !volume_is_visible(evaluated) {
            return Evaluation::passes(RenderPasses::NONE);
        }
        let particle_time = evaluated.paint_f32(SLOT_TIME).unwrap_or(-1.0);
        let animated = (!particle_time.is_finite() || particle_time < 0.0) && cx.time_point_ns().is_some();
        Evaluation { passes: RenderPasses::TRANSLUCENT, needs_repaint: animated, ..Evaluation::default() }
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, Self::TileResources>, draws: &mut Draws<'_>) {
        let evaluated = cx.evaluated();
        if !volume_is_visible(evaluated) {
            return;
        }
        let count = evaluated.paint_f32(SLOT_VOLUME_COUNT).unwrap_or(256.0).clamp(0.0, MAX_VOLUME_COUNT);
        let instance_count = volume_instance_count(count);
        if instance_count == 0 {
            return;
        }

        let image_name = evaluated.paint_str(SLOT_IMAGE).unwrap_or("").to_owned();
        let Ok((sprite_mode, sprite_tex)) = self.sprites.resolve(cx, &image_name) else {
            return;
        };

        let frame = cx.frame();
        let finfo = frame.info();
        let view = frame.view();
        let vinfo = view.info();
        let variant = cx.projection_variant();
        let ground_depth = frame.ground_depth_texture();

        let shared = SharedProps::read(evaluated, finfo.time_point_ns);
        let thinning = evaluated.paint_f32(SLOT_VOLUME_CENTER_THINNING).unwrap_or(0.0).clamp(0.0, 1.0);
        let props_ubo = ParticlePropsUbo::from_shared(&shared, count, 0.0, thinning, sprite_mode);

        let sprite_slot = self.sprite_slot;
        let ground_depth_slot = self.ground_depth_slot;
        let mut res = cx.resources();
        if self.ensure_mesh(&mut res, variant, instance_count).is_err() {
            return;
        }
        let Some((_, _, mesh)) = &self.mesh else {
            return;
        };
        let _ = mesh.set_texture(&mut res, sprite_slot, Some(&sprite_tex));
        let _ = mesh.set_texture(&mut res, ground_depth_slot, ground_depth.as_ref());

        let screen = [
            finfo.pixels_to_gl_units[0],
            finfo.pixels_to_gl_units[1],
            finfo.width as f32 / finfo.pixel_ratio.max(1e-6),
            finfo.height as f32 / finfo.pixel_ratio.max(1e-6),
        ];

        let (center_tile, basis, lattice) = volume_frame_basis(frame, shared.space, shared.scale);
        let Ok(projection) = frame.tile_projection(
            center_tile,
            TileTransform { translate_anchor: Alignment::Map, ..TileTransform::default() },
        ) else {
            return;
        };

        let draw_ubo = VolumeDrawUbo {
            frame_c: basis.c,
            frame_x: basis.x,
            frame_y: basis.y,
            frame_z: basis.z,
            screen,
            view: [vinfo.camera_to_center_distance as f32, finfo.pixel_ratio, basis.size_unit, basis.perspective],
            volume_eye: lattice.eye,
            volume_pool0: lattice.pool0,
            volume_pool1: lattice.pool1,
            volume_weights: lattice.weights,
            anchor_geo: basis.anchor_geo,
            anchor_scale: basis.anchor_scale,
        };

        let mut main = draws.main();
        let _ = main.set_block(&self.program, "props", bytemuck::bytes_of(&props_ubo));
        let _ = main.push_at(mesh, center_tile, &projection, DrawOptions::default(), &[bytemuck::bytes_of(&draw_ubo)]);
    }
}
