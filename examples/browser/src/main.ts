// The page: a continuous map on a full-page canvas, which the pointer, the
// wheel and the keys move, with a style picker. A Web Worker runs the map
// (map.worker.ts) and draws on the canvas, which the page transfers to it.
//
// It takes `?style=<key>`, a style of examples/styles.json, and
// `?backend=webgpu` or `?backend=webgl2`, by default WebGPU where the
// browser has an adapter for it.

import type { Backend, GestureInput } from "@maplibre/native";

import { addGestures } from "./gestures.ts";
import type { FromWorker, ToWorker } from "./protocol.ts";
import { type Style, styleFor, styles } from "./styles.ts";

import "./main.css";

const canvas = document.querySelector<HTMLCanvasElement>("#map")!;
const picker = document.querySelector<HTMLSelectElement>("#style")!;
const status = document.querySelector<HTMLElement>("#status")!;
const attribution = document.querySelector<HTMLElement>("#attribution")!;

const params = new URLSearchParams(location.search);
let style = styleFor(params.get("style"));

const worker = new Worker(new URL("./map.worker.ts", import.meta.url), {
  type: "module",
});

function send(message: ToWorker, transfer: Transferable[] = []): void {
  worker.postMessage(message, transfer);
}

// Once the page shows a fatal error, nothing replaces it. A style's error
// lasts until the user picks another style.
let failed = false;

function showStatus(text: string, kind: "busy" | "error" = "busy"): void {
  if (failed) return;
  status.textContent = text;
  status.dataset.kind = kind;
  status.hidden = text === "";
}

/** Matches the page to the style: its theme, and the canvas before a frame. */
function showStyle(picked: Style): void {
  document.documentElement.dataset.theme = picked.dark ? "dark" : "light";
  showStatus(`Loading ${picked.name}…`);
  showAttributions([]);
}

/**
 * Shows the style's attributions, which are HTML. The page keeps only their
 * text and their links.
 */
function showAttributions(attributions: readonly string[]): void {
  const items = [...new Set(attributions)].map((html) => {
    const item = document.createElement("span");
    const parsed = new DOMParser().parseFromString(html, "text/html");
    item.append(...safeNodes(parsed.body));
    return item;
  });
  attribution.replaceChildren(...items);
  attribution.hidden = items.length === 0;
}

function safeNodes(parent: Node): Node[] {
  return [...parent.childNodes].flatMap((node): Node[] => {
    if (node.nodeType === Node.TEXT_NODE) {
      return [document.createTextNode(node.textContent ?? "")];
    }
    if (!(node instanceof Element)) return [];
    if (node instanceof HTMLAnchorElement && /^https?:/.test(node.href)) {
      const link = document.createElement("a");
      link.href = node.href;
      link.target = "_blank";
      link.rel = "noopener";
      link.textContent = node.textContent;
      return [link];
    }
    return safeNodes(node);
  });
}

/** Fills the style picker, grouped by provider. */
function fillPicker(): void {
  const groups = Map.groupBy(styles, (entry) => entry.provider);
  for (const [provider, group] of groups) {
    const optgroup = document.createElement("optgroup");
    optgroup.label = provider;
    for (const entry of group) {
      optgroup.append(
        new Option(entry.name, entry.key, false, entry === style),
      );
    }
    picker.append(optgroup);
  }
  picker.addEventListener("change", () => {
    style = styleFor(picker.value);
    const url = new URL(location.href);
    url.searchParams.set("style", style.key);
    history.replaceState(null, "", url);
    showStyle(style);
    send({ type: "style", style: style.key });
  });
}

// The map's scale factor, which stays as it starts.
const scaleFactor = devicePixelRatio;

/** The canvas's size in CSS pixels, which the map takes as logical pixels. */
function logicalSize(): { width: number; height: number } {
  return {
    width: Math.max(1, Math.round(canvas.clientWidth)),
    height: Math.max(1, Math.round(canvas.clientHeight)),
  };
}

function parseBackend(value: string | null): Backend | undefined {
  return value === "webgpu" || value === "webgl2" ? value : undefined;
}

worker.addEventListener("message", ({ data }: MessageEvent<FromWorker>) => {
  switch (data.type) {
    case "ready":
      document.documentElement.dataset.backend = data.backend;
      addGestures(canvas, (event: Event, inputs: readonly GestureInput[]) => {
        send({
          type: "gesture",
          inputs,
          time: performance.timeOrigin + event.timeStamp,
        });
      });
      break;
    case "loaded":
      if (data.style === style.key) {
        showStatus("");
        document.documentElement.dataset.loaded = data.style;
      }
      break;
    case "attributions":
      showAttributions(data.attributions);
      break;
    case "error":
      showStatus(data.message, "error");
      failed ||= data.fatal;
      break;
  }
});
worker.addEventListener("error", (event) => {
  showStatus(event.message || "The map's Web Worker failed.", "error");
  failed = true;
});

fillPicker();
showStyle(style);
// The session sizes the canvas's drawing buffer to the map's size at its
// scale factor; the page sizes the element.
const offscreen = canvas.transferControlToOffscreen();
send(
  {
    type: "start",
    canvas: offscreen,
    size: logicalSize(),
    scaleFactor,
    backend: parseBackend(params.get("backend")),
    style: style.key,
  },
  [offscreen],
);
new ResizeObserver(() => send({ type: "resize", size: logicalSize() })).observe(
  canvas,
);
canvas.focus();
