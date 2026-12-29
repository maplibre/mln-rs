//! On-demand sprite providers for styles using `icon-image`.

mod svg;

use std::collections::BTreeMap;

use mln_plugin::{Error, Result, SpriteCatalog, SpriteGlyph, SpritePlugin};
use serde::Deserialize;
pub use svg::Svg;

/// Maps icon names to Unicode strings that shape to one glyph in a style font.
pub struct Font;

#[derive(Deserialize)]
struct Declaration {
    #[serde(rename = "org.maplibre.mlnrs:font")]
    font: String,
    #[serde(rename = "org.maplibre.mlnrs:assets")]
    assets: BTreeMap<String, String>,
}

impl SpritePlugin for Font {
    fn name(&self) -> &'static str {
        "font"
    }

    fn parse(&self, json: &str) -> Result<SpriteCatalog> {
        let Declaration { font, assets } =
            serde_json::from_str(json).map_err(|e| Error::invalid_argument(e.to_string()))?;
        if font.is_empty() || assets.values().any(|text| text.is_empty() || text.len() > 256) {
            return Err(Error::invalid_argument("expected a font name and 1..=256 bytes per glyph"));
        }
        let glyphs = assets.into_iter().map(|(name, text)| (name, SpriteGlyph { font: font.clone(), text })).collect();
        Ok(SpriteCatalog { glyphs, ..SpriteCatalog::default() })
    }
}

/// Registers both providers with either a native or a plugin ABI registrar.
pub fn register(registrar: &mut impl mln_plugin::PluginRegistrar) -> Result<()> {
    registrar.add_sprite_plugin(Svg)?;
    registrar.add_sprite_plugin(Font)
}
