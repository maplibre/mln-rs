// A tile's draw, with the quads of the tile's mask, is built again when the
// tile's mask or its DEM's border changes. The tile's value keeps the texture
// of its DEM's heights, which the tile's next value takes while the DEM is the
// same, rewriting only its border where a neighbour backfilled that. The
// heights are decoded on the CPU into half floats, which a GPU filters as
// heights; filtering the DEM's encoded channels instead interpolates bytes,
// which some GPUs round to 8 bits, so the height would jump inside texels where
// a higher byte differs. The tiles are made in the frame's encode, so the
// decode is of whole DEMs only when they're new. The elevation stops
// texture is made anew when the ramp changes, since its size changes with the
// ramp. Where every color of the ramp is opaque and so is the layer, the draws
// draw in the opaque pass.

use std::rc::Rc;

#[cfg(not(target_family = "wasm"))]
use half::f16;
#[cfg(not(target_family = "wasm"))]
use half::slice::HalfFloatSliceExt as _;
use mln_engine::draw::projection::{TileTransform, tile_projection};
use mln_engine::draw::{Draw, Draws, Mesh, Resources, Texture, Textures, Uniforms};
use mln_engine::layer::{
    DemContents, EvaluateCx, Evaluation, FrameTile, ImageId, Layer, LayerValues, OnTerrain, PrepareCx, TileCx, TileData,
};
use mln_engine::source::DemTiles;
use mln_engine::tile::dem::DemUnpack;
use mln_gfx::ColorMode;
use mln_gfx::gpu::TextureFormat;
use mln_gfx::shaders::bindings::TextureSlot;
use mln_gfx::texture2d::SamplerState;
use mln_gfx::types::TextureFilterType;
use mln_style::StyleValue as _;
use mln_style::bitmap::PremultipliedImage;
use mln_style::layers::ColorRelief;
use mln_style::property::color_ramp::ColorRampPropertyValue;
use mln_style::size::Size;
use mln_style::types::ResamplingType;

use crate::layers::color_ramp::ColorRampState;
use crate::layers::color_relief::programs;
use crate::layers::color_relief::ubo::{ColorReliefDrawableUBO, ColorReliefEvaluatedPropsUBO, ColorReliefTilePropsUBO};
use crate::layers::quads::{MaskedTileGeometry, raster_tile_mesh};
use crate::layers::{clamp_sampler, opaque_2d, opaque_image};

#[cfg(not(target_family = "wasm"))]
type Half = f16;
#[cfg(target_family = "wasm")]
type Half = u16;

/// The slots of the programs' textures that the draws bind.
const COLOR_STOPS_SLOT: TextureSlot = programs::COLOR_RELIEF.texture_slot("color_stops");
const ELEVATION_STOPS_SLOT: TextureSlot = programs::COLOR_RELIEF.texture_slot("elevation_stops");
const IMAGE_SLOT: TextureSlot = programs::COLOR_RELIEF.texture_slot("image");

/// What the layer keeps of a tile: the mesh that colors its DEM, with the
/// DEM's properties it was built with and the texture of its heights.
pub(crate) struct ReliefTile {
    mesh: Mesh,
    tile_props: ColorReliefTilePropsUBO,
    dem: DemTexture,
}

/// The texture of the heights of a DEM's current, possibly backfilled,
/// image, with the id of the tile's contents and the generation of the DEM's
/// border it was made at.
struct DemTexture {
    id: ImageId,
    generation: u64,
    texture: Texture,
}

pub(crate) struct RenderColorReliefLayer {
    // Color ramp data
    color_ramp_size: u32,
    color_ramp_changed: bool,
    color_ramp_state: ColorRampState,

    /// Elevation values for each stop (RGBA floats, elevation in R).
    elevation_stops_data: Vec<f32>,
    /// RGB colors for each stop
    color_stops: PremultipliedImage,

    // GPU textures
    elevation_stops_texture: Option<Texture>,
    color_stops_texture: Option<Texture>,

    geometry: MaskedTileGeometry,
}

impl RenderColorReliefLayer {
    /// Makes the ramps of the layer's `values`.
    fn update_color_ramp(&mut self, values: &LayerValues<ColorRelief>) {
        // Get the color property value, using default if undefined
        let default_value;
        let color_value = values.transitioning.color_relief_color.value();
        let color_value = if color_value.is_undefined() {
            default_value = ColorRampPropertyValue::default();
            &default_value
        } else {
            color_value
        };

        let Some(expr) = color_value.expression() else {
            return;
        };

        let mut elevations: Vec<f32> = Vec::new();
        if let Some(interpolate) = expr.as_interpolate() {
            elevations.reserve(interpolate.stop_count());
            interpolate.each_stop(|elevation, _output_expr| {
                elevations.push(elevation as f32);
            });
        } else {
            // Fallback: Sample the color ramp uniformly
            const NUM_SAMPLES: u32 = 256;
            const MIN_ELEVATION: f32 = -500.0;
            const MAX_ELEVATION: f32 = 9000.0;

            elevations.reserve(NUM_SAMPLES as usize);
            for i in 0..NUM_SAMPLES {
                let t = i as f32 / (NUM_SAMPLES - 1) as f32;
                elevations.push(MIN_ELEVATION + t * (MAX_ELEVATION - MIN_ELEVATION));
            }
        }

        let ramp_size = elevations.len() as u32;
        if ramp_size == 0 {
            return;
        }

        // The ramps at their new size, as RGBA floats and premultiplied colors.
        self.elevation_stops_data.resize(ramp_size as usize * 4, 0.0);
        let mut color_stops = PremultipliedImage::new(Size::new(ramp_size, 1));
        self.color_ramp_size = ramp_size;
        let global_state = self.color_ramp_state.global_state();
        let camera = self.color_ramp_state.camera();

        for (i, &elevation) in elevations.iter().enumerate() {
            let color = color_value.evaluate_ramp_with_camera(f64::from(elevation), global_state, camera);

            let base = i * 4;
            self.elevation_stops_data[base] = elevation;
            self.elevation_stops_data[base + 1] = 0.0;
            self.elevation_stops_data[base + 2] = 0.0;
            self.elevation_stops_data[base + 3] = 1.0;

            let [r, g, b, a] = color.to_premultiplied();
            color_stops.data[base] = (r * 255.0) as u8;
            color_stops.data[base + 1] = (g * 255.0) as u8;
            color_stops.data[base + 2] = (b * 255.0) as u8;
            color_stops.data[base + 3] = (a * 255.0) as u8;
        }
        self.color_stops = color_stops;

        self.color_ramp_changed = true;
    }

    /// Whether the layer, at `opacity`, covers what is under it: every
    /// color of its ramp, which its draws mix between and clamp to, is
    /// opaque.
    fn draws_opaque(&self, opacity: f32) -> bool {
        opacity >= 1.0 && opaque_image(&self.color_stops)
    }

    /// Makes the ramps' textures again if the ramps changed since.
    fn update_ramp_textures(&mut self, res: &mut Resources<'_>) {
        if !self.color_ramp_changed {
            return;
        }
        // RGBA32F rather than R32F, which llvmpipe can't sample.
        let elevation_stops = res.texture(TextureFormat::Rgba32Float, clamp_sampler(TextureFilterType::Nearest));
        let data = bytemuck::cast_slice(self.elevation_stops_data.as_slice());
        if let Err(error) = res.write_texture(&elevation_stops, data, mln_gfx::Size::new(self.color_ramp_size, 1)) {
            res.fail(crate::builtins_msg!("Uploading the elevation stops failed: {error}"));
        }
        self.elevation_stops_texture = Some(elevation_stops);

        let linear = clamp_sampler(TextureFilterType::Linear);
        let color_stops = Rc::new(self.color_stops.clone());
        match &self.color_stops_texture {
            Some(texture) => {
                res.set_image(texture, color_stops);
                res.set_sampler(texture, linear);
            }
            None => self.color_stops_texture = Some(res.image_texture(color_stops, linear)),
        }

        self.color_ramp_changed = false;
    }
}

/// The texture of `dem`'s heights: `previous`, if that was made of the same
/// DEM, with its border written again if that changed since, or a new one.
fn dem_texture(previous: Option<DemTexture>, res: &mut Resources<'_>, dem: &DemContents) -> DemTexture {
    let (id, generation) = (dem.id(), dem.generation());
    let (unpack, image) = (DemUnpack::of(dem.dem().encoding), dem.dem().image());
    match previous {
        Some(previous) if previous.id == id => {
            if previous.generation != generation {
                write_border(res, &previous.texture, unpack, image);
            }
            DemTexture { generation, ..previous }
        }
        _ => DemTexture { id, generation, texture: height_texture(res, unpack, image) },
    }
}

/// A texture of the heights of a DEM's `image`, whose texels decode by
/// `unpack`.
fn height_texture(res: &mut Resources<'_>, unpack: DemUnpack, image: &PremultipliedImage) -> Texture {
    let texture = res.texture(TextureFormat::R16Float, SamplerState::default());
    let heights = half_heights(unpack, image.data.as_chunks().0);
    let size = mln_gfx::Size::new(image.size.width, image.size.height);
    if let Err(error) = res.write_texture(&texture, half_bytes(&heights), size) {
        res.fail(crate::builtins_msg!("Uploading a color relief's heights failed: {error}"));
    }
    texture
}

/// Writes the heights of the border of a DEM's `image`, the texels a
/// neighbour backfills, to `texture`, a [`height_texture`] of the image.
fn write_border(res: &mut Resources<'_>, texture: &Texture, unpack: DemUnpack, image: &PremultipliedImage) {
    let Some(strips) = border(unpack, image) else {
        return;
    };
    for Strip { heights, x, y, size } in strips {
        if let Err(error) = res.write_texture_region(texture, half_bytes(&heights), x, y, size) {
            res.fail(crate::builtins_msg!("Uploading a color relief's heights failed: {error}"));
        }
    }
}

/// The heights of a region of `size` at `(x, y)` of a DEM, in rows from the
/// top.
struct Strip {
    heights: Vec<Half>,
    x: u32,
    y: u32,
    size: mln_gfx::Size,
}

/// The heights of the border of a DEM's `image`, whose texels decode by
/// `unpack`: its first and last rows, then the rest of its first and last
/// columns. `None` for an image too small to have a border.
fn border(unpack: DemUnpack, image: &PremultipliedImage) -> Option<[Strip; 4]> {
    let (width, height) = (image.size.width, image.size.height);
    let texels = image.data.as_chunks::<4>().0;
    if width < 2 || height < 2 || texels.len() != width as usize * height as usize {
        return None;
    }
    let row = |y: u32| Strip {
        heights: half_heights(unpack, &texels[(y * width) as usize..((y + 1) * width) as usize]),
        x: 0,
        y,
        size: mln_gfx::Size::new(width, 1),
    };
    let mut col_buf = Vec::with_capacity((height - 2) as usize);
    let mut column = |x: u32| {
        col_buf.clear();
        for y in 1..height - 1 {
            col_buf.push(texels[(y * width + x) as usize]);
        }
        Strip { heights: half_heights(unpack, &col_buf), x, y: 1, size: mln_gfx::Size::new(1, height - 2) }
    };
    Some([row(0), row(height - 1), column(0), column(width - 1)])
}

/// Converts a finite `f32` to IEEE 754 binary16 bits (round-to-nearest-even).
#[cfg(any(target_family = "wasm", test))]
fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if frac != 0 { 0x0200 } else { 0 };
    }
    let unbiased = exp - 127;
    if unbiased < -25 {
        return sign;
    }
    if unbiased < -14 {
        let mant = frac | 0x0080_0000;
        let shift = (-14 - unbiased) as u32 + 13;
        let round_bit = 1u32 << (shift - 1);
        let sticky = mant & (round_bit - 1);
        let mut sub = mant >> shift;
        if (mant & round_bit) != 0 && (sticky != 0 || (sub & 1) != 0) {
            sub += 1;
        }
        return sign | sub as u16;
    }
    if unbiased > 15 {
        return sign | 0x7c00;
    }
    let mut h_exp = (unbiased + 15) as u32;
    let mut h_frac = frac >> 13;
    let rem = frac & 0x1fff;
    if rem > 0x1000 || (rem == 0x1000 && (h_frac & 1) != 0) {
        h_frac += 1;
        if h_frac == 0x0400 {
            h_frac = 0;
            h_exp += 1;
        }
    }
    sign | ((h_exp << 10) | h_frac) as u16
}

/// The heights in meters of `texels`, which decode by `unpack`, as half
/// floats. Heights beyond a half float's range clamp to it.
fn half_heights(unpack: DemUnpack, texels: &[[u8; 4]]) -> Vec<Half> {
    #[cfg(not(target_family = "wasm"))]
    {
        // Converted a chunk at a time, which converts with the CPU's
        // instructions for half floats where it has them.
        const CHUNK: usize = 256;
        let max = f32::from(f16::MAX);
        let mut heights = vec![f16::ZERO; texels.len()];
        let mut chunk = [0.0; CHUNK];
        for (texels, heights) in texels.chunks(CHUNK).zip(heights.chunks_mut(CHUNK)) {
            let chunk = &mut chunk[..texels.len()];
            for (height, &texel) in chunk.iter_mut().zip(texels) {
                *height = unpack.decode(texel).clamp(-max, max);
            }
            heights.convert_from_f32_slice(chunk);
        }
        heights
    }
    #[cfg(target_family = "wasm")]
    {
        const MAX_F16: f32 = 65504.0;
        let mut heights = Vec::with_capacity(texels.len());
        for &texel in texels {
            heights.push(f32_to_f16_bits(unpack.decode(texel).clamp(-MAX_F16, MAX_F16)));
        }
        heights
    }
}

/// The bytes of `heights`, for a texture of them.
fn half_bytes(heights: &[Half]) -> &[u8] {
    #[cfg(not(target_family = "wasm"))]
    {
        bytemuck::cast_slice::<u16, u8>(heights.reinterpret_cast())
    }
    #[cfg(target_family = "wasm")]
    {
        bytemuck::cast_slice::<u16, u8>(heights)
    }
}

impl Layer for RenderColorReliefLayer {
    type Style = ColorRelief;
    type Input = DemTiles;
    type Tile = ReliefTile;
    const TERRAIN: OnTerrain = OnTerrain::Drapes;

    fn new(values: &LayerValues<ColorRelief>) -> Self {
        // Initialize color ramp data with RGBA format (4 floats per stop)
        let color_ramp_size = 256;
        let mut layer = RenderColorReliefLayer {
            color_ramp_size,
            color_ramp_changed: true,
            color_ramp_state: ColorRampState::default(),
            elevation_stops_data: vec![0.0; color_ramp_size as usize * 4],
            color_stops: PremultipliedImage::new(Size::new(color_ramp_size, 1)),
            elevation_stops_texture: None,
            color_stops_texture: None,
            geometry: MaskedTileGeometry::new(),
        };

        // Initialize with default color ramp immediately to avoid
        // uninitialized state
        layer.update_color_ramp(values);
        layer
    }

    fn evaluate(&mut self, cx: EvaluateCx<'_, Self>) -> Evaluation {
        // Build the ramp here rather than in transition(), which has no global state.
        if self.color_ramp_state.update(cx.values.transitioning.color_relief_color.value(), cx.parameters) {
            self.update_color_ramp(cx.values);
        }
        let opacity = *cx.evaluated.paint.color_relief_opacity.uniform();
        if opacity <= 0.0 {
            return Evaluation::NONE;
        }
        let evaluation = if self.draws_opaque(opacity) { Evaluation::OPAQUE } else { Evaluation::TRANSLUCENT };
        Evaluation { drapes_by_zoom: false, ..evaluation }
    }

    /// The draw that colors a tile's DEM with the ramps, with the DEM's
    /// texture of the tile's previous value where that is of the same DEM;
    /// none for a tile without a DEM to draw, or before the ramps have
    /// textures.
    fn tile(
        &mut self,
        cx: &mut TileCx<'_, '_, Self>,
        tile: FrameTile<'_, RenderColorReliefLayer>,
        dem: TileData<'_, RenderColorReliefLayer>,
        previous: Option<ReliefTile>,
    ) -> Option<ReliefTile> {
        if !dem.has_data() {
            return None;
        }
        let res = &mut cx.res;
        self.update_ramp_textures(res);
        let RenderColorReliefLayer { color_ramp_size, elevation_stops_texture, color_stops_texture, geometry, .. } =
            self;

        let color_relief_shader =
            res.shader_key(&programs::COLOR_RELIEF, Uniforms::default(), cx.base.projection_variant);
        let (Some(elevation_stops_texture), Some(color_stops_texture)) =
            (elevation_stops_texture.as_ref(), color_stops_texture.as_ref())
        else {
            return None;
        };

        let tile_id = tile.draw_id();
        let dem_data = dem.dem();
        let tile_props = ColorReliefTilePropsUBO {
            // Use stride (dim + 2) for dimension, as the texture includes a
            // 1-pixel border
            dimension: [dem_data.stride as f32, dem_data.stride as f32],
            color_ramp_size: *color_ramp_size as i32,
            pad_tile0: 0.0,
        };
        let dem_texture = dem_texture(previous.map(|previous| previous.dem), res, dem);

        let tile_geom = geometry.of_mask(res, cx.base.projection_variant, &tile_id.canonical, dem.masking.mask());
        let mut draw_textures = Textures::default();
        draw_textures[IMAGE_SLOT] = Some(dem_texture.texture.clone());
        draw_textures[ELEVATION_STOPS_SLOT] = Some(elevation_stops_texture.clone());
        draw_textures[COLOR_STOPS_SLOT] = Some(color_stops_texture.clone());
        let mesh = raster_tile_mesh(res, color_relief_shader, ColorMode::alpha_blended(), tile_geom, draw_textures);
        Some(ReliefTile { mesh, tile_props, dem: dem_texture })
    }

    /// Pushes the frame's draws of the layer, one of each of its tiles.
    fn prepare(
        &mut self,
        cx: &mut PrepareCx<'_, '_, Self>,
        render_tiles: &[FrameTile<'_, RenderColorReliefLayer>],
        out: &mut Draws,
    ) {
        self.geometry.prepare(cx.base.projection_variant);
        self.update_ramp_textures(&mut cx.res);
        let opacity = *cx.values.evaluated.paint.color_relief_opacity.uniform();
        let (color_mode, draw) = opaque_2d(self.draws_opaque(opacity), 0);
        let RenderColorReliefLayer { elevation_stops_texture, color_stops_texture, .. } = self;

        // Skip rendering if color ramp textures aren't ready
        let (Some(elevation_stops_texture), Some(color_stops_texture)) =
            (elevation_stops_texture.as_ref(), color_stops_texture.as_ref())
        else {
            return;
        };

        let dem_sampler = clamp_sampler(match *cx.values.evaluated.paint.resampling.uniform() {
            ResamplingType::Linear => TextureFilterType::Linear,
            ResamplingType::Nearest => TextureFilterType::Nearest,
        });

        for tile in render_tiles {
            let tile_id = tile.draw_id();
            if !tile.data().is_some_and(DemContents::has_data) {
                cx.tiles.drop_value(&tile.id());
                continue;
            }
            let Some(cached) = cx.tiles.get_mut(&tile.id()) else {
                continue;
            };
            let res = &mut cx.res;
            let dem_texture = &cached.dem.texture;
            res.set_sampler(dem_texture, dem_sampler);
            // The ramps' textures change with the ramps.
            let textures = [
                (IMAGE_SLOT, dem_texture),
                (ELEVATION_STOPS_SLOT, elevation_stops_texture),
                (COLOR_STOPS_SLOT, color_stops_texture),
            ];
            for (slot, texture) in textures {
                cached.mesh.set_texture(res, slot, Some(texture));
            }
            let projection = tile_projection(&tile_id.to_unwrapped(), cx.frame, TileTransform::NONE);
            let drawable = ColorReliefDrawableUBO { matrix: projection.fallback_matrix.as_mat4().to_cols_array() };
            cached.mesh.set_color_mode(res, color_mode);
            let draw = Draw { order: cached.mesh.seq(), ..draw };
            let projection = projection.ubo();
            crate::layers::push_draw_at2(
                out.main(),
                &cached.mesh,
                tile_id,
                &projection,
                draw,
                &drawable,
                &cached.tile_props,
            );
        }

        let props = ColorReliefEvaluatedPropsUBO { opacity, pad_eval0: 0.0, pad_eval1: 0.0, pad_eval2: 0.0 };
        crate::layers::push_block(out.main(), &props);
    }
}

#[cfg(test)]
mod tests {
    use mln_style::tileset::RasterEncoding;

    use super::*;

    /// A bordered DEM image 6 texels a side, of distinct heights, whose
    /// border texels have `border` for green.
    fn dem_image(border: u8) -> PremultipliedImage {
        let mut image = PremultipliedImage::new(Size::new(6, 6));
        for (i, texel) in image.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % 6, i / 6);
            let edge = x == 0 || y == 0 || x == 5 || y == 5;
            *texel = [1, if edge { border } else { i as u8 }, (i * 7) as u8, 255];
        }
        image
    }

    #[test]
    fn a_dems_border_holds_every_texel_a_backfill_changes() {
        let unpack = DemUnpack::of(RasterEncoding::Mapbox);
        let backfilled = dem_image(200);
        // The heights before the backfill, with the border's written over
        // them.
        let mut heights = half_heights(unpack, dem_image(10).data.as_chunks().0);
        for Strip { heights: strip, x, y, size } in border(unpack, &backfilled).into_iter().flatten() {
            let texels = (0..size.height).flat_map(|row| (0..size.width).map(move |column| (x + column, y + row)));
            for ((x, y), height) in texels.zip(strip) {
                heights[(y * 6 + x) as usize] = height;
            }
        }
        assert_eq!(heights, half_heights(unpack, backfilled.data.as_chunks().0));
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn f32_to_f16_bits_matches_half_crate() {
        let cases = [
            0.0f32,
            -0.0,
            1.0,
            -1.0,
            0.5,
            65504.0,
            -65504.0,
            1e-4,
            6.103_515_6e-5,
            5.960_464_5e-8,
            3.0e-8,
            2f32.powi(-25),
            1.0e-8,
            -42.375,
            1234.5,
            8848.86,
            -430.5,
        ];
        for v in cases {
            assert_eq!(f32_to_f16_bits(v), f16::from_f32(v).to_bits(), "{v}");
        }
    }
}
