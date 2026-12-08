//! The `GObject` adapter that tools/binding-gen generates for its fixture
//! surface (`tests/fixtures/surface/gobject/adapter`), compiled over the
//! `GObject` binding's runtime (bindings/gobject/src/runtime) against the
//! fixture surface that tools/binding-gen/fixture compiles, as a shared
//! library that g-ir-scanner introspects with the generated header, so that
//! every shape of the model that the fixture holds builds, introspects and
//! runs in `GObject`'s terms (`mise run gobject:fixture`).
//!
//! `hooks` adds what the fixture's tests drive the fixture surface with,
//! which include/maplibre-gobject-fixture.h declares.

//!
//! It builds only with the `system-glib` feature, which links the system's
//! `GLib`: without it the library is empty.

#![cfg_attr(
    feature = "system-glib",
    expect(unsafe_code, reason = "the library's exports are C functions over GLib's C API")
)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(
    dead_code,
    unfulfilled_lint_expectations,
    reason = "the GObject binding's runtime expects lints of that binding, whose surface uses other parts of it"
)]

#[cfg(feature = "system-glib")]
#[path = "../../tests/fixtures/surface/gobject/adapter/mod.rs"]
mod generated;
#[cfg(feature = "system-glib")]
#[path = "../../../../bindings/gobject/src/runtime/mod.rs"]
mod runtime;

#[cfg(feature = "system-glib")]
mod hooks {
    use glib::subclass::prelude::*;
    use mln_ffi_runtime::api;

    use crate::generated::runtime::Runtime;
    use crate::runtime::{Name, object};

    /// `maplibre_fixture_send_events()`: sends `count` events to the
    /// runtime's event handler, from another thread, as the library does.
    ///
    /// # Safety
    ///
    /// `runtime` is null or a live `GTypeInstance`.
    #[unsafe(no_mangle)]
    pub(crate) unsafe extern "C" fn maplibre_fixture_send_events(runtime: object::Ptr<Runtime>, count: u32) {
        crate::runtime::export_infallible(|| {
            // SAFETY: as the caller vouches.
            let Ok(runtime) = (unsafe { object::borrow::<Runtime>(runtime, Name::Arg("runtime")) }) else { return };
            let Ok(object) = runtime.imp().0.get() else { return };
            let events: Vec<api::runtime::RuntimeEvent> = (0..count)
                .map(|index| api::runtime::RuntimeEvent {
                    region: i64::from(index),
                    message: format!("event {index}"),
                    levels: api::runtime::ZoomLevels { levels: vec![1, 2] },
                })
                .collect();
            let sent = std::thread::spawn(move || object.send_events(&events));
            let _ = sent.join();
        });
    }
}
