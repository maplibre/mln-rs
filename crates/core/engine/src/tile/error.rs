/// An error reading tile data: a layer, a feature or a feature's geometry
/// that can't be decoded.
#[cfg(not(target_family = "wasm"))]
#[derive(Debug, thiserror::Error)]
pub enum TileError {
    /// A tile, layer or feature fast-mvt can't decode, or a feature's
    /// malformed tags.
    #[error(transparent)]
    Mvt(#[from] fast_mvt::MvtError),
    /// A feature's geometry that can't be decoded.
    #[error("{0}")]
    Geometry(String),
    /// An index past the end.
    #[error(transparent)]
    OutOfRange(#[from] mln_style::feature::OutOfRange),
}

/// Zero-sized tile error on `wasm32`, avoiding `fast_mvt::MvtError`/`buffa`
/// `Display` formatting and `Result<_, TileError>` drop glue.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug)]
pub struct TileError;

impl TileError {
    /// The error for index `n` of a list of `size` elements.
    #[must_use]
    pub(crate) fn out_of_range(n: usize, size: usize) -> TileError {
        #[cfg(target_family = "wasm")]
        {
            let _ = (n, size);
            TileError
        }
        #[cfg(not(target_family = "wasm"))]
        {
            TileError::OutOfRange(mln_style::feature::OutOfRange { index: n, len: size })
        }
    }

    #[must_use]
    #[cfg_attr(
        target_family = "wasm",
        expect(clippy::needless_pass_by_value, reason = "API parity with native TileError::geometry")
    )]
    pub(crate) fn geometry(msg: impl Into<String>) -> TileError {
        #[cfg(target_family = "wasm")]
        {
            let _ = msg;
            TileError
        }
        #[cfg(not(target_family = "wasm"))]
        {
            TileError::Geometry(msg.into())
        }
    }
}

#[cfg(target_family = "wasm")]
impl std::fmt::Display for TileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("tile error")
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for TileError {}

#[cfg(target_family = "wasm")]
impl From<()> for TileError {
    #[inline]
    fn from((): ()) -> Self {
        TileError
    }
}

#[cfg(target_family = "wasm")]
impl From<mln_style::feature::OutOfRange> for TileError {
    #[inline]
    fn from(_: mln_style::feature::OutOfRange) -> Self {
        TileError
    }
}

impl From<TileError> for mln_style::error::Error {
    fn from(error: TileError) -> Self {
        #[cfg(target_family = "wasm")]
        {
            let _ = error;
            crate::eng_err!(Failed, "tile error")
        }
        #[cfg(not(target_family = "wasm"))]
        {
            mln_style::error::Error::failed(error.to_string())
        }
    }
}
