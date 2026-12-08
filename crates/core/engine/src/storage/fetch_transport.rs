//! The browser's `fetch`, which the `HTTPFileSource` starts its transfers
//! with. The browser's HTTP cache does the caching. A host can hand it
//! responses it fetched ahead (`OnlineCore::set_fetch_preloads`).
//!
//! A request for a resource the requester already has a copy of (one with
//! prior validators or an expiry) revalidates it: it asks the server, in
//! fetch's `no-cache` mode, rather than take the browser's copy, which may
//! be the same stale one under `stale-while-revalidate`.
//!
//! When the server can't be reached, a resource that the requester has no
//! copy of comes from the browser's stored copy, however old, unless the
//! server requires checking it first (`must-revalidate`, `no-cache`): the
//! native cache, too, shows a stale copy rather than none, where the
//! browser's cache would fail the request.
//!
//! A tile or image request sends its `Accept` (`accept_header`), which is
//! CORS-safelisted, so it needs no preflight, and follows redirects.
//!
//! The host's headers (`TransferRequest::headers`) go with the request, which
//! makes a cross-origin request one that the server must allow in its CORS
//! preflight. fetch follows a redirect with every header it was given, and
//! can't drop them when the redirect leaves the origin, so a request with the
//! host's headers doesn't follow redirects: a redirect fails it.
//!
//! Dropping a request aborts its fetch, which would otherwise keep loading
//! beside the fetches that are still wanted.

use wasm_bindgen::prelude::*;

use crate::eng_msg;
use crate::storage::http_file_source::{self, Transfer, TransferRequest};
use crate::storage::response::{Reason, ResourceError};

#[wasm_bindgen(inline_js = r#"
let nextId = 1;
const aborts = new Map();
export function fetchAlloc() {
  const id = nextId++;
  if (typeof AbortController === "function") aborts.set(id, new AbortController());
  return id;
}
export function fetchAbort(id) {
  const c = aborts.get(id);
  if (c) { aborts.delete(id); c.abort(); }
}
function usableStored(resp, hasRange) {
  if (hasRange && resp.status !== 206) return false;
  const cc = resp.headers.get("Cache-Control");
  if (!cc) return true;
  let start = 0, q = false, esc = false;
  for (let i = 0; i <= cc.length; i++) {
    if (i < cc.length) {
      const c = cc[i];
      if (esc) { esc = false; continue; }
      if (q && c === "\\") { esc = true; continue; }
      if (c === "\"") { q = !q; continue; }
      if (q || c !== ",") continue;
    }
    const el = cc.slice(start, i);
    start = i + 1;
    const eq = el.indexOf("=");
    const name = (eq >= 0 ? el.slice(0, eq) : el).trim().toLowerCase();
    if (name === "must-revalidate" || (name === "no-cache" && eq < 0)) return false;
  }
  return true;
}
export function fetchRun(id, url, hdrs, manualRedirect, revalidate, hasRange, preload, done) {
  (async () => {
    const ctrl = aborts.get(id);
    const makeInit = (cache) => {
      const init = { cache };
      if (ctrl) init.signal = ctrl.signal;
      if (hdrs && hdrs.length > 0) {
        const h = new Headers();
        for (let i = 0; i < hdrs.length; i += 2) h.set(hdrs[i], hdrs[i + 1]);
        init.headers = h;
      }
      if (manualRedirect) init.redirect = "manual";
      return init;
    };
    try {
      let resp = null, stale = false;
      if (preload) {
        try {
          const v = await preload(url);
          if (v instanceof Response) resp = v;
        } catch {}
      }
      if (!resp) {
        try {
          resp = await fetch(new Request(url, makeInit(revalidate ? "no-cache" : "default")));
        } catch (err) {
          if (revalidate || ctrl?.signal.aborted) return [0, 5, null, err];
          try {
            const cached = await fetch(new Request(url, makeInit("force-cache")));
            if (usableStored(cached, hasRange)) {
              resp = cached;
              stale = true;
            } else {
              return [0, 5, null, err];
            }
          } catch {
            return [0, 5, null, err];
          }
        }
      }
      if (resp.type === "opaqueredirect") return [0, 4, null, null];
      const outHdrs = [];
      resp.headers.forEach((v, k) => { outHdrs.push(k, v); });
      try {
        const buf = await resp.arrayBuffer();
        return [resp.status, stale ? 1 : 0, outHdrs, new Uint8Array(buf)];
      } catch (err) {
        return [resp.status, stale ? 3 : 2, outHdrs, err];
      }
    } finally {
      aborts.delete(id);
    }
  })().then((v) => done(true, v), (e) => done(false, e));
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = fetchAlloc)]
    fn fetch_alloc() -> u32;
    #[wasm_bindgen(js_name = fetchAbort)]
    fn fetch_abort(id: u32);
    #[wasm_bindgen(js_name = fetchRun)]
    fn fetch_run(
        id: u32,
        url: &str,
        hdrs: &JsValue,
        manual_redirect: bool,
        revalidate: bool,
        has_range: bool,
        preload: Option<&js_sys::Function>,
        done: &JsValue,
    );
}

#[derive(Default)]
pub(crate) struct FetchTransport {
    /// Where the host's responses fetched ahead come from.
    preloads: Option<js_sys::Function>,
}

impl FetchTransport {
    /// Sets where the transport looks before it fetches a whole resource
    /// (one without a data range): `take(url)` returns a promise of the
    /// `Response` the host fetched ahead for exactly `url`, at most once for
    /// each, or undefined. A promise that rejects is fetched again, as if
    /// there had been none. Responses are used as they are, whatever their
    /// status, as a fetch of `url` would have answered.
    pub(crate) fn set_preloads(&mut self, take: Option<js_sys::Function>) {
        self.preloads = take;
    }

    /// Starts the transfer of `request` in a task of the browser's event
    /// loop, which calls `request.finish` once it is done, or aborts the
    /// fetch once the request is dropped.
    pub(crate) fn start(&self, request: TransferRequest) {
        if request.is_cancelled() {
            return;
        }
        let id = fetch_alloc();
        request.set_cancel_handler(move || fetch_abort(id));
        if request.is_cancelled() {
            return;
        }
        let resource = request.resource();
        let extra = request.headers();
        let range = http_file_source::range_header(resource);
        let accept = http_file_source::accept_header(resource, extra);
        let revalidate = resource.prior_caching.expires.is_some()
            || resource.prior_etag.is_some()
            || resource.prior_modified.is_some();
        let has_range = range.is_some();
        let manual_redirect = !extra.is_empty();
        let hdrs = if has_range || accept.is_some() || manual_redirect {
            let arr = js_sys::Array::new();
            if let Some(range) = range.as_deref() {
                arr.push(&JsValue::from_str("Range"));
                arr.push(&JsValue::from_str(range));
            }
            if let Some(accept) = accept {
                arr.push(&JsValue::from_str("Accept"));
                arr.push(&JsValue::from_str(accept));
            }
            for (name, value) in extra {
                arr.push(&JsValue::from_str(name));
                arr.push(&JsValue::from_str(value));
            }
            arr.into()
        } else {
            JsValue::NULL
        };
        let preload = if !has_range && !revalidate { self.preloads.as_ref() } else { None };
        let url = resource.url.clone();
        let cb = Closure::once_into_js(move |ok: bool, value: JsValue| {
            if request.is_cancelled() {
                return;
            }
            request.finish(unpack_transfer(if ok { Ok(value) } else { Err(value) }));
        });
        fetch_run(id, &url, &hdrs, manual_redirect, revalidate, has_range, preload, &cb);
    }
}

#[inline(never)]
fn unpack_transfer(resolved: Result<JsValue, JsValue>) -> Result<Transfer, Box<ResourceError>> {
    let val = match resolved {
        Ok(val) => val,
        Err(err) => return Err(connection_error(err)),
    };
    let arr: js_sys::Array = val.unchecked_into();
    let status = arr.get(0).as_f64().unwrap_or(0.0) as i64;
    let kind = arr.get(1).as_f64().unwrap_or(5.0) as u32;
    let payload = arr.get(3);
    if kind == 4 {
        return Err(Box::new(ResourceError::new(
            Reason::Other,
            eng_msg!("A request with the host's HTTP headers can't follow a redirect in the browser"),
        )));
    }
    if kind >= 5 {
        return Err(connection_error(payload));
    }
    let stale = (kind & 1) != 0;
    let hdr_arr: js_sys::Array = arr.get(2).unchecked_into();
    let len = hdr_arr.length();
    let mut headers = Vec::with_capacity((len / 2) as usize);
    let mut i = 0;
    while i + 1 < len {
        headers
            .push((hdr_arr.get(i).as_string().unwrap_or_default(), hdr_arr.get(i + 1).as_string().unwrap_or_default()));
        i += 2;
    }
    let body = if kind < 2 {
        Ok(payload.unchecked_into::<js_sys::Uint8Array>().to_vec())
    } else {
        Err(connection_error(payload))
    };
    Ok(Transfer { status, headers, body, stale })
}

#[inline(never)]
#[expect(
    clippy::needless_pass_by_value,
    clippy::unnecessary_box_returns,
    reason = "used as compact boxed error helper"
)]
fn connection_error(error: JsValue) -> Box<ResourceError> {
    let message = error.as_string().unwrap_or_else(|| eng_msg!("{error:?}"));
    Box::new(ResourceError::new(Reason::Connection, message))
}
