//! The module.

/// A point.
#[ffi::record(sized)]
pub struct Point {
    pub x: f64,
}

/// A mode.
#[ffi::options]
#[derive(Default)]
pub struct Mode {
    pub on: bool,
}

/// A session.
#[ffi::object]
pub struct Session(Arc<Inner>);

/// Moves a point, which it borrows.
#[ffi::export]
pub fn move_point(point: &Point) {}

/// Sets a mode, or none.
#[ffi::export]
pub fn set_mode(mode: Option<Mode>) {}

/// Reads a mode, or none.
#[ffi::export]
pub fn get_mode() -> Option<Mode> {}

/// A session, as a stream yields it.
#[ffi::record]
pub struct SessionMessage {
    pub session: Session,
}

/// Receives a session, which it takes.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = SessionMessage))]
pub trait SessionCallback: Send + Sync {
    fn call(&self, session: Session);
}
