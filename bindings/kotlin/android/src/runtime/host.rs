//! What Kotlin hands the library to call: a call's completion, a stream's
//! sink, a synchronous callback and a wake. Each holds a global reference to
//! its Kotlin object, which the library calls on its own threads
//! ([`vm::with_env`]) with the values that cross as bytes ([`wire`]).
//!
//! The Kotlin objects are the binding's own (`JniCompletion`, `JniSink`,
//! `JniCallback` and a `Runnable`), whose methods never throw: each catches
//! what the caller's code throws, and reports it.

use jni::objects::{Global, JByteArray, JObject, JValue};
use jni::{Env, jni_sig, jni_str};
use mln_ffi_runtime::vocab::Wake;
use mln_style::error::Error;

use super::vm;
use super::wire::{Decode, Encode, Reader, Writer};

/// The completion of a call that the library completes later.
pub(crate) struct Completion(Global<JObject<'static>>);

impl Completion {
    pub(crate) fn new(target: Global<JObject<'static>>) -> Self {
        Self(target)
    }

    /// Completes the call as `completion` does, once it does.
    pub(crate) fn follow<T: Encode + Send + 'static>(self, completion: mln_runtime::Completion<T>) {
        completion.on_complete(move |result| self.settle(result));
    }

    /// Completes the call with `result`, which `encode` writes the value of.
    #[expect(dead_code, reason = "no call of the surface completes with an object yet")]
    pub(crate) fn follow_with<T: Send + 'static>(
        self,
        completion: mln_runtime::Completion<T>,
        encode: impl FnOnce(&T, &mut Writer) + Send + 'static,
    ) {
        completion.on_complete(move |result| {
            let result = result.map(|value| {
                let mut writer = Writer::new();
                encode(&value, &mut writer);
                writer
            });
            self.end(result);
        });
    }

    /// Completes the call with `result`.
    pub(crate) fn settle<T: Encode>(self, result: Result<T, Error>) {
        self.end(result.map(|value| Writer::of(&value)));
    }

    fn end(self, result: Result<Writer, Error>) {
        vm::with_env(|env| match result {
            Ok(value) => {
                let value = env.byte_array_from_slice(&value.into_bytes())?;
                env.call_method(&self.0, jni_str!("complete"), jni_sig!("([B)V"), &[JValue::Object(&value)])?;
                Ok(())
            }
            Err(error) => {
                let status = crate::generated::errors::status(error.kind);
                let message = env.new_string(&error.message)?;
                env.call_method(
                    &self.0,
                    jni_str!("fail"),
                    jni_sig!("(ILjava/lang/String;)V"),
                    &[JValue::Int(status), JValue::Object(&message)],
                )?;
                Ok(())
            }
        });
    }
}

/// The sink of a stream callback's calls, which Kotlin's flow collects.
/// Dropping it, as the library does once it releases the registration, ends
/// the stream.
pub(crate) struct Sink(Global<JObject<'static>>);

impl Sink {
    pub(crate) fn new(target: Global<JObject<'static>>) -> Self {
        Self(target)
    }

    /// Queues the item of a call, whose arguments `write` writes, for the
    /// stream.
    pub(crate) fn send(&self, write: impl FnOnce(&mut Writer)) {
        let mut writer = Writer::new();
        write(&mut writer);
        self.deliver(jni_str!("send"), writer);
    }

    /// Queues each of `items` for the stream, in order.
    pub(crate) fn send_all<T: Encode>(&self, items: &[T]) {
        self.deliver(jni_str!("sendAll"), Writer::of(items));
    }

    fn deliver(&self, method: &jni::strings::JNIStr, value: Writer) {
        vm::with_env(|env| {
            let value = env.byte_array_from_slice(&value.into_bytes())?;
            env.call_method(&self.0, method, jni_sig!("([B)V"), &[JValue::Object(&value)])?;
            Ok(())
        });
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        vm::with_env(|env| {
            env.call_method(&self.0, jni_str!("released"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }
}

/// A synchronous callback, which the library calls on its thread and waits
/// for.
pub(crate) struct Callback(Global<JObject<'static>>);

impl Callback {
    pub(crate) fn new(target: Global<JObject<'static>>) -> Self {
        Self(target)
    }

    /// Calls the callback with the arguments that `write` writes, and
    /// returns its result, or the result's default when the callback threw,
    /// which Kotlin reported, or can't be called.
    pub(crate) fn call<R: Decode + Default>(&self, write: impl FnOnce(&mut Writer)) -> R {
        let mut writer = Writer::new();
        write(&mut writer);
        let answer = vm::with_env(|env| -> jni::errors::Result<Option<Vec<u8>>> {
            let arguments = env.byte_array_from_slice(&writer.into_bytes())?;
            let result =
                env.call_method(&self.0, jni_str!("invoke"), jni_sig!("([B)[B"), &[JValue::Object(&arguments)])?.l()?;
            if result.is_null() {
                return Ok(None);
            }
            let result = env.cast_local::<JByteArray<'_>>(result)?;
            env.convert_byte_array(&result).map(Some)
        });
        let Some(Some(bytes)) = answer else { return R::default() };
        Reader::new(bytes, Vec::new()).read().unwrap_or_default()
    }
}

/// A wake that runs `target`, a `Runnable`, on the library's thread.
pub(crate) fn wake(target: Global<JObject<'static>>) -> Wake {
    Wake::new(move || {
        vm::with_env(|env: &mut Env<'_>| {
            env.call_method(&target, jni_str!("run"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    })
}
