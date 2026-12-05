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

/// Work that a host services, even after its release.
#[ffi::object]
pub struct Work(Arc<Inner>);

#[ffi::export]
impl Work {
    /// Ends the work.
    pub fn release(&self) -> Result<Completion<()>, Error> {}

    /// Ends the work in the background, with no end to wait for.
    pub fn dispose(&self) -> Result<(), Error> {}

    /// Runs the work.
    #[ffi(after_release)]
    pub fn service(&self) -> Result<(), Error> {}
}

/// Work that nothing services after its release.
#[ffi::object]
pub struct Job(Arc<Inner>);

#[ffi::export]
impl Job {
    /// Ends the job.
    pub fn release(&self) -> Result<Completion<()>, Error> {}

    /// Ends the job in the background, with an end that no method waits for.
    pub fn dispose(&self) -> Result<Completion<()>, Error> {}
}
