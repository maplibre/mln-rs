//! Browser (`wasm32-unknown-unknown`) network reachability via `navigator.onLine`
//! and `online`/`offline` events on `globalThis` (`Window` or `WorkerGlobalScope`).

#![expect(unsafe_code, reason = "wasm32-unknown-unknown has no threads, so JS handles are Send + Sync")]

use std::sync::Arc;

use wasm_bindgen::prelude::*;

use crate::storage::network_monitor::{MonitorCallback, PlatformMonitor};
use crate::storage::network_status::Status;

#[wasm_bindgen(inline_js = r#"
export function nmOnline() {
  return globalThis.navigator?.onLine ?? true;
}
export function nmListen(on, off) {
  if (typeof globalThis.addEventListener !== "function") return false;
  globalThis.addEventListener("online", on);
  globalThis.addEventListener("offline", off);
  return true;
}
export function nmUnlisten(on, off) {
  globalThis.removeEventListener("online", on);
  globalThis.removeEventListener("offline", off);
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = nmOnline)]
    fn nm_online() -> bool;
    #[wasm_bindgen(js_name = nmListen)]
    fn nm_listen(on: &JsValue, off: &JsValue) -> bool;
    #[wasm_bindgen(js_name = nmUnlisten)]
    fn nm_unlisten(on: &JsValue, off: &JsValue);
}

struct WebMonitor {
    online: Closure<dyn Fn()>,
    offline: Closure<dyn Fn()>,
}

// SAFETY: the browser build (`wasm32-unknown-unknown` without atomics) runs on
// a single thread, so the closures are only ever touched on it.
unsafe impl Send for WebMonitor {}
// SAFETY: as for `Send`.
unsafe impl Sync for WebMonitor {}

impl PlatformMonitor for WebMonitor {}

impl Drop for WebMonitor {
    fn drop(&mut self) {
        nm_unlisten(self.online.as_ref(), self.offline.as_ref());
    }
}

pub(super) fn start(callback: MonitorCallback) -> Option<Box<dyn PlatformMonitor>> {
    let initial_online = nm_online();
    callback(if initial_online { Status::Online } else { Status::Offline }, false);

    let on_online_cb = Arc::clone(&callback);
    let online = Closure::<dyn Fn()>::new(move || {
        on_online_cb(Status::Online, true);
    });
    let on_offline_cb = callback;
    let offline = Closure::<dyn Fn()>::new(move || {
        on_offline_cb(Status::Offline, true);
    });

    if !nm_listen(online.as_ref(), offline.as_ref()) {
        return None;
    }

    Some(Box::new(WebMonitor { online, offline }))
}
