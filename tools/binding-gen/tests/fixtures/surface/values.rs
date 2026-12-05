//! Values of every shape.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::ffi;
use crate::vocab::{Completion, Error, ErrorKind, NativeId, NativePointer, WebObject};

/// A point on the map.
#[ffi::record(c_receiver = "coordinate")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatLng {
    pub latitude: f64,
    pub longitude: f64,
}

/// The overlays that show how the map draws, each a bit of its own.
#[ffi::flags(
    bits(
        /// The borders of each tile.
        TILE_BORDERS = 0,
        /// The boxes that keep labels apart, which [`DebugOverlays::TILE_BORDERS`]
        /// and [`TILE_BORDERS`](DebugOverlays::TILE_BORDERS) draw beside.
        COLLISION = 40,
    ),
    constants(
        /// Every overlay.
        ALL = [TILE_BORDERS, COLLISION],
    ),
    c_bit_prefix = "debug_overlay",
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugOverlays(u64);

/// Space around the map's center, in pixels.
#[ffi::options(unsized, c_mask = "edge")]
#[derive(Clone, Copy, Default)]
pub struct Edges {
    #[ffi(bit = 0)]
    pub top: Option<f64>,
    #[ffi(bit = 1)]
    pub bottom: Option<f64>,
}

/// How the camera moves.
#[ffi::options(c_mask = "camera_option")]
#[derive(Clone, Copy, Default)]
pub struct CameraOptions {
    /// Where the camera looks, or none to keep its center.
    #[ffi(bit = 0)]
    pub center: Option<LatLng>,
    pub padding: Edges,
    /// Where the map draws from now on, or none to keep its surface.
    #[ffi(bit = 1)]
    pub surface: Option<Surface>,
}

/// How the camera is padded, each setting given or kept.
#[ffi::options(c_mask = "padding_option")]
#[derive(Clone, Default)]
pub struct PaddingOptions {
    /// The camera's padding.
    #[ffi(bit = 0)]
    pub edges: Option<Edges>,
    /// The zooms at which the padding applies, of which the map keeps the
    /// first as its zoom.
    #[ffi(bit = 1)]
    pub zooms: Option<Vec<f64>>,
}

/// What a source reports about itself.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceState {
    /// The zoom that the source has loaded, if any.
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
    /// Why the source failed, or none.
    pub error: Option<ErrorKind>,
}

/// Where a map draws.
#[ffi::union(sized, c_kind = "surface_kind")]
#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Surface {
    /// Nowhere, until it gets a surface.
    Detached = 0,
    /// Around a point.
    Anchored(LatLng) = 1,
}

/// What a map shows and follows.
#[ffi::record(sized)]
pub struct MapStatus {
    /// Where the map draws.
    pub surface: Surface,
    /// The map that this one follows, if any.
    pub leader: Option<Map>,
}

/// A window of the host's that a map draws into, by its platform's objects.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeWindow {
    /// The window.
    pub window: NativePointer,
    /// The window's display, or none for the platform's default one.
    pub display: Option<NativePointer>,
    /// The texture that the window shows, or none.
    pub texture: Option<NativeId<u32>>,
    /// The canvas of the window's page, or none.
    pub canvas: Option<WebObject>,
}

/// A map.
#[ffi::object]
#[derive(Clone)]
pub struct Map(Arc<MapState>);

/// What a [`Map`] holds.
#[derive(Default)]
pub struct MapState {
    surface: Mutex<Option<LatLng>>,
    center: Mutex<LatLng>,
    zoom: Mutex<Option<f64>>,
    debug: Mutex<u64>,
    padding: Mutex<(Option<f64>, Option<f64>)>,
    leader: Mutex<Option<Map>>,
    window: Mutex<Option<NativeWindow>>,
}

#[ffi::export]
impl Map {
    /// Creates a map.
    pub fn new(surface: Surface) -> Result<Self, Error> {
        let anchor = match surface {
            Surface::Detached => None,
            Surface::Anchored(anchor) => Some(anchor),
        };
        let state = MapState { surface: Mutex::new(anchor), ..MapState::default() };
        Ok(Self(Arc::new(state)))
    }

    /// Moves the camera.
    pub fn jump_to(&self, options: CameraOptions) -> Result<(), Error> {
        if let Some(center) = options.center {
            *self.0.center.lock() = center;
        }
        *self.0.padding.lock() = (options.padding.top, options.padding.bottom);
        if let Some(surface) = options.surface {
            *self.0.surface.lock() = match surface {
                Surface::Detached => None,
                Surface::Anchored(anchor) => Some(anchor),
            };
        }
        Ok(())
    }

    /// Pads the camera as [`PaddingOptions`] say.
    pub fn pad(&self, options: PaddingOptions) -> Result<(), Error> {
        if let Some(edges) = options.edges {
            *self.0.padding.lock() = (edges.top, edges.bottom);
        }
        if let Some(zooms) = options.zooms {
            *self.0.zoom.lock() = zooms.into_iter().next();
        }
        Ok(())
    }

    /// Centers the map, or keeps its center for none, at a zoom, or its zoom
    /// for none, and shows overlays, or keeps its overlays for none.
    pub fn set_center(
        &self,
        center: Option<LatLng>,
        zoom: Option<f64>,
        overlays: Option<DebugOverlays>,
    ) -> Result<(), Error> {
        if let Some(center) = center {
            *self.0.center.lock() = center;
        }
        if zoom.is_some() {
            *self.0.zoom.lock() = zoom;
        }
        if let Some(overlays) = overlays {
            *self.0.debug.lock() = overlays.0;
        }
        Ok(())
    }

    /// Reads the map's center.
    pub fn get_center(&self) -> LatLng {
        *self.0.center.lock()
    }

    /// Reads the map's zoom, if it has one.
    #[ffi(c_result = "zoom")]
    pub fn get_zoom(&self) -> Option<f64> {
        *self.0.zoom.lock()
    }

    /// Reads the overlays that the map shows.
    pub fn get_debug(&self) -> DebugOverlays {
        DebugOverlays(*self.0.debug.lock())
    }

    /// Reads a source's state, or none when the map has no such source.
    pub fn get_source_state(&self, id: &str) -> Result<Option<SourceState>, Error> {
        Ok(match id {
            "" => return Err(Error::invalid_argument("id must not be empty")),
            "loaded" => Some(SourceState { zoom: *self.0.zoom.lock(), error: None }),
            "broken" => Some(SourceState { zoom: None, error: Some(ErrorKind::NotFound) }),
            _ => None,
        })
    }

    /// Reads where the map draws.
    pub fn get_surface(&self) -> Surface {
        self.0.surface.lock().map_or(Surface::Detached, Surface::Anchored)
    }

    /// Reads how the camera was last moved, as [`Self::jump_to`] takes it.
    pub fn get_camera(&self) -> CameraOptions {
        let (top, bottom) = *self.0.padding.lock();
        CameraOptions { center: Some(*self.0.center.lock()), padding: Edges { top, bottom }, surface: None }
    }

    /// Reads how the camera was last moved, as [`Self::get_camera`] does,
    /// once the map has applied its earlier commands.
    #[ffi(execution = query)]
    pub fn read_camera(&self) -> Result<Completion<CameraOptions>, Error> {
        Ok(Completion::ready(Ok(self.get_camera())))
    }

    /// Reads what the map shows and follows.
    pub fn get_status(&self) -> MapStatus {
        MapStatus { surface: self.get_surface(), leader: self.get_leader() }
    }

    /// Reads the map that this one follows, if any.
    pub fn get_leader(&self) -> Option<Map> {
        self.0.leader.lock().clone()
    }

    /// Follows another map, or stops following for none.
    pub fn follow(&self, leader: Option<&Map>) -> Result<(), Error> {
        if leader == Some(self) {
            return Err(Error::invalid_argument("a map can't follow itself"));
        }
        *self.0.leader.lock() = leader.cloned();
        Ok(())
    }

    /// Draws into a window from now on.
    pub fn set_window(&self, window: NativeWindow) -> Result<(), Error> {
        *self.0.window.lock() = Some(window);
        Ok(())
    }

    /// Reads the window that the map draws into.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`] when the map has no window.
    pub fn get_window(&self) -> Result<NativeWindow, Error> {
        self.0.window.lock().ok_or_else(|| Error::new(ErrorKind::NotFound, "the map has no window"))
    }
}

/// The most maps at once.
#[ffi::export]
pub fn max_maps() -> u32 {
    16
}
