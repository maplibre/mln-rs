use crate::collections::VecMap;
use crate::image::{ImageContent, ImageStretches, TextFit};

/// Experimental sprite extension key selecting a sprite type (`"svg"`).
pub const SVG_TYPE_EXTENSION: &str = "org.maplibre.mlnrs:type";

/// Experimental sprite extension key declaring named SVG assets.
pub const SVG_ASSETS_EXTENSION: &str = "org.maplibre.mlnrs:assets";

/// Experimental sprite extension key setting the default `sdf` flag for SVG
/// icons loaded from this sprite.
pub const SVG_SDF_EXTENSION: &str = "org.maplibre.mlnrs:sdf";

/// How an SVG asset in an experimental SVG sprite supplies its markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SvgAssetSource {
    /// A URL (`https://`, `asset://`, `file://`, `data:image/svg+xml,...`)
    /// providing the SVG document.
    Url(String),
    /// Inline `<svg ...>...</svg>` markup embedded directly in the style.
    Inline(String),
}

/// One named SVG icon declared in an SVG sprite's `org.maplibre.mlnrs:assets`
/// map.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgAsset {
    pub source: SvgAssetSource,
    /// Overrides the sprite's `org.maplibre.mlnrs:sdf` default when set.
    pub sdf: Option<bool>,
    /// Optional logical-to-SVG pixel ratio override (default `1.0`).
    pub pixel_ratio: Option<f32>,
    pub stretch_x: ImageStretches,
    pub stretch_y: ImageStretches,
    pub content: Option<ImageContent>,
    pub text_fit_width: Option<TextFit>,
    pub text_fit_height: Option<TextFit>,
}

impl SvgAsset {
    /// Creates an SVG asset from `source` with default metadata.
    #[must_use]
    pub fn new(source: SvgAssetSource) -> Self {
        Self {
            source,
            sdf: None,
            pixel_ratio: None,
            stretch_x: ImageStretches::new(),
            stretch_y: ImageStretches::new(),
            content: None,
            text_fit_width: None,
            text_fit_height: None,
        }
    }
}

/// Experimental SVG sprite configuration (`org.maplibre.mlnrs:type: "svg"`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SvgSprite {
    /// Default `sdf` mode for icons loaded from this sprite.
    pub sdf: bool,
    /// Named SVG assets declared directly in the style, in document order.
    pub assets: VecMap<String, SvgAsset>,
}

/// A sprite that a style names: its id, the URL its images and index load from
/// (or a `{name}` URL template for an SVG sprite), and optional experimental
/// SVG sprite configuration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sprite {
    pub id: String,
    pub sprite_url: String,
    pub svg: Option<SvgSprite>,
}

impl Sprite {
    pub fn new(id: impl Into<String>, sprite_url: impl Into<String>) -> Self {
        Sprite { id: id.into(), sprite_url: sprite_url.into(), svg: None }
    }

    /// Creates an experimental SVG sprite with `id`, optional `{name}` URL
    /// template `sprite_url`, and `svg` configuration.
    pub fn new_svg(id: impl Into<String>, sprite_url: impl Into<String>, svg: SvgSprite) -> Self {
        Sprite { id: id.into(), sprite_url: sprite_url.into(), svg: Some(svg) }
    }

    /// Whether this sprite is an experimental SVG sprite.
    #[must_use]
    pub fn is_svg(&self) -> bool {
        self.svg.is_some()
    }

    /// The full style-image id for an icon named `local_name` in this sprite.
    #[must_use]
    pub fn icon_id(&self, local_name: &str) -> String {
        if self.id == "default" { local_name.to_owned() } else { format!("{}:{local_name}", self.id) }
    }

    /// Strips this sprite's prefix from `full_id`, returning the local icon
    /// name if `full_id` can belong to this sprite.
    #[must_use]
    pub fn local_name<'a>(&self, full_id: &'a str) -> Option<&'a str> {
        if self.id == "default" { Some(full_id) } else { full_id.strip_prefix(&self.id)?.strip_prefix(':') }
    }

    /// Expands this sprite's `{name}` URL template for `local_name`, if it has
    /// one.
    #[must_use]
    pub fn template_url(&self, local_name: &str) -> Option<String> {
        if self.sprite_url.is_empty() || !self.sprite_url.contains("{name}") {
            return None;
        }
        Some(self.sprite_url.replace("{name}", local_name))
    }
}
