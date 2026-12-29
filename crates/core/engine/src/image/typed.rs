//! The renderer owns one cache per style. A tile waits for its images
//! through the same inbox and revision as the other layout dependencies.

use std::sync::Arc;

use mln_plugin::{SpriteAsset, SpriteBitmap, SpriteGlyph, SpritePlugin};
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::hash::{HashMap, HashSet};
use mln_style::image::StyleImage;
use mln_style::size::Size;
use mln_style::sprite::Sprite;

use crate::exec::panic::catch;
use crate::exec::pool::TaskGroup;
use crate::image::image_store::{ImageDependencies, ImageMap};
use crate::storage::resource::encode_component;
use crate::storage::{Data, FileSourceExt as _, Request, Resource, ResponseBody};
use crate::tile_store::inbox::{InboxSender, TileEvent};
use crate::tile_store::layer_resources::LoadCx;
use crate::{Registry, log_target};

struct Collection {
    plugin: Arc<dyn SpritePlugin>,
    assets: HashMap<String, SpriteAsset>,
    glyphs: HashMap<String, SpriteGlyph>,
    template: Option<SpriteAsset>,
}

impl Collection {
    fn asset(&self, name: &str) -> Option<SpriteAsset> {
        if let Some(asset) = self.assets.get(name) {
            return Some(asset.clone());
        }
        // A name from a feature is a single path component even when
        // the template is a file URL. Never allow a relative directory.
        if matches!(name, "" | "." | "..") {
            return None;
        }
        let mut asset = self.template.clone()?;
        // File and asset loaders decode the path before opening it.
        if name.contains(['/', '\\']) && crate::layer::layer_resource::reads_local_files(&asset.url) {
            return None;
        }
        asset.url = asset.url.replace("{name}", &encode_component(name));
        Some(asset)
    }
}

#[derive(Default)]
struct Entry {
    // Keep the previous bitmap visible until its higher resolution is ready.
    image: Option<Arc<StyleImage>>,
    data: Option<Data>,
    /// Highest successful demand, independent of a pending upgrade.
    scale: u8,
    /// Failure serial for each of the four scale buckets. A tile waits
    /// at most once for a failed scale. A later layout can try again.
    failed: [u64; 4],
    pending: Option<Pending>,
}

struct Pending {
    scale: u8,
    token: Arc<()>,
    _request: Option<Request>,
}

pub(crate) struct Reply {
    pub(crate) id: String,
    token: Arc<()>,
    result: Result<(StyleImage, Data), Error>,
}

#[derive(Default)]
pub(super) struct Sprites {
    collections: HashMap<String, Collection>,
    pub(super) fonts: HashSet<String>,
    entries: HashMap<String, Entry>,
    pub(super) bytes: usize,
    failures: u64,
}

impl Sprites {
    pub(super) fn new(sprites: &[Sprite], registry: &Registry) -> Self {
        let mut store = Self::default();
        for sprite in sprites {
            let Some(declaration) = &sprite.declaration else { continue };
            let Some(plugin) = registry.sprite_type(&declaration.kind) else {
                tracing::warn!(target: log_target::STYLE, kind = %declaration.kind, "Unknown sprite type");
                continue;
            };
            let catalog = catch(|| plugin.parse(&declaration.json)).and_then(|r| r.map_err(|e| e.message));
            let catalog = match catalog {
                Ok(catalog) => catalog,
                Err(error) => {
                    tracing::warn!(target: log_target::STYLE, id = %sprite.id, %error, "Invalid sprite declaration");
                    continue;
                }
            };
            if catalog.template.as_ref().is_some_and(|asset| !asset.url.contains("{name}")) {
                tracing::warn!(target: log_target::STYLE, id = %sprite.id, "Sprite URL template lacks a name token");
                continue;
            }
            for (_, glyph) in &catalog.glyphs {
                if !store.fonts.contains(&glyph.font) {
                    store.fonts.insert(glyph.font.clone());
                }
            }
            let collection = Collection {
                plugin,
                assets: catalog.assets.into_iter().collect(),
                template: catalog.template,
                glyphs: catalog.glyphs.into_iter().collect(),
            };
            store.collections.insert(sprite.id.clone(), collection);
        }
        store
    }

    pub(super) fn image(&self, id: &str) -> Option<&Arc<StyleImage>> {
        self.entries.get(id)?.image.as_ref()
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &String> {
        self.entries.keys()
    }

    pub(super) fn scale(&self, id: &str) -> Option<u8> {
        self.entries.get(id).map(|entry| entry.scale)
    }

    /// Returns true when a tile still needs a reply. A failed request
    /// settles at its scale and permits the usual missing-image fallback.
    pub(super) fn request(
        &mut self,
        wants: &ImageDependencies,
        images: &ImageMap,
        since: &mut Option<u64>,
        pool: &TaskGroup,
        cx: &LoadCx<'_>,
        mut glyph: impl FnMut(&str, &SpriteGlyph, u8),
    ) -> bool {
        let since = *since.get_or_insert(self.failures);
        let mut waiting = false;
        for (id, want) in wants {
            if images.contains_key(id) {
                continue;
            }
            if let Some(entry) = self.entries.get(id) {
                if entry.scale >= want.scale || entry.failed_at(want.scale) > since {
                    continue;
                }
                if entry.pending.is_some() {
                    waiting = true;
                    continue;
                }
            }
            let (prefix, name) = id.split_once(':').unwrap_or(("default", id));
            let Some(collection) = self.collections.get(prefix) else { continue };
            if let Some(mapping) = collection.glyphs.get(name) {
                glyph(id, mapping, want.scale);
                continue;
            }
            let Some(asset) = collection.asset(name) else { continue };
            let plugin = Arc::clone(&collection.plugin);
            let entry = self.entry(id);
            let token = Arc::new(());
            let pending_token = Arc::clone(&token);
            let inbox = cx.inbox.clone();
            let id = id.clone();
            let scale = want.scale;
            let pool = pool.clone();
            let draw = move |data: Result<Data, Error>| {
                pool.spawn(move || {
                    let result = data.and_then(|data| {
                        let bitmap = catch(|| plugin.rasterize(&asset.parameters, &data, scale))
                            .map_err(Error::failed)?
                            .map_err(|e| Error::failed(e.message))?;
                        Ok((validate(id.clone(), bitmap)?, data))
                    });
                    inbox.send(TileEvent::Sprite(Reply { id, token, result }));
                });
            };
            let request = if let Some(data) = &entry.data {
                draw(Ok(Arc::clone(data)));
                None
            } else if asset.url.is_empty() {
                draw(Ok(Arc::default()));
                None
            } else if let Some(source) = cx.file_source {
                let mut callback = Some(draw);
                Some(source.request(&Resource::plugin(&asset.url), move |response| {
                    if response.is_not_modified() {
                        return;
                    }
                    if let Some(draw) = callback.take() {
                        draw(match response.body {
                            ResponseBody::Data(data) => Ok(data),
                            ResponseBody::Error(e) => Err(Error::failed(e.message)),
                            _ => Err(Error::failed("empty sprite response")),
                        });
                    }
                }))
            } else {
                draw(Err(Error::failed("sprite has no file source")));
                None
            };
            entry.pending = Some(Pending { scale, token: pending_token, _request: request });
            waiting = true;
        }
        waiting
    }

    fn entry(&mut self, id: &str) -> &mut Entry {
        self.entries.entry(id.to_owned()).or_insert_with(|| {
            // Count failures too. A stream of unknown names must eventually
            // let the store evict unused entries even if none has pixels.
            self.bytes += id.len() + size_of::<Entry>();
            Entry::default()
        })
    }

    pub(super) fn supply_glyph(&mut self, id: String, scale: u8, bitmap: Option<SpriteBitmap>, inbox: &InboxSender) {
        let entry = self.entry(&id);
        let token = Arc::new(());
        entry.pending = Some(Pending { scale, token: Arc::clone(&token), _request: None });
        let result = bitmap
            .ok_or_else(|| Error::failed(format!("font sprite {id} did not shape to one drawable glyph")))
            .and_then(|bitmap| validate(id.clone(), bitmap))
            .map(|image| (image, Arc::default()));
        inbox.send(TileEvent::Sprite(Reply { id, token, result }));
    }

    /// A dropped request or a replaced style cannot publish a late result.
    pub(super) fn receive(&mut self, reply: Reply) -> Option<Result<(), Error>> {
        let entry = self.entries.get_mut(&reply.id)?;
        if !Arc::ptr_eq(&entry.pending.as_ref()?.token, &reply.token) {
            return None;
        }
        let scale = entry.pending.take()?.scale;
        if reply.result.is_err() {
            self.failures += 1;
            if let Some(at) = entry.failed.get_mut(scale.trailing_zeros() as usize) {
                *at = self.failures;
            }
        }
        Some(reply.result.map(|(image, data)| {
            entry.scale = if image.sdf { u8::MAX } else { scale };
            self.bytes -= entry.bytes();
            entry.data = (!image.sdf).then_some(data);
            entry.image = Some(Arc::new(image));
            self.bytes += entry.bytes();
        }))
    }

    pub(super) fn evict(&mut self, used: &HashSet<String>, mut removed: impl FnMut(&str)) {
        self.entries.retain(|id, entry| {
            if used.contains(id) || entry.pending.is_some() {
                return true;
            }
            self.bytes -= entry.bytes() + id.len() + size_of::<Entry>();
            removed(id);
            false
        });
    }
}

impl Entry {
    fn failed_at(&self, scale: u8) -> u64 {
        self.failed.get(scale.trailing_zeros() as usize).copied().unwrap_or_default()
    }

    fn bytes(&self) -> usize {
        self.data.as_ref().map_or(0, |data| data.len())
            + self.image.as_ref().and_then(|image| image.pixels()).map_or(0, PremultipliedImage::bytes)
    }
}

fn validate(id: String, bitmap: SpriteBitmap) -> Result<StyleImage, Error> {
    let SpriteBitmap { width, height, pixel_ratio, sdf, pixels } = bitmap;
    let count = width.checked_mul(height).and_then(|n| n.checked_mul(4));
    if width > 4096 || height > 4096 || count.map(|n| n as usize) != Some(pixels.len()) {
        return Err(Error::invalid_argument("invalid sprite dimensions or pixel length"));
    }
    let image = PremultipliedImage::from_vec(Size::new(width, height), pixels);
    StyleImage::new(id, image, pixel_ratio, sdf, Vec::new(), Vec::new(), None, None, None)
}

#[cfg(test)]
mod tests {
    use mln_plugin::SpriteCatalog;
    use mln_style::sprite::SpriteDeclaration;

    use super::*;
    use crate::RegistryBuilder;
    use crate::exec::pool::Pool;
    use crate::image::ImageType;
    use crate::image::image_store::ImageRequest;
    use crate::storage::stub_file_source::{ResponseType, StubFileSource};
    use crate::storage::{FileSource, Response};
    use crate::tile_store::inbox::Inbox;

    struct Dots;

    impl SpritePlugin for Dots {
        fn name(&self) -> &'static str {
            "dots"
        }

        fn parse(&self, _: &str) -> mln_plugin::Result<SpriteCatalog> {
            Ok(SpriteCatalog {
                glyphs: Vec::new(),
                assets: vec![("red".into(), SpriteAsset { url: "asset://red".into(), parameters: String::new() })],
                template: Some(SpriteAsset {
                    url: "https://example.org/dots/{name}".into(),
                    parameters: String::new(),
                }),
            })
        }

        fn rasterize(&self, _: &str, data: &[u8], scale: u8) -> mln_plugin::Result<SpriteBitmap> {
            if scale > 4 {
                return Err(mln_plugin::Error::invalid_argument("image too large"));
            }
            Ok(SpriteBitmap {
                width: u32::from(scale),
                height: u32::from(scale),
                pixel_ratio: f32::from(scale),
                pixels: data.repeat(usize::from(scale).pow(2)),
                sdf: false,
            })
        }
    }

    fn sprites() -> Sprites {
        let mut builder = RegistryBuilder::new();
        builder.add_sprite_plugin(Dots).unwrap();
        let mut sprite = Sprite::new("icons", "");
        sprite.declaration = Some(Arc::new(SpriteDeclaration { kind: "dots".into(), json: "{}".into() }));
        Sprites::new(&[sprite], &builder.build())
    }

    fn reply(inbox: &Inbox, pool: &TaskGroup) -> Reply {
        pool.wait();
        let Some(TileEvent::Sprite(reply)) = inbox.next() else { panic!("missing sprite reply") };
        reply
    }

    #[test]
    fn an_upgrade_reuses_the_named_asset_and_keeps_the_previous_bitmap_until_ready() {
        let mut sprites = sprites();
        let source = Arc::new(StubFileSource::new(ResponseType::Manual));
        let files: Arc<dyn FileSource> = Arc::<StubFileSource>::clone(&source);
        let pool = TaskGroup::new(&Pool::local());
        let inbox = Inbox::new(Arc::new(|| {}));
        let request = |sprites: &mut Sprites, scale| {
            let wants = [("icons:red".into(), ImageRequest { kind: ImageType::Icon, scale })].into_iter().collect();
            sprites.request(
                &wants,
                &ImageMap::new(),
                &mut None,
                &pool,
                &LoadCx { file_source: Some(&files), inbox: inbox.sender() },
                |_, _, _| unreachable!(),
            )
        };
        assert!(request(&mut sprites, 1));
        let (resource, responder) = source.take_newest().unwrap();
        assert_eq!(resource.url, "asset://red");
        responder.send(Response::ok(Arc::new(vec![255, 0, 0, 255])));
        sprites.receive(reply(&inbox, &pool)).unwrap().unwrap();
        assert!(request(&mut sprites, 4));
        assert_eq!(sprites.image("icons:red").unwrap().size(), Size::new(1, 1));
        sprites.receive(reply(&inbox, &pool)).unwrap().unwrap();
        assert_eq!(sprites.image("icons:red").unwrap().size(), Size::new(4, 4));
        assert!(!request(&mut sprites, 2));
        sprites.evict(&HashSet::default(), |_| {});
        assert_eq!(sprites.bytes, 0);
        assert!(sprites.image("icons:red").is_none());
    }

    #[test]
    fn a_replaced_style_cancels_fetches_and_rejects_completed_work_with_the_same_name() {
        let source = Arc::new(StubFileSource::new(ResponseType::Manual));
        let files: Arc<dyn FileSource> = Arc::<StubFileSource>::clone(&source);
        let pool = TaskGroup::new(&Pool::local());
        let inbox = Inbox::new(Arc::new(|| {}));
        let wants = [("icons:a/b?c".into(), ImageType::Icon.into())].into_iter().collect();
        let start = || {
            let mut store = sprites();
            assert!(store.request(
                &wants,
                &ImageMap::new(),
                &mut None,
                &pool,
                &LoadCx { file_source: Some(&files), inbox: inbox.sender() },
                |_, _, _| unreachable!(),
            ));
            store
        };
        let first = start();
        let (resource, responder) = source.take_newest().unwrap();
        assert_eq!(resource.url, "https://example.org/dots/a%2fb%3fc");
        responder.send(Response::ok(Arc::new(vec![0; 4])));
        drop(first);
        let mut next = start();
        let (_, request) = source.take_newest().unwrap();
        assert!(next.receive(reply(&inbox, &pool)).is_none());
        assert!(next.image("icons:a/b?c").is_none());
        drop(next);
        assert!(request.is_cancelled());
    }

    #[test]
    fn local_file_templates_only_accept_single_path_components() {
        let mut sprites = sprites();
        let collection = sprites.collections.get_mut("icons").unwrap();
        for scheme in ["file", "asset"] {
            collection.template.as_mut().unwrap().url = format!("{scheme}:///dots/{{name}}");
            assert!(collection.asset("..").is_none());
            assert!(collection.asset("../red").is_none());
            assert!(collection.asset(r"..\red").is_none());
            assert!(collection.asset("blue dot").is_some());
        }
    }

    #[test]
    fn failed_demand_settles_once_and_allows_a_smaller_image_or_a_later_retry() {
        let mut sprites = sprites();
        let source = Arc::new(StubFileSource::new(ResponseType::Manual));
        let files: Arc<dyn FileSource> = Arc::<StubFileSource>::clone(&source);
        let pool = TaskGroup::new(&Pool::local());
        let inbox = Inbox::new(Arc::new(|| {}));
        let cx = LoadCx { file_source: Some(&files), inbox: inbox.sender() };
        let request = |sprites: &mut Sprites, scale, since: &mut Option<u64>| {
            let wants = [("icons:red".into(), ImageRequest { kind: ImageType::Icon, scale })].into_iter().collect();
            sprites.request(&wants, &ImageMap::new(), since, &pool, &cx, |_, _, _| unreachable!())
        };
        let mut wait = None;
        assert!(request(&mut sprites, 8, &mut wait));
        source.take_newest().unwrap().1.send(Response::ok(Arc::new(vec![0; 4])));
        assert!(sprites.receive(reply(&inbox, &pool)).unwrap().is_err());
        assert!(!request(&mut sprites, 8, &mut wait));
        assert!(request(&mut sprites, 1, &mut None));
        source.take_newest().unwrap().1.send(Response::ok(Arc::new(vec![0; 4])));
        sprites.receive(reply(&inbox, &pool)).unwrap().unwrap();

        let mut upgrade = None;
        assert!(request(&mut sprites, 8, &mut upgrade));
        assert!(sprites.receive(reply(&inbox, &pool)).unwrap().is_err());
        assert!(!request(&mut sprites, 8, &mut upgrade));
        assert_eq!(sprites.image("icons:red").unwrap().size(), Size::new(1, 1));
        assert!(request(&mut sprites, 8, &mut None));
        pool.wait();
    }

    #[test]
    fn malformed_plugin_images_are_rejected_before_atlas_allocation() {
        let bitmap =
            |width, pixel_ratio| SpriteBitmap { width, height: 1, pixel_ratio, sdf: false, pixels: vec![0; 4] };
        assert!(validate("x".into(), bitmap(u32::MAX, 1.0)).is_err());
        assert!(validate("x".into(), bitmap(2, 1.0)).is_err());
        assert!(validate("x".into(), bitmap(1, f32::NAN)).is_err());
    }
}
