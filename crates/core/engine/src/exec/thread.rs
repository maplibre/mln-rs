//! The threads mln-rs starts, and the waits for them to end.
//!
//! A runtime or a render session owns library threads, which [`spawn`]
//! starts, and a [`Joined`] waits for one to end when it drops on a host's
//! thread. On a library thread it doesn't wait, since the thread it would
//! wait for could be waiting for this one: it leaves it to end alone.

use std::cell::Cell;
use std::thread::JoinHandle;

use parking_lot::Mutex;

/// The stack size of every thread mln-rs starts. Parsing and evaluating
/// style JSON, filters and expressions recurses once per nesting level, so
/// a thread gets this much whatever `RUST_MIN_STACK` or the platform's
/// default would give it.
pub(crate) const STACK_SIZE: usize = 2 * 1024 * 1024;

// Workaround for OpenJDK HotSpot bug JDK-8394484 ("C2 stack bang on Windows
// can lead to non-recoverable crash"):
// - Upstream bug: https://bugs.openjdk.org/browse/JDK-8394484
// - Upstream fix: https://github.com/openjdk/jdk/pull/33729
//
// On Windows, `std::thread::Builder::stack_size` reserves `STACK_SIZE` bytes
// but only commits a small initial region (~12 KiB) followed by a single
// `PAGE_GUARD` page. When a library thread (such as `Runtime`) executes a
// C2-compiled JVM Foreign Function & Memory (FFM) upcall, HotSpot's C2 stack
// bang writes past the guard page directly into `MEM_RESERVE` (up to
// `StackShadowPages`, ~68-80 KiB). HotSpot's top-level exception filter
// commits through the faulting address with `VirtualAlloc(MEM_COMMIT)`,
// overwriting the `PAGE_GUARD` page without updating `TEB->StackLimit` or
// placing a new guard page below it. Subsequent native calls on the same
// thread (such as Vulkan/DXCore loader initialization) then cross into
// uncommitted `MEM_RESERVE` without a guard page and crash the process with
// `STATUS_ACCESS_VIOLATION` (`0xC0000005`).
//
// Precommitting 256 KiB sequentially in steps smaller than a 4 KiB page
// triggers Windows' normal guard-page stack expansion before any FFM upcall
// runs, keeping `StackShadowPages` inside committed stack memory and leaving
// the guard page intact below it.
//
// Removal condition: remove this workaround once every supported Windows JDK
// release (Java 25 LTS updates and later) ships the fix for JDK-8394484.
#[cfg(windows)]
const WINDOWS_INITIAL_STACK_COMMIT: usize = 256 * 1024;

#[cfg(windows)]
const WINDOWS_STACK_PROBE_STEP: usize = 2048;

#[cfg(windows)]
#[inline(never)]
fn precommit_windows_stack(steps: usize) {
    if steps == 0 {
        return;
    }
    let mut chunk = [0u8; WINDOWS_STACK_PROBE_STEP];
    std::hint::black_box(&mut chunk);
    precommit_windows_stack(steps - 1);
    std::hint::black_box(&chunk);
}

/// A builder for a thread named `name` with a `STACK_SIZE` stack. It isn't a
/// library thread: a [`Joined`] that drops on it waits, so a thread that a
/// runtime's or a session's work may wait for starts with [`spawn`].
pub fn builder(name: impl Into<String>) -> std::thread::Builder {
    std::thread::Builder::new().name(name.into()).stack_size(STACK_SIZE)
}

/// Starts a library thread named `name`, with a `STACK_SIZE` stack, that
/// runs `work`.
///
/// # Errors
///
/// Fails when the operating system can't start the thread.
pub fn spawn<T: Send + 'static>(
    name: impl Into<String>,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<JoinHandle<T>> {
    builder(name).spawn(move || {
        #[cfg(windows)]
        precommit_windows_stack(WINDOWS_INITIAL_STACK_COMMIT / WINDOWS_STACK_PROBE_STEP);
        LIBRARY.with(|library| library.set(true));
        work()
    })
}

thread_local! {
    /// Whether [`spawn`] started this thread.
    static LIBRARY: Cell<bool> = const { Cell::new(false) };
}

/// Whether the current thread was started by [`spawn`].
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub fn is_library_thread() -> bool {
    LIBRARY.try_with(Cell::get).unwrap_or(false)
}

/// A library thread that ends by itself once its owner lets go of it, which
/// this waits for when it drops on a host's thread, unless it was
/// [`detach`](Self::detach)ed. On a library thread, whose locals are still
/// there, the drop leaves the thread to end alone.
#[derive(Debug)]
pub struct Joined(Mutex<Option<JoinHandle<()>>>);

impl Joined {
    /// Waits for `thread` when this drops on a host's thread.
    #[must_use]
    pub fn new(thread: JoinHandle<()>) -> Joined {
        Joined(Mutex::new(Some(thread)))
    }

    /// Leaves the thread to end alone: the drop no longer waits for it.
    pub fn detach(&self) {
        self.0.lock().take();
    }

    /// Takes the thread handle out so another owner can join it instead of
    /// `Drop`.
    #[must_use]
    pub fn take(&self) -> Option<JoinHandle<()>> {
        self.0.lock().take()
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        let Some(thread) = self.0.get_mut().take() else { return };
        if !LIBRARY.try_with(Cell::get).unwrap_or(false) {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};

    use super::*;

    #[test]
    fn names_the_thread() {
        let name = builder("parse").spawn(|| std::thread::current().name().map(str::to_owned)).unwrap().join();
        assert_eq!(name.unwrap().as_deref(), Some("parse"));
    }

    /// A library thread that ends once `gate` closes, and the flag that it
    /// sets as it ends.
    fn gated() -> (Joined, mpsc::Sender<()>, Arc<AtomicBool>) {
        let (open, gate) = mpsc::channel::<()>();
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let thread = spawn("gated", move || {
            let _ = gate.recv();
            flag.store(true, Ordering::SeqCst);
        })
        .unwrap();
        (Joined::new(thread), open, ended)
    }

    #[test]
    fn a_drop_on_a_host_thread_waits_for_the_thread() {
        let (joined, open, ended) = gated();
        drop(open);
        drop(joined);
        assert!(ended.load(Ordering::SeqCst));
    }

    #[test]
    fn a_drop_on_a_library_thread_leaves_the_thread() {
        let (joined, open, ended) = gated();
        let owner = spawn("owner", move || drop(joined)).unwrap();
        owner.join().unwrap();
        assert!(!ended.load(Ordering::SeqCst));
        drop(open);
    }

    #[test]
    fn a_drop_on_the_thread_itself_leaves_it() {
        let (joined, joined_here) = mpsc::channel::<Joined>();
        let thread = spawn("itself", move || drop(joined_here.recv().unwrap())).unwrap();
        joined.send(Joined::new(thread)).unwrap();
        // The thread ends, and nothing waits for it.
        drop(joined);
    }

    #[test]
    fn a_detached_thread_is_left_to_end_alone() {
        let (joined, open, ended) = gated();
        joined.detach();
        drop(joined);
        assert!(!ended.load(Ordering::SeqCst));
        drop(open);
    }
}
