//! What the binding's own tests call (`testing*` in the native table), to
//! check the runtime's streams, signals and promises without the library's
//! work. Each sends from a thread of its own, as a library thread would, or
//! in the browser build, which has one thread, from the call itself, as the
//! library's own tasks there do.

use mln_runtime::Completion;
use mln_style::error::Error;

use super::stream::{self, Overflow};
use super::{Args, Cx, JsResult, Name, Value, completion, value, wake};

#[expect(clippy::needless_pass_by_value, reason = "a stream's encoder takes its item")]
fn text(cx: &mut Cx, item: String) -> JsResult<Value> {
    cx.string(&item)
}

/// `testingStream(capacity, overflow, items)`: a stream of `items`, strings,
/// which a source sends at once into a stream of `capacity` that overflows
/// as `overflow`, "drop-oldest", "drop-newest" or "fail", says, and then
/// ends.
pub(crate) fn stream(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let capacity: usize = value::decode(cx, &args.get(0), Name::Arg("capacity"))?;
    let overflow: String = value::decode(cx, &args.get(1), Name::Arg("overflow"))?;
    let overflow = match overflow.as_str() {
        "drop-oldest" => Overflow::DropOldest,
        "drop-newest" => Overflow::DropNewest,
        "fail" => Overflow::Fail,
        _ => return Err(value::type_error(cx, Name::Arg("overflow"), "drop-oldest, drop-newest or fail")),
    };
    let items: Vec<String> = value::list(cx, &args.get(2), Name::Arg("items"), value::decode)?;
    let (sender, stream) = stream::channel(capacity, overflow);
    on_library_thread(move || {
        for item in items {
            sender.send(item, text);
        }
    });
    stream::open(cx, stream)
}

/// `testingRegistered(items, failure?)`: a stream of `items`, whose callback
/// a command registered and the library dropped since: the command
/// succeeded, or failed with `failure`.
pub(crate) fn registered(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let items: Vec<String> = value::list(cx, &args.get(0), Name::Arg("items"), value::decode)?;
    let failure: Option<String> =
        value::optional(cx, &args.get(1), |cx, failure| value::decode(cx, failure, Name::Arg("failure")))?;
    let (sender, stream) = stream::channel(items.len().max(1), Overflow::Fail);
    for item in items {
        sender.send(item, text);
    }
    drop(sender);
    let result = failure.map_or(Ok(()), |message| Err(Error::failed(message)));
    stream::open(cx, stream.registered_by(Completion::ready(result)))
}

/// `testingWake(signal, count)`: feeds `signal` `count` wakes from another
/// thread, as the library would.
pub(crate) fn wake(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let wake = wake::decode(cx, &args.get(0), Name::Arg("signal"))?;
    let count: u32 = value::decode(cx, &args.get(1), Name::Arg("count"))?;
    on_library_thread(move || {
        for _ in 0..count {
            wake.notify();
        }
    });
    cx.undefined()
}

/// `testingReady(value)`: a promise of `value`, a string, which a thread
/// completes as the library's would.
pub(crate) fn ready(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let text: String = value::decode(cx, &args.get(0), Name::Arg("value"))?;
    let (completion, complete) = Completion::channel();
    let promise = completion::promise(cx, completion, |cx, text: String| cx.string(&text))?;
    on_library_thread(move || complete(Ok(text)));
    Ok(promise)
}

/// `testingFailed(message)`: a promise that a thread rejects with a
/// `MapLibreError` with kind "failed" and `message`.
pub(crate) fn failed(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let message: String = value::decode(cx, &args.get(0), Name::Arg("message"))?;
    let (completion, complete) = Completion::channel();
    let promise = completion::promise(cx, completion, value::undefined_of)?;
    on_library_thread(move || complete(Err(Error::failed(message))));
    Ok(promise)
}

/// Runs `work` as the library would: on a thread of its own, which it waits
/// for, or in the browser build, on the instance's one thread.
fn on_library_thread(work: impl FnOnce() + Send) {
    #[cfg(not(target_family = "wasm"))]
    std::thread::scope(|scope| {
        scope.spawn(work);
    });
    #[cfg(target_family = "wasm")]
    work();
}
