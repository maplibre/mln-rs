//! A host's wake as a signal: an async iterator of the library's wakes.
//!
//! The host passes a `Signal` where the binding surface takes a wake, and
//! the binding gives the library a wake of its own that feeds it, from any of
//! the library's threads. The signal holds at most one item, `undefined`,
//! which stands for every wake that came since the consumer took the last:
//! wakes that come while one waits add none. Its consumer wakes through the
//! dispatcher, as a stream's does, and a waiting signal doesn't keep the
//! environment's loop alive. A signal ends once its consumer ends it, and
//! wakes that come after are dropped.

use core::any::Any;
use std::sync::Arc;

use mln_ffi_runtime::vocab::Wake;

use super::napi::Wrapped;
use super::object::Wrappable;
use super::stream::{self, AsStream, Overflow, Sender, Stream};
use super::{Args, Cx, JsResult, Name, Value, value};

/// The wakes that the library sends a host, as an async iterator.
pub(crate) struct Signal {
    stream: Stream,
    /// What each wake that feeds the signal holds. The signal holds it too,
    /// so that the library's drop of its wakes doesn't end it.
    sender: Arc<Sender>,
}

/// The item of a signal.
fn undefined(cx: &mut Cx, (): ()) -> JsResult<Value> {
    cx.undefined()
}

impl AsStream for Signal {
    fn stream(&self) -> &Stream {
        &self.stream
    }
}

impl Wrappable for Signal {
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn is_live(&self) -> bool {
        self.stream.is_live()
    }

    fn close(&self) {
        self.stream.close();
    }
}

/// The wake that `value`, a `Signal` or none, names: one that feeds it, or
/// one that's off.
pub(crate) fn decode(cx: &mut Cx, value: &Value, name: Name<'_>) -> JsResult<Wake> {
    let signal = value::optional(cx, value, |cx, value| {
        let signal = cx.unwrap(*value)?.and_then(|wrapped| wrapped.as_any().downcast::<Signal>().ok());
        signal.ok_or_else(|| value::type_error(cx, name, "a Signal"))
    })?;
    Ok(match signal {
        Some(signal) => {
            let sender = Arc::clone(&signal.sender);
            Wake::new(move || sender.send((), undefined))
        }
        None => Wake::off(),
    })
}

/// `signalCreate(signal)`: makes `signal`, a new `Signal`, one that no wake
/// feeds yet.
pub(crate) fn create(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let (sender, stream) = stream::channel(1, Overflow::DropNewest);
    let signal = Signal { stream, sender: Arc::new(sender) };
    cx.wrap(args.get(0), Wrapped { object: Arc::new(signal), finalize: None })?;
    cx.undefined()
}
