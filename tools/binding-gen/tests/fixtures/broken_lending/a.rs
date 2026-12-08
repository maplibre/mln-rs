//! Broken lent values.

/// No levels at all.
#[ffi::constant]
pub const NO_LEVELS: u32 = 0;

/// Levels in a list of no capacity.
#[ffi::record]
pub struct Empty {
    #[ffi(capacity = NO_LEVELS)]
    pub levels: Vec<u16>,
}

/// Levels in a list of an unknown capacity.
#[ffi::record]
pub struct Unknown {
    #[ffi(capacity = MAX_LEVELS)]
    pub levels: Vec<u16>,
}

/// A named place.
#[ffi::record(sized)]
pub struct Place {
    pub name: String,
}

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session(Arc<Inner>);

#[ffi::export]
impl Session {
    /// The names of `ids`.
    #[ffi(result_len = ids, c_result = "names")]
    pub fn names(&self, ids: &[u64]) -> Vec<String> {}

    /// The places of `ids`.
    #[ffi(result_len = ids, c_result = "places")]
    pub fn places(&self, ids: &[u64]) -> Vec<Place> {}

    /// The session's last place, which ends the session.
    pub fn finish(self) -> Place {}
}

/// The session's place, which no receiver lends.
#[ffi::export]
pub fn place() -> Result<Place, Error> {}
