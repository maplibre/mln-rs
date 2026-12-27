// The style's images, on the render thread, owned by the orchestrator. Tiles
// don't register with it: a tile waiting for images asks it to `resolve`
// them again after it changes (`revision`). An image missing once the sprite
// loaded is asked for with `styleimagemissing`, and resolves as missing in
// the next update, once the app has had its frame to add it.

use std::sync::Arc;

use mln_style::collections::{VecMap, VecSet};
use mln_style::hash::{HashMap, HashSet};
use mln_style::image::StyleImage;
use mln_style::sprite::Sprite;

use crate::log_target;
use crate::render::events::RendererEvent;

/// How many bytes of the images an app adds for
/// [`RendererEvent::StyleImageMissing`] the store holds before it asks for
/// unused ones to go. An average sprite image is about 2 kB at pixel ratio
/// 1, and 8 kB at 2.
pub(crate) const DEFAULT_ON_DEMAND_IMAGES_CACHE_SIZE: usize = 100 * 8192;

/// What a layout uses an image as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, mln_wire::Wire)]
pub enum ImageType {
    Icon,
    Pattern,
}

/// Images by id.
///
/// A `VecMap` rather than a `HashMap`:
/// `DynamicTextureAtlas::upload_icons_and_patterns` reserves atlas space in
/// iteration order, and a `HashMap`'s order changes from process to process,
/// which would move icons in the atlas and change rendered pixels between runs.
pub(crate) type ImageMap = VecMap<String, Arc<StyleImage>>;

/// The images that a layout uses, by id.
pub(crate) type ImageDependencies = HashMap<String, ImageType>;

/// The maximum requested physical scale bucket (`1`, `2`, `4`, or `8`) per
/// image id in a tile's layout, used to demand-scale multi-color SVG icons.
pub(crate) type ImageScales = HashMap<String, u8>;

/// One wait for images, across the resolves it takes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ImageWait {
    /// The update in which the wait found images missing and asked for them.
    asked: Option<u64>,
    /// The update in which the wait asked for a higher SVG scale bucket.
    asked_scale: Option<u64>,
}

/// What a tile's image dependencies resolved to. A requested image absent
/// from both is missing.
pub(crate) struct ResolvedImages {
    pub(crate) icons: ImageMap,
    pub(crate) patterns: ImageMap,
}

pub struct ImageStore {
    /// Whether the sprite loaded: before, a missing image may still come
    /// with it.
    loaded: bool,
    images: ImageMap,
    pub(crate) frames: Arc<crate::image::ImageFrames>,
    /// The keys of `images`.
    available_images: Arc<VecSet<String>>,
    /// The images asked for with `styleimagemissing`, which the app may add
    /// and the store asks it to remove once no tile uses them.
    requested: VecSet<String>,
    /// The bytes of the requested images the app added.
    requested_images_cache_size: usize,
    /// The update each image was last asked for in.
    asked: VecMap<String, u64>,
    /// Experimental SVG sprites in the active style, used to recognize which
    /// image ids support demand-scaled SVG rasterization.
    svg_sprites: Vec<Sprite>,
    /// Highest physical scale bucket already requested for each SVG icon id.
    asked_scales: HashMap<String, u8>,
    /// The orchestrator's updates, counted.
    update: u64,
    /// Whether this update asked for an image.
    asked_this_update: bool,
    revision: u64,
    /// Monotonic version incremented only when images are added, updated,
    /// removed, or cleared (used by plugins to detect CPU image changes).
    images_version: u64,
    /// What the store reported since the last `take_events`: the images it
    /// asked the app for and the ones it asks the app to remove.
    events: Vec<RendererEvent>,
}

impl Default for ImageStore {
    fn default() -> Self {
        ImageStore {
            loaded: false,
            images: ImageMap::new(),
            frames: Arc::default(),
            available_images: Arc::default(),
            requested: VecSet::new(),
            requested_images_cache_size: 0,
            asked: VecMap::new(),
            svg_sprites: Vec::new(),
            asked_scales: HashMap::default(),
            update: 0,
            asked_this_update: false,
            revision: 0,
            images_version: 0,
            events: Vec::new(),
        }
    }
}

impl ImageStore {
    /// What the store reported since the last call, oldest first.
    pub(crate) fn take_events(&mut self) -> Vec<RendererEvent> {
        std::mem::take(&mut self.events)
    }

    /// Changes whenever a resolve that waited could now give another answer.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes whenever a style image is added, updated, removed, or cleared.
    #[must_use]
    pub fn images_version(&self) -> u64 {
        self.images_version
    }

    /// Starts an update: the images asked for in the last one now resolve as
    /// missing if the app didn't add them.
    pub(crate) fn begin_update(&mut self) {
        self.update += 1;
        if std::mem::take(&mut self.asked_this_update) {
            self.revision += 1;
        }
    }

    pub(crate) fn set_frames(&mut self, frames: &Arc<crate::image::ImageFrames>) {
        self.frames = Arc::clone(frames);
    }

    pub(crate) fn clear_frames(&mut self) {
        self.frames = Arc::default();
    }

    pub(crate) fn set_loaded(&mut self, loaded: bool) {
        if self.loaded != loaded {
            self.loaded = loaded;
            self.revision += 1;
        }
    }

    /// Updates the active style's SVG sprite definitions so the store knows
    /// which icons can be demand-scaled on the map thread.
    pub(crate) fn set_sprites(&mut self, sprites: &[Sprite]) {
        let svg_sprites: Vec<Sprite> = sprites.iter().filter(|sprite| sprite.is_svg()).cloned().collect();
        if self.svg_sprites != svg_sprites {
            self.svg_sprites = svg_sprites;
            self.asked_scales.clear();
            self.revision += 1;
        }
    }

    fn is_svg_icon_id(&self, id: &str) -> bool {
        if self.svg_sprites.is_empty() {
            return false;
        }
        // Check prefixed sprites first, then fall back to a default SVG sprite.
        for sprite in &self.svg_sprites {
            if sprite.id != "default" && sprite.local_name(id).is_some() {
                return true;
            }
        }
        self.svg_sprites.iter().any(|sprite| sprite.id == "default")
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub(crate) fn dump_debug_logs(&self) {
        tracing::info!(target: log_target::GENERAL, "Images: loaded {}", self.is_loaded());
    }

    #[must_use]
    pub fn image(&self, id: &str) -> Option<&Arc<StyleImage>> {
        self.images.get(id)
    }

    pub(crate) fn available_images(&self) -> &Arc<VecSet<String>> {
        &self.available_images
    }

    pub(crate) fn add_image(&mut self, image: Arc<StyleImage>) {
        debug_assert!(!self.images.contains_key(&image.id));
        if self.requested.contains(&image.id) {
            self.requested_images_cache_size += image.pixels().map_or(0, mln_style::bitmap::PremultipliedImage::bytes);
        }
        Arc::make_mut(&mut self.available_images).insert(image.id.clone());
        self.images.entry(image.id.clone()).or_insert(image);
        self.revision += 1;
        self.images_version += 1;
    }

    /// Replaces an image; true when the tiles that use it need a relayout:
    /// the update changed something a layout keeps of the image besides its
    /// pixels. Otherwise the atlas patches its bins.
    pub(crate) fn update_image(&mut self, image: Arc<StyleImage>) -> bool {
        let Some(old_image) = self.images.get(&image.id) else {
            debug_assert!(false);
            return false;
        };
        let size_changed = old_image.size() != image.size();
        let layout_changed = size_changed
            || old_image.sdf != image.sdf
            || old_image.pixel_ratio != image.pixel_ratio
            || old_image.stretch_x != image.stretch_x
            || old_image.stretch_y != image.stretch_y
            || old_image.content != image.content
            || old_image.text_fit_width != image.text_fit_width
            || old_image.text_fit_height != image.text_fit_height;
        if self.requested.contains(&image.id) {
            let old_bytes = old_image.pixels().map_or(0, mln_style::bitmap::PremultipliedImage::bytes);
            let new_bytes = image.pixels().map_or(0, mln_style::bitmap::PremultipliedImage::bytes);
            self.requested_images_cache_size = self.requested_images_cache_size - old_bytes + new_bytes;
        }
        self.images.insert(image.id.clone(), image);
        self.revision += 1;
        self.images_version += 1;
        layout_changed
    }

    pub(crate) fn remove_image(&mut self, id: &str) {
        let Some(image) = self.images.remove(id) else {
            debug_assert!(false);
            return;
        };
        if self.requested.remove(id) {
            self.requested_images_cache_size -= image.pixels().map_or(0, mln_style::bitmap::PremultipliedImage::bytes);
        }
        Arc::make_mut(&mut self.available_images).remove(id);
        self.revision += 1;
        self.images_version += 1;
    }

    /// The images of `wants`, once each is there or known missing. Until
    /// then `None`: before the sprite loads, a missing image may still come
    /// with it; after, the store asks for it and waits an update for the app
    /// to add it.
    #[cfg(test)]
    pub(crate) fn resolve(&mut self, wants: &ImageDependencies, wait: &mut ImageWait) -> Option<ResolvedImages> {
        self.resolve_with_scales(wants, &ImageScales::default(), wait)
    }

    /// Requests higher raster scale buckets for any non-SDF SVG icons in
    /// `scales` whose current raster is coarser than requested.
    ///
    /// Used when a relayout completes immediately with a cached atlas answer
    /// (for example after a dynamic `icon-size` change) without pausing in
    /// [`Self::resolve_with_scales`].
    pub(crate) fn note_scales(&mut self, scales: &ImageScales) {
        if !self.loaded || scales.is_empty() || self.svg_sprites.is_empty() {
            return;
        }
        let mut upgrades: Vec<(&String, u8)> = scales
            .iter()
            .filter_map(|(id, &needed)| {
                if needed <= 1 || !self.is_svg_icon_id(id) {
                    return None;
                }
                let image = self.images.get(id)?;
                if image.sdf || f32::from(needed) <= image.pixel_ratio + 0.25 {
                    return None;
                }
                Some((id, needed))
            })
            .collect();
        upgrades.sort_unstable_by(|a, b| a.0.cmp(b.0));
        for (id, scale) in upgrades {
            let asked = self.asked_scales.entry(id.clone()).or_insert(0);
            if scale > *asked {
                *asked = scale;
                self.events.push(RendererEvent::StyleImageScale { id: id.clone(), scale });
            }
        }
    }

    /// Like [`Self::resolve`], also checking `scales` for multi-color SVG
    /// icons that need a higher physical raster scale bucket.
    pub(crate) fn resolve_with_scales(
        &mut self,
        wants: &ImageDependencies,
        scales: &ImageScales,
        wait: &mut ImageWait,
    ) -> Option<ResolvedImages> {
        let mut missing: Vec<&String> = wants.keys().filter(|id| !self.images.contains_key(*id)).collect();
        if !missing.is_empty() {
            if !self.loaded {
                return None;
            }
            match wait.asked {
                // The app had its update to add them.
                Some(asked) if asked < self.update => {}
                Some(_) => return None,
                None => {
                    missing.sort_unstable();
                    for id in missing {
                        if let Some(&scale) = scales.get(id)
                            && scale > 1
                            && self.is_svg_icon_id(id)
                        {
                            let asked = self.asked_scales.entry(id.clone()).or_insert(0);
                            if scale > *asked {
                                *asked = scale;
                                self.events.push(RendererEvent::StyleImageScale { id: id.clone(), scale });
                            }
                        }
                        self.requested.insert(id.clone());
                        // Once per update, however many tiles miss it.
                        if self.asked.insert(id.clone(), self.update) != Some(self.update) {
                            self.events.push(RendererEvent::StyleImageMissing(id.clone()));
                        }
                    }
                    wait.asked = Some(self.update);
                    self.asked_this_update = true;
                    return None;
                }
            }
        }

        // Check whether any resolved non-SDF SVG icon needs a higher scale
        // bucket than its current raster.
        if !scales.is_empty() && !self.svg_sprites.is_empty() {
            let mut upgrades: Vec<(&String, u8)> = wants
                .keys()
                .filter_map(|id| {
                    let &needed = scales.get(id)?;
                    if needed <= 1 || !self.is_svg_icon_id(id) {
                        return None;
                    }
                    let image = self.images.get(id)?;
                    if image.sdf || f32::from(needed) <= image.pixel_ratio + 0.25 {
                        return None;
                    }
                    Some((id, needed))
                })
                .collect();

            if !upgrades.is_empty() {
                if !self.loaded {
                    return None;
                }
                upgrades.sort_unstable_by(|a, b| a.0.cmp(b.0));
                let mut newly_asked = false;
                for (id, scale) in upgrades {
                    let asked = self.asked_scales.entry(id.clone()).or_insert(0);
                    if scale > *asked {
                        *asked = scale;
                        self.events.push(RendererEvent::StyleImageScale { id: id.clone(), scale });
                        newly_asked = true;
                    }
                }
                if newly_asked {
                    wait.asked_scale = Some(self.update);
                    self.asked_this_update = true;
                    return None;
                }
                if wait.asked_scale == Some(self.update) {
                    return None;
                }
            }
        }

        let mut resolved = ResolvedImages { icons: ImageMap::new(), patterns: ImageMap::new() };
        for (id, kind) in wants {
            if let Some(image) = self.images.get(id) {
                let images = match kind {
                    ImageType::Icon => &mut resolved.icons,
                    ImageType::Pattern => &mut resolved.patterns,
                };
                images.insert(id.clone(), Arc::clone(image));
            }
        }
        Some(resolved)
    }

    /// Asks the app to remove the requested images that it added and that
    /// no tile uses: none of `used`.
    pub(crate) fn reduce_memory_use(&mut self, used: &HashSet<String>) {
        let unused: Vec<String> =
            self.requested.iter().filter(|id| self.images.contains_key(*id) && !used.contains(*id)).cloned().collect();
        if !unused.is_empty() {
            self.events.push(RendererEvent::UnusedStyleImages(unused));
        }
    }

    /// Whether the requested images the app added take more than
    /// `DEFAULT_ON_DEMAND_IMAGES_CACHE_SIZE` bytes, so that
    /// `reduce_memory_use` should run.
    pub(crate) fn exceeds_cache_size_limit(&self) -> bool {
        self.requested_images_cache_size > DEFAULT_ON_DEMAND_IMAGES_CACHE_SIZE
    }

    pub(crate) fn clear(&mut self) {
        self.images.clear();
        self.frames = Arc::default();
        self.available_images = Arc::default();
        self.requested.clear();
        self.requested_images_cache_size = 0;
        self.asked.clear();
        self.svg_sprites.clear();
        self.asked_scales.clear();
        self.loaded = false;
        self.revision += 1;
        self.images_version += 1;
    }
}

#[cfg(test)]
#[path = "image_store_test.rs"]
mod tests;
