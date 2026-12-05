//! The wakes that a host takes from the library, as an async iterator.
//!
//! The host passes a `Wake` where the binding surface takes a wake, and
//! the binding gives the library a wake of its own that feeds it, from any of
//! the library's threads. A `Wake` holds at most one item, `undefined`,
//! which stands for every wake that came since the consumer took the last:
//! wakes that come while one waits add none. Its consumer wakes through the
//! dispatcher, as a stream's does, and a waiting `Wake` doesn't keep the
//! environment's loop alive. A `Wake` ends once its consumer ends it, and
//! wakes that come after are dropped.

use core::any::Any;
use std::sync::Arc;

use mln_ffi_runtime::vocab::Wake;

use super::object::{Wrappable, Wrapped};
use super::stream::{self, AsStream, Overflow, Sender, Stream};
use super::{Args, Cx, JsResult, Name, Value, value};

/// The wakes that the library sends a host, as an async iterator.
pub(crate) struct WakeStream {
    stream: Stream,
    /// What each of the library's wakes that feeds it holds. It holds it too,
    /// so that the library's drop of its wakes doesn't end it.
    sender: Arc<Sender>,
}

/// The item of a `Wake`.
fn undefined(cx: &mut Cx, (): ()) -> JsResult<Value> {
    cx.undefined()
}

impl AsStream for WakeStream {
    fn stream(&self) -> &Stream {
        &self.stream
    }
}

impl Wrappable for WakeStream {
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

/// The wake that `value`, a `Wake` or none, names: one that feeds it, or
/// one that's off.
pub(crate) fn decode(cx: &mut Cx, value: &Value, name: Name<'_>) -> JsResult<Wake> {
    let wake = value::optional(cx, value, |cx, value| {
        let wake = cx.unwrap(*value)?.and_then(|wrapped| wrapped.as_any().downcast::<WakeStream>().ok());
        wake.ok_or_else(|| value::type_error(cx, name, "a Wake"))
    })?;
    Ok(match wake {
        Some(wake) => {
            let sender = Arc::clone(&wake.sender);
            Wake::new(move || sender.send((), undefined))
        }
        None => Wake::off(),
    })
}

/// `wakeCreate(wake)`: makes `wake`, a new `Wake`, one that none of the
/// library's wakes feeds yet.
pub(crate) fn create(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let (sender, stream) = stream::channel(1, Overflow::DropNewest);
    let wake = WakeStream { stream, sender: Arc::new(sender) };
    cx.wrap(args.get(0), Wrapped { object: Arc::new(wake), finalize: None })?;
    cx.undefined()
}
