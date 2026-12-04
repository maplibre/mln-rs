//! A completion as the Rust future that a coroutine awaits.
//!
//! A method whose function returns a completion is an `async fn`, which pyo3
//! makes a coroutine on the running asyncio loop. The coroutine awaits
//! [`settle`], whose result arrives through the dispatcher: the library's
//! thread that resolves the completion posts it, and the dispatcher, which
//! holds the GIL, wakes the coroutine, which pyo3 schedules on its loop with
//! `call_soon_threadsafe`. The value is converted to Python's types on the
//! loop's thread as the coroutine resumes. A cancelled coroutine drops the
//! future, and its result with it.

use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::Arc;

use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;

use super::dispatch;

/// The result of `completion`, once the library resolves it.
pub(crate) fn settle<T: Send + 'static>(completion: Completion<T>) -> Settled<T> {
    let slot = Arc::new(Mutex::new(Slot { result: None, waker: None }));
    let filled = Arc::clone(&slot);
    completion.on_complete(move |result| {
        dispatch::post(move |_| {
            let waker = {
                let mut slot = filled.lock();
                slot.result = Some(result);
                slot.waker.take()
            };
            // pyo3's waker takes the GIL, which the dispatcher holds.
            if let Some(waker) = waker {
                waker.wake();
            }
        });
    });
    Settled(slot)
}

struct Slot<T> {
    result: Option<Result<T, Error>>,
    waker: Option<Waker>,
}

/// The future of a completion's result ([`settle`]).
pub(crate) struct Settled<T>(Arc<Mutex<Slot<T>>>);

impl<T> Future for Settled<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.0.lock();
        if let Some(result) = slot.result.take() {
            return Poll::Ready(result);
        }
        slot.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}
