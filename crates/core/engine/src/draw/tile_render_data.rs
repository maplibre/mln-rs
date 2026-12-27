use crate::draw::dynamic_texture_atlas::{DynamicTextureAtlas, PageId};
use crate::draw::store::Texture;

/// The glyph and icon (+ pattern) atlas textures of a tile's layout: the
/// pages its glyphs and images are on, and their GPU textures, which the
/// atlas makes in the frame's upload.
#[derive(Clone, Debug, Default)]
pub struct TileAtlasTextures {
    glyph_page: Option<PageId>,
    icon_page: Option<PageId>,
    has_vector: bool,
    glyph: Option<Texture>,
    icon: Option<Texture>,
    vector: Option<Texture>,
}

impl TileAtlasTextures {
    /// The textures of the pages `glyph` and `icon` (and optionally the vector
    /// glyph atlas), which `resolve` finds.
    pub(crate) fn new(glyph: PageId, icon: PageId, has_vector: bool) -> Self {
        TileAtlasTextures {
            glyph_page: Some(glyph),
            icon_page: Some(icon),
            has_vector,
            glyph: None,
            icon: None,
            vector: None,
        }
    }

    /// Finds the pages' textures in `atlas`, once it uploaded them.
    pub(crate) fn resolve(&mut self, atlas: &DynamicTextureAtlas) {
        if self.glyph.is_none() {
            self.glyph = self.glyph_page.and_then(|page| atlas.page_texture(page)).cloned();
        }
        if self.icon.is_none() {
            self.icon = self.icon_page.and_then(|page| atlas.page_texture(page)).cloned();
        }
        if self.has_vector && self.vector.is_none() {
            self.vector = atlas.vector_texture().cloned();
        }
    }

    /// The glyph page's texture, once uploaded.
    #[must_use]
    pub fn glyph(&self) -> Option<&Texture> {
        self.glyph.as_ref()
    }

    /// The icon and pattern page's texture, once uploaded.
    #[must_use]
    pub fn icon(&self) -> Option<&Texture> {
        self.icon.as_ref()
    }

    /// The GPU vector color-glyph atlas texture, once uploaded.
    #[must_use]
    pub fn vector(&self) -> Option<&Texture> {
        self.vector.as_ref()
    }
}
