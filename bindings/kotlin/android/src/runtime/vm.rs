//! The Java VM that loaded the library, and the library's threads' calls
//! into it.
//!
//! A library thread that calls into Kotlin attaches to the VM as a daemon,
//! so that it never holds the VM's exit, and detaches as the thread ends.
//! Once the VM starts to exit ([`exiting`]), the library's calls into Kotlin
//! return at once: its threads may still run while the VM tears down what
//! they would call.

use core::cell::Cell;
use core::ffi::c_void;
use core::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use jni::objects::JClass;
use jni::sys::{JNI_OK, JNI_VERSION_1_6, jint};
use jni::{Env, EnvUnowned, JavaVM};

use crate::log_target;

/// The VM that loaded the library.
static VM: OnceLock<JavaVM> = OnceLock::new();

/// Whether the VM has started to exit.
static EXITING: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The daemon attachment of a library thread, which detaches it as the
    /// thread ends.
    static DAEMON: Cell<Option<Daemon>> = const { Cell::new(None) };
}

/// A library thread's attachment as a daemon.
struct Daemon(*mut jni::sys::JavaVM);

impl Drop for Daemon {
    fn drop(&mut self) {
        // SAFETY: the VM's pointer, which outlives its attached threads, on
        // the thread that it attached.
        #[expect(unsafe_code, reason = "JNI's invocation interface")]
        unsafe {
            ((**self.0).v1_1.DetachCurrentThread)(self.0);
        }
    }
}

/// Keeps the VM that loads the library, which the library's threads attach
/// to.
///
/// # Safety
///
/// The VM calls it with a valid `JavaVM*` as it loads the library.
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "the VM's entry point, which JNI names")]
extern "system" fn JNI_OnLoad(vm: *mut jni::sys::JavaVM, _: *mut c_void) -> jint {
    // SAFETY: the VM's own pointer, as JNI_OnLoad receives it.
    let vm = unsafe { JavaVM::from_raw(vm) };
    let _ = VM.set(vm);
    JNI_VERSION_1_6
}

/// Notes that the VM has started to exit, which the binding's shutdown hook
/// tells the library.
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "a JNI export, by its Java name")]
extern "system" fn Java_org_maplibre_mln_JniRuntime_exiting<'local>(_: EnvUnowned<'local>, _: JClass<'local>) {
    EXITING.store(true, Ordering::Release);
}

/// Whether the VM has started to exit.
pub(crate) fn exiting() -> bool {
    EXITING.load(Ordering::Acquire)
}

/// Runs `work` with the calling thread's [`Env`]: a library thread's, which
/// attaches as a daemon the first time, or a Java thread's own. Returns
/// `None` once the VM exits, when the thread can't attach, or when `work`
/// fails, which is logged; a Java exception that `work` leaves is cleared.
pub(crate) fn with_env<T>(work: impl FnOnce(&mut Env<'_>) -> jni::errors::Result<T>) -> Option<T> {
    if exiting() {
        return None;
    }
    let vm = VM.get()?;
    if !attach_daemon(vm) {
        return None;
    }
    let result = vm.attach_current_thread(|env| -> jni::errors::Result<T> {
        let result = work(env);
        if env.exception_check() {
            env.exception_describe();
            env.exception_clear();
        }
        result
    });
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::error!(target: log_target::GENERAL, error = %error, "a call into Kotlin failed");
            None
        }
    }
}

/// Attaches the calling thread to `vm` as a daemon unless it's attached
/// already: whether it is attached.
fn attach_daemon(vm: &JavaVM) -> bool {
    let raw = vm.get_raw();
    let mut env: *mut c_void = ptr::null_mut();
    // SAFETY: the VM's pointer, which JNI_OnLoad kept, and an out pointer.
    #[expect(unsafe_code, reason = "JNI's invocation interface")]
    let status = unsafe { ((**raw).v1_2.GetEnv)(raw, &raw mut env, JNI_VERSION_1_6) };
    if status == JNI_OK {
        return true;
    }
    // SAFETY: as above; no thread group or name.
    #[expect(unsafe_code, reason = "JNI's invocation interface")]
    let status = unsafe { ((**raw).v1_4.AttachCurrentThreadAsDaemon)(raw, &raw mut env, ptr::null_mut()) };
    if status != JNI_OK {
        return false;
    }
    DAEMON.with(|daemon| daemon.set(Some(Daemon(raw))));
    true
}
