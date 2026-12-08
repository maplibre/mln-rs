//! The mechanics that the generated code shares.
//!
//! No library thread ever waits for the interpreter: a call into the library
//! releases the GIL ([`call`]), and what the library's threads hand back, a
//! completion's result or a stream's or signal's wake, goes through the
//! module's one dispatcher thread ([`dispatch`]), which alone takes the GIL
//! for them and stops before the interpreter finalizes. Values cross by copy.
//!
//! - [`dispatch`]: the dispatcher thread.
//! - [`completion`]: a completion as the future of a coroutine.
//! - [`stream`]: a stream callback's calls as an async iterator.
//! - [`object`]: an object's handle, and the one Python object of each.
//! - [`value`]: the binding vocabulary's values in Python's types.
//! - [`wake`]: a host's wake as a signal that it iterates.

pub(crate) mod completion;
pub(crate) mod dispatch;
pub(crate) mod object;
pub(crate) mod stream;
pub(crate) mod value;
pub(crate) mod wake;

use core::fmt;

use mln_style::error::Error;
use pyo3::prelude::*;

/// Sets the module up: its started, stream and signal types, the `_testing` submodule
/// of the binding's own tests, the dispatcher's stop when the interpreter
/// exits, and a new dispatcher in a forked child.
pub(crate) fn init(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<completion::Started>()?;
    module.add_class::<stream::Stream>()?;
    module.add_class::<wake::Signal>()?;
    let testing = PyModule::new(py, "_testing")?;
    testing.add_function(wrap_pyfunction!(stream::synthetic, &testing)?)?;
    testing.add_function(wrap_pyfunction!(stream::registered, &testing)?)?;
    testing.add_function(wrap_pyfunction!(wake::wake, &testing)?)?;
    testing.add_function(wrap_pyfunction!(completion::ready, &testing)?)?;
    module.add_submodule(&testing)?;
    let stop = wrap_pyfunction!(dispatch::stop, module)?;
    py.import("atexit")?.call_method1("register", (stop,))?;
    // Windows has no fork.
    let os = py.import("os")?;
    if os.hasattr("register_at_fork")? {
        let kwargs = pyo3::types::PyDict::new(py);
        kwargs.set_item("after_in_child", wrap_pyfunction!(dispatch::forget, module)?)?;
        os.call_method("register_at_fork", (), Some(&kwargs))?;
    }
    Ok(())
}

/// Calls the library with the GIL released, so that none of the library's
/// threads waits for the interpreter while this one waits for them, and
/// raises its error, or a panic in it as [`Error::failed`], as the exception
/// of its kind.
pub(crate) fn call<T: Send>(py: Python<'_>, work: impl FnOnce() -> Result<T, Error> + Send) -> PyResult<T> {
    mln_ffi_runtime::logging::install();
    py.detach(|| {
        mln_engine::exec::panic::catch(work).unwrap_or_else(|message| Err(mln_ffi_runtime::panicked(&message)))
    })
    .map_err(|error| raise(py, error))
}

/// The exception of `error`'s kind, from `mln.errors`, with its message.
pub(crate) fn raise(py: Python<'_>, error: Error) -> PyErr {
    crate::generated::errors::exception(py, error)
}

/// How an error names the value that it is about: an argument, or a field or
/// item within one, as `camera.center.latitude` or `textures[2]`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Name<'a> {
    Arg(&'a str),
    Field(&'a Name<'a>, &'a str),
    Item(&'a Name<'a>, usize),
}

impl Name<'_> {
    /// The name of the field `field` of this value.
    pub(crate) fn field<'a>(&'a self, field: &'a str) -> Name<'a> {
        Name::Field(self, field)
    }
}

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Name::Arg(name) => f.write_str(name),
            Name::Field(owner, field) => write!(f, "{owner}.{field}"),
            Name::Item(list, index) => write!(f, "{list}[{index}]"),
        }
    }
}
