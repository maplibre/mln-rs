//! A host's wake as a signal: an async iterator of the library's wakes.
//!
//! The host passes a [`Signal`] where the binding surface takes a wake, and
//! the binding gives the library a wake of its own that feeds it, from any of
//! the library's threads and without the GIL. The signal holds at most one
//! item, `None`, which stands for every wake that came since the consumer
//! took the last: wakes that come while one waits add none. Its consumer
//! wakes through the dispatcher, as a stream's does, on the loop that awaits
//! it. A signal ends once its consumer closes it, and wakes that come after
//! are dropped.

use std::sync::Arc;

use mln_ffi_runtime::vocab::Wake;
use pyo3::prelude::*;

use super::stream::{self, Overflow, Sender, Stream};
use super::{Name, value};

/// The wakes that the library sends a host, as an async iterator.
#[pyclass(frozen, module = "mln")]
pub(crate) struct Signal {
    stream: Stream,
    /// What each wake that feeds the signal holds. The signal holds it too,
    /// so that the library's drop of its wakes doesn't end it.
    sender: Arc<Sender>,
}

/// The item of a signal.
#[expect(clippy::unnecessary_wraps, reason = "a stream's items encode fallibly")]
fn none(py: Python<'_>, (): ()) -> PyResult<Bound<'_, PyAny>> {
    Ok(py.None().into_bound(py))
}

/// The wake that `value`, a [`Signal`] or none, names: one that feeds it, or
/// one that's off.
pub(crate) fn decode(value: Option<&Bound<'_, PyAny>>, name: Name<'_>) -> PyResult<Wake> {
    let Some(value) = value.filter(|value| !value.is_none()) else { return Ok(Wake::off()) };
    let signal = value.cast::<Signal>().map_err(|_| value::type_error(value, name, "a Signal or None"))?;
    let sender = Arc::clone(&signal.get().sender);
    Ok(Wake::new(move || sender.send((), none)))
}

#[pymethods]
impl Signal {
    /// A signal that no wake feeds yet.
    #[new]
    fn new() -> Self {
        let (sender, stream) = stream::channel(1, Overflow::DropNewest);
        Self { stream, sender: Arc::new(sender) }
    }

    fn __aiter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    /// `None`, once a wake comes, as a future on the running loop.
    fn __anext__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.stream.__anext__(py)
    }

    /// Ends the signal: later wakes are dropped, and a pending wait ends.
    #[expect(clippy::unused_async, reason = "Python awaits `aclose`")]
    async fn aclose(slf: Py<Self>) {
        slf.get().stream.close();
    }

    /// Returns the signal.
    #[expect(clippy::unused_async, clippy::unused_async_trait_impl, reason = "Python awaits `__aenter__`")]
    async fn __aenter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    /// Ends the signal, as `aclose` does.
    #[expect(clippy::unused_async, reason = "Python awaits `__aexit__`")]
    async fn __aexit__(slf: Py<Self>, _exc_type: Py<PyAny>, _exc: Py<PyAny>, _traceback: Py<PyAny>) {
        slf.get().stream.close();
    }
}

/// For the binding's own tests: a wake, as a function that takes one makes
/// it, which `notify` calls as the library would.
#[pyclass(frozen, module = "mln")]
pub(crate) struct Notifier(Wake);

#[pymethods]
impl Notifier {
    /// Calls the wake, with the GIL released, as a library thread would.
    fn notify(&self, py: Python<'_>) {
        py.detach(|| self.0.notify());
    }
}

/// For the binding's own tests: the wake that feeds `signal`, which may be
/// none.
#[pyfunction]
#[pyo3(signature = (signal))]
pub(crate) fn wake(signal: &Bound<'_, PyAny>) -> PyResult<Notifier> {
    decode(Some(signal), Name::Arg("signal")).map(Notifier)
}
