// Browser SVG rasterizer used on wasm32.
//
// Browsers only decode `image/svg+xml` via `HTMLImageElement` on the page's
// main thread (not inside a Web Worker via `createImageBitmap`). When running
// inside a worker whose host installed `globalThis.__mlnRasterizeSvg`, delegate
// to the page thread; on a Window thread decode directly with `new Image()`.
export async function rasterizeSvg(bytes, drawW, drawH, padPx) {
  if (typeof globalThis.__mlnRasterizeSvg === "function") {
    return await globalThis.__mlnRasterizeSvg(bytes, drawW, drawH, padPx);
  }

  const totalW = drawW + padPx * 2;
  const totalH = drawH + padPx * 2;
  const blob = new Blob([bytes], { type: "image/svg+xml;charset=utf-8" });
  const canvas = new OffscreenCanvas(totalW, totalH);
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw new Error("no 2d context");

  if (typeof Image !== "undefined") {
    const url = URL.createObjectURL(blob);
    try {
      const img = new Image();
      img.decoding = "async";
      await new Promise((resolve, reject) => {
        img.onload = () => resolve();
        img.onerror = () => reject(new Error("failed to decode SVG image"));
        img.src = url;
      });
      ctx.drawImage(img, padPx, padPx, drawW, drawH);
    } finally {
      URL.revokeObjectURL(url);
    }
  } else {
    const bitmap = await createImageBitmap(blob, {
      resizeWidth: drawW,
      resizeHeight: drawH,
      premultiplyAlpha: "none",
      colorSpaceConversion: "none",
    });
    try {
      ctx.drawImage(bitmap, padPx, padPx, drawW, drawH);
    } finally {
      bitmap.close();
    }
  }

  const imageData = ctx.getImageData(0, 0, totalW, totalH);
  return new Uint8Array(
    imageData.data.buffer,
    imageData.data.byteOffset,
    imageData.data.byteLength,
  );
}
