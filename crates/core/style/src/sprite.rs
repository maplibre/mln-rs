use std::sync::Arc;

/// A plugin declaration. Retaining it by value lets a renderer identify
/// which collection changed across style edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpriteDeclaration {
    pub kind: String,
    pub json: String,
}

/// A sprite that a style names: its id, and the URL its images and index
/// load from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sprite {
    pub id: String,
    pub sprite_url: String,
    pub declaration: Option<Arc<SpriteDeclaration>>,
}

impl Sprite {
    pub fn new(id: impl Into<String>, sprite_url: impl Into<String>) -> Self {
        Sprite { id: id.into(), sprite_url: sprite_url.into(), declaration: None }
    }
}
