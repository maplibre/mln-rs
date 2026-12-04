// Generic Web Lab drawer: renders `LabSnapshot` (probes, global overlays,
// 7-primitive controls, and Nucleus-style verification checklists) with zero
// per-probe TypeScript.

import type {
  LabActiveProbe,
  LabControl,
  LabControlValue,
  LabSnapshot,
} from "./protocol.ts";

export interface LabUiOptions {
  button: HTMLButtonElement;
  buttonName: HTMLElement;
  buttonDetail: HTMLElement;
  drawer: HTMLElement;
  overlaysBox: HTMLElement;
  inspectBox: HTMLElement;
  body: HTMLElement;
  onSelectProbe(id: string | null): void;
  onControl(id: string, value: LabControlValue): void;
  onOverlay(id: string, on: boolean): void;
  onToggleDebug(on: boolean): void;
  onToggleCompare(on: boolean): void;
}

export interface LabUi {
  readonly open: boolean;
  show(): void;
  hide(): void;
  toggle(): void;
  update(snapshot: LabSnapshot): void;
  setWebToggles(state: { debug: boolean; compare: boolean }): void;
}

function formatSlider(value: number, step: number, unit: string): string {
  const decimals = step >= 1 ? 0 : step >= 0.1 ? 1 : 2;
  return `${value.toFixed(decimals)}${unit}`;
}

export function createLabUi(options: LabUiOptions): LabUi {
  const {
    button,
    buttonName,
    buttonDetail,
    drawer,
    overlaysBox,
    inspectBox,
    body,
  } = options;

  let isOpen = false;
  let browsingProbes = false;
  let snapshot: LabSnapshot | null = null;
  let webToggles = { debug: false, compare: false };
  const checkedItems = new Set<string>();

  // In-place patching state so dragging sliders / typing regexes never loses focus.
  let renderedKey = "";
  const controlUpdaters = new Map<string, (ctrl: LabControl) => void>();

  // Static global overlay checkboxes built once.
  const overlayChecks = new Map<string, HTMLInputElement>();
  const makeOverlayChip = (
    id: string,
    label: string,
    onChange: (on: boolean) => void,
  ) => {
    const wrap = document.createElement("label");
    wrap.className = "lab-chip";
    const input = document.createElement("input");
    input.type = "checkbox";
    input.addEventListener("change", () => onChange(input.checked));
    const text = document.createElement("span");
    text.textContent = label;
    wrap.append(input, text);
    overlayChecks.set(id, input);
    return wrap;
  };

  overlaysBox.replaceChildren(
    makeOverlayChip("collision-boxes", "Collisions", (on) =>
      options.onOverlay("collision-boxes", on),
    ),
    makeOverlayChip("tile-boundaries", "Tile bounds", (on) =>
      options.onOverlay("tile-boundaries", on),
    ),
    makeOverlayChip("tap-inspect", "Tap inspect", (on) =>
      options.onOverlay("tap-inspect", on),
    ),
    makeOverlayChip("debug", "Perf HUD (D)", (on) => options.onToggleDebug(on)),
    makeOverlayChip("compare", "Compare GL JS", (on) =>
      options.onToggleCompare(on),
    ),
  );

  function syncButton() {
    const active = snapshot?.active ?? null;
    const overlaysOn =
      (snapshot?.overlays.collision_boxes ?? false) ||
      (snapshot?.overlays.tile_boundaries ?? false) ||
      (snapshot?.overlays.tap_inspect ?? false) ||
      webToggles.debug ||
      webToggles.compare;
    button.classList.toggle("active", isOpen || active !== null || overlaysOn);
    button.setAttribute("aria-expanded", String(isOpen));
    buttonName.textContent = active ? active.title : "Lab";
    buttonDetail.textContent = active
      ? "Active probe · L"
      : overlaysOn
        ? "Overlays on · L"
        : "Probes & tools · L";
  }

  function syncOverlays() {
    const set = (id: string, val: boolean) => {
      const el = overlayChecks.get(id);
      if (el) el.checked = val;
    };
    set("collision-boxes", snapshot?.overlays.collision_boxes ?? false);
    set("tile-boundaries", snapshot?.overlays.tile_boundaries ?? false);
    set("tap-inspect", snapshot?.overlays.tap_inspect ?? false);
    set("debug", webToggles.debug);
    set("compare", webToggles.compare);

    const readout = snapshot?.inspect_readout;
    inspectBox.hidden = !readout;
    inspectBox.textContent = readout ?? "";
  }

  function renderCatalog(current: LabSnapshot) {
    renderedKey = "catalog";
    controlUpdaters.clear();
    const frag = document.createDocumentFragment();

    if (current.active) {
      const bar = document.createElement("div");
      bar.className = "lab-row";
      const resume = document.createElement("button");
      resume.type = "button";
      resume.className = "lab-btn primary";
      resume.textContent = `Resume: ${current.active.title}`;
      resume.addEventListener("click", () => {
        browsingProbes = false;
        renderBody();
      });
      const exit = document.createElement("button");
      exit.type = "button";
      exit.className = "lab-btn";
      exit.textContent = "Exit";
      exit.addEventListener("click", () => {
        browsingProbes = false;
        options.onSelectProbe(null);
      });
      bar.append(resume, exit);
      frag.append(bar);
    }

    const byCategory = new Map<string, typeof current.probes>();
    for (const item of current.probes) {
      const list = byCategory.get(item.category_label);
      if (list) list.push(item);
      else byCategory.set(item.category_label, [item]);
    }

    for (const [heading, items] of byCategory) {
      const section = document.createElement("section");
      section.className = "lab-group";
      const title = document.createElement("h3");
      title.className = "lab-group-title";
      title.textContent = heading;
      section.append(title);
      for (const item of items) {
        const card = document.createElement("button");
        card.type = "button";
        card.className = "lab-probe-item";
        if (current.active?.id === item.id) {
          card.setAttribute("aria-current", "true");
        }
        const name = document.createElement("span");
        name.className = "lab-probe-title";
        name.textContent = item.title;
        const summary = document.createElement("span");
        summary.className = "lab-probe-summary";
        summary.textContent = item.summary;
        card.append(name, summary);
        card.addEventListener("click", () => {
          browsingProbes = false;
          options.onSelectProbe(item.id);
        });
        section.append(card);
      }
      frag.append(section);
    }

    body.replaceChildren(frag);
  }

  function buildControl(ctrl: LabControl): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "lab-control";
    if (ctrl.hint) wrap.title = ctrl.hint;

    switch (ctrl.type) {
      case "toggle": {
        const label = document.createElement("label");
        label.className = "lab-toggle";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.checked = ctrl.value;
        input.addEventListener("change", () =>
          options.onControl(ctrl.id, { type: "bool", value: input.checked }),
        );
        const text = document.createElement("span");
        text.textContent = ctrl.label;
        label.append(input, text);
        wrap.append(label);
        controlUpdaters.set(ctrl.id, (next) => {
          if (next.type === "toggle") input.checked = next.value;
        });
        break;
      }
      case "slider": {
        const header = document.createElement("div");
        header.className = "lab-control-head";
        const label = document.createElement("span");
        label.textContent = ctrl.label;
        const valEl = document.createElement("span");
        valEl.className = "lab-value";
        valEl.textContent =
          ctrl.display ?? formatSlider(ctrl.value, ctrl.step, ctrl.unit);
        header.append(label, valEl);

        const input = document.createElement("input");
        input.type = "range";
        input.className = "lab-slider";
        input.min = String(ctrl.min);
        input.max = String(ctrl.max);
        input.step = String(ctrl.step);
        input.value = String(ctrl.value);
        input.addEventListener("input", () => {
          const num = Number(input.value);
          if (!ctrl.display) {
            valEl.textContent = formatSlider(num, ctrl.step, ctrl.unit);
          }
          options.onControl(ctrl.id, { type: "number", value: num });
        });
        wrap.append(header, input);
        controlUpdaters.set(ctrl.id, (next) => {
          if (next.type !== "slider") return;
          valEl.textContent =
            next.display ?? formatSlider(next.value, next.step, next.unit);
          if (document.activeElement !== input) {
            input.value = String(next.value);
          }
        });
        break;
      }
      case "choice": {
        const label = document.createElement("label");
        label.className = "lab-label";
        label.textContent = ctrl.label;
        const select = document.createElement("select");
        select.className = "lab-select";
        for (const opt of ctrl.options) {
          const el = document.createElement("option");
          el.value = opt.value;
          el.textContent = opt.label;
          select.append(el);
        }
        select.value = ctrl.value;
        select.addEventListener("change", () =>
          options.onControl(ctrl.id, { type: "string", value: select.value }),
        );
        wrap.append(label, select);
        controlUpdaters.set(ctrl.id, (next) => {
          if (next.type === "choice") select.value = next.value;
        });
        break;
      }
      case "button": {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = `lab-btn${ctrl.style === "primary" ? " primary" : ""}`;
        btn.textContent = ctrl.label;
        btn.addEventListener("click", () =>
          options.onControl(ctrl.id, { type: "trigger" }),
        );
        wrap.append(btn);
        break;
      }
      case "color": {
        const header = document.createElement("div");
        header.className = "lab-control-head";
        const label = document.createElement("span");
        label.textContent = ctrl.label;
        const valEl = document.createElement("span");
        valEl.className = "lab-value";
        valEl.textContent = ctrl.value;
        header.append(label, valEl);

        const row = document.createElement("div");
        row.className = "lab-swatches";
        const buttons: { hex: string; el: HTMLButtonElement }[] = [];
        for (const hex of ctrl.presets) {
          const swatch = document.createElement("button");
          swatch.type = "button";
          swatch.className = "lab-swatch";
          swatch.style.background = hex;
          swatch.title = hex;
          swatch.setAttribute(
            "aria-pressed",
            String(hex.toLowerCase() === ctrl.value.toLowerCase()),
          );
          swatch.addEventListener("click", () =>
            options.onControl(ctrl.id, { type: "string", value: hex }),
          );
          row.append(swatch);
          buttons.push({ hex, el: swatch });
        }
        wrap.append(header, row);
        controlUpdaters.set(ctrl.id, (next) => {
          if (next.type !== "color") return;
          valEl.textContent = next.value;
          for (const { hex, el } of buttons) {
            el.setAttribute(
              "aria-pressed",
              String(hex.toLowerCase() === next.value.toLowerCase()),
            );
          }
        });
        break;
      }
      case "text": {
        const label = document.createElement("label");
        label.className = "lab-label";
        label.textContent = ctrl.label;
        const input = document.createElement("input");
        input.type = "text";
        input.className = "lab-text";
        input.value = ctrl.value;
        input.placeholder = ctrl.placeholder;
        input.addEventListener("input", () =>
          options.onControl(ctrl.id, { type: "string", value: input.value }),
        );
        wrap.append(label, input);
        controlUpdaters.set(ctrl.id, (next) => {
          if (next.type === "text" && document.activeElement !== input) {
            input.value = next.value;
          }
        });
        break;
      }
      case "readout": {
        const label = document.createElement("div");
        label.className = "lab-label";
        label.textContent = ctrl.label;
        const pre = document.createElement("pre");
        pre.className = "lab-readout";
        pre.textContent = ctrl.text;
        wrap.append(label, pre);
        controlUpdaters.set(ctrl.id, (next) => {
          if (next.type === "readout") pre.textContent = next.text;
        });
        break;
      }
    }
    return wrap;
  }

  function renderActiveProbe(probe: LabActiveProbe) {
    const key =
      `probe:${probe.id}:` +
      probe.controls.map((c) => `${c.id}:${c.type}`).join(",");
    if (key === renderedKey) {
      for (const ctrl of probe.controls) {
        controlUpdaters.get(ctrl.id)?.(ctrl);
      }
      return;
    }

    renderedKey = key;
    controlUpdaters.clear();
    const frag = document.createDocumentFragment();

    const nav = document.createElement("div");
    nav.className = "lab-nav";
    const back = document.createElement("button");
    back.type = "button";
    back.className = "lab-btn";
    back.textContent = "← Probes";
    back.addEventListener("click", () => {
      browsingProbes = true;
      renderBody();
    });
    const exit = document.createElement("button");
    exit.type = "button";
    exit.className = "lab-btn";
    exit.textContent = "Exit";
    exit.addEventListener("click", () => {
      browsingProbes = false;
      options.onSelectProbe(null);
    });
    nav.append(back, exit);
    frag.append(nav);

    const cat = document.createElement("div");
    cat.className = "lab-category-tag";
    cat.textContent = probe.category_label;
    const heading = document.createElement("h2");
    heading.className = "lab-probe-heading";
    heading.textContent = probe.title;
    const summary = document.createElement("p");
    summary.className = "lab-probe-desc";
    summary.textContent = probe.summary;
    frag.append(cat, heading, summary);

    const controlsBox = document.createElement("div");
    controlsBox.className = "lab-controls";
    for (const ctrl of probe.controls) {
      controlsBox.append(buildControl(ctrl));
    }
    frag.append(controlsBox);

    if (probe.checklist.length > 0) {
      const verify = document.createElement("section");
      verify.className = "lab-checklist";
      const verifyTitle = document.createElement("h3");
      verifyTitle.className = "lab-group-title";
      verifyTitle.textContent = "Verify";
      verify.append(verifyTitle);
      probe.checklist.forEach((item, index) => {
        const checkKey = `${probe.id}:${index}`;
        const row = document.createElement("label");
        row.className = "lab-check-item";
        const box = document.createElement("input");
        box.type = "checkbox";
        box.checked = checkedItems.has(checkKey);
        box.addEventListener("change", () => {
          if (box.checked) checkedItems.add(checkKey);
          else checkedItems.delete(checkKey);
        });
        const text = document.createElement("span");
        text.textContent = item;
        row.append(box, text);
        verify.append(row);
      });
      frag.append(verify);
    }

    body.replaceChildren(frag);
  }

  function renderBody() {
    if (!snapshot) return;
    if (snapshot.active && !browsingProbes) {
      renderActiveProbe(snapshot.active);
    } else {
      renderCatalog(snapshot);
    }
  }

  function setOpen(next: boolean) {
    isOpen = next;
    drawer.hidden = !isOpen;
    syncButton();
    if (isOpen) renderBody();
  }

  button.addEventListener("click", () => setOpen(!isOpen));

  return {
    get open() {
      return isOpen;
    },
    show() {
      setOpen(true);
    },
    hide() {
      setOpen(false);
    },
    toggle() {
      setOpen(!isOpen);
    },
    update(next) {
      const prevActive = snapshot?.active?.id ?? null;
      snapshot = next;
      if (next.active?.id !== prevActive) {
        browsingProbes = false;
      }
      syncButton();
      syncOverlays();
      if (isOpen) renderBody();
    },
    setWebToggles(state) {
      webToggles = state;
      syncButton();
      syncOverlays();
    },
  };
}
