//! The errors of the Zig binding of mln-rs's C API: one for each failing
//! status. `support` re-exports them, as the binding does.
//!
//! Generated from mln-rs's binding model by `binding-gen emit zig`; don't edit
//! it.

const c = @import("c");

/// The errors of a call or of a completion, one for each failing
/// `mln_status`.
pub const Error = error{
    /// An argument is invalid, such as malformed JSON or a value out of range.
    InvalidArgument,
    /// The call doesn't fit the current state, such as adding a layer to a
    /// style that hasn't loaded.
    InvalidState,
    /// The call came from a thread that can't make it.
    WrongThread,
    /// The platform, the build or the render target lacks the feature.
    Unsupported,
    /// The library or the platform hit an error, such as a malformed tile or a
    /// failed graphics driver call. A status that this binding doesn't know is
    /// this error too.
    Failed,
    /// The work stopped before it finished, such as when its owner went away.
    Cancelled,
    /// Another call is still using the same object.
    Busy,
    /// The render target can't be drawn to anymore.
    TargetLost,
    /// Nothing has the given ID.
    NotFound,
    /// Something already has the given ID.
    AlreadyExists,
};

/// The error of a failing status, or null for `MLN_STATUS_OK`.
pub fn errorOf(status: c.mln_status) ?Error {
    return switch (status) {
        c.MLN_STATUS_OK => null,
        c.MLN_STATUS_INVALID_ARGUMENT => error.InvalidArgument,
        c.MLN_STATUS_INVALID_STATE => error.InvalidState,
        c.MLN_STATUS_WRONG_THREAD => error.WrongThread,
        c.MLN_STATUS_UNSUPPORTED => error.Unsupported,
        c.MLN_STATUS_NATIVE_ERROR => error.Failed,
        c.MLN_STATUS_CANCELLED => error.Cancelled,
        c.MLN_STATUS_BUSY => error.Busy,
        c.MLN_STATUS_TARGET_LOST => error.TargetLost,
        c.MLN_STATUS_NOT_FOUND => error.NotFound,
        c.MLN_STATUS_ALREADY_EXISTS => error.AlreadyExists,
        else => error.Failed,
    };
}

/// The status of an error, or `MLN_STATUS_OK` for null.
pub fn statusOf(err: ?Error) c.mln_status {
    const value = err orelse return c.MLN_STATUS_OK;
    return switch (value) {
        error.InvalidArgument => c.MLN_STATUS_INVALID_ARGUMENT,
        error.InvalidState => c.MLN_STATUS_INVALID_STATE,
        error.WrongThread => c.MLN_STATUS_WRONG_THREAD,
        error.Unsupported => c.MLN_STATUS_UNSUPPORTED,
        error.Failed => c.MLN_STATUS_NATIVE_ERROR,
        error.Cancelled => c.MLN_STATUS_CANCELLED,
        error.Busy => c.MLN_STATUS_BUSY,
        error.TargetLost => c.MLN_STATUS_TARGET_LOST,
        error.NotFound => c.MLN_STATUS_NOT_FOUND,
        error.AlreadyExists => c.MLN_STATUS_ALREADY_EXISTS,
    };
}
