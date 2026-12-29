//! Map generations and failure reporting for commands submitted without a reply.

use crate::host::error::Error;
use crate::host::types::MLN_STATUS_CANCELLED;
use crate::log_target;

/// The generations that a map command's completion reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Generations {
    /// The first map snapshot generation that includes the change.
    pub(crate) snapshot: u64,
    /// The first render update generation that includes the change.
    pub(crate) render_update: u64,
}

/// Zero-allocation runtime [`Reply`](crate::Reply) for fire-and-forget
/// commands: ignores success and logs non-cancellation failures.
pub(crate) fn discard_reply<T>() -> crate::Reply<T> {
    crate::Reply::discard(|error| log_discarded(&error.into()))
}

/// Logs the failure of a command whose caller passed no completion as one
/// warning, so it isn't lost. A cancellation isn't logged.
pub(crate) fn log_discarded(error: &Error) {
    let status = error.status();
    if status != MLN_STATUS_CANCELLED {
        tracing::warn!(target: log_target::GENERAL, status, error = error.message(), "discarded command failed");
    }
}

#[cfg(test)]
pub(crate) mod tests {
    /// The general warnings that `body` logs on this thread with "discarded
    /// command failed".
    pub(crate) fn discard_warnings(body: impl FnOnce()) -> Vec<String> {
        use mln_rpc::api::events::{LogEvent, LogSeverity};

        use crate::host::logging::tests::{LogState, records, synchronous};
        let _state = LogState::take();
        let mut client = synchronous();
        body();
        records(&mut client, "discarded command failed")
            .into_iter()
            .filter(|seen| (seen.severity, seen.event) == (LogSeverity::Warning, LogEvent::General))
            .map(|seen| seen.message)
            .collect()
    }

    #[test]
    fn cancellation_is_not_a_discarded_command_failure() {
        let warnings = discard_warnings(|| {
            super::log_discarded(&crate::host::error::Error::new(
                mln_style::error::ErrorKind::Cancelled,
                "map released",
            ));
        });
        assert_eq!(warnings, Vec::<String>::new());
    }
}
