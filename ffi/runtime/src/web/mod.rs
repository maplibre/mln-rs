//! The browser build: what a wasm instance needs to run mln-rs in a
//! browser (`wasm32-unknown-unknown` without atomics, single-threaded).
//!
//! - [`pump`]: the instance's work on its own event loop. Its pool and timers
//!   wake it, and it runs them in short slices so input, fetches, and
//!   animation frames get in between.
//! - [`shaper`]: the font-face shaper as a second module, which the map's
//!   instance loads the first time a style declares font faces.
//! - [`tile_workers`] / [`tile_worker`]: compatibility shims; tiles lay out
//!   directly in-process on the runtime's time-sliced `Pool::local()`.

pub mod pump;
pub mod shaper;
pub mod tile_worker;
pub mod tile_workers;

use std::cell::UnsafeCell;
use std::sync::Arc;

use mln_engine::storage::OnlineFileSource;
use mln_engine::storage::network_status::NetworkStatus;
pub use tile_workers::{WebWorkerPlugin, WebWorkerRegistryPlan, WebWorkerRegistryStep};

/// Single-threaded `RefCell` wrapper that implements `Send + Sync` on
/// `wasm32-unknown-unknown` (no threads/atomics), avoiding `thread_local!` +
/// `LocalTable` indirection for `!Send` browser state.
#[expect(clippy::disallowed_types, reason = "single-threaded wasm32 cell with try_borrow_mut re-entrancy guard")]
pub(crate) struct WasmRefCell<T>(std::cell::RefCell<T>);

#[cfg(not(target_feature = "atomics"))]
// SAFETY: wasm32-unknown-unknown without atomics has one thread.
#[expect(unsafe_code, reason = "single-threaded wasm32 cell avoids thread_local! and LocalTable overhead")]
unsafe impl<T> Send for WasmRefCell<T> {}
#[cfg(not(target_feature = "atomics"))]
// SAFETY: wasm32-unknown-unknown without atomics has one thread.
#[expect(unsafe_code, reason = "single-threaded wasm32 cell avoids thread_local! and LocalTable overhead")]
unsafe impl<T> Sync for WasmRefCell<T> {}

impl<T> WasmRefCell<T> {
    pub(crate) const fn new(value: T) -> Self {
        #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 cell")]
        Self(std::cell::RefCell::new(value))
    }

    #[inline]
    pub(crate) fn borrow(&self) -> std::cell::Ref<'_, T> {
        self.0.borrow()
    }

    #[inline]
    pub(crate) fn borrow_mut(&self) -> std::cell::RefMut<'_, T> {
        self.0.borrow_mut()
    }

    #[inline]
    pub(crate) fn try_borrow_mut(&self) -> Result<std::cell::RefMut<'_, T>, std::cell::BorrowMutError> {
        self.0.try_borrow_mut()
    }
}

/// Single-threaded write-once cell for `wasm32-unknown-unknown`, avoiding
/// `std::sync::OnceLock` and `thread_local!` initialization overhead.
pub(crate) struct WasmOnceCell<T>(UnsafeCell<Option<T>>);

#[cfg(not(target_feature = "atomics"))]
// SAFETY: wasm32-unknown-unknown without atomics has one thread.
#[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell avoids OnceLock overhead")]
unsafe impl<T> Send for WasmOnceCell<T> {}
#[cfg(not(target_feature = "atomics"))]
// SAFETY: wasm32-unknown-unknown without atomics has one thread.
#[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell avoids OnceLock overhead")]
unsafe impl<T> Sync for WasmOnceCell<T> {}

impl<T> WasmOnceCell<T> {
    pub(crate) const fn new() -> Self {
        Self(UnsafeCell::new(None))
    }

    #[inline]
    #[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell")]
    pub(crate) fn get(&self) -> Option<&T> {
        // SAFETY: single-threaded wasm32; once set, value is never overwritten.
        unsafe { (*self.0.get()).as_ref() }
    }

    #[inline]
    #[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell")]
    pub(crate) fn set(&self, value: T) -> Result<(), T> {
        // SAFETY: single-threaded wasm32; no concurrent access.
        unsafe {
            let slot = &mut *self.0.get();
            if slot.is_some() {
                return Err(value);
            }
            *slot = Some(value);
            Ok(())
        }
    }

    #[inline]
    #[expect(unsafe_code, reason = "single-threaded wasm32 write-once cell")]
    pub(crate) fn get_or_init(&self, init: fn() -> T) -> &T {
        // SAFETY: single-threaded wasm32; `init` does not re-enter this cell,
        // and once set, the value is never overwritten.
        unsafe {
            let slot = &mut *self.0.get();
            if slot.is_none() {
                *slot = Some(init());
            }
            match slot.as_ref() {
                Some(v) => v,
                None => core::hint::unreachable_unchecked(),
            }
        }
    }
}

#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
let mc,pCb=null,tid=0,sm=null,se=null,shCb=null,b0=null,b1=null,uA=[],pR=null,pP=null;
const F=[null],FF=[],u8=a=>new Uint8Array(a.buffer,a.byteOffset,a.byteLength);
export function rtErr(v){const e=v===undefined?se:v;return e instanceof Error?e.message:typeof e==="string"?e:"js error";}
export function rtPump(op,arg,val){
if(op===0){pCb=val;try{mc=new MessageChannel();mc.port1.onmessage=()=>pCb(0);return 1;}catch(e){console.error(e);return 0;}}
if(op===1){if(mc)mc.port2.postMessage(null);return 0;}
if(op===2){if(tid)clearTimeout(tid);tid=setTimeout(()=>{tid=0;pCb(1);},arg);return 0;}
if(op===3){if(tid){clearTimeout(tid);tid=0;}return 0;}
if(op===4){console.error(val);globalThis.mlnPanic=val;return 0;}
if(op===5){shCb=val;return 0;}
if(op===6){try{const p=val();if(!(p instanceof Promise))throw new TypeError("not a Promise");p.then(m=>{sm=m;shCb(0);},e=>{se=e;shCb(1);});}catch(e){Promise.resolve().then(()=>{se=e;shCb(1);});}return 0;}
if(op===7){uA.push(val);return 0;}
if(op===8){val?.close?.();return 0;}
try{val.dropInstance(arg>>>0);return 0;}catch(_){return 1;}}
export function rtShOp(op,a,b,c,s,bytes){
try{
if(op===0){if(!sm){se="shaper unloaded";return -1;}const f=sm.openFace(a,bytes,b,c);if(!f)return 0;const i=FF.length?FF.pop():F.length;F[i]=f;return i;}
const f=F[a];
if(op===1){const r=f.glyphOf(String.fromCodePoint(b));return r==null?-1:r;}
if(op===2){F[a]=null;FF.push(a);if(f)f.free();return 0;}
if(op===3){b0=u8(f.shape(s.slice(c),b,s.slice(0,c)));return 1;}
if(op===4){const r=f.rasterize(b);b0=u8(r[0]);b1=r[1];return 1;}
if(op===5){const n=b*4,r=f.shapeBatch(s.slice(c),new Uint32Array(bytes.slice(0,n).buffer),bytes.subarray(n),s.slice(0,c));b0=u8(r[0]);b1=u8(r[1]);return 1;}
const r=f.rasterizeSdfBatch(new Uint16Array(bytes.slice().buffer));b0=u8(r[0]);b1=r[1];return 1;
}catch(e){se=e;return -2;}}
export function rtShTake(w){const v=w?b1:b0;if(w)b1=null;else b0=null;return v||new Uint8Array(0);}
export function cUp(f){const x=uA;uA=[];return f.apply(null,x);}
export function cPlg(b,i,o,m,h,r,p){const s=m!=null?b.loadModule(i,m,o,new Uint8Array(r)):b.invoke(i,o,h,new Uint8Array(r),new Uint8Array(p));if(typeof s?.status!=='number')throw 0;if(m==null){pR=s.reply;pP=s.payload;}return s.status|0;}
export function cTake(k){const v=k?pP:pR;if(k)pP=null;else pR=null;if(v==null)return new Uint8Array(0);if(!(v instanceof Uint8Array))throw 0;return v;}
export function cRes(s,r,p,d){return{status:s,reply:r.length?new Uint8Array(r):null,payload:p.length?new Uint8Array(p):null,diagnostic:d||null};}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = rtErr)]
    pub(crate) fn rt_err(v: &wasm_bindgen::JsValue) -> String;

    #[wasm_bindgen(js_name = rtPump)]
    pub(crate) fn rt_pump(op: u8, arg: i32, val: &wasm_bindgen::JsValue) -> i32;

    #[wasm_bindgen(js_name = rtShOp)]
    pub(crate) fn rt_sh_op(op: u8, a: u32, b: u32, c: u32, s: &str, bytes: &[u8]) -> i32;

    #[wasm_bindgen(js_name = rtShTake)]
    pub(crate) fn rt_sh_take(which: u8) -> Vec<u8>;

    #[wasm_bindgen(catch, js_name = cUp)]
    fn c_up(f: &wasm_bindgen::JsValue) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>;

    #[wasm_bindgen(catch, js_name = cPlg)]
    fn c_plg(
        bridge: &wasm_bindgen::JsValue,
        instance_id: u32,
        op_or_ver: u32,
        module: &wasm_bindgen::JsValue,
        handle: u64,
        req: &[u8],
        payload: &[u8],
    ) -> Result<i32, wasm_bindgen::JsValue>;

    #[wasm_bindgen(catch, js_name = cTake)]
    fn c_take(slot: u8) -> Result<Vec<u8>, wasm_bindgen::JsValue>;

    #[wasm_bindgen(js_name = cRes)]
    fn c_res(status: i32, reply: &[u8], payload: &[u8], diag: &str) -> wasm_bindgen::JsValue;
}

/// Shared JavaScript bridge helpers for `mln-rs-c`, reusing `mln-rs-runtime`'s
/// inline JS snippet so the shipped browser bundle avoids an extra snippet file.
#[doc(hidden)]
pub mod c_bridge {
    use wasm_bindgen::JsValue;

    #[inline]
    pub fn push_arg(arg: &JsValue) {
        let _ = super::rt_pump(7, 0, arg);
    }

    #[inline]
    pub fn call_upcall(dispatcher: &JsValue) -> Result<JsValue, JsValue> {
        super::c_up(dispatcher)
    }

    #[inline]
    pub fn close_port(port: &JsValue) {
        let _ = super::rt_pump(8, 0, port);
    }

    #[inline]
    #[must_use]
    pub fn drop_plugin(bridge: &JsValue, instance_id: u32) -> bool {
        super::rt_pump(9, instance_id as i32, bridge) == 0
    }

    #[inline]
    pub fn plugin_call(
        bridge: &JsValue,
        instance_id: u32,
        op_or_ver: u32,
        module: &JsValue,
        handle: u64,
        req: &[u8],
        payload: &[u8],
    ) -> Result<i32, JsValue> {
        super::c_plg(bridge, instance_id, op_or_ver, module, handle, req, payload)
    }

    #[inline]
    pub fn take_plugin_bytes(slot: u8) -> Result<Vec<u8>, JsValue> {
        super::c_take(slot)
    }

    #[inline]
    #[must_use]
    pub fn host_result(status: i32, reply: &[u8], payload: &[u8], diag: &str) -> JsValue {
        super::c_res(status, reply, payload, diag)
    }
}

/// Logs a panic's message to the console, and leaves it in the global
/// `mlnPanic`, for the JavaScript that runs the instance: wasm32-unknown-unknown
/// aborts on a panic, which traps the instance, and nothing may call into it
/// after that.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = mlnWebSetPanicHook)]
pub fn set_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let _ = rt_pump(4, 0, &wasm_bindgen::JsValue::from_str(&info.to_string()));
    }));
}

/// Asks the pump for a slice once `queue`'s earliest timed task is due.
fn wake_for_timed<S>(queue: &mln_engine::exec::queue::Queue<S>) {
    if let Some(deadline) = queue.next_deadline() {
        pump::wake_at(deadline);
    }
}

/// The runtime's own network loading, which looks for the host's responses
/// fetched ahead with `fetch_preloads` first. Its core's queue runs in the
/// pump's slices until the source drops, and in a slice of its own once a
/// retry or revalidation is due.
pub(crate) fn online(network: Arc<NetworkStatus>, fetch_preloads: Option<js_sys::Function>) -> OnlineFileSource {
    let (online, queue, mut core) = OnlineFileSource::local(network);
    core.set_fetch_preloads(fetch_preloads);
    queue.set_waker(Some(pump::waker()));
    let mut core = Some(core);
    pump::add_timed(move |deadline| {
        let Some(state) = &mut core else { return false };
        pump::run_queue(&queue, state, deadline);
        let stopped = queue.is_stopped() && !queue.has_pending();
        if stopped {
            queue.close();
            drop(core.take());
        } else {
            wake_for_timed(&queue);
        }
        !stopped
    })
    .detach();
    online
}
