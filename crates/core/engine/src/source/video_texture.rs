//! The texture that a video source's frames go into, which raster layers
//! sample as they sample an image source's image.
//!
//! A frame in RGBA memory is written to the texture as it is. Any other is
//! drawn into it by the video frame program, which samples the frame's
//! planes, in memory or as the backend imported them from the GPU, and
//! turns YUV into RGB.

use std::borrow::Cow;
use std::sync::Arc;

use mln_gfx::gpu::{
    BindGroupEntry, BindingsDesc, BufferSlice, BufferUsage, ColorAttachment, DepthState, Draw, DynamicState,
    FixedState, GeometryDesc, GeometryId, Gpu, GpuError, LoadOp, PassDesc, PipelineKey, Scissor, ShaderId,
    StencilState, TargetFormats, TextureFormat, TextureId, VertexAttribute, VertexBufferBinding, VertexBufferLayout,
    VertexStep,
};
use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::shaders::bindings::{BlockBinding, PROJECTION_ID, TextureSlot};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::texture2d::SamplerState;
use mln_gfx::types::{TextureFilterType, TextureWrapType};
use mln_gfx::video::{CpuPlane, ImportedPlanes, PlaneLayout, YuvColor};
use mln_gfx::{AttributeDataType, ColorMode, CullFaceMode, DepthMode, DrawModeType, Rgba, Size, StencilMode};

use crate::draw::buffer::Buffer;
use crate::draw::context::Context;
use crate::draw::objects::Entries;
use crate::draw::owned::Owned;
use crate::draw::store::Texture;
use crate::draw::texture2d::texture_size;
use crate::draw::vertex_attribute::Uniforms;
use crate::image::ImageFrame;
use crate::log_target;
use crate::render::static_data::RenderStaticData;
use crate::shaders::programs;
use crate::shaders::ubo::VideoFramePropsUBO;
use crate::video::{FrameSlot, VideoFrame, VideoPixels};

/// The ids of the buffers and the slots of the planes that the conversion
/// binds.
const PROPS_ID: BlockBinding = programs::VIDEO_FRAME.block_binding("props");
const PLANE_SLOTS: [TextureSlot; 3] = [
    programs::VIDEO_FRAME.texture_slot("plane0"),
    programs::VIDEO_FRAME.texture_slot("plane1"),
    programs::VIDEO_FRAME.texture_slot("plane2"),
];

/// Outcome of writing a video source's newest frame into `ImageTile::dynamic_texture`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VideoUpload {
    /// Whether the source can satisfy a still render request.
    pub(crate) ready: bool,
    /// Whether a new frame was written into the texture (invalidating terrain drapes).
    pub(crate) changed: bool,
    /// Whether the target texture was created or replaced (requiring raster layer rebind).
    pub(crate) rebound: bool,
}

/// Uploads a video source's frames into the shared standalone texture owned by
/// [`ImageTile`](super::render_image_source::ImageTile).
pub(crate) struct VideoTexture {
    frames: Arc<FrameSlot>,
    /// The generation of the frame the texture holds, 0 for none.
    seen: u64,
    /// Turns YUV and imported GPU planes into the target's RGBA, once one comes.
    converter: Option<Box<VideoConverter>>,
}

impl VideoTexture {
    pub(crate) fn new(frames: Arc<FrameSlot>) -> VideoTexture {
        VideoTexture { frames, seen: 0, converter: None }
    }

    /// Whether this uploader tracks the exact same `FrameSlot`.
    pub(crate) fn is_same_stream(&self, frames: &Arc<FrameSlot>) -> bool {
        Arc::ptr_eq(&self.frames, frames)
    }

    /// Resets GPU state on context loss so the next frame re-uploads cleanly.
    pub(crate) fn reset(&mut self) {
        self.seen = 0;
        self.converter = None;
    }

    /// Writes the slot's newest frame into `target` through `gpu`, if `target`
    /// doesn't hold it yet.
    pub(crate) fn upload(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        target: &mut Option<Texture>,
    ) -> VideoUpload {
        let Some(newest) = self.frames.newer_than(self.seen) else {
            return VideoUpload { ready: self.seen != 0, changed: false, rebound: false };
        };
        let size = newest.frame.size;
        // Leave the last drawable frame intact if a decoder changes
        // resolution and the new import is refused.
        let previous = target.take_if(|texture| context.texture(texture).is_none_or(|t| t.size() != size));
        let rebound = self.seen == 0 || previous.is_some();
        let result = self.write(gpu, context, target, &newest.frame);
        if result.is_err() {
            if previous.is_some() {
                *target = previous;
            } else if self.seen == 0 {
                *target = None;
            }
        }
        match result {
            Ok(()) => {
                self.seen = newest.generation;
                VideoUpload { ready: true, changed: true, rebound }
            }
            Err(GpuError::Unsupported(what)) if newest.frame.pixels.on_gpu() => {
                // Keep the last frame until the replacement arrives.
                if !self.frames.gpu_frames_refused() {
                    tracing::info!(target: log_target::RENDER, unsupported = %what, "Video frames go through memory");
                }
                self.frames.refuse_gpu_frames();
                VideoUpload { ready: false, changed: false, rebound: false }
            }
            Err(error) => {
                tracing::error!(target: log_target::RENDER, error = %error, "Drawing a video frame failed");
                self.frames.fail(error.to_string());
                VideoUpload { ready: false, changed: false, rebound: false }
            }
        }
    }

    fn write(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        target: &mut Option<Texture>,
        frame: &VideoFrame,
    ) -> Result<(), GpuError> {
        let size = frame.size;
        if size.is_empty() || size.width.max(size.height) > context.caps().max_texture_size {
            return Err(GpuError::Invalid("invalid video frame dimensions".to_owned()));
        }
        let texture = target
            .get_or_insert_with(|| {
                context.add_texture_with(|texture| {
                    texture.set_format(TextureFormat::Rgba8Unorm);
                    texture.set_render_target();
                })
            })
            .clone();
        match &frame.pixels {
            VideoPixels::Image(image) => {
                if texture_size(image.size()) != size || matches!(image, ImageFrame::Pixels(pixels) if !pixels.valid())
                {
                    return Err(GpuError::Invalid("invalid video image".into()));
                }
                context.upload_image_frame(gpu, &texture, image)
            }
            #[cfg(target_family = "wasm")]
            VideoPixels::Bitmap(bitmap) => {
                let image = bitmap.bitmap().ok_or_else(|| GpuError::Invalid("missing video bitmap".into()))?;
                if let Some(mut handle) = context.texture_mut(&texture) {
                    handle.set_size(size);
                }
                let dest = context.create_texture(gpu, &texture)?;
                gpu.write_texture_from_bitmap(dest, 0, 0, &image)
            }
            pixels => {
                let converter = self.converter.get_or_insert_with(|| Box::new(VideoConverter::new()));
                converter.convert(gpu, context, size, pixels, &texture)
            }
        }
    }
}

/// The rows of `plane` with no padding between them, `row_bytes` each.
fn tight_rows(plane: &CpuPlane, row_bytes: usize, rows: usize) -> Result<Cow<'_, [u8]>, GpuError> {
    let short =
        || GpuError::Invalid(format!("a video plane of {} bytes for {rows} rows of {row_bytes}", plane.data.len()));
    if plane.stride < row_bytes {
        return Err(short());
    }
    let needed =
        plane.stride.checked_mul(rows.saturating_sub(1)).and_then(|n| n.checked_add(row_bytes)).ok_or_else(short)?;
    if rows == 0 || plane.data.len() < needed {
        return Err(short());
    }
    if plane.stride == row_bytes {
        return Ok(Cow::Borrowed(&plane.data[..row_bytes * rows]));
    }
    let mut data = Vec::with_capacity(row_bytes * rows);
    for row in plane.data.chunks(plane.stride).take(rows) {
        data.extend_from_slice(&row[..row_bytes]);
    }
    Ok(Cow::Owned(data))
}

/// The size of a 4:2:0 frame's chroma planes: half the frame's, rounded up.
fn chroma_size(size: Size) -> Size {
    Size::new(size.width.div_ceil(2), size.height.div_ceil(2))
}

/// The textures a frame's planes are in for its draw.
enum Planes {
    /// Written from memory to the converter's textures.
    Uploaded(Vec<Texture>),
    /// The backend's import of a GPU frame, which goes after the draw.
    Imported(Vec<Owned<TextureId>>),
}

/// The variant, pipeline and geometry of the draws of one layout, of GL ES
/// external textures or not.
struct Program {
    layout: PlaneLayout,
    external: bool,
    shader: ShaderId,
    geometry: Owned<GeometryId>,
}

/// What draws a video source's frames that aren't RGBA in memory: the
/// textures its frames in memory are written to, and the draw that turns
/// their planes into the source's texture.
struct VideoConverter {
    /// The planes of frames in memory, made with the first such frame.
    planes: [Option<Texture>; 3],
    programs: Vec<Program>,
    /// The unit square the draws cover, and its indices.
    quad: Option<(Buffer, Buffer)>,
    props: Option<Buffer>,
    /// A projection the shader doesn't read, for the block that OpenGL's
    /// prelude declares, which WebGL2 rejects a draw without a buffer for.
    projection: Option<Buffer>,
}

/// The vertex layout of the square: a corner of the unit square in two
/// shorts.
fn layout() -> VertexBufferLayout {
    VertexBufferLayout {
        stride: 4,
        step: VertexStep::Vertex,
        attributes: vec![VertexAttribute {
            location: const { programs::VIDEO_FRAME.location("pos") as u32 },
            format: AttributeDataType::Short2,
            offset: 0,
        }],
    }
}

/// How the conversion samples the planes: linearly, which the chroma
/// planes of half the frame's size need, and clamped at the edges.
const PLANE_SAMPLER: SamplerState = SamplerState {
    filter: TextureFilterType::Linear,
    wrap_u: TextureWrapType::Clamp,
    wrap_v: TextureWrapType::Clamp,
    max_anisotropy: 1,
    mipmapped: false,
    compare: None,
};

impl VideoConverter {
    fn new() -> VideoConverter {
        VideoConverter { planes: [None, None, None], programs: Vec::new(), quad: None, props: None, projection: None }
    }

    /// Draws the frame of `size` with `pixels` into `target`, an RGBA
    /// texture of the context's store, at the frame's size. The backend
    /// holds a decoder frame until the GPU finishes reading it. Fails with
    /// [`GpuError::Unsupported`] for a GPU frame the backend doesn't import.
    fn convert(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        size: Size,
        pixels: &VideoPixels,
        target: &Texture,
    ) -> Result<(), GpuError> {
        let chroma = chroma_size(size);
        let (layout, color, external, planes) = match pixels {
            VideoPixels::Nv12 { y, uv, color } => {
                let luma = tight_rows(y, size.width as usize, size.height as usize)?;
                let interleaved = tight_rows(uv, chroma.width as usize * 2, chroma.height as usize)?;
                let planes = vec![
                    self.upload(gpu, context, 0, TextureFormat::R8Unorm, size, &luma)?,
                    self.upload(gpu, context, 1, TextureFormat::Rg8Unorm, chroma, &interleaved)?,
                ];
                (PlaneLayout::Nv12, *color, false, Planes::Uploaded(planes))
            }
            VideoPixels::I420 { y, u, v, color } => {
                let (width, height) = (chroma.width as usize, chroma.height as usize);
                let luma = tight_rows(y, size.width as usize, size.height as usize)?;
                let planes = vec![
                    self.upload(gpu, context, 0, TextureFormat::R8Unorm, size, &luma)?,
                    self.upload(gpu, context, 1, TextureFormat::R8Unorm, chroma, &tight_rows(u, width, height)?)?,
                    self.upload(gpu, context, 2, TextureFormat::R8Unorm, chroma, &tight_rows(v, width, height)?)?,
                ];
                (PlaneLayout::I420, *color, false, Planes::Uploaded(planes))
            }
            VideoPixels::Gpu(source) => {
                let ImportedPlanes { layout, planes, color, external } = gpu.import_sampled_planes(source)?;
                let owned = planes.into_iter().map(|id| context.own(id, Vec::new())).collect();
                (layout, color, external, Planes::Imported(owned))
            }
            _ => return Err(GpuError::Unsupported("this kind of video frame".to_owned())),
        };
        let planes = match &planes {
            Planes::Uploaded(textures) => textures
                .iter()
                .map(|texture| context.texture_binding(gpu, texture, Some(PLANE_SAMPLER)).map(|(id, _)| id))
                .collect::<Result<Vec<_>, _>>()?,
            Planes::Imported(owned) => owned.iter().map(Owned::id).collect(),
        };
        if let Some(mut texture) = context.texture_mut(target) {
            texture.set_size(size);
        }
        let target = context.create_texture(gpu, target)?;
        self.draw(gpu, context, size, (layout, external), color, &planes, target)
    }

    /// Plane `index`'s texture of `format` and `size`, holding `data`.
    fn upload(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        index: usize,
        format: TextureFormat,
        size: Size,
        data: &[u8],
    ) -> Result<Texture, GpuError> {
        let plane = self.planes[index]
            .get_or_insert_with(|| context.add_texture_with(|texture| texture.set_format(format)))
            .clone();
        if let Some(mut texture) = context.texture_mut(&plane) {
            texture.set_format(format);
        }
        context.upload_texture_data(gpu, &plane, data, size)?;
        Ok(plane)
    }

    /// Draws `planes`, of `layout` in `color` and GL ES external textures
    /// if `external`, into `target`, of `size`.
    #[expect(clippy::too_many_arguments, reason = "the parts of one draw")]
    fn draw(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        size: Size,
        (layout, external): (PlaneLayout, bool),
        color: YuvColor,
        planes: &[TextureId],
        target: TextureId,
    ) -> Result<(), GpuError> {
        let first = *planes.first().ok_or_else(|| GpuError::Invalid("a video frame without planes".to_owned()))?;
        let [to_r, to_g, to_b] = color.to_rgb_rows();
        let props = VideoFramePropsUBO {
            to_rgb: [to_r, to_g, to_b],
            size: [size.width as f32, size.height as f32],
            ..VideoFramePropsUBO::default()
        };
        context.device().write_uniforms(gpu, &mut self.props, bytemuck::bytes_of(&props), false);
        if self.projection.is_none() {
            let projection = ProjectionUBO::default();
            context.device().write_uniforms(gpu, &mut self.projection, bytemuck::bytes_of(&projection), false);
        }
        if self.quad.is_none() {
            let vertices: [[i16; 2]; 4] = [[0, 0], [1, 0], [0, 1], [1, 1]];
            let indices = RenderStaticData::quad_triangle_indices();
            self.quad = Some((
                context.device().buffer(gpu, BufferUsage::Vertex, bytemuck::cast_slice(&vertices))?,
                context.device().buffer(gpu, BufferUsage::Index, bytemuck::cast_slice(&indices))?,
            ));
        }
        let (Some(props), Some(projection), Some((vertices, indices))) = (&self.props, &self.projection, &self.quad)
        else {
            return Err(GpuError::Invalid("the video frame program's buffers weren't made".to_owned()));
        };
        let made = self.programs.iter().position(|program| (program.layout, program.external) == (layout, external));
        let index = if let Some(index) = made {
            index
        } else {
            self.programs.push(Self::program(gpu, context, (layout, external), vertices, indices)?);
            self.programs.len() - 1
        };
        let program = &self.programs[index];

        let sampler = context.sampler(gpu, PLANE_SAMPLER)?;
        let global = context.global_uniform_buffers();
        let mut entries = Entries::new();
        for id in BlockBinding::all() {
            let buffer = match id {
                PROPS_ID => props,
                PROJECTION_ID => projection,
                _ => match global.get(id) {
                    Some(buffer) => buffer,
                    None => continue,
                },
            };
            entries.push(BindGroupEntry::Buffer {
                id: id.into(),
                buffer: buffer.id(),
                offset: 0,
                size: buffer.size() as u64,
            });
        }
        // Every plane slot binds a texture: the layouts with fewer planes
        // bind the first again where the program reads none.
        for (index, slot) in PLANE_SLOTS.into_iter().enumerate() {
            let texture = planes.get(index).copied().unwrap_or(first);
            entries.push(BindGroupEntry::Texture { slot, texture, sampler });
        }
        let bindings = gpu.create_bindings(&BindingsDesc {
            label: "video frame",
            shader: program.shader,
            entries: entries.as_slice(),
        })?;
        let bindings = context.own(bindings, Vec::new());
        let unblended = ColorMode::unblended();
        let pipeline = context.pipeline(
            gpu,
            &PipelineKey {
                shader: program.shader,
                vertex_buffers: vec![self::layout()],
                state: FixedState {
                    primitive: DrawModeType::Triangles,
                    cull: CullFaceMode::disabled(),
                    blend: unblended.blend_function,
                    color_mask: unblended.mask,
                    depth: DepthState::from(&DepthMode::disabled()),
                    stencil: StencilState::from(&StencilMode::disabled()),
                },
                targets: TargetFormats { color: Some(TextureFormat::Rgba8Unorm), depth_stencil: None },
            },
        )?;
        gpu.begin_pass(&PassDesc {
            label: "video frame",
            color: Some(ColorAttachment { texture: target, load: LoadOp::Clear(Rgba::new(0.0, 0.0, 0.0, 1.0)) }),
            depth_stencil: None,
        })?;
        let drawn = gpu.draw(&Draw {
            pipeline,
            bindings: bindings.id(),
            geometry: program.geometry.id(),
            first_index: 0,
            index_count: 6,
            base_vertex: 0,
            first_instance: 0,
            instance_count: 1,
            global_index: 0,
            dynamic: DynamicState {
                depth_range: (0.0, 1.0),
                scissor: Scissor { x: 0, y: 0, width: size.width, height: size.height },
                stencil_reference: 0,
                blend_constant: Rgba::default(),
                line_width: 1.0,
            },
        });
        let ended = gpu.end_pass();
        drawn.and(ended)?;
        let stats = context.rendering_stats();
        stats.num_draw_calls += 1;
        stats.total_draw_calls += 1;
        Ok(())
    }

    /// The variant of the program that reads `layout`'s planes, as GL ES
    /// external textures if `external`, and its geometry over `vertices`
    /// and `indices`. An external texture is one plane, which its sampler
    /// reads as RGB.
    fn program(
        gpu: &mut dyn Gpu,
        context: &mut Context,
        (layout, external): (PlaneLayout, bool),
        vertices: &Buffer,
        indices: &Buffer,
    ) -> Result<Program, GpuError> {
        let key = context.shader_key(&programs::VIDEO_FRAME, Uniforms::default(), ProjectionVariant::Mercator);
        let key = match layout {
            PlaneLayout::Rgba => key,
            PlaneLayout::Nv12 => key.with_define(programs::VIDEO_FRAME.define("VIDEO_CHROMA")),
            PlaneLayout::I420 => key
                .with_define(programs::VIDEO_FRAME.define("VIDEO_CHROMA"))
                .with_define(programs::VIDEO_FRAME.define("VIDEO_CR")),
        };
        let key = if external { key.with_define(programs::VIDEO_FRAME.define("EXTERNAL_u_plane0")) } else { key };
        let shader = context.shader(gpu, &key)?;
        let geometry = gpu.create_geometry(&GeometryDesc {
            shader,
            vertex_buffers: &[VertexBufferBinding {
                layout: &self::layout(),
                slice: BufferSlice { buffer: vertices.id(), offset: 0 },
            }],
            index_buffer: indices.id(),
        })?;
        Ok(Program { layout, external, shader, geometry: context.own(geometry, Vec::new()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tight_rows_drop_the_padding_between_rows() {
        let plane = CpuPlane { data: vec![1, 2, 0, 3, 4, 0], stride: 3 };
        assert_eq!(&[1, 2, 3, 4], &*tight_rows(&plane, 2, 2).unwrap());
        let tight = CpuPlane { data: vec![1, 2, 3, 4], stride: 2 };
        assert!(matches!(tight_rows(&tight, 2, 2).unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn a_plane_too_short_for_its_rows_is_invalid() {
        let cases = [CpuPlane { data: vec![0; 4], stride: 3 }, CpuPlane { data: vec![0; 8], stride: 1 }];
        for plane in cases {
            assert!(matches!(tight_rows(&plane, 2, 2), Err(GpuError::Invalid(_))), "{plane:?}");
        }
    }

    #[test]
    fn chroma_planes_round_up_odd_sizes() {
        assert_eq!(Size::new(3, 2), chroma_size(Size::new(5, 4)));
    }
}
