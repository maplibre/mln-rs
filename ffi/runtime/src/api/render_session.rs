//! The life of a render session, its frame demands and results, and the work
//! it runs on its driver.

use std::any::Any;
use std::sync::Arc;

use mln_style::error::{Error, ErrorKind};

use crate::api::map::Map;
use crate::ffi;
use crate::vocab::Completion;

/// A render session: what draws a map's frames into a target, on a GPU
/// device.
#[ffi::object]
#[derive(Clone)]
pub struct RenderSession(Arc<SessionInner>);

/// What a render session and its clones share.
struct SessionInner {
    session: mln_runtime::RenderSession,
    /// The session's map, whose snapshot gives the generations of the
    /// session's queries.
    map: Map,
    /// What the adapter keeps alive while the session lives, such as the
    /// host's wakes.
    _keep_alive: Box<dyn Any + Send + Sync>,
}

/// Disposes of the session unless it was released or disposed, so that
/// dropping the last handle never waits for the session's thread.
impl Drop for SessionInner {
    fn drop(&mut self) {
        // The only error is that the session was released or disposed
        // already.
        let _ = self.session.dispose();
    }
}

#[ffi::export]
impl RenderSession {
    /// Detaches the session from its map and frees its graphics objects.
    ///
    /// Release every acquired frame first. Pending frame demands finish as
    /// their target not being ready. Once the detach completes, the library no
    /// longer uses your graphics objects, and you can attach another session
    /// to the map. Release the session afterward.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the session was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the detach runs.
    #[ffi(execution = operation)]
    pub fn detach(&self) -> Result<Completion<()>, Error> {
        self.0.session.detach()
    }

    /// Releases the session, detaching it first when it is attached.
    ///
    /// Pending frame demands finish as their target not being ready. Once the
    /// release completes, the library no longer uses your graphics objects,
    /// and you can attach another session to the map.
    ///
    /// A session that your graphics thread drives detaches at your next
    /// service of its driver work, so keep servicing it until the release
    /// completes. When the session isn't attached, such as
    /// while it attaches or after it fails, or when you release or dispose its
    /// map before that service, the release abandons it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] while you hold one of the session's
    ///   acquired frames, or when the session was released.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        self.0.session.release()
    }

    /// Releases the session in any state, and finishes in the background.
    ///
    /// Use it from destructors and finalizers, and [`release`](Self::release)
    /// elsewhere. It ends the session as a release does, except that it
    /// abandons a session whose frames you hold, which ends those frames. Keep
    /// servicing a session that your graphics thread drives until its driver
    /// work no longer accepts it. A session that was released
    /// or disposed already is left as it is.
    pub fn dispose(&self) -> Result<(), Error> {
        match self.0.session.dispose() {
            // The only error is that the session was released or disposed
            // already, which leaves nothing to do.
            Err(error) if error.kind == ErrorKind::InvalidState => Ok(()),
            result => result,
        }
    }
}

impl RenderSession {
    /// The session of `session` on `map`, which keeps `keep_alive` alive
    /// while it lives, for adapter code that attaches sessions outside the
    /// binding surface.
    #[must_use]
    pub fn new(session: mln_runtime::RenderSession, map: Map, keep_alive: Box<dyn Any + Send + Sync>) -> Self {
        Self(Arc::new(SessionInner { session, map, _keep_alive: keep_alive }))
    }

    /// The wrapped session of mln-rs's Rust API, for adapter code outside
    /// the binding surface.
    #[must_use]
    pub fn inner(&self) -> &mln_runtime::RenderSession {
        &self.0.session
    }

    /// The session's map.
    #[must_use]
    pub fn map(&self) -> &Map {
        &self.0.map
    }
}

impl std::fmt::Debug for RenderSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RenderSession").field(&self.0.session).finish()
    }
}
