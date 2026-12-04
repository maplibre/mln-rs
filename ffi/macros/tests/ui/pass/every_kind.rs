//! An item of every kind, which the macros accept.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use std::collections::HashSet;
use std::sync::Arc;

use mln_ffi_macros as ffi;
use vocab::{Completion, Error, Json};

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
}

/// Where a session draws.
#[ffi::union]
#[repr(u32)]
pub enum Target {
    #[ffi(platforms(macos, ios))]
    Offscreen(Size) = 1,
}

/// A platform's handle.
#[ffi::newtype]
pub struct Handle(pub u64);

/// The most sessions at once.
#[ffi::constant]
pub const MAX_SESSIONS: u32 = 8;

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session(Arc<u32>);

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

    /// Reads the session's state.
    #[ffi(execution = query)]
    pub fn read(&self) -> Result<Completion<Json>, Error> {
        Err(Error::invalid_argument("never read"))
    }
}

/// Receives a message.
#[ffi::callback(reentrant = false, stream(capacity = 8, overflow = drop_oldest, item = Message))]
pub trait MessageCallback: Send + Sync {
    fn message(&self, severity: Severity, text: &str, session: &Session);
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
#[ffi(c_name = "message_set_handler")]
pub fn set_handler(handler: MessageHandler) {}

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
    assert!(FilterRules { hosts: vec!["example.org".to_owned()] }.allows("https://example.org/a"));
}
