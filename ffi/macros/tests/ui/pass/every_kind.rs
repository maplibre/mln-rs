//! An item of every kind, which the macros accept.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use std::collections::HashSet;
use std::sync::Arc;

use mln_ffi_macros as ffi;
use vocab::{Completion, Error, ErrorKind, Json, NativeId, Started, Wake};

mod external {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u32)]
    pub enum Mode {
        On = 1,
        Off = 2,
    }
}

/// The severity of a message.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Severity {
    None = 0,
    Info = 1,
    Warning = 2,
}

/// A set of severities.
#[ffi::flags(of = Severity, offset = 1, constants(
    /// Every severity.
    ALL = [Info, Warning],
))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Severities(u32);

/// Debug overlays, of their own bits.
#[ffi::flags(
    bits(
        /// Tile borders.
        TILE_BORDERS = 0,
        /// Collision boxes.
        COLLISION = 40,
    ),
    constants(
        /// Every overlay.
        ALL = [TILE_BORDERS, COLLISION],
    ),
    c_bit_prefix = "overlay",
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlays(u64);

/// A mode, mirrored from another module.
#[ffi::remote(crate::external::Mode)]
#[repr(u32)]
pub enum Mode {
    On = 1,
    Off = 2,
}

/// A size.
#[ffi::record(sized)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// A source's state.
#[ffi::record(c_mask = "source_state", c_receiver = "state")]
pub struct SourceState {
    /// The zoom, if known.
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
    /// Why the source failed, if it did.
    #[ffi(bit = 1)]
    pub error: Option<ErrorKind>,
    pub attribution: Option<String>,
}

/// Padding, as a field.
#[ffi::options(unsized, c_mask = "edge")]
#[derive(Default)]
pub struct Edges {
    #[ffi(bit = 0)]
    pub top: Option<f64>,
}

/// The settings of a new session.
#[ffi::options]
#[derive(Default)]
pub struct SessionOptions {
    /// The zoom, if any.
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
    pub label: Option<String>,
    pub tags: Vec<String>,
    #[ffi(c_count = "seed_length")]
    pub seed: Vec<u8>,
    pub edges: Edges,
}

/// Where a session draws.
#[ffi::union(sized, c_kind = "target_kind")]
#[repr(u32)]
pub enum Target {
    /// Nowhere.
    Nowhere = 0,
    #[ffi(platforms(macos, ios))]
    Offscreen(Size) = 1,
}

/// A platform's handle.
#[ffi::newtype]
pub struct Handle(pub u64);

/// A platform object's ID, which holds none as 0.
#[ffi::newtype]
pub struct ObjectId(pub NativeId<u64>);

/// What a session's surface names.
#[ffi::record]
pub struct SurfaceIds {
    pub surface: ObjectId,
    /// The depth surface, if there is one.
    pub depth: Option<ObjectId>,
}

/// The most sessions at once.
#[ffi::constant]
pub const MAX_SESSIONS: u32 = 8;

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session(Arc<u32>);

/// A view of a session, which keeps it in place while the view lives.
#[ffi::object(c_release = "session_view_end")]
#[derive(Clone)]
pub struct SessionView(Arc<u32>);

#[ffi::export]
impl Session {
    /// Creates a session.
    pub fn create(options: SessionOptions) -> Result<Self, Error> {
        Ok(Self(Arc::new(0)))
    }

    /// Labels the session, from another one's data.
    pub fn label(&self, label: &str, other: &Session, data: &[u8]) -> Size {
        Size { width: 0, height: 0 }
    }

    /// Ends the session and hands its work to `other`.
    pub fn merge_into(self, other: Session) -> Result<(), Error> {
        Ok(())
    }

    /// Moves the session, or keeps its place.
    pub fn move_to(&self, zoom: Option<f64>, size: Option<Size>, target: Option<Target>, other: Option<&Session>) {}

    /// Reads the session's zoom, if any.
    #[ffi(c_result = "zoom")]
    pub fn zoom(&self) -> Option<f64> {
        None
    }

    /// Reads the session's severity.
    pub fn severity(&self) -> Option<Severity> {
        None
    }

    /// Reads a source's state.
    pub fn source(&self, id: &str) -> Result<Option<SourceState>, Error> {
        Ok(None)
    }

    /// Reads the session's state.
    #[ffi(execution = query)]
    pub fn read(&self) -> Result<Completion<Json>, Error> {
        Err(Error::invalid_argument("never read"))
    }

    /// Starts a session that's ready once its work has run.
    #[ffi(execution = operation)]
    pub fn start() -> Result<Started<Self>, Error> {
        Err(Error::invalid_argument("never started"))
    }

    /// Measures each of `ids`.
    #[ffi(result_len = ids, c_result = "sizes")]
    pub fn measure(&self, ids: &[u64]) -> Vec<u64> {
        ids.to_vec()
    }

    /// Begins a view of the session.
    pub fn begin_view(&self) -> SessionView {
        SessionView(Arc::new(0))
    }

    /// Reads the session's zoom levels.
    pub fn levels(&self) -> Levels {
        Levels { zooms: Vec::new() }
    }
}

#[ffi::export]
impl SessionView {
    /// Ends the view's session, once the view's work is done.
    #[ffi(retires)]
    pub fn finish(&self, surface: SurfaceIds) -> Result<(), Error> {
        Ok(())
    }
}

/// The zoom levels of a session, at most [`MAX_SESSIONS`].
#[ffi::record]
pub struct Levels {
    #[ffi(capacity = MAX_SESSIONS)]
    pub zooms: Vec<u16>,
}

/// Receives a message.
#[ffi::callback(reentrant = false, stream(capacity = 8, overflow = drop_oldest, item = Message))]
pub trait MessageCallback: Send + Sync {
    fn message(&self, severity: Severity, code: Option<i64>, text: &str, session: &Session);
}

/// A message, as a [`MessageCallback`]'s stream yields it.
#[ffi::record]
pub struct Message {
    pub severity: Severity,
    #[ffi(bit = 0)]
    pub code: Option<i64>,
    pub text: String,
    pub session: Session,
}

/// Receives messages in batches.
#[ffi::callback(stream(capacity = 8, overflow = fail, item = Message, batch))]
pub trait MessageBatchCallback: Send + Sync {
    fn messages(&self, messages: &[Message]);
}

/// A message callback, for [`set_handler`].
#[ffi::registration]
pub struct MessageHandler {
    pub callback: Box<dyn MessageCallback>,
    pub severities: Severities,
}

/// Decides whether a request may go to `url`.
#[ffi::callback(synchronous, rules = FilterRules)]
pub trait Filter: Send + Sync {
    fn allows(&self, url: &str) -> bool;
}

/// The hosts that requests may go to.
#[ffi::record]
pub struct FilterRules {
    pub hosts: Vec<String>,
}

impl Filter for FilterRules {
    fn allows(&self, url: &str) -> bool {
        self.hosts.iter().any(|host| url.contains(host.as_str()))
    }
}

/// Sends messages to a handler.
#[ffi::export]
#[ffi(c_name = "message_set_handler", stream = "messages")]
pub fn set_handler(handler: MessageHandler) {}

/// Picks a session's zoom, without rules for hosts that can't run it.
#[ffi::callback(synchronous)]
pub trait ZoomPicker: Send + Sync {
    fn zoom(&self, label: &str) -> f64;
}

/// A zoom picker, or none.
#[ffi::registration]
pub struct ZoomPicking {
    pub callback: Option<Box<dyn ZoomPicker>>,
}

/// How a session picks its zoom.
#[ffi::options]
#[derive(Default)]
pub struct ZoomOptions {
    pub picker: Option<ZoomPicking>,
    pub wake: Wake,
}

/// The most sessions on this platform.
#[ffi::export]
pub fn session_limit() -> u32 {
    MAX_SESSIONS
}

fn main() {
    let session = Session(Arc::new(0));
    let clone = session.clone();
    assert!(session == clone);
    assert!(session != Session(Arc::new(0)));
    assert_eq!(HashSet::from([session, clone]).len(), 1);

    let severities: Severities = [Severity::Info, Severity::Warning].into_iter().collect();
    assert_eq!(severities, Severities::ALL);
    assert!(!Severities::of(Severity::None).contains(Severity::None));
    assert!(Severities::from_bits(1 << 5, "severities").is_err());

    let mut overlays = Overlays::TILE_BORDERS;
    overlays.insert(Overlays::COLLISION);
    assert_eq!(overlays, Overlays::ALL);
    assert_eq!(overlays.bits(), 1 | 1 << 40);
    assert!(overlays.contains(Overlays::COLLISION));
    overlays.remove(Overlays::TILE_BORDERS);
    assert!(!overlays.contains(Overlays::ALL));
    assert!(Overlays::from_bits(1 << 2, "overlays").is_err());
    assert_eq!(Overlays::from_bits_truncate(u64::MAX), Overlays::ALL);
    assert!(FilterRules { hosts: vec!["example.org".to_owned()] }.allows("https://example.org/a"));
}
