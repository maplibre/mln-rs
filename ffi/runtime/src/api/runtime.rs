//! Create runtimes, control how they load and cache resources, and receive
//! their events.

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use mln_runtime::{EventMask, EventType, MapId};
use mln_style::error::{Error, ErrorKind};
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use crate::api::map::{Map, MapInner};
use crate::api::registry::Registry;
use crate::vocab::Completion;
use crate::{ffi, network, process_exit};

mod events;
mod network_status;
mod offline;
mod resources;
mod transforms;

pub use events::*;
pub use network_status::*;
pub use offline::*;
pub use resources::*;
pub use transforms::*;

/// The kind of an event.
///
/// Only maps in [`MapMode::Continuous`](crate::api::map::MapMode::Continuous)
/// raise [`MapLoadingFinished`](Self::MapLoadingFinished),
/// [`MapIdle`](Self::MapIdle), and the render frame and render map events.
/// Offline region events come only for the regions and types that the
/// runtime observes.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum RuntimeEventType {
    MapCameraWillChange = 1,
    MapCameraIsChanging = 2,
    MapCameraDidChange = 3,
    MapStyleLoaded = 4,
    /// The map started to load a style.
    MapLoadingStarted = 5,
    /// The map loaded its style and everything that the current view needs,
    /// and rendered the result.
    MapLoadingFinished = 6,
    /// The map failed to load a style.
    MapLoadingFailed = 7,
    /// The map rendered a complete frame and has nothing left to load,
    /// animate, or redraw.
    MapIdle = 8,
    /// Rendering a frame failed on the GPU, as when the device runs out of
    /// memory or the driver rejects a shader. The frame shows what did
    /// render. A map in [`MapMode::Continuous`](crate::api::map::MapMode::Continuous)
    /// raises it once for a run of failed frames, and renders again shortly
    /// in case the failure passes.
    MapRenderError = 9,
    MapRenderFrameStarted = 10,
    MapRenderFrameFinished = 11,
    MapRenderMapStarted = 12,
    MapRenderMapFinished = 13,
    /// The style uses an image that it doesn't have.
    MapStyleImageMissing = 14,
    /// A tile moved to another step of loading.
    MapTileAction = 15,
    /// A source in the style changed, such as when its TileJSON loads.
    MapSourceChanged = 16,
    OfflineRegionStatusChanged = 17,
    /// A resource that the region needs failed to download.
    OfflineRegionResponseError = 18,
    MapGlyphsRequested = 19,
    MapGlyphsLoaded = 20,
    MapGlyphsError = 21,
    MapSpriteRequested = 22,
    MapSpriteLoaded = 23,
    MapSpriteError = 24,
}

/// A set of event types.
#[ffi::flags(of = RuntimeEventType, offset = 0, c_bit_prefix = "runtime_event", constants(
    /// Every event that a map raises.
    ALL_MAP_EVENTS = [
        MapCameraWillChange, MapCameraIsChanging, MapCameraDidChange, MapStyleLoaded, MapLoadingStarted,
        MapLoadingFinished, MapLoadingFailed, MapIdle, MapRenderError, MapRenderFrameStarted,
        MapRenderFrameFinished, MapRenderMapStarted, MapRenderMapFinished, MapStyleImageMissing, MapTileAction,
        MapSourceChanged, MapGlyphsRequested, MapGlyphsLoaded, MapGlyphsError, MapSpriteRequested,
        MapSpriteLoaded, MapSpriteError,
    ],
    /// Every event that a runtime raises itself.
    ALL_RUNTIME_EVENTS = [OfflineRegionStatusChanged, OfflineRegionResponseError],
    /// Every event.
    ALL = [
        MapCameraWillChange, MapCameraIsChanging, MapCameraDidChange, MapStyleLoaded, MapLoadingStarted,
        MapLoadingFinished, MapLoadingFailed, MapIdle, MapRenderError, MapRenderFrameStarted,
        MapRenderFrameFinished, MapRenderMapStarted, MapRenderMapFinished, MapStyleImageMissing, MapTileAction,
        MapSourceChanged, OfflineRegionStatusChanged, OfflineRegionResponseError, MapGlyphsRequested,
        MapGlyphsLoaded, MapGlyphsError, MapSpriteRequested, MapSpriteLoaded, MapSpriteError,
    ],
))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RuntimeEvents(u32);

/// Maps each event type to the runtime's and back.
macro_rules! event_types {
    ($($event_type:ident),* $(,)?) => {
        impl From<RuntimeEventType> for EventType {
            fn from(event_type: RuntimeEventType) -> Self {
                match event_type {
                    $(RuntimeEventType::$event_type => Self::$event_type,)*
                }
            }
        }

        impl From<EventType> for RuntimeEventType {
            fn from(event_type: EventType) -> Self {
                match event_type {
                    $(EventType::$event_type => Self::$event_type,)*
                }
            }
        }

        impl From<EventMask> for RuntimeEvents {
            fn from(mask: EventMask) -> Self {
                [$(EventType::$event_type),*]
                    .into_iter()
                    .filter(|event_type| mask.contains(*event_type))
                    .map(RuntimeEventType::from)
                    .collect()
            }
        }
    };
}

event_types!(
    MapCameraWillChange,
    MapCameraIsChanging,
    MapCameraDidChange,
    MapStyleLoaded,
    MapLoadingStarted,
    MapLoadingFinished,
    MapLoadingFailed,
    MapIdle,
    MapRenderError,
    MapRenderFrameStarted,
    MapRenderFrameFinished,
    MapRenderMapStarted,
    MapRenderMapFinished,
    MapStyleImageMissing,
    MapTileAction,
    MapSourceChanged,
    OfflineRegionStatusChanged,
    OfflineRegionResponseError,
    MapGlyphsRequested,
    MapGlyphsLoaded,
    MapGlyphsError,
    MapSpriteRequested,
    MapSpriteLoaded,
    MapSpriteError,
);

impl From<RuntimeEvents> for EventMask {
    fn from(events: RuntimeEvents) -> Self {
        events.iter().map(EventType::from).fold(EventMask::NONE, EventMask::with)
    }
}

/// Whether a frame drew the map complete, or lacked resources that are still
/// loading.
#[ffi::remote(mln_engine::RenderMode)]
#[repr(u32)]
pub enum RenderMode {
    Partial = 0,
    Full = 1,
}

/// A maintenance action on a runtime's cache database.
///
/// The cache database is the file that [`RuntimeOptions::cache_path`] names.
/// It holds the ambient cache, meaning the resources that maps loaded, and the
/// offline regions.
#[ffi::remote(mln_runtime::CacheDatabaseOperation)]
#[repr(u32)]
pub enum CacheDatabaseOperation {
    /// Deletes the ambient cache's resources and frees the space they used.
    /// Offline regions keep their resources.
    Clear = 1,
    /// Keeps the ambient cache's resources, but makes them stale: maps check each
    /// one with the server when they next use it, and show it meanwhile unless
    /// the server requires checking it first. Offline regions keep their
    /// resources as they are.
    Invalidate = 2,
    /// Compacts the whole database file to free the disk space that it no longer
    /// uses.
    Pack = 3,
    /// Deletes the whole database, offline regions included, and starts an empty
    /// one.
    Reset = 4,
}

/// Options for [`Runtime::create`].
#[ffi::options]
#[derive(Clone, Debug, Default)]
pub struct RuntimeOptions {
    /// The directory that `asset://` URLs load from. Without one, they load
    /// from the working directory, or the app's assets on Android.
    pub asset_path: Option<String>,
    /// The path of the cache database file, which holds the ambient cache and
    /// offline regions. Its directory must be writable. Without one, the cache
    /// stays in memory.
    pub cache_path: Option<String>,
    /// A registry of layer types, source types, and expression functions.
    /// Without one, the runtime uses the library's default registry, which
    /// holds the MapLibre Style Spec built-ins only.
    pub registry: Option<Registry>,
    /// The `User-Agent` header of the runtime's HTTP requests outside the
    /// browser, when a header transform doesn't set its own. Without one, the
    /// library's default.
    pub user_agent: Option<String>,
}

/// A runtime: maps, and the resource loading, cache, and offline regions that
/// they share.
#[ffi::object]
#[derive(Clone)]
pub struct Runtime(Arc<RuntimeInner>);

struct RuntimeInner {
    runtime: mln_runtime::Runtime,
    registry: Registry,
    maps: RuntimeMaps,
}

/// The maps of a runtime, by the IDs that its events name them by. It holds
/// neither the runtime nor its maps, so a runtime's event handler can keep
/// one.
#[derive(Clone, Default)]
pub struct RuntimeMaps(Arc<Mutex<HashMap<MapId, Weak<MapInner>>>>);

impl RuntimeMaps {
    /// The map that the runtime's events name `id`, while anything holds it.
    #[must_use]
    pub fn get(&self, id: MapId) -> Option<Map> {
        self.0.lock().get(&id).and_then(Weak::upgrade).map(Map::from_inner)
    }
}

impl std::fmt::Debug for RuntimeMaps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.lock().keys()).finish()
    }
}

/// Disposes of the runtime unless it was released or disposed, so that
/// dropping the last handle never waits for the runtime's threads, whichever
/// thread drops it.
impl Drop for RuntimeInner {
    fn drop(&mut self) {
        // The only error is that the runtime was released or disposed
        // already.
        let _ = self.runtime.dispose();
    }
}

#[ffi::export]
impl Runtime {
    /// Creates a runtime.
    ///
    /// A runtime holds maps and the resource loading, cache, and offline
    /// regions that they share.
    ///
    /// # Web
    ///
    /// The library runs on the thread that loaded its module and never blocks
    /// it: commands, render sessions, completions, wakes and callbacks all run
    /// on that thread, in tasks of the library's own after the call that
    /// started them returns. Wait for a completion with a callback, or yield to
    /// the event loop; a blocking wait can't end. Load the module on a
    /// dedicated Web Worker, so that the map's work doesn't delay the page. On
    /// the page's thread it works too, but every frame and style parse runs
    /// there.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the cache database file that
    ///   [`RuntimeOptions::cache_path`] names can't be opened or created, or
    ///   when [`RuntimeOptions::user_agent`] isn't a valid HTTP `User-Agent`
    ///   header value.
    /// - [`ErrorKind::Unsupported`] in a browser for a cache path: the browser
    ///   caches the runtime's requests.
    pub fn create(options: RuntimeOptions) -> Result<Self, Error> {
        let path = |path: Option<String>| path.filter(|path| !path.is_empty()).map(PathBuf::from);
        let runtime_options = mln_runtime::RuntimeOptions {
            asset_path: path(options.asset_path),
            cache_path: path(options.cache_path),
            network_status: Some(network::status()),
            user_agent: options.user_agent.filter(|user_agent| !user_agent.is_empty()),
            #[cfg(target_family = "wasm")]
            fetch_preloads: None,
        };
        let registry = options.registry.unwrap_or_default();
        // Before the runtime's threads can call the host.
        process_exit::watch();
        // In the browser, tile workers' Web Workers build the registry again,
        // by the steps that built it, unless a plugin of it runs only here.
        #[cfg(target_family = "wasm")]
        let runtime = mln_runtime::Runtime::with_registry_and_web_worker_plan(
            &runtime_options,
            Arc::clone(registry.registry()),
            registry.web_worker_plan(),
        )?;
        #[cfg(not(target_family = "wasm"))]
        let runtime = mln_runtime::Runtime::with_registry(&runtime_options, Arc::clone(registry.registry()))?;
        Ok(Self(Arc::new(RuntimeInner { runtime, registry, maps: RuntimeMaps::default() })))
    }

    /// Runs a maintenance action on the runtime's cache database.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] without a cache database: in a browser, or
    ///   in a build without SQLite.
    #[ffi(execution = operation)]
    pub fn run_cache_database_operation(&self, operation: CacheDatabaseOperation) -> Result<Completion<()>, Error> {
        self.0.runtime.run_cache_database_operation(operation)
    }

    /// Limits the size of the runtime's ambient cache.
    ///
    /// `size` is in bytes. Offline regions don't count toward it. It
    /// defaults to 50 MB, or to 0 in a browser when the runtime has no cache
    /// file.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] without an ambient cache: in a browser, or
    ///   in a build without one.
    #[ffi(execution = operation)]
    pub fn set_maximum_ambient_cache_size(&self, size: u64) -> Result<Completion<()>, Error> {
        self.0.runtime.set_maximum_ambient_cache_size(size)
    }

    /// Stops sending the events of the runtime and its maps to a callback.
    #[ffi(execution = command)]
    pub fn clear_event_handler(&self) -> Result<Completion<()>, Error> {
        self.0.runtime.clear_event_handler()
    }

    /// Releases a runtime.
    ///
    /// Release the runtime's maps first.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime has maps that aren't
    ///   released, or was released.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        self.0.runtime.release()
    }

    /// Releases a runtime in any state, without waiting.
    ///
    /// The runtime finishes its teardown after its maps are released. A
    /// runtime that was released or disposed already is left as it is.
    pub fn dispose(&self) -> Result<(), Error> {
        match self.0.runtime.dispose() {
            // The only error is that the runtime was released or disposed
            // already, which leaves nothing to do.
            Err(error) if error.kind == ErrorKind::InvalidState => Ok(()),
            result => result,
        }
    }
}

impl Runtime {
    /// The wrapped runtime of mln-rs's Rust API, for adapter code outside
    /// the binding surface.
    #[must_use]
    pub fn inner(&self) -> &mln_runtime::Runtime {
        &self.0.runtime
    }

    /// The registry that the runtime's maps use.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.0.registry
    }

    /// The runtime's maps, by the IDs that its events name them by.
    #[must_use]
    pub fn maps(&self) -> RuntimeMaps {
        self.0.maps.clone()
    }

    /// Creates a map with `create`, under the lock of the runtime's maps, so
    /// that the events of the map's creation find it.
    pub(crate) fn add_map(
        &self,
        create: impl FnOnce(&mln_runtime::Runtime) -> Result<(Arc<MapInner>, Completion<()>), Error>,
    ) -> Result<(Map, Completion<()>), Error> {
        let mut maps = self.0.maps.0.lock();
        let (inner, created) = create(&self.0.runtime)?;
        maps.retain(|_, map| map.strong_count() > 0);
        maps.insert(inner.id(), Arc::downgrade(&inner));
        Ok((Map::from_inner(inner), created))
    }
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Runtime").field(&self.0.runtime).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use mln_runtime::{MapOptions, RuntimeEvent};
    use mln_style::size::Size;

    use super::*;

    fn runtime() -> Runtime {
        Runtime::create(RuntimeOptions::default()).unwrap()
    }

    /// Runs its function when it drops. The lock makes it `Sync`, as an
    /// event handler is.
    struct OnDrop<F: FnOnce()>(Mutex<Option<F>>);

    impl<F: FnOnce()> Drop for OnDrop<F> {
        fn drop(&mut self) {
            if let Some(f) = self.0.get_mut().take() {
                f();
            }
        }
    }

    /// Runs `f` on the runtime's thread: there, the runtime drops the event
    /// handler that clearing it replaces.
    fn on_runtime_thread(runtime: &Runtime, f: impl FnOnce() + Send + 'static) {
        let on_drop = OnDrop(Mutex::new(Some(f)));
        let set = runtime.inner().set_event_handler(move |_: &[RuntimeEvent]| {
            let _ = &on_drop;
        });
        // Commands run in order, so neither completion needs waiting for.
        drop(set.unwrap());
        drop(runtime.inner().clear_event_handler().unwrap());
    }

    #[test]
    fn event_sets_hold_the_runtimes_event_types() {
        let cases = [
            (RuntimeEvents::ALL, EventMask::ALL),
            (RuntimeEvents::ALL_MAP_EVENTS, EventMask::ALL_MAP_EVENTS),
            (RuntimeEvents::ALL_RUNTIME_EVENTS, EventMask::ALL_RUNTIME_EVENTS),
            (RuntimeEvents::default(), EventMask::NONE),
            (RuntimeEvents::of(RuntimeEventType::MapSpriteError), EventMask::NONE.with(EventType::MapSpriteError)),
        ];
        for (events, mask) in cases {
            assert_eq!(EventMask::from(events), mask, "{events:?}");
            assert_eq!(RuntimeEvents::from(mask), events, "{mask:?}");
        }
    }

    #[test]
    fn release_after_teardown_fails_and_dispose_does_nothing() {
        type Teardown = fn(&Runtime);
        let teardowns: [(&str, Teardown); 2] = [
            ("release", |runtime| runtime.release().unwrap().wait().unwrap()),
            ("dispose", |runtime| runtime.dispose().unwrap()),
        ];
        for (name, teardown) in teardowns {
            let runtime = runtime();
            teardown(&runtime);
            let error = runtime.release().map(drop).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidState, "release after {name}: {error}");
            assert_eq!(runtime.dispose(), Ok(()), "dispose after {name}");
            let error = runtime.clear_event_handler().map(drop).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidState, "a call after {name}: {error}");
        }
    }

    #[test]
    fn dropping_the_last_handle_on_the_runtimes_thread_returns() {
        let runtime = runtime();
        let (dropped, done) = mpsc::channel();
        let last = runtime.clone();
        on_runtime_thread(&runtime, move || {
            drop(last);
            let _ = dropped.send(());
        });
        drop(runtime);
        done.recv().unwrap();
    }

    #[test]
    fn dropping_the_last_handle_never_waits_for_the_runtimes_thread() {
        let runtime = runtime();
        let (entered, on_thread) = mpsc::channel();
        let (resume, resumed) = mpsc::channel::<()>();
        on_runtime_thread(&runtime, move || {
            let _ = entered.send(());
            let _ = resumed.recv();
        });
        // The runtime's thread now waits for this one, so a drop that waited
        // for it would never return.
        on_thread.recv().unwrap();
        drop(runtime);
        resume.send(()).unwrap();
    }

    #[test]
    fn a_release_with_a_live_map_fails_and_keeps_the_runtime() {
        let runtime = runtime();
        let options = MapOptions {
            map: mln_engine::map::MapOptions { size: Size::new(256, 256), ..Default::default() },
            ..Default::default()
        };
        let (map, created) = runtime.inner().create_map(options).unwrap();
        created.wait().unwrap();

        let error = runtime.release().unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidState, "{error}");

        map.release().unwrap().wait().unwrap();
        runtime.release().unwrap().wait().unwrap();
    }
}
