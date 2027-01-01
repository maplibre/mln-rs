//! Map lifecycle.

use std::sync::Arc;

use ::mln_engine::map::{MapMode, TerrainOptions, TerrainSkirtLength};
use mln_rpc::api::settings::MapSnapshot;
use mln_rpc::api::{CreateMap, Encoded, SkirtLength};
use mln_rpc::types::WireMapMode;
use mln_style::size::Size;
use parking_lot::Mutex;

use crate::host::completion::Generations;
use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::parse_thread;
use crate::host::runtime::{self, MapHandles};
use crate::host::types::{mln_map, mln_runtime};
use crate::{Applied, EventMask, MapOptions};

struct CachedSnapshot {
    version: (u64, u64, EventMask),
    reply: Encoded<MapSnapshot>,
}

pub(crate) struct MapObject {
    snapshot: Mutex<Option<CachedSnapshot>>,
    pub(crate) map: crate::Map,
    /// The handles of the runtime's maps, which this map's entry leaves once
    /// it is released.
    handles: Arc<MapHandles>,
    /// Keeps the runtime's registry subscriptions alive while this map
    /// lives.
    pub(crate) keep_alive: crate::host::registry::KeepAlive,
    /// The queued wakes of the map's current or most recent attached render
    /// target, if any.
    pub(crate) wakes: Mutex<Option<crate::host::render_session::TargetWakes>>,
}

impl MapObject {
    pub(crate) fn snapshot(&self) -> Result<Encoded<MapSnapshot>, Error> {
        let mut cached = self.snapshot.lock();
        if let Some(entry) = cached.as_ref()
            && entry.version == self.map.snapshot_version()?
        {
            return Ok(entry.reply.clone());
        }

        // The map can advance between reads. Cache the version we encoded.
        let (snapshot, mask) = self.map.snapshot_and_event_mask()?;
        let version = (snapshot.generation, snapshot.update_generation, mask);
        let reply = Encoded::encode(
            &crate::host::settings::snapshot(&snapshot, mask.bits()),
            cached.take().map(|old| old.reply),
        )?;
        *cached = Some(CachedSnapshot { version, reply: reply.clone() });
        Ok(reply)
    }

    /// Returns the queued wakes of the attached render target, or
    /// `InvalidState` when none has been attached yet.
    pub(crate) fn wakes(&self) -> Result<crate::host::render_session::TargetWakes, Error> {
        self.wakes.lock().clone().ok_or_else(|| Error::invalid_state("the map has no attached render target"))
    }
}

static MAPS: HandleTable<MapObject> = HandleTable::new(HandleKind::Map);

/// The map that `map` names.
pub(crate) fn resolve(map: mln_map) -> Result<Arc<MapObject>, Error> {
    MAPS.get(map)
}

/// The map that `map` names, or `None` when it was retired.
pub(crate) fn find(map: mln_map) -> Result<Option<Arc<MapObject>>, Error> {
    MAPS.find(map)
}

/// The generations of the map's latest snapshot, which a query or a failed
/// command reports, as do the failure's events.
pub(crate) fn snapshot_generations(map: &crate::Map) -> Generations {
    map.snapshot_version()
        .map_or(Generations::default(), |(snapshot, render_update, _)| Generations { snapshot, render_update })
}

/// The generations that a command's completion reports: those it applied
/// at, or for a failure, those of the map's latest snapshot.
pub(crate) fn generations(map: &crate::Map, applied: Option<&Applied>) -> Generations {
    applied.map_or_else(
        || snapshot_generations(map),
        |applied| Generations { snapshot: applied.generation, render_update: applied.render_update_generation },
    )
}

fn map_options(options: CreateMap) -> Result<MapOptions, Error> {
    let event_mask = match options.event_mask {
        None => EventMask::ALL,
        Some(bits) => {
            EventMask::from_bits(bits).ok_or_else(|| Error::invalid_argument("event_mask contains unknown bits"))?
        }
    };
    let extent = options.initial_extent;
    if extent.width == 0 || extent.height == 0 || !extent.scale_factor.is_finite() || extent.scale_factor <= 0.0 {
        return Err(Error::invalid_argument("initial extent dimensions and scale factor must be positive"));
    }
    let mode = match options.map_mode {
        WireMapMode::Continuous => MapMode::Continuous,
        WireMapMode::Static => MapMode::Static,
        WireMapMode::Tile => MapMode::Tile,
    };
    let terrain = TerrainOptions {
        skirt_length: match options.terrain_skirt_length {
            Some(SkirtLength::None) => TerrainSkirtLength::None,
            Some(SkirtLength::Auto) | None => TerrainSkirtLength::Auto,
        },
        drape_memory_limit: options.terrain_drape_memory_limit,
    };
    let fallback_font_faces = options
        .fallback_font_faces
        .map(|json| match json {
            mln_rpc::api::JsonInput::Text(text) => mln_wire::json::JsonInput::Text(text),
            mln_rpc::api::JsonInput::Wire(wire) => mln_wire::json::JsonInput::Wire(wire),
        })
        .filter(|input| !input.is_empty())
        .map(|input| {
            let faces = parse_thread::run(move || mln_style::parse_fallback_font_faces(&input))?.map_err(|error| {
                Error::invalid_argument(format!("fallback_font_faces is invalid: {}", error.message()))
            })?;
            let faces: ::mln_engine::text::glyph::FontFaces =
                faces.iter().map(::mln_engine::text::glyph::FontFace::from).collect();
            Ok::<_, Error>(::mln_engine::map::FallbackFontFaces::Parsed(Arc::new(faces)))
        })
        .transpose()?;
    let text_language = options.text_language.filter(|s| !s.is_empty());
    if let Some(language) = &text_language
        && !is_language_tag(language)
    {
        return Err(Error::invalid_argument(format!("text_language {language:?} isn't a BCP 47 language tag")));
    }
    let options = MapOptions {
        map: ::mln_engine::map::MapOptions {
            map_mode: mode,
            size: Size::new(extent.width, extent.height),
            scale_factor: extent.scale_factor,
            terrain,
            fallback_font_faces,
            system_fonts: options.system_fonts_enabled.unwrap_or(true),
            local_ideographs: options.local_ideographs_enabled.unwrap_or(true),
            text_language,
            tile_cache_enabled: options.tile_cache_enabled.unwrap_or(true),
            antialiasing_sample_count: options.antialiasing_sample_count.unwrap_or(1).max(1),
            ..Default::default()
        },
        event_mask,
    };
    Ok(options)
}

/// Whether `tag` is spelled as a BCP 47 language tag: subtags of one to
/// eight ASCII letters and digits, joined by hyphens. A POSIX locale, such
/// as `en_US.UTF-8`, isn't.
fn is_language_tag(tag: &str) -> bool {
    tag.split('-').all(|subtag| (1..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(crate) fn create(runtime: mln_runtime, input: CreateMap, reply: crate::Reply<Applied>) -> Result<u64, Error> {
    let options = map_options(input)?;
    let runtime = runtime::resolve(runtime)?;
    runtime.runtime.create_map_with(options, reply, |map| {
        let id = map.id();
        let handle = MAPS.insert(Arc::new(MapObject {
            map,
            handles: Arc::clone(&runtime.maps),
            keep_alive: Arc::clone(&runtime.keep_alive),
            wakes: Mutex::new(None),
            snapshot: Mutex::new(None),
        }))?;
        // Publish the handle before creation posts so creation events and
        // the completion callback both see it.
        runtime.maps.lock().insert(id, handle);
        Ok(handle)
    })
}

pub(crate) fn release(
    map: mln_map,
    complete: impl FnOnce(Result<(), mln_style::error::Error>) + Send + 'static,
) -> Result<(), Error> {
    let object = resolve(map)?;
    let id = object.map.id();
    let handles = Arc::clone(&object.handles);
    let keep_alive = Arc::clone(&object.keep_alive);
    let retiring_id = Arc::new(Mutex::new(None));
    let retiring_cb = Arc::clone(&retiring_id);
    let reply = crate::Reply::callback(move |result| {
        let target_id = retiring_cb.lock().take();
        if let Some(target_id) = target_id {
            crate::host::render_session::clear_retiring(map, target_id);
        }
        handles.lock().remove(&id);
        drop(keep_alive);
        complete(result);
    });
    object.map.release_with(
        |target_id| {
            if let Some(target_id) = target_id {
                *retiring_id.lock() = Some(target_id);
                crate::host::render_session::mark_retiring(map, target_id);
            } else if let Some(wakes) = object.wakes.lock().as_ref() {
                crate::host::render_session::mark_retiring_if_servicing(map, wakes.id);
            }
            let _ = MAPS.remove(map);
        },
        reply,
    )?;
    Ok(())
}

/// Releases `map` whatever its state, without waiting, as
/// `mln_handle_dispose()` does. A map that was released or disposed already
/// leaves nothing to do. With `keep_graphics`, any attached target keeps its
/// graphics objects until process exit, for host GC finalizers.
pub(crate) fn dispose(map: mln_map, keep_graphics: bool) -> Result<(), Error> {
    let Some(object) = MAPS.retire(map)? else { return Ok(()) };
    let id = object.map.id();
    let handles = Arc::clone(&object.handles);
    let keep_alive = Arc::clone(&object.keep_alive);
    let retiring_id = Arc::new(Mutex::new(None));
    let retiring_cb = Arc::clone(&retiring_id);
    let reply = crate::Reply::callback(move |_| {
        let target_id = retiring_cb.lock().take();
        if let Some(target_id) = target_id {
            crate::host::render_session::clear_retiring(map, target_id);
        }
        handles.lock().remove(&id);
        drop(keep_alive);
    });
    object.map.dispose_with(
        keep_graphics,
        |target_id| {
            let previous = object.wakes.lock().take();
            if let Some(target_id) = target_id {
                *retiring_id.lock() = Some(target_id);
                crate::host::render_session::mark_retiring(map, target_id);
            } else if let Some(wakes) = previous {
                crate::host::render_session::mark_retiring_if_servicing(map, wakes.id);
            }
            let _ = MAPS.remove(map);
        },
        reply,
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::host::types::MLN_STATUS_INVALID_ARGUMENT;
    pub(crate) fn options(scale_factor: f64) -> CreateMap {
        CreateMap {
            initial_extent: mln_rpc::api::LogicalExtent { width: 64, height: 32, scale_factor },
            ..CreateMap::default()
        }
    }

    pub(crate) fn create_map(runtime: mln_runtime, options: &CreateMap) -> mln_map {
        let (tx, rx) = std::sync::mpsc::channel();
        let reply = crate::Reply::callback(move |result| {
            let _ = tx.send(result);
        });
        let map = create(runtime, options.clone(), reply).unwrap();
        rx.recv().unwrap().unwrap();
        map
    }

    pub(crate) fn release_map(map: mln_map) {
        let (tx, rx) = std::sync::mpsc::channel();
        release(map, move |result| {
            let _ = tx.send(result);
        })
        .unwrap();
        rx.recv().unwrap().unwrap();
    }

    pub(crate) fn load_style(map: mln_map, json: &str) -> Applied {
        let (tx, rx) = std::sync::mpsc::channel();
        let reply = crate::Reply::callback(move |result| {
            let _ = tx.send(result);
        });
        resolve(map).unwrap().map.set_style_json(json, reply).unwrap();
        rx.recv().unwrap().unwrap()
    }

    #[test]
    fn retained_snapshot_replies_survive_new_settings_and_map_release() {
        use mln_rpc::api::settings::MapSettings;

        use crate::host::mailbox::client::Client;
        use crate::host::types::MLN_STATUS_OK;

        let runtime = runtime::tests::create();
        let map = create_map(runtime, &options(1.0));
        let object = resolve(map).unwrap();
        let before = object.snapshot().unwrap();
        let original = before.decode().unwrap();
        assert_eq!(object.snapshot().unwrap().decode().unwrap(), original);

        let mut host = Client::new();
        let mute = MapSettings { event_mask: Some(0), ..MapSettings::default() };
        assert_ne!(original.event_mask, 0);
        assert_eq!(host.command("set_map_settings", map, &mute), MLN_STATUS_OK);
        assert_eq!(object.snapshot().unwrap().decode().unwrap().event_mask, 0);

        let delta = original.tile.prefetch_zoom_delta ^ 1;
        let tiles = MapSettings { prefetch_zoom_delta: Some(delta), ..MapSettings::default() };
        assert_eq!(host.command("set_map_settings", map, &tiles), MLN_STATUS_OK);
        let after = object.snapshot().unwrap().decode().unwrap();
        assert_eq!(after.tile.prefetch_zoom_delta, delta);
        assert_eq!(after.event_mask, 0);

        release_map(map);
        assert!(object.snapshot().is_err());
        assert_eq!(before.decode().unwrap(), original);
        runtime::tests::release(runtime);
    }

    #[test]
    fn terrain_options_default_to_automatic_skirts_and_no_memory_limit() {
        assert_eq!(map_options(options(1.0)).unwrap().map.terrain, TerrainOptions::default());
        let set = CreateMap {
            terrain_skirt_length: Some(SkirtLength::None),
            terrain_drape_memory_limit: Some(1 << 20),
            ..options(1.0)
        };
        let expected = TerrainOptions { skirt_length: TerrainSkirtLength::None, drape_memory_limit: Some(1 << 20) };
        assert_eq!(map_options(set).unwrap().map.terrain, expected);
    }

    /// The text language is a BCP 47 tag, or none when it's empty.
    #[test]
    fn the_text_language_is_a_language_tag() {
        let read = |language: &str| {
            let options = CreateMap { text_language: Some(language.into()), ..options(1.0) };
            map_options(options).map(|options| options.map.text_language)
        };
        for (language, expected) in
            [("", Some(None)), ("sr", Some(Some("sr"))), ("zh-Hant-TW", Some(Some("zh-Hant-TW")))]
        {
            assert_eq!(read(language).ok(), expected.map(|tag| tag.map(str::to_owned)), "{language:?}");
        }
        for language in ["en_US.UTF-8", "sr-", "-sr", "sr Latn", "toolongsubtag"] {
            let error = read(language).expect_err(language);
            assert_eq!(error.status(), MLN_STATUS_INVALID_ARGUMENT, "{language:?}");
        }
    }

    #[test]
    fn font_settings_are_on_unless_the_options_turn_them_off() {
        let defaults = map_options(options(1.0)).unwrap().map;
        assert!(defaults.system_fonts && defaults.local_ideographs);
        let off =
            CreateMap { system_fonts_enabled: Some(false), local_ideographs_enabled: Some(false), ..options(1.0) };
        let map = map_options(off).unwrap().map;
        assert!(!map.system_fonts && !map.local_ideographs);
    }

    #[test]
    fn antialiasing_sample_count_create_option_defaults_to_one_and_clamps_zero() {
        let read = |antialiasing_sample_count| {
            let options = CreateMap { antialiasing_sample_count, ..options(1.0) };
            map_options(options).unwrap().map.antialiasing_sample_count
        };
        assert_eq!(read(None), 1);
        assert_eq!(read(Some(0)), 1);
        assert_eq!(read(Some(4)), 4);
    }
}
