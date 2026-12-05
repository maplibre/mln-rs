//! The mechanics that the generated code shares.
//!
//! Each function of the binding's `NativeApi` is a JNI export of its own,
//! which [`export`] runs: its arguments cross as bytes and an array of the
//! Kotlin objects that the library calls back ([`wire`]), its failure
//! becomes the Kotlin exception of its kind, and a panic in it a failure.
//! The library's threads call back into Kotlin on their own, attached to the
//! VM as daemons ([`vm`]), through the objects that Kotlin gave ([`host`]).
//!
//! - [`vm`]: the Java VM and the library's threads' attachment to it.
//! - [`wire`]: the values as bytes.
//! - [`object`]: the table of the objects that Kotlin holds, and the owner of
//!   each.
//! - [`host`]: completions, stream sinks, synchronous callbacks and wakes.

pub(crate) mod host;
pub(crate) mod object;
pub(crate) mod vm;
pub(crate) mod wire;

use jni::objects::{JByteArray, JObjectArray, JValue};
use jni::sys::jbyteArray;
use jni::{Env, EnvUnowned, jni_sig, jni_str};
use mln_style::error::Error;

use self::wire::{Reader, Writer};

/// Why a call failed: the library's error, or a thread-bound call from
/// another thread, which the surface's errors have no kind for.
#[derive(Debug)]
pub(crate) enum Failure {
    Error(Error),
    WrongThread(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

impl From<jni::errors::Error> for Failure {
    fn from(error: jni::errors::Error) -> Self {
        Self::Error(Error::failed(format!("a call into the Java VM failed: {error}")))
    }
}

impl Failure {
    /// The status of the failure, which Kotlin's `errorOf` makes the
    /// exception of.
    fn status(&self) -> i32 {
        match self {
            Self::Error(error) => crate::generated::errors::status(error.kind),
            Self::WrongThread(_) => crate::generated::errors::WRONG_THREAD,
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Error(error) => &error.message,
            Self::WrongThread(message) => message,
        }
    }
}

/// Runs `call`, the body of a JNI export, with the call's arguments: `args`,
/// the values, and `refs`, the Kotlin objects that they name. Returns its
/// result's bytes, or null for none, and throws its failure, or a panic's,
/// as the Kotlin exception of its kind.
pub(crate) fn export<'local>(
    mut env: EnvUnowned<'local>,
    args: &JByteArray<'local>,
    refs: &JObjectArray<'local>,
    call: impl FnOnce(&mut Reader) -> Result<Option<Writer>, Failure>,
) -> jbyteArray {
    mln_ffi_runtime::logging::install();
    let outcome = env.with_env(|env| -> Result<jbyteArray, jni::errors::Error> {
        let result = arguments(env, args, refs).and_then(|mut reader| {
            mln_engine::exec::panic::catch(|| call(&mut reader))
                .unwrap_or_else(|message| Err(mln_ffi_runtime::panicked(&message).into()))
        });
        match result {
            Ok(None) => Ok(core::ptr::null_mut()),
            Ok(Some(result)) => Ok(env.byte_array_from_slice(&result.into_bytes())?.into_raw()),
            Err(failure) => {
                throw(env, &failure)?;
                Ok(core::ptr::null_mut())
            }
        }
    });
    outcome.resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// Runs `call`, the body of a JNI export that takes no values, and throws
/// its failure, or a panic's, as the Kotlin exception of its kind.
pub(crate) fn run<'local>(mut env: EnvUnowned<'local>, call: impl FnOnce(&mut Env<'local>) -> Result<(), Failure>) {
    mln_ffi_runtime::logging::install();
    let outcome = env.with_env(|env| -> Result<(), jni::errors::Error> {
        let result = mln_engine::exec::panic::catch(|| call(env))
            .unwrap_or_else(|message| Err(mln_ffi_runtime::panicked(&message).into()));
        match result {
            Ok(()) => Ok(()),
            Err(failure) => throw(env, &failure),
        }
    });
    outcome.resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

/// The call's arguments: its bytes, and a global reference to each of the
/// Kotlin objects that they name, which the library may keep.
fn arguments(env: &mut Env<'_>, args: &JByteArray<'_>, refs: &JObjectArray<'_>) -> Result<Reader, Failure> {
    let bytes = if args.is_null() { Vec::new() } else { env.convert_byte_array(args)? };
    let mut globals = Vec::new();
    if !refs.is_null() {
        let count = refs.len(env)?;
        for index in 0..count {
            let local = refs.get_element(env, index)?;
            globals.push(if local.is_null() { None } else { Some(env.new_global_ref(&local)?) });
        }
    }
    Ok(Reader::new(bytes, globals))
}

/// Throws the Kotlin exception of `failure`.
fn throw(env: &mut Env<'_>, failure: &Failure) -> jni::errors::Result<()> {
    let message = env.new_string(failure.message())?;
    let exception = env
        .call_static_method(
            jni_str!("org/maplibre/mln/JniRuntime"),
            jni_str!("error"),
            jni_sig!("(ILjava/lang/String;)Ljava/lang/Throwable;"),
            &[JValue::Int(failure.status()), JValue::Object(&message)],
        )?
        .l()?;
    let exception = env.cast_local::<jni::objects::JThrowable<'_>>(exception)?;
    env.throw(exception)
}
