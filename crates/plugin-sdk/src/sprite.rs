//! On-demand images for a named collection in a style's sprite array.

use crate::Result;

/// How to fetch and draw an image. The host loads the URL and gives the
/// bytes and opaque parameters back to the same plugin. An empty URL
/// means that the parameters alone describe the image.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpriteAsset {
    pub url: String,
    pub parameters: String,
}

/// Named images take precedence over the optional fallback. The fallback
/// URL must contain `{name}`, replaced by one encoded path component.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpriteCatalog {
    pub assets: Vec<(String, SpriteAsset)>,
    pub template: Option<SpriteAsset>,
}

/// An atlas-ready image in row-major, premultiplied RGBA8. An SDF stores
/// the signed distance in alpha and has a fixed resolution. The ratio
/// converts physical pixels to the image's logical dimensions.
#[derive(Clone, Debug)]
pub struct SpriteBitmap {
    pub width: u32,
    pub height: u32,
    pub pixel_ratio: f32,
    pub sdf: bool,
    pub pixels: Vec<u8>,
}

/// A sprite type selected by `org.maplibre.mlnrs:type`. Calls can overlap
/// across styles and workers. A plugin must not rely on a particular
/// instance having parsed the declaration before it draws an asset.
pub trait SpritePlugin: Send + Sync + 'static {
    fn name(&self) -> &str;

    /// Parses one sprite entry, including its id and any URL template.
    fn parse(&self, json: &str) -> Result<SpriteCatalog>;

    /// Rasterizes a requested image at 1, 2, 4 or 8 physical pixels per
    /// logical pixel. A fixed-resolution SDF can ignore `scale`.
    fn rasterize(&self, parameters: &str, data: &[u8], scale: u8) -> Result<SpriteBitmap>;
}
