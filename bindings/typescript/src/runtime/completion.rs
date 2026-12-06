//! A completion as a promise.
//!
//! The promise settles on its environment's thread, through the
//! dispatcher, with the completion's value in JavaScript's types or its
//! error as a `MapLibreError`. While it is pending, it keeps the
//! environment's loop alive, as a pending timer would. A function that
//! starts an object gives the object only through its promise, so a start
//! that fails ends the object, as a scope's close would.

use mln_runtime::Completion;
use mln_style::error::Error;

use super::{Cx, JsResult, Value, throw};

/// A promise of `completion`'s value, which `encode` makes a JavaScript
/// value of on the environment's thread.
pub(crate) fn promise<T: Send + 'static>(
    cx: &mut Cx,
    completion: Completion<T>,
    encode: impl FnOnce(&mut Cx, T) -> JsResult<Value> + Send + 'static,
) -> JsResult<Value> {
    settle(cx, completion, move |cx, result| match result {
        Ok(value) => encode(cx, value),
        Err(error) => Err(throw(cx, error)),
    })
}

/// A promise of what `settle` makes of `completion`'s result, on the
/// environment's thread.
fn settle<T: Send + 'static>(
    cx: &mut Cx,
    completion: Completion<T>,
    settle: impl FnOnce(&mut Cx, Result<T, Error>) -> JsResult<Value> + Send + 'static,
) -> JsResult<Value> {
    let (deferred, promise) = cx.promise()?;
    let poster = cx.poster()?;
    poster.hold(cx);
    completion.on_complete(move |result| {
        let held = poster.clone();
        poster.post(move |cx| {
            held.release(cx);
            // A promise that can't settle has no one left to tell.
            let _ = match settle(cx, result) {
                Ok(value) => cx.resolve(deferred, value),
                Err(error) => cx.reject(deferred, error),
            };
        });
    });
    Ok(promise)
}

/// A promise of `object` once `ready` completes, or of `ready`'s error,
/// which ends `object`: the promise was the only way to it.
pub(crate) fn started(cx: &mut Cx, object: Value, ready: Completion<()>) -> JsResult<Value> {
    let object = cx.reference(object, true)?;
    settle(cx, ready, move |cx, result| {
        let value = cx.deref(&object);
        cx.delete(object);
        let value = value?;
        match result {
            Err(error) => {
                if let Some(value) = value
                    && let Some(wrapped) = cx.unwrap(value)?
                {
                    wrapped.close();
                }
                Err(throw(cx, error))
            }
            Ok(()) => match value {
                Some(value) => Ok(value),
                None => cx.undefined(),
            },
        }
    })
}
