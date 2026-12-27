//! The map's style loader: it fetches a style document, the sprites the
//! document names and the descriptions of the style's sources, and parses
//! the style document, the sprites and the descriptions that need it, and
//! decodes image sources' images, on the thread pool.
//!
//! Requests and jobs answer into one inbox of [`Reply`]s, from whichever
//! thread sends the response or finishes the job. The map drains it in
//! `process_events` and hands each reply to [`StyleLoader::on_reply`], which
//! returns what the map does as [`LoadEvent`]s. Each reply carries the number
//! of its load or request, so one that arrives after a later load or request
//! replaced its own is dropped.
//!
//! The loader watches each version of the style ([`StyleLoader::watch_sources`])
//! and loads the description of each source whose instance or
//! [`load`](mln_style::source::SourceData::load) it hasn't seen, or, for a
//! type whose description is in the style's world square, whose world it
//! hasn't seen, as the source's type in the map's registry says
//! ([`SourceType::load`](crate::source::SourceType::load)). What a load finds goes back into the style as an
//! [`Edit::SetSourceDescription`].

use std::sync::Arc;

use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::hash::{HashMap, HashSet};
use mln_style::source::ErasedDescription;
use mln_style::sprite::{Sprite, SvgAssetSource};
use mln_style::{Edit, Source, SourceInstance, Style, StyleLoadError, StyleRegistry, image};

use crate::exec::event_queue::{EventQueue, Waker};
use crate::exec::pool::{Pool, TaskGroup};
use crate::image::decoder;
use crate::image::sprite::load_sprite;
use crate::image::svg::{SDF_SVG_SCALE, SvgIconMetadata, decode_svg_data_url, rasterize_svg_icon, svg_scale_bucket};
use crate::log_target;
use crate::registry::Registry;
use crate::source::erased::{DescribeImageJob, DescribeJob, ErasedSourceType};
use crate::source::{Described, Fetch, Load, Respond};
use crate::storage::{Data, FileSource, FileSourceExt, Request, Resource, ResourceError, Response, ResponseBody};
use crate::text::glyph::{FontFaces, style_font_faces};

/// What a request or a job of the loader answers.
pub(crate) enum Reply {
    /// A response to the style document's request.
    Style { load: u64, response: Response },
    /// A style document parsed on the pool, for the `parsing`th response to
    /// the load, or why it didn't.
    StyleParsed { load: u64, parsing: u64, result: Result<Arc<Style>, Error> },
    /// A response to a sprite's index or image request.
    Sprite { id: String, load: u64, part: SpritePart, response: Response },
    /// A sprite parsed, or why it didn't.
    SpriteParsed { id: String, load: u64, result: Result<Vec<Arc<image::StyleImage>>, Error> },
    /// A response to an SVG icon asset fetch (eager or lazy `{name}` template).
    SvgAssetFetched {
        sprite_id: String,
        icon_id: String,
        style_load: u64,
        sprite_load: u64,
        meta: SvgIconMetadata,
        scale_bucket: u8,
        eager: bool,
        response: Response,
    },
    /// An SVG icon finished rasterizing (or failed).
    SvgAssetRasterized {
        sprite_id: String,
        icon_id: String,
        style_load: u64,
        sprite_load: u64,
        scale_bucket: u8,
        eager: bool,
        result: Result<Arc<image::StyleImage>, Error>,
    },
    /// A response to a source's description request, the `fetch`th
    /// request of the loader.
    Source { load: SourceLoadId, fetch: u64, response: Response },
    /// What a source's fetched description data describes, for the
    /// `describing`th response to the load.
    SourceDescribed { load: SourceLoadId, describing: u64, result: Described<ErasedDescription> },
}

/// A load of a source's description: the source's id and instance, and the
/// [`load`](mln_style::source::SourceData::load) of its data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceLoadId {
    pub(crate) id: Arc<str>,
    pub(crate) instance: SourceInstance,
    pub(crate) load: u64,
    /// The style's world square that the description is in, for a type
    /// whose description depends on it
    /// ([`SourceType::DESCRIBES_IN_WORLD`](crate::source::SourceType::DESCRIBES_IN_WORLD)):
    /// a description in another world is another load.
    pub(crate) world: Option<WorldMapping>,
}

/// Which of a sprite's two resources a response is for.
#[derive(Clone, Copy)]
pub(crate) enum SpritePart {
    Json,
    Image,
}

/// What the map does about a load, in the order the loader returns them.
pub(crate) enum LoadEvent {
    /// A load began.
    Loading,
    /// A style document parsed, which replaces the style, with the faces
    /// the map draws its text with.
    Parsed(Arc<Style>, Option<Arc<FontFaces>>),
    /// The style and its sprite requests are in place.
    Loaded,
    /// The style document failed to load or parse.
    Failed(StyleLoadError),
    /// A resource failed to load, which fails a pending still image.
    ResourceError(Error),
    SpriteRequested(Option<Sprite>),
    /// A sprite's images, for the style.
    SpriteImages(Option<Sprite>, Vec<Arc<image::StyleImage>>),
    SpriteFailed(Option<Sprite>, Error),
    /// One SVG icon rasterized on demand (lazy `{name}` fetch or scale upgrade).
    SvgImage(Arc<image::StyleImage>),
    /// One lazy `{name}` SVG icon failed to fetch or rasterize.
    SvgIconFailed(String, Error),
    /// What a load of a source's description found, for the style as an
    /// [`Edit::SetSourceDescription`]. An `Err` is already the loader's last
    /// error.
    SourceDescribed {
        load: SourceLoadId,
        result: Described<ErasedDescription>,
    },
}

/// Where the load of a style source's description stands.
struct SourceLoad {
    load: SourceLoadId,
    /// Held to keep the request running, as a file source that revalidates
    /// answers again; dropping it cancels it.
    request: Option<Request>,
    /// The number of the request, which its responses carry.
    fetch: u64,
    /// Counts the responses whose data went to be described, so that a
    /// description of older data doesn't replace a newer one's.
    describing: u64,
    /// Whether the description loaded, or the source has nothing to load.
    loaded: bool,
    /// The last response was an error (`error_streak`).
    failing: bool,
    /// Whether the fetch is an image, which the loader decodes before the
    /// source's type describes it.
    image: bool,
}

/// A sprite of the parsed style, and where its load stands.
struct SpriteLoad {
    /// `None` for a style without a sprite.
    sprite: Option<Sprite>,
    /// Which load this is, so a reply to an earlier load doesn't answer it.
    load: u64,
    json: Option<Data>,
    image: Option<Data>,
    /// Held to keep the requests running; dropping them cancels them.
    requests: Vec<Request>,
    /// Whether the sprite loaded or failed for good. A style without a
    /// sprite that has no file source never loads.
    loaded: bool,
    /// The last response to the JSON request, and to the image request, was
    /// an error (`error_streak`).
    failing: [bool; 2],
    /// For SVG sprites: number of eager `assets` still fetching/rasterizing.
    pending_svg_assets: usize,
    /// For SVG sprites: eager rasterized images collected before emitting
    /// `SpriteImages`.
    svg_images: Vec<Arc<image::StyleImage>>,
}

/// Cached raw SVG bytes and current raster scale for one icon, enabling
/// zero-refetch demand-scaled re-rasterization when drawn at larger sizes.
struct CachedSvgIcon {
    sprite_id: String,
    sprite_load: u64,
    bytes: Arc<Vec<u8>>,
    meta: SvgIconMetadata,
    scale_bucket: u8,
    in_flight_scale: u8,
}

/// Loads a map's style document, its sprites and its sources' descriptions
/// (see the module docs).
///
/// "Loaded" has two meanings here. The document is loaded from the time a
/// document parses until the next URL load begins: the map refuses edits of
/// the loaded document meanwhile, since the parse that ends the load
/// replaces the whole style. The sprites are loaded once each sprite of the
/// parsed document loaded or failed for good, and a source once its
/// description loaded or it has none to load; together they make the style
/// loaded for a still image. A source whose load failed isn't loaded.
pub(crate) struct StyleLoader {
    file_source: Option<Arc<dyn FileSource>>,
    jobs: TaskGroup,
    replies: EventQueue<Reply>,
    /// The URL of the style document, or `None` for a style loaded from
    /// JSON.
    url: Option<String>,
    request: Option<Request>,
    /// Counts the loads, style documents and sprites alike, and the source
    /// description requests.
    loads: u64,
    /// The load that the document request answers.
    style_load: u64,
    /// Counts the responses to the document request whose data went to parse,
    /// so that an older parse finishing late doesn't replace a newer one.
    style_parsing: u64,
    /// Whether a response to the document request brought a style, which a
    /// later response without content or not modified confirms.
    delivered: bool,
    /// The document request's last response was an error (`error_streak`).
    failing: bool,
    /// The parsed document's sprites.
    sprite_list: Vec<Sprite>,
    sprites: Vec<SpriteLoad>,
    /// Cached raw SVG icons keyed by full style image id.
    svg_cache: HashMap<String, CachedSvgIcon>,
    /// Lazy `{name}` SVG icon ids currently being fetched/rasterized.
    svg_in_flight: HashSet<String>,
    /// Lazy `{name}` SVG icon ids whose fetch or rasterization failed for this
    /// style load.
    svg_failed: HashSet<String>,
    /// Requested physical scale buckets per SVG icon id (also remembers scales
    /// requested before an icon finishes loading).
    svg_requested_scales: HashMap<String, u8>,
    /// Active requests for lazy `{name}` SVG fetches (dropped on style reload).
    svg_requests: HashMap<String, Request>,
    /// Count of in-flight lazy `{name}` SVG fetches and scale upgrades.
    pending_svg_jobs: usize,
    pixel_ratio: f32,
    fallback_font_faces: Option<Arc<FontFaces>>,
    /// The last error of the style's document, a sprite or a source, which
    /// fails still images.
    last_error: Option<Error>,
    /// A style document parsed, and no URL load began since.
    document_loaded: bool,
    /// The loads of the style's sources' descriptions, by source id.
    sources: HashMap<Arc<str>, SourceLoad>,
    /// An edit changed the style since its document parsed, so a later
    /// answer to the document's request doesn't replace it.
    edited: bool,
}

impl StyleLoader {
    /// A loader that requests from `file_source` and parses style documents
    /// and sprites and describes sources in a group of its own on `pool`, for
    /// `pixel_ratio`.
    pub(crate) fn new(file_source: Option<Arc<dyn FileSource>>, pool: &Pool, pixel_ratio: f32) -> Self {
        StyleLoader {
            file_source,
            jobs: TaskGroup::new(pool),
            replies: EventQueue::new(),
            url: None,
            request: None,
            loads: 0,
            style_load: 0,
            style_parsing: 0,
            delivered: false,
            failing: false,
            sprite_list: Vec::new(),
            sprites: Vec::new(),
            svg_cache: HashMap::default(),
            svg_in_flight: HashSet::default(),
            svg_failed: HashSet::default(),
            svg_requested_scales: HashMap::default(),
            svg_requests: HashMap::default(),
            pending_svg_jobs: 0,
            pixel_ratio,
            fallback_font_faces: None,
            last_error: None,
            document_loaded: false,
            sources: HashMap::default(),
            edited: false,
        }
    }

    fn next_load(&mut self) -> u64 {
        self.loads += 1;
        self.loads
    }

    /// Takes the replies that arrived since the last call, oldest first.
    pub(crate) fn take_replies(&self) -> Vec<Reply> {
        self.replies.take()
    }

    pub(crate) fn has_replies(&self) -> bool {
        !self.replies.is_empty()
    }

    /// Sets the waker that runs, on any thread, when a reply arrives.
    pub(crate) fn set_waker(&self, waker: Option<Waker>) {
        self.replies.set_waker(waker);
    }

    /// Loads the style document `json`, parsed against `registry`, and
    /// cancels a URL load.
    pub(crate) fn load_json(&mut self, registry: &Arc<StyleRegistry>, json: &str) -> Vec<LoadEvent> {
        let mut events = vec![LoadEvent::Loading];
        self.request = None;
        self.style_load = self.next_load();
        self.url = None;
        let result = Style::from_json(registry, json).map(Arc::new);
        self.apply_parsed(result, &mut events);
        events
    }

    /// Fetches the style document at `url`, which replaces the style when
    /// it arrives. The style stays meanwhile, but its document isn't loaded.
    pub(crate) fn load_url(&mut self, url: &str) -> Vec<LoadEvent> {
        let Some(file_source) = self.file_source.clone() else {
            return vec![LoadEvent::Failed(StyleLoadError::Load(
                "Unable to find resource provider for style url.".to_owned(),
            ))];
        };

        self.last_error = None;
        self.document_loaded = false;
        self.url = Some(url.to_owned());

        self.delivered = false;
        self.failing = false;
        let load = self.next_load();
        self.style_load = load;
        let replies = self.replies.clone();
        self.request = Some(
            file_source.request(&Resource::style(url), move |response| replies.push(Reply::Style { load, response })),
        );
        vec![LoadEvent::Loading]
    }

    /// Handles a reply from the inbox for the map whose style is `style`,
    /// parsing a style document against its registry, and whose sources
    /// load through `registry`.
    pub(crate) fn on_reply(&mut self, registry: &Registry, style: &Style, reply: Reply) -> Vec<LoadEvent> {
        let mut events = Vec::new();
        match reply {
            Reply::Style { load, response } => {
                self.on_document_response(style.registry(), load, &response, &mut events);
            }
            Reply::StyleParsed { load, parsing, result } => {
                if load != self.style_load || parsing != self.style_parsing || (self.edited && self.document_loaded) {
                    return events;
                }
                self.apply_parsed(result, &mut events);
            }
            Reply::Sprite { id, load, part, response } => {
                self.on_sprite_response(&id, load, part, response, &mut events);
            }
            Reply::SpriteParsed { id, load, result } => {
                let Some(entry) = self.sprite_load(&id, load) else { return events };
                let sprite = entry.sprite.clone();
                match result {
                    Ok(images) => {
                        entry.loaded = true;
                        events.push(LoadEvent::SpriteImages(sprite, images));
                    }
                    Err(error) => self.sprite_failed(sprite, error, &mut events),
                }
            }
            Reply::SvgAssetFetched {
                sprite_id,
                icon_id,
                style_load,
                sprite_load,
                meta,
                scale_bucket,
                eager,
                response,
            } => {
                self.on_svg_fetched(
                    sprite_id,
                    icon_id,
                    style_load,
                    sprite_load,
                    meta,
                    scale_bucket,
                    eager,
                    response,
                    &mut events,
                );
            }
            Reply::SvgAssetRasterized { sprite_id, icon_id, style_load, sprite_load, scale_bucket, eager, result } => {
                self.on_svg_rasterized(
                    &sprite_id,
                    icon_id,
                    style_load,
                    sprite_load,
                    scale_bucket,
                    eager,
                    result,
                    &mut events,
                );
            }
            Reply::Source { load, fetch, response } => {
                self.on_source_response(registry, style, load, fetch, response, &mut events);
            }
            Reply::SourceDescribed { load, describing, result } => {
                let Some(entry) = self.sources.get_mut(&load.id).filter(|entry| entry.load == load) else {
                    return events;
                };
                if entry.describing != describing {
                    return events;
                }
                match &result {
                    Ok(_) => entry.loaded = true,
                    Err(error) => self.last_error = Some(error.clone()),
                }
                events.push(LoadEvent::SourceDescribed { load, result });
            }
        }
        events
    }

    /// Loads the description of each source of `style` whose load the
    /// loader hasn't seen, through its type in `registry`, and forgets the
    /// loads of the sources `style` lacks. Returns the edits that give
    /// sources the descriptions their types know without a fetch, for the
    /// map to make before it publishes `style`.
    pub(crate) fn watch_sources(&mut self, registry: &Registry, style: &Style) -> Vec<Edit> {
        let sources = style.sources();
        self.sources.retain(|id, entry| sources.get(id).is_some_and(|source| source.instance() == entry.load.instance));
        let world = style.world();
        let mut edits = Vec::new();
        for source in sources.iter() {
            let source_type = registry.source_type(source.info().name());
            let load = SourceLoadId {
                id: Arc::from(source.id()),
                instance: source.instance(),
                load: source.data().load(),
                world: source_type.filter(|source_type| source_type.describes_in_world()).map(|_| world.clone()),
            };
            if self.sources.get(&load.id).is_some_and(|entry| entry.load == load) {
                continue;
            }
            let mut entry = SourceLoad {
                load: load.clone(),
                request: None,
                fetch: 0,
                describing: 0,
                loaded: true,
                failing: false,
                image: false,
            };
            match source_type.map_or(Load::Done, |source_type| source_type.plan_load(source)) {
                Load::Done => {}
                Load::Ready(description) => edits.push(Edit::SetSourceDescription {
                    id: source.id().to_owned(),
                    instance: load.instance,
                    load: load.load,
                    description: Some(description),
                }),
                Load::Describe => {
                    if let Some(source_type) = source_type {
                        entry.loaded = false;
                        entry.describing = 1;
                        self.describe(&**source_type, source, &world, load.clone(), 1, None);
                    }
                }
                Load::Fetch(target) => {
                    entry.loaded = false;
                    entry.image = matches!(target, Fetch::Image(_));
                    let resource = match &target {
                        Fetch::Source(url) => Resource::source(url),
                        Fetch::Image(url) => Resource::image(url),
                    };
                    if let Some(file_source) = self.file_source.clone() {
                        let replies = self.replies.clone();
                        let reply_load = load.clone();
                        let fetch = self.next_load();
                        entry.fetch = fetch;
                        entry.request = Some(file_source.request(&resource, move |response| {
                            replies.push(Reply::Source { load: reply_load.clone(), fetch, response });
                        }));
                    }
                }
            }
            self.sources.insert(Arc::clone(&load.id), entry);
        }
        edits
    }

    /// Describes the data of a response to the description request of
    /// `style`'s source, on the thread pool if the source's type asks for
    /// it. A failed response fails the load at once.
    fn on_source_response(
        &mut self,
        registry: &Registry,
        style: &Style,
        load: SourceLoadId,
        fetch: u64,
        res: Response,
        events: &mut Vec<LoadEvent>,
    ) {
        let Some(entry) = self.sources.get_mut(&load.id).filter(|entry| entry.load == load && entry.fetch == fetch)
        else {
            return;
        };
        let Some(source) = style.source(&load.id).filter(|source| source.instance() == load.instance) else {
            return;
        };
        if let Err(error) = error_streak(&mut entry.failing, &res) {
            if let Some(error) = error {
                let error = Error::failed(error.message.clone());
                self.last_error = Some(error.clone());
                events.push(LoadEvent::SourceDescribed { load, result: Err(error) });
            }
            return;
        }
        if res.is_not_modified() {
            return;
        }
        let Some(source_type) = registry.source_type(source.info().name()) else { return };
        let data = match res.body {
            ResponseBody::Data(data) => Some(data),
            ResponseBody::NoContent | ResponseBody::AbsentTile | ResponseBody::NotModified | ResponseBody::Error(_) => {
                None
            }
        };
        entry.describing += 1;
        let describing = entry.describing;
        if entry.image {
            let replies = self.replies.clone();
            let respond: Respond<_> =
                Box::new(move |result| replies.push(Reply::SourceDescribed { load, describing, result }));
            let describe = source_type.describe_image_job(source);
            self.jobs.spawn(move || describe_image(data, describe, respond));
            return;
        }
        self.describe(&**source_type, source, &style.world(), load, describing, data);
    }

    /// Describes `data`, the `describing`th data of `source`'s load `load`,
    /// in the style's world square `world`, through its type: on the thread
    /// pool if the type asks for it.
    fn describe(
        &self,
        source_type: &dyn ErasedSourceType,
        source: &Source,
        world: &WorldMapping,
        load: SourceLoadId,
        describing: u64,
        data: Option<Data>,
    ) {
        let replies = self.replies.clone();
        let respond: Respond<_> =
            Box::new(move |result| replies.push(Reply::SourceDescribed { load, describing, result }));
        let job: DescribeJob = source_type.describe_job(source, world, data);
        if source_type.describes_in_background() {
            self.jobs.spawn(move || job(respond));
        } else {
            job(respond);
        }
    }

    fn on_document_response(
        &mut self,
        registry: &Arc<StyleRegistry>,
        load: u64,
        res: &Response,
        events: &mut Vec<LoadEvent>,
    ) {
        // A later answer doesn't replace a loaded style that an edit changed.
        if load != self.style_load || (self.edited && self.document_loaded) {
            return;
        }
        // An error fails the load only if no earlier response brought a
        // style.
        if let Err(error) = error_streak(&mut self.failing, res) {
            if let Some(error) = error {
                let message = format!("loading style failed: {}", error.message);
                tracing::error!(target: log_target::SETUP, error = %error.message, "Loading the style failed");
                let error = Error::failed(error.message.clone());
                if !self.delivered {
                    self.last_error = Some(error.clone());
                    events.push(LoadEvent::Failed(StyleLoadError::Load(message)));
                }
                events.push(LoadEvent::ResourceError(error));
            }
            return;
        }
        // A response without content or not modified confirms the style an
        // earlier response brought. Without one, the load has no style, so
        // it fails.
        match &res.body {
            ResponseBody::NoContent | ResponseBody::NotModified | ResponseBody::AbsentTile => {
                if !self.delivered {
                    let error = if res.is_not_modified() {
                        "the style request returned not modified, but no earlier response delivered the style"
                    } else {
                        "the style request returned no content"
                    };
                    let message = format!("loading style failed: {error}");
                    tracing::error!(target: log_target::SETUP, error, "Loading the style failed");
                    let error = Error::failed(error);
                    self.last_error = Some(error.clone());
                    events.push(LoadEvent::Failed(StyleLoadError::Load(message)));
                    events.push(LoadEvent::ResourceError(error));
                }
            }
            ResponseBody::Data(data) => {
                self.delivered = true;
                self.style_parsing += 1;
                let parsing = self.style_parsing;
                let data = Arc::clone(data);
                let registry = Arc::clone(registry);
                let replies = self.replies.clone();
                self.jobs.spawn(move || {
                    let json = String::from_utf8_lossy(&data);
                    let result = Style::from_json(&registry, &json).map(Arc::new);
                    replies.push(Reply::StyleParsed { load, parsing, result });
                });
            }
            ResponseBody::Error(_) => {}
        }
    }

    /// Applies the result of parsing a style document and requests its sprites.
    fn apply_parsed(&mut self, result: Result<Arc<Style>, Error>, events: &mut Vec<LoadEvent>) {
        let parsed = match result {
            Ok(parsed) => parsed,
            Err(error) => {
                let message = format!("Failed to parse style: {error}");
                tracing::error!(target: log_target::PARSE_STYLE, error = %error, "Failed to parse the style");
                // A document that fails to parse leaves a loaded style as it
                // is, its error with it.
                if !self.document_loaded {
                    self.last_error = Some(error.clone());
                }
                events.push(LoadEvent::Failed(StyleLoadError::Parse(message)));
                events.push(LoadEvent::ResourceError(error));
                return;
            }
        };
        // The document's sprites and sources load anew, so an error of the
        // load so far, as of a request that failed before its retry brought
        // this document, is past.
        self.last_error = None;
        self.document_loaded = true;
        self.edited = false;
        self.sprites.clear();
        self.svg_cache.clear();
        self.svg_in_flight.clear();
        self.svg_failed.clear();
        self.svg_requested_scales.clear();
        self.svg_requests.clear();
        self.pending_svg_jobs = 0;
        self.sprite_list = parsed.sprites().to_vec();
        let mut sprite_events = Vec::new();
        let all_self_contained_svg = !self.sprite_list.is_empty()
            && self.sprite_list.iter().all(|sprite| {
                sprite.svg.as_ref().is_some_and(|svg| {
                    svg.assets.values().all(|asset| match &asset.source {
                        SvgAssetSource::Inline(_) => true,
                        SvgAssetSource::Url(url) => decode_svg_data_url(url).is_some(),
                    })
                })
            });
        if self.file_source.is_none() && !all_self_contained_svg {
            self.sprites.push(SpriteLoad::new(None, 0));
            self.sprite_failed(
                None,
                Error::failed("Unable to find resource provider for sprite url."),
                &mut sprite_events,
            );
        } else if self.sprite_list.is_empty() {
            // A style without a sprite loads as one with an empty sprite.
            let mut entry = SpriteLoad::new(None, 0);
            entry.loaded = true;
            self.sprites.push(entry);
            sprite_events.push(LoadEvent::SpriteImages(None, Vec::new()));
        } else {
            for sprite in self.sprite_list.clone() {
                if sprite.is_svg() {
                    self.request_svg_sprite(sprite, &mut sprite_events);
                } else {
                    self.request_sprite(sprite, &mut sprite_events);
                }
            }
        }
        // The map publishes the parsed style once it knows where its sprites
        // stand.
        let font_faces =
            style_font_faces(parsed.font_faces().map(|faces| &**faces), self.fallback_font_faces.as_deref());
        events.push(LoadEvent::Parsed(parsed, font_faces));
        events.extend(sprite_events);
        events.push(LoadEvent::Loaded);
    }

    /// Requests `sprite`'s index and image, replacing an earlier load of it.
    fn request_sprite(&mut self, sprite: Sprite, events: &mut Vec<LoadEvent>) {
        let Some(file_source) = self.file_source.clone() else { return };
        events.push(LoadEvent::SpriteRequested(Some(sprite.clone())));

        let load = self.next_load();
        let request = |part: SpritePart, resource: Resource| {
            let replies = self.replies.clone();
            let id = sprite.id.clone();
            file_source.request(&resource, move |response| {
                replies.push(Reply::Sprite { id: id.clone(), load, part, response });
            })
        };
        let requests = vec![
            request(SpritePart::Json, Resource::sprite_json(&sprite.sprite_url, self.pixel_ratio)),
            request(SpritePart::Image, Resource::sprite_image(&sprite.sprite_url, self.pixel_ratio)),
        ];
        let mut entry = SpriteLoad::new(Some(sprite), load);
        entry.requests = requests;
        match self.sprites.iter_mut().find(|other| other.id() == entry.id()) {
            // The earlier load's requests are cancelled as they drop.
            Some(other) => *other = entry,
            None => self.sprites.push(entry),
        }
    }

    fn desired_svg_scale(&self, icon_id: &str, sdf: bool) -> u8 {
        if sdf {
            return SDF_SVG_SCALE;
        }
        let base = svg_scale_bucket(self.pixel_ratio);
        self.svg_requested_scales.get(icon_id).copied().unwrap_or(1).max(base)
    }

    /// Starts loading an experimental SVG sprite's declared `assets` (inline,
    /// `data:image/svg+xml`, or remote URLs). A pure `{name}` template sprite
    /// with no eager assets marks itself loaded at once and loads icons lazily
    /// as tiles request them.
    fn request_svg_sprite(&mut self, sprite: Sprite, events: &mut Vec<LoadEvent>) {
        let Some(svg) = sprite.svg.clone() else { return };
        events.push(LoadEvent::SpriteRequested(Some(sprite.clone())));

        let sprite_load = self.next_load();
        let style_load = self.style_load;
        let mut entry = SpriteLoad::new(Some(sprite.clone()), sprite_load);

        if svg.assets.is_empty() {
            entry.loaded = true;
            events.push(LoadEvent::SpriteImages(Some(sprite), Vec::new()));
            self.sprites.push(entry);
            return;
        }

        entry.pending_svg_assets = svg.assets.len();
        entry.svg_images = Vec::with_capacity(svg.assets.len());
        let mut requests = Vec::new();
        let mut immediate_jobs = Vec::new();
        let mut immediate_errors = Vec::new();

        for (local_name, asset) in &svg.assets {
            let icon_id = sprite.icon_id(local_name);
            let meta = SvgIconMetadata::from_asset(asset, svg.sdf);
            let scale_bucket = self.desired_svg_scale(&icon_id, meta.sdf);

            match &asset.source {
                SvgAssetSource::Inline(markup) => {
                    immediate_jobs.push((icon_id, Arc::new(markup.as_bytes().to_vec()), meta, scale_bucket));
                }
                SvgAssetSource::Url(url) => {
                    if let Some(decoded) = decode_svg_data_url(url) {
                        match decoded {
                            Ok(bytes) => immediate_jobs.push((icon_id, Arc::new(bytes), meta, scale_bucket)),
                            Err(err) => immediate_errors.push((icon_id, err)),
                        }
                    } else if let Some(file_source) = self.file_source.clone() {
                        let replies = self.replies.clone();
                        let sprite_id = sprite.id.clone();
                        let req_icon_id = icon_id;
                        let req_meta = meta;
                        let req = file_source.request(&Resource::image(url), move |response| {
                            replies.push(Reply::SvgAssetFetched {
                                sprite_id: sprite_id.clone(),
                                icon_id: req_icon_id.clone(),
                                style_load,
                                sprite_load,
                                meta: req_meta.clone(),
                                scale_bucket,
                                eager: true,
                                response,
                            });
                        });
                        requests.push(req);
                    } else {
                        immediate_errors
                            .push((icon_id, Error::failed("Unable to find resource provider for SVG sprite url.")));
                    }
                }
            }
        }

        entry.requests = requests;
        match self.sprites.iter_mut().find(|other| other.id() == entry.id()) {
            Some(other) => *other = entry,
            None => self.sprites.push(entry),
        }

        for (icon_id, bytes, meta, scale_bucket) in immediate_jobs {
            self.cache_and_rasterize_svg(
                sprite.id.clone(),
                icon_id,
                style_load,
                sprite_load,
                bytes,
                meta,
                scale_bucket,
                true,
            );
        }

        for (icon_id, error) in immediate_errors {
            self.on_svg_rasterized(&sprite.id, icon_id, style_load, sprite_load, 1, true, Err(error), events);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper threading reply fields to a background job")]
    fn cache_and_rasterize_svg(
        &mut self,
        sprite_id: String,
        icon_id: String,
        style_load: u64,
        sprite_load: u64,
        bytes: Arc<Vec<u8>>,
        meta: SvgIconMetadata,
        scale_bucket: u8,
        eager: bool,
    ) {
        self.svg_cache.insert(
            icon_id.clone(),
            CachedSvgIcon {
                sprite_id: sprite_id.clone(),
                sprite_load,
                bytes: Arc::clone(&bytes),
                meta: meta.clone(),
                scale_bucket: 0,
                in_flight_scale: scale_bucket,
            },
        );
        self.spawn_svg_rasterize(sprite_id, icon_id, style_load, sprite_load, bytes, meta, scale_bucket, eager);
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper threading reply fields to a background job")]
    fn spawn_svg_rasterize(
        &self,
        sprite_id: String,
        icon_id: String,
        style_load: u64,
        sprite_load: u64,
        bytes: Arc<Vec<u8>>,
        meta: SvgIconMetadata,
        scale_bucket: u8,
        eager: bool,
    ) {
        let replies = self.replies.clone();
        self.jobs.spawn(move || {
            let reply_icon_id = icon_id.clone();
            rasterize_svg_icon(
                icon_id,
                bytes.as_slice(),
                scale_bucket,
                meta,
                Box::new(move |result| {
                    replies.push(Reply::SvgAssetRasterized {
                        sprite_id,
                        icon_id: reply_icon_id,
                        style_load,
                        sprite_load,
                        scale_bucket,
                        eager,
                        result,
                    });
                }),
            );
        });
    }

    #[expect(clippy::too_many_arguments, reason = "reply handler unpacking SvgAssetFetched fields")]
    fn on_svg_fetched(
        &mut self,
        sprite_id: String,
        icon_id: String,
        style_load: u64,
        sprite_load: u64,
        meta: SvgIconMetadata,
        scale_bucket: u8,
        eager: bool,
        res: Response,
        events: &mut Vec<LoadEvent>,
    ) {
        if style_load != self.style_load {
            return;
        }
        if !eager {
            self.svg_requests.remove(&icon_id);
        }
        if let Some(err) = res.error_ref() {
            let error = Error::failed(err.message.clone());
            self.on_svg_rasterized(
                &sprite_id,
                icon_id,
                style_load,
                sprite_load,
                scale_bucket,
                eager,
                Err(error),
                events,
            );
            return;
        }
        if res.is_not_modified() {
            return;
        }
        let data = match res.body {
            ResponseBody::Data(data) => data,
            ResponseBody::NoContent | ResponseBody::AbsentTile | ResponseBody::NotModified | ResponseBody::Error(_) => {
                let error = Error::failed("SVG icon response had no content");
                self.on_svg_rasterized(
                    &sprite_id,
                    icon_id,
                    style_load,
                    sprite_load,
                    scale_bucket,
                    eager,
                    Err(error),
                    events,
                );
                return;
            }
        };
        let target_scale = self.desired_svg_scale(&icon_id, meta.sdf).max(scale_bucket);
        self.cache_and_rasterize_svg(sprite_id, icon_id, style_load, sprite_load, data, meta, target_scale, eager);
    }

    #[expect(clippy::too_many_arguments, reason = "reply handler unpacking SvgAssetRasterized fields")]
    fn on_svg_rasterized(
        &mut self,
        sprite_id: &str,
        icon_id: String,
        style_load: u64,
        sprite_load: u64,
        scale_bucket: u8,
        eager: bool,
        result: Result<Arc<image::StyleImage>, Error>,
        events: &mut Vec<LoadEvent>,
    ) {
        if style_load != self.style_load {
            return;
        }

        if eager {
            let Some(index) =
                self.sprites.iter().position(|entry| entry.id() == sprite_id && entry.load == sprite_load)
            else {
                return;
            };
            match result {
                Ok(img) => {
                    if let Some(cached) = self.svg_cache.get_mut(&icon_id) {
                        cached.scale_bucket = cached.scale_bucket.max(scale_bucket);
                        cached.in_flight_scale = cached.in_flight_scale.max(scale_bucket);
                    }
                    self.sprites[index].svg_images.push(img);
                }
                Err(error) => {
                    tracing::error!(target: log_target::SPRITE, icon_id = %icon_id, error = %error, "Failed to rasterize SVG asset");
                    self.last_error = Some(error.clone());
                    events.push(LoadEvent::ResourceError(error));
                }
            }
            let entry = &mut self.sprites[index];
            entry.pending_svg_assets = entry.pending_svg_assets.saturating_sub(1);
            if entry.pending_svg_assets == 0 {
                entry.loaded = true;
                let sprite = entry.sprite.clone();
                let images = std::mem::take(&mut entry.svg_images);
                events.push(LoadEvent::SpriteImages(sprite, images));
            }
            return;
        }

        self.svg_in_flight.remove(&icon_id);
        self.pending_svg_jobs = self.pending_svg_jobs.saturating_sub(1);
        match result {
            Ok(img) => {
                if let Some(cached) = self.svg_cache.get_mut(&icon_id) {
                    cached.scale_bucket = cached.scale_bucket.max(scale_bucket);
                    cached.in_flight_scale = cached.in_flight_scale.max(scale_bucket);
                }
                events.push(LoadEvent::SvgImage(img));
            }
            Err(error) => {
                self.svg_failed.insert(icon_id.clone());
                self.last_error = Some(error.clone());
                events.push(LoadEvent::ResourceError(error.clone()));
                events.push(LoadEvent::SvgIconFailed(icon_id, error));
            }
        }
    }

    /// Starts fetching and rasterizing `id` from a matching SVG sprite's
    /// `{name}` URL template. Returns `true` when an SVG sprite owns the fetch
    /// (so the caller should wait instead of emitting `StyleImageMissing`).
    pub(crate) fn request_svg_icon(&mut self, id: &str) -> bool {
        if self.svg_cache.contains_key(id) || self.svg_failed.contains(id) {
            return false;
        }
        if self.svg_in_flight.contains(id) {
            return true;
        }

        // Check non-default prefixed SVG sprites first, then a default SVG sprite.
        let matched = self
            .sprite_list
            .iter()
            .filter(|s| s.is_svg() && s.id != DEFAULT_SPRITE)
            .find_map(|s| {
                let local = s.local_name(id)?;
                let url = s.template_url(local)?;
                Some((s.clone(), url))
            })
            .or_else(|| {
                self.sprite_list.iter().find(|s| s.is_svg() && s.id == DEFAULT_SPRITE).and_then(|s| {
                    let local = s.local_name(id)?;
                    let url = s.template_url(local)?;
                    Some((s.clone(), url))
                })
            });

        let Some((sprite, url)) = matched else {
            return false;
        };
        let Some(svg) = &sprite.svg else {
            return false;
        };

        let meta = SvgIconMetadata::from_template(svg.sdf);
        let scale_bucket = self.desired_svg_scale(id, meta.sdf);
        let style_load = self.style_load;
        let sprite_load = self.sprites.iter().find(|e| e.id() == sprite.id).map_or(0, |e| e.load);

        if let Some(decoded) = decode_svg_data_url(&url) {
            if let Ok(bytes) = decoded {
                self.svg_in_flight.insert(id.to_owned());
                self.pending_svg_jobs += 1;
                self.cache_and_rasterize_svg(
                    sprite.id,
                    id.to_owned(),
                    style_load,
                    sprite_load,
                    Arc::new(bytes),
                    meta,
                    scale_bucket,
                    false,
                );
                return true;
            }
            self.svg_failed.insert(id.to_owned());
            return false;
        }

        let Some(file_source) = self.file_source.clone() else {
            self.svg_failed.insert(id.to_owned());
            return false;
        };

        self.svg_in_flight.insert(id.to_owned());
        self.pending_svg_jobs += 1;
        let replies = self.replies.clone();
        let sprite_id = sprite.id.clone();
        let icon_id = id.to_owned();
        let req_icon_id = icon_id.clone();
        let req = file_source.request(&Resource::image(&url), move |response| {
            replies.push(Reply::SvgAssetFetched {
                sprite_id: sprite_id.clone(),
                icon_id: req_icon_id.clone(),
                style_load,
                sprite_load,
                meta: meta.clone(),
                scale_bucket,
                eager: false,
                response,
            });
        });
        self.svg_requests.insert(icon_id, req);
        true
    }

    /// Records that a layout needs `id` at physical scale bucket `scale`
    /// (`1`, `2`, `4`, or `8`). If `id` is a cached non-SDF SVG icon currently
    /// rasterized at a smaller bucket, starts re-rasterizing it from the cached
    /// SVG bytes and returns `true`.
    pub(crate) fn note_svg_scale(&mut self, id: &str, scale: u8) -> bool {
        let clamped = svg_scale_bucket(f32::from(scale));
        let requested = self.svg_requested_scales.entry(id.to_owned()).or_insert(1);
        if clamped > *requested {
            *requested = clamped;
        }

        let Some(cached) = self.svg_cache.get_mut(id) else {
            return false;
        };
        if cached.meta.sdf || clamped <= cached.scale_bucket || clamped <= cached.in_flight_scale {
            return false;
        }

        cached.in_flight_scale = clamped;
        let sprite_id = cached.sprite_id.clone();
        let sprite_load = cached.sprite_load;
        let bytes = Arc::clone(&cached.bytes);
        let meta = cached.meta.clone();
        let style_load = self.style_load;
        self.pending_svg_jobs += 1;
        self.spawn_svg_rasterize(sprite_id, id.to_owned(), style_load, sprite_load, bytes, meta, clamped, false);
        true
    }

    fn sprite_load(&mut self, id: &str, load: u64) -> Option<&mut SpriteLoad> {
        self.sprites.iter_mut().find(|entry| entry.id() == id && entry.load == load)
    }

    fn on_sprite_response(
        &mut self,
        id: &str,
        load: u64,
        part: SpritePart,
        res: Response,
        events: &mut Vec<LoadEvent>,
    ) {
        let Some(entry) = self.sprite_load(id, load) else { return };
        if let Err(error) = error_streak(&mut entry.failing[part as usize], &res) {
            if let Some(error) = error {
                let sprite = entry.sprite.clone();
                self.sprite_failed(sprite, Error::failed(error.message.clone()), events);
            }
            return;
        }
        if res.is_not_modified() {
            return;
        }
        // Only parse again for new data.
        let value = match res.body {
            ResponseBody::Data(data) => Some(data),
            ResponseBody::NoContent => Some(Arc::new(Vec::new())),
            ResponseBody::AbsentTile | ResponseBody::NotModified | ResponseBody::Error(_) => None,
        };
        match part {
            SpritePart::Json => entry.json = value,
            SpritePart::Image => entry.image = value,
        }
        let (Some(image), Some(json)) = (entry.image.clone(), entry.json.clone()) else { return };

        let id = id.to_owned();
        let replies = self.replies.clone();
        // The image decodes through the `decoder`, which may answer after
        // the job returns (the browser's).
        let job_id = id.clone();
        self.jobs.spawn(move || {
            load_sprite(
                job_id,
                image,
                json,
                Box::new(move |result| replies.push(Reply::SpriteParsed { id, load, result })),
            );
        });
    }

    /// Records that `sprite` failed with `error`, which counts as loaded
    /// for a sprite the document names.
    fn sprite_failed(&mut self, sprite: Option<Sprite>, error: Error, events: &mut Vec<LoadEvent>) {
        self.last_error = Some(error.clone());
        tracing::error!(target: log_target::STYLE, error = %error, "Failed to load the sprite");
        let id = sprite.as_ref().map_or(DEFAULT_SPRITE, |sprite| sprite.id.as_str());
        if let Some(entry) = self.sprites.iter_mut().find(|entry| entry.id() == id) {
            entry.loaded = sprite.is_some();
        }
        events.push(LoadEvent::ResourceError(error.clone()));
        events.push(LoadEvent::SpriteFailed(sprite, error));
    }

    /// Sets the pixel ratio that sprites load for. Where that picks the
    /// sprites' other resolution, the loader loads them again; the style
    /// keeps its images until the new ones arrive.
    pub(crate) fn set_pixel_ratio(&mut self, pixel_ratio: f32) -> Vec<LoadEvent> {
        let before = Resource::sprite_json("", self.pixel_ratio).url;
        let svg_bucket_before = svg_scale_bucket(self.pixel_ratio);
        self.pixel_ratio = pixel_ratio;
        let mut events = Vec::new();
        if Resource::sprite_json("", pixel_ratio).url != before {
            for sprite in self.sprite_list.clone() {
                if !sprite.is_svg() {
                    self.request_sprite(sprite, &mut events);
                }
            }
        }
        let svg_bucket = svg_scale_bucket(pixel_ratio);
        if svg_bucket > svg_bucket_before {
            let ids: Vec<String> = self.svg_cache.keys().cloned().collect();
            for id in ids {
                self.note_svg_scale(&id, svg_bucket);
            }
        }
        events
    }

    /// Sets the font faces that every font stack falls back to after the
    /// style's own, for the documents that parse from now on.
    pub(crate) fn set_fallback_font_faces(&mut self, faces: Option<Arc<FontFaces>>) {
        self.fallback_font_faces = faces;
    }

    /// Whether every sprite of the parsed document loaded or failed for
    /// good. False before a document parsed or while lazy SVG fetches / scale
    /// upgrades are in flight.
    pub(crate) fn sprites_loaded(&self) -> bool {
        !self.sprites.is_empty() && self.sprites.iter().all(|entry| entry.loaded) && self.pending_svg_jobs == 0
    }

    /// Whether each source of `style` loaded its description, or has none to
    /// load.
    pub(crate) fn sources_loaded(&self, style: &Style) -> bool {
        style.sources().iter().all(|source| self.source_loaded(source.id()))
    }

    /// Whether the source `id` loaded its description, or has none to load.
    pub(crate) fn source_loaded(&self, id: &str) -> bool {
        self.sources.get(id).is_some_and(|entry| entry.loaded)
    }

    /// Whether a style document parsed, and no URL load began since.
    pub(crate) fn document_loaded(&self) -> bool {
        self.document_loaded
    }

    /// Whether a URL's style document is requested, which its answer may
    /// yet load.
    pub(crate) fn document_requested(&self) -> bool {
        self.request.is_some()
    }

    /// Records that an edit changed the style since its document parsed.
    pub(crate) fn edited(&mut self) {
        self.edited = true;
    }

    /// The last error of the style's document, a sprite or a source since
    /// the last load began or the document last parsed.
    pub(crate) fn last_error(&self) -> Option<&Error> {
        self.last_error.as_ref()
    }

    /// The URL of the style document, or `None` for one loaded from JSON.
    pub(crate) fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// Queues `response` as a later answer to the style document's request,
    /// as a file source that revalidates the style answers again.
    #[cfg(test)]
    pub(crate) fn push_style_response(&self, response: Response) {
        self.replies.push(Reply::Style { load: self.style_load, response });
    }

    /// Queues `reply` into the loader's inbox.
    #[cfg(test)]
    pub(crate) fn push_reply(&self, reply: Reply) {
        self.replies.push(reply);
    }

    /// Waits for every background job of the loader to finish.
    #[cfg(test)]
    pub(crate) fn wait_jobs(&self) {
        self.jobs.wait();
    }
}

/// Follows a request's streak of errors in `failing`, so that each streak
/// reports once: returns `res`'s error as `Err`, which is `Some` only for
/// the first of a streak.
fn error_streak<'r>(failing: &mut bool, res: &'r Response) -> Result<(), Option<&'r ResourceError>> {
    let Some(error) = res.error_ref() else {
        *failing = false;
        return Ok(());
    };
    Err((!std::mem::replace(failing, true)).then_some(error))
}

/// Decodes `data`, an image source's fetched image, and describes the
/// image with `describe`, answering through `respond`: at once or, where the
/// platform decodes images asynchronously (the browser), later.
fn describe_image(data: Option<Data>, describe: DescribeImageJob, respond: Respond<Described<ErasedDescription>>) {
    let Some(data) = data else {
        respond(Err(Error::failed("unexpectedly empty image url")));
        return;
    };
    decoder::decode(&data, move |result| {
        respond(result.map_err(|error| Error::failed(error.message)).and_then(describe));
    });
}

/// The id a style without a sprite loads under.
const DEFAULT_SPRITE: &str = "default";

impl SpriteLoad {
    fn new(sprite: Option<Sprite>, load: u64) -> Self {
        SpriteLoad {
            sprite,
            load,
            json: None,
            image: None,
            requests: Vec::new(),
            loaded: false,
            failing: [false; 2],
            pending_svg_assets: 0,
            svg_images: Vec::new(),
        }
    }

    fn id(&self) -> &str {
        self.sprite.as_ref().map_or(DEFAULT_SPRITE, |sprite| sprite.id.as_str())
    }
}
