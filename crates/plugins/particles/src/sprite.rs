//! Shared GPU helpers for particle layers: the reusable 4-vertex unit quad and
//! optional style-image sprite texture cache.

use mln_plugin::{
    IndexBuffer, PrepareCx, Result, SamplerState, Texture, TextureFilter, TextureFormat, TextureWrap, VertexBuffer,
};

use crate::schema::SpriteMode;

/// The four corners of a unit particle quad (`[-1, 1]²`).
pub(crate) const QUAD_CORNERS: [[i16; 2]; 4] = [[-1, -1], [1, -1], [1, 1], [-1, 1]];

/// Two triangles covering [`QUAD_CORNERS`].
pub(crate) const QUAD_INDEXES: [u16; 6] = [0, 1, 2, 0, 2, 3];

/// Lazily allocated 4-vertex unit quad shared across draws of a layer instance.
#[derive(Default)]
pub(crate) struct UnitQuad {
    vertices: Option<VertexBuffer>,
    indexes: Option<IndexBuffer>,
}

impl UnitQuad {
    /// Returns the shared unit quad vertex and index buffers, creating them on
    /// first use.
    pub(crate) fn get_or_init(&mut self, res: &mut mln_plugin::Resources<'_>) -> Result<(&VertexBuffer, &IndexBuffer)> {
        if self.vertices.is_none() {
            let vb = res.create_vertices(
                bytemuck::cast_slice(&QUAD_CORNERS),
                QUAD_CORNERS.len(),
                size_of::<[i16; 2]>() as u32,
            )?;
            self.vertices = Some(vb);
        }
        if self.indexes.is_none() {
            let ib = res.create_indexes(&QUAD_INDEXES)?;
            self.indexes = Some(ib);
        }
        // Both options were populated above.
        match (&self.vertices, &self.indexes) {
            (Some(v), Some(i)) => Ok((v, i)),
            _ => Err(mln_plugin::Error::invalid_state("unit quad buffers were not initialized")),
        }
    }
}

/// Caches the GPU texture bound at `sprite_tex`: either a 1×1 transparent
/// fallback (for procedural shapes) or a style image uploaded when its name or
/// `style_image_version` changes.
#[derive(Default)]
pub(crate) struct SpriteCache {
    fallback: Option<Texture>,
    loaded_name: String,
    loaded_version: u64,
    loaded_mode: Option<SpriteMode>,
    loaded_texture: Option<Texture>,
}

impl SpriteCache {
    /// Resolves `(sprite_mode, texture)` for `image_name` against the frame's
    /// style image store.
    pub(crate) fn resolve<T: 'static>(
        &mut self,
        cx: &mut PrepareCx<'_, T>,
        image_name: &str,
    ) -> Result<(SpriteMode, Texture)> {
        if !image_name.is_empty() {
            let version = cx.style_image_version();
            if self.loaded_name == image_name && self.loaded_version == version {
                if let (Some(mode), Some(tex)) = (self.loaded_mode, self.loaded_texture.as_ref()) {
                    return Ok((mode, tex.clone()));
                }
            } else if let (Some(info), Some(pixels)) =
                (cx.style_image_info(image_name), cx.style_image_pixels(image_name))
                && info.width > 0
                && info.height > 0
            {
                let pixels_owned = pixels.to_vec();
                let mut res = cx.resources();
                let sampler = SamplerState {
                    filter: TextureFilter::Linear,
                    wrap_u: TextureWrap::Clamp,
                    wrap_v: TextureWrap::Clamp,
                    max_anisotropy: 1,
                    mipmapped: false,
                };
                let tex = match self.loaded_texture.as_ref() {
                    Some(existing) => existing.clone(),
                    None => res.create_texture(TextureFormat::Rgba8Unorm, sampler)?,
                };
                res.write_texture(&tex, &pixels_owned, info.width, info.height)?;
                let mode = if info.sdf { SpriteMode::Sdf } else { SpriteMode::Rgba };
                self.loaded_name.clear();
                self.loaded_name.push_str(image_name);
                self.loaded_version = version;
                self.loaded_mode = Some(mode);
                self.loaded_texture = Some(tex.clone());
                return Ok((mode, tex));
            } else {
                self.loaded_name.clear();
                self.loaded_name.push_str(image_name);
                self.loaded_version = version;
                self.loaded_mode = None;
            }
        }

        if self.fallback.is_none() {
            let mut res = cx.resources();
            let sampler = SamplerState {
                filter: TextureFilter::Nearest,
                wrap_u: TextureWrap::Clamp,
                wrap_v: TextureWrap::Clamp,
                max_anisotropy: 1,
                mipmapped: false,
            };
            let tex = res.create_texture(TextureFormat::Rgba8Unorm, sampler)?;
            res.write_texture(&tex, &[255, 255, 255, 255], 1, 1)?;
            self.fallback = Some(tex);
        }
        let tex = self
            .fallback
            .as_ref()
            .ok_or_else(|| mln_plugin::Error::invalid_state("fallback sprite texture missing"))?
            .clone();
        Ok((SpriteMode::Procedural, tex))
    }
}
