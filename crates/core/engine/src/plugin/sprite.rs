//! The native and isolated adapters both record into one engine draw group.

use mln_plugin::{PreparedSprite, Result, SpritePlugin, SpriteRenderCx, SpriteRequest, StyleImageInfo};

use super::layer::resources::EngineResources;
use crate::draw::{Group, Resources};

pub trait SpriteProvider: Send + Sync + 'static {
    fn name(&self) -> &str;
    fn prepare(&self, request: SpriteRequest<'_>) -> Result<PreparedSprite>;
    fn create(&self, info: StyleImageInfo, recipe: &[u8]) -> Result<Box<dyn SpriteRenderer>>;
    #[cfg(all(target_family = "wasm", mln_wasm_split))]
    fn prepare_split(&self) -> Option<crate::web::split::SplitChunk> {
        None
    }
}

#[cfg(all(target_family = "wasm", mln_wasm_split))]
#[doc(hidden)]
pub fn boxed_sprite_provider<P: SpritePlugin>(plugin: P) -> std::sync::Arc<dyn SpriteProvider> {
    std::sync::Arc::new(plugin)
}

#[cfg(all(target_family = "wasm", mln_wasm_split))]
pub(crate) struct LazySpriteProvider {
    name: &'static str,
    chunk: crate::web::split::SplitChunk,
    init: unsafe fn() -> Option<std::sync::Arc<dyn SpriteProvider>>,
    resolved: std::sync::OnceLock<std::sync::Arc<dyn SpriteProvider>>,
}

#[cfg(all(target_family = "wasm", mln_wasm_split))]
impl LazySpriteProvider {
    pub(crate) fn new(
        name: &'static str,
        chunk: crate::web::split::SplitChunk,
        init: unsafe fn() -> Option<std::sync::Arc<dyn SpriteProvider>>,
    ) -> Self {
        Self { name, chunk, init, resolved: std::sync::OnceLock::new() }
    }

    fn inner(&self) -> Result<&std::sync::Arc<dyn SpriteProvider>> {
        if let Some(inner) = self.resolved.get() {
            return Ok(inner);
        }
        if !(self.chunk.is_loaded)() {
            return Err(mln_plugin::Error::invalid_state(format!(
                "sprite split chunk '{}' is not loaded",
                self.chunk.name
            )));
        }
        #[expect(unsafe_code, reason = "split chunk is loaded so its init export is live in the table")]
        let provider = unsafe { (self.init)() }.ok_or_else(|| {
            mln_plugin::Error::invalid_state(format!(
                "sprite split chunk '{}' init returned no provider",
                self.chunk.name
            ))
        })?;
        Ok(self.resolved.get_or_init(|| provider))
    }
}

#[cfg(all(target_family = "wasm", mln_wasm_split))]
impl SpriteProvider for LazySpriteProvider {
    fn name(&self) -> &str {
        self.name
    }

    fn prepare(&self, request: SpriteRequest<'_>) -> Result<PreparedSprite> {
        self.inner()?.prepare(request)
    }

    fn create(&self, info: StyleImageInfo, recipe: &[u8]) -> Result<Box<dyn SpriteRenderer>> {
        self.inner()?.create(info, recipe)
    }

    fn prepare_split(&self) -> Option<crate::web::split::SplitChunk> {
        Some(self.chunk)
    }
}

pub struct SpriteResult {
    pub pixels: Option<Vec<u8>>,
    pub delay: Option<u64>,
}

pub trait SpriteRenderer {
    fn render(&mut self, time: Option<i64>, resources: &mut Resources<'_>, group: &mut Group) -> Result<SpriteResult>;
}

impl<P: SpritePlugin> SpriteProvider for P {
    fn name(&self) -> &str {
        SpritePlugin::name(self)
    }
    fn prepare(&self, request: SpriteRequest<'_>) -> Result<PreparedSprite> {
        SpritePlugin::prepare(self, request)
    }
    fn create(&self, info: StyleImageInfo, recipe: &[u8]) -> Result<Box<dyn SpriteRenderer>> {
        Ok(Box::new(Native(self.create_instance(info, recipe)?)))
    }
}

struct Native(Box<dyn mln_plugin::SpriteInstance>);
impl SpriteRenderer for Native {
    fn render(&mut self, time: Option<i64>, resources: &mut Resources<'_>, group: &mut Group) -> Result<SpriteResult> {
        let mut allocator = EngineResources { inner: resources };
        let mut cx = SpriteRenderCx::new(
            time,
            mln_plugin::Resources::from_backend(&mut allocator),
            mln_plugin::DrawGroup::from_backend(group),
        );
        self.0.render(&mut cx)?;
        let (pixels, delay) = cx.finish()?;
        Ok(SpriteResult { pixels, delay })
    }
}
