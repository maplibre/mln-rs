//! The browser's decoders as the `ImageDecoder`, so that the Rust PNG and
//! WebP decoders stay out of the wasm module.
//!
//! `createImageBitmap` decodes without premultiplying or converting colours,
//! as the native decoders decode, and its straight RGBA8 texels are
//! read back through a `VideoFrame` or a canvas (`read_bitmap`), then
//! premultiplied as the Rust decoders premultiply them. The decoding and the
//! readback are Orbis's (github.com/sargunv/orbis, crates/orb-web's host).
//!
//! A raster tile's image skips the readback (`decode_bitmap`): the browser
//! premultiplies its texels as it decodes them, rounding as `premultiply`
//! does, and the bitmap goes to the GPU as it is.

use js_sys::Uint8Array;
use mln_style::bitmap::UnassociatedImage;
use mln_style::error::Error;
use mln_style::size::Size;
use mln_wire::host_bitmap::HostBitmap;
use wasm_bindgen::prelude::*;

use crate::image::decoder::{DecodeDone, ImageDecoder, Source};
use crate::image::image::ImageType;
use crate::image::premultiply::premultiply;
use crate::tile_store::raster::RasterImage;

mod js {
    use wasm_bindgen::prelude::*;

    // `decodeStraight(bytes, done)` decodes an image without premultiplying or
    // converting colours, reads its straight RGBA8 texels through a
    // `VideoFrame` where this context reads one exactly (probed once on a
    // 4 × 4 PNG whose texel bytes count up by 37 from 11) and otherwise
    // through a shared `OffscreenCanvas`, closes the bitmap, and calls
    // `done(true, [width, height, Uint8Array])` or `done(false, err)`.
    // `decodeBitmap(bytes, done)` decodes directly into a premultiplied
    // `ImageBitmap` and calls `done(true, bitmap)` or `done(false, err)`.
    #[wasm_bindgen(inline_js = r#"
const PROBE = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAT0lEQVR42gFEALv/AAswVXqfxOkOM1h9osfsETYAW4Clyu8UOV6DqM3yFzxhhgCr0PUaP2SJrtP4HUJnjLHWAPsgRWqPtNn+I0htkrfcASYmMCAhKZAw6QAAAABJRU5ErkJggg==";
let exact, canvas, ctx;
async function read(bitmap) {
  const frame = new VideoFrame(bitmap, { timestamp: 0 });
  try {
    const { width, height } = bitmap;
    const format = frame.format ?? "";
    const bgr = format.startsWith("BGR");
    if (!bgr && !format.startsWith("RGB")) throw new Error(`frame format ${format}`);
    const data = new Uint8Array(width * height * 4);
    await frame.copyTo(data, { layout: [{ offset: 0, stride: width * 4 }] });
    const opaque = format.endsWith("X");
    if (bgr || opaque) {
      for (let i = 0; i < data.length; i += 4) {
        if (bgr) [data[i], data[i + 2]] = [data[i + 2], data[i]];
        if (opaque) data[i + 3] = 255;
      }
    }
    return data;
  } finally {
    frame.close();
  }
}
async function readFrame(bitmap) {
  exact ??= createImageBitmap(new Blob([Uint8Array.from(atob(PROBE), (c) => c.charCodeAt(0))]),
    { premultiplyAlpha: "none", colorSpaceConversion: "none" })
    .then((probe) => read(probe).finally(() => probe.close()))
    .then((data) => data.every((v, i) => v === (11 + 37 * i) % 256), () => false);
  return (await exact) ? read(bitmap).catch(() => undefined) : undefined;
}
function readCanvas(bitmap) {
  const { width, height } = bitmap;
  if (!canvas) {
    canvas = new OffscreenCanvas(width, height);
    ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) throw new Error("no 2d context");
  } else if (canvas.width === width && canvas.height === height) {
    ctx.clearRect(0, 0, width, height);
  } else {
    canvas.width = width;
    canvas.height = height;
  }
  ctx.drawImage(bitmap, 0, 0);
  const d = ctx.getImageData(0, 0, width, height).data;
  return new Uint8Array(d.buffer, d.byteOffset, d.byteLength);
}
export function decodeStraight(bytes, done) {
  const blob = new Blob([bytes.slice()]);
  (async () => {
    const bitmap = await createImageBitmap(blob, { premultiplyAlpha: "none", colorSpaceConversion: "none" });
    try {
      const pixels = (await readFrame(bitmap)) ?? readCanvas(bitmap);
      return [bitmap.width, bitmap.height, pixels];
    } finally {
      bitmap.close();
    }
  })().then((v) => done(true, v), (e) => done(false, e));
}
export function decodeBitmap(bytes, done) {
  const blob = new Blob([bytes.slice()]);
  createImageBitmap(blob, { premultiplyAlpha: "premultiply", colorSpaceConversion: "none" })
    .then((v) => done(true, v), (e) => done(false, e));
}
"#)]
    extern "C" {
        #[wasm_bindgen(js_name = decodeStraight)]
        pub(super) fn decode_straight(bytes: &[u8], done: &JsValue);
        #[wasm_bindgen(js_name = decodeBitmap)]
        pub(super) fn decode_bitmap(bytes: &[u8], done: &JsValue);
    }
}

pub(crate) struct BrowserDecoder;

impl BrowserDecoder {
    pub(crate) fn decode_straight(
        data: Source<'_>,
        kind: ImageType,
        done: Box<dyn FnOnce(Result<UnassociatedImage, Error>)>,
    ) {
        let cb = Closure::once_into_js(move |ok: bool, value: JsValue| {
            let result = if ok {
                let arr: js_sys::Array = value.unchecked_into();
                let width = arr.get(0).as_f64().unwrap_or(0.0) as u32;
                let height = arr.get(1).as_f64().unwrap_or(0.0) as u32;
                let pixels = arr.get(2).unchecked_into::<Uint8Array>().to_vec();
                Ok(UnassociatedImage::from_vec(Size::new(width, height), pixels))
            } else {
                Err(decode_error(kind, &value))
            };
            done(result);
        });
        js::decode_straight(data.bytes(), &cb);
    }

    /// Decodes a raster tile's image into a bitmap of premultiplied texels,
    /// which a texture uploads as it is.
    pub(crate) fn decode_bitmap(data: Source<'_>, kind: ImageType, done: Box<dyn FnOnce(Result<RasterImage, Error>)>) {
        let cb = Closure::once_into_js(move |ok: bool, value: JsValue| {
            let result = if ok {
                Ok(RasterImage::Bitmap(HostBitmap::new(value.unchecked_into())))
            } else {
                Err(decode_error(kind, &value))
            };
            done(result);
        });
        js::decode_bitmap(data.bytes(), &cb);
    }
}

impl ImageDecoder for BrowserDecoder {
    fn decode(&self, data: Source<'_>, kind: ImageType, done: DecodeDone) {
        Self::decode_straight(data, kind, Box::new(move |result| done(result.map(premultiply))));
    }
}

/// The error of an image of type `kind` that the browser didn't decode.
fn decode_error(kind: ImageType, error: &JsValue) -> Error {
    let _ = (kind, error);
    crate::eng_err!(InvalidArgument, "invalid image")
}
