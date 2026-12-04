// The Lab controls over the map, in egui, matching the web Lab's chrome:
// - top-left: style picker button + Lab drawer button
// - left drawer: global debug overlays + grouped probe list + generic 7-widget
//   control inspector + Nucleus-style manual verification checklist
// - top-right: clean About & Gestures popover
// - bottom-left: backend badge / switcher
// - bottom-right: zoom, compass, attributions
//
// The WebGPU logo (assets/webgpu.svg) is W3C's, under CC BY 4.0, which the
// about panel credits; the Metal logo (assets/metal.svg) is Apple's, from
// Wikimedia Commons, where it is in the public domain; the Vulkan logo
// (assets/vulkan.svg) is Khronos's, from Wikimedia Commons. Vulkan and the
// Vulkan logo are trademarks of the Khronos Group, which the about panel
// says. The OpenGL logo (assets/opengl.svg) is from Wikimedia Commons too,
// vectorised by Vulphere: too simple for copyright, so in the public domain,
// and a trademark of Hewlett Packard Enterprise that the Khronos Group uses
// under licence.

use std::collections::{BTreeMap, BTreeSet};

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Frame, Id, LayerId, Margin, Order, Rect, Response, RichText, Sense,
    Shadow, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use mln_engine::geo::ScreenCoordinate;
use mln_example_common::catalog::StyleEntry;
use mln_example_common::lab::{
    ActiveProbeSnapshot, ButtonStyle, Control, ControlKind, ControlValue, LabSnapshot, ProbeCategory,
};

use crate::backend::Kind;

/// What the controls ask of the map or Lab.
#[derive(Clone)]
pub(crate) enum Action {
    ZoomIn,
    ZoomOut,
    /// Ease the bearing and pitch back to zero.
    ResetNorth,
    /// Load the catalog style at this index of `Shown::styles`.
    PickStyle(usize),
    /// Activate a Lab probe by ID, or `None` to return to free exploration.
    SelectProbe(Option<String>),
    /// Update one control of the active Lab probe.
    SetProbeControl {
        id: String,
        value: ControlValue,
    },
    /// Toggle a global Lab overlay (`collision-boxes`, `tile-boundaries`, `tap-inspect`).
    SetGlobalOverlay {
        id: &'static str,
        on: bool,
    },
    /// Render with this backend from the next frame on.
    SetBackend(Kind),
}

/// What the controls show, as of this frame.
pub(crate) struct Shown<'a> {
    pub styles: &'a [StyleEntry],
    pub style: &'a StyleEntry,
    /// Whether the active style (catalog or probe-owned) uses a dark theme.
    pub dark: bool,
    /// The loaded style's own name, for a custom URL or probe style.
    pub style_name: &'a str,
    pub loading: bool,
    pub bearing: f64,
    pub pitch: f64,
    /// The sources' attributions, as HTML.
    pub attributions: &'a [String],
    /// The backend the map renders with.
    pub backend: Kind,
    /// Lines about the renderer: its adapter, its frame time.
    pub status: &'a [String],
    /// The box a box-zoom drag draws, corner to corner in logical pixels.
    pub box_zoom: Option<[ScreenCoordinate; 2]>,
    /// Current Lab snapshot (probes, active probe controls, global overlays).
    pub lab: &'a LabSnapshot,
}

/// The controls' own UI state.
#[derive(Default)]
pub(crate) struct Controls {
    styles_open: bool,
    about_open: bool,
    pub(crate) lab_open: bool,
    /// When true, show the probe catalog list even while a probe is active.
    browsing_probes: bool,
    /// Per-probe local text buffers for [`ControlKind::Text`] inputs.
    text_buffers: BTreeMap<String, String>,
    /// Checked items in each probe's verification checklist: `(probe_id, index)`.
    checked_items: BTreeSet<(String, usize)>,
}

impl Controls {
    pub(crate) fn open_lab(&mut self) {
        self.lab_open = true;
        self.browsing_probes = false;
        self.styles_open = false;
        self.about_open = false;
    }

    pub(crate) fn toggle_lab(&mut self) {
        self.lab_open = !self.lab_open;
        if self.lab_open {
            self.styles_open = false;
            self.about_open = false;
        }
    }
}

const GAP: f32 = 10.0;
const BUTTON: f32 = 32.0;
const PANEL_WIDTH: f32 = 300.0;
const LAB_WIDTH: f32 = 332.0;

/// The web demo's colour tokens (page.css), light or dark.
struct Palette {
    surface: Color32,
    surface_alt: Color32,
    ink: Color32,
    muted: Color32,
    line: Color32,
    hover: Color32,
    north: Color32,
    accent: Color32,
    shadow: Color32,
}

impl Palette {
    fn new(dark: bool) -> Self {
        let hex = |s: &str| Color32::from_hex(s).unwrap_or(Color32::MAGENTA);
        if dark {
            Palette {
                surface: hex("#222a33"),
                surface_alt: hex("#1b222a"),
                ink: hex("#e6eaee"),
                muted: hex("#9ba6b1"),
                line: Color32::from_white_alpha(36),
                hover: Color32::from_white_alpha(20),
                north: hex("#ff6a5a"),
                accent: hex("#7eaaf2"),
                shadow: Color32::from_black_alpha(128),
            }
        } else {
            Palette {
                surface: hex("#ffffff"),
                surface_alt: hex("#f4f6f8"),
                ink: hex("#1d2733"),
                muted: hex("#5d6874"),
                line: Color32::from_rgba_unmultiplied(29, 39, 51, 36),
                hover: Color32::from_rgba_unmultiplied(29, 39, 51, 18),
                north: hex("#d2392b"),
                accent: hex("#2f6fd6"),
                shadow: Color32::from_black_alpha(40),
            }
        }
    }

    fn apply(&self, ctx: &egui::Context, dark: bool) {
        let mut visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        visuals.override_text_color = Some(self.ink);
        visuals.hyperlink_color = self.accent;
        visuals.selection.bg_fill = self.accent;
        visuals.window_fill = self.surface;
        visuals.window_stroke = Stroke::new(1.0, self.line);
        visuals.widgets.hovered.weak_bg_fill = self.hover;
        visuals.widgets.hovered.bg_fill = self.hover;
        visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ctx.set_visuals(visuals);
    }

    fn control(&self) -> Frame {
        Frame::new()
            .fill(self.surface)
            .stroke(Stroke::new(1.0, self.line))
            .corner_radius(CornerRadius::same(6))
            .shadow(Shadow { offset: [0, 1], blur: 3, spread: 0, color: self.shadow })
    }

    fn panel(&self) -> Frame {
        Frame::new()
            .fill(self.surface)
            .stroke(Stroke::new(1.0, self.line))
            .corner_radius(CornerRadius::same(8))
            .shadow(Shadow { offset: [0, 6], blur: 24, spread: 0, color: self.shadow })
            .inner_margin(Margin::same(8))
    }
}

fn box_zoom(ctx: &egui::Context, palette: &Palette, [a, b]: [ScreenCoordinate; 2]) {
    let rect = Rect::from_two_pos(pos2(a.x as f32, a.y as f32), pos2(b.x as f32, b.y as f32));
    let painter = ctx.layer_painter(LayerId::new(Order::Background, Id::unique("box zoom")));
    let fill = palette.accent.gamma_multiply(0.15);
    painter.rect(rect, CornerRadius::ZERO, fill, Stroke::new(1.0, palette.accent), StrokeKind::Inside);
}

fn layer(id: &str, anchor: Align2, offset: Vec2) -> egui::Area {
    egui::Area::new(Id::unique(id)).anchor(anchor, offset).order(Order::Foreground).constrain(true)
}

fn icon_button(
    ui: &mut Ui,
    palette: &Palette,
    hint: &str,
    icon: impl FnOnce(&egui::Painter, Rect, &Palette),
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(BUTTON), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), palette.hover);
    }
    icon(ui.painter(), rect, palette);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint)
}

impl Controls {
    /// Lays the controls out over the map for one frame; returns what the user
    /// asked of the map or Lab.
    pub(crate) fn show(&mut self, ctx: &egui::Context, shown: &Shown<'_>) -> Vec<Action> {
        let palette = Palette::new(shown.dark);
        palette.apply(ctx, shown.dark);
        let mut actions = Vec::new();

        // Popovers close when pressing the map; the Lab drawer stays open so
        // users can pan, tilt, and tap the map while interacting with probes.
        let pressed_map = ctx.input(|i| i.pointer.any_pressed()) && !ctx.is_pointer_over_egui();
        if pressed_map {
            self.styles_open = false;
            self.about_open = false;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.styles_open || self.about_open {
                self.styles_open = false;
                self.about_open = false;
            } else {
                self.lab_open = false;
            }
        }

        self.top_left_bar(ctx, &palette, shown);
        if self.styles_open {
            self.style_list(ctx, &palette, shown, &mut actions);
        } else if self.lab_open {
            self.lab_drawer(ctx, &palette, shown, &mut actions);
        }
        self.about_button(ctx, &palette);
        if self.about_open {
            about_panel(ctx, &palette, shown);
        }
        camera_controls(ctx, &palette, shown, &mut actions);
        backend_label(ctx, &palette, shown.backend, &mut actions);
        attribution(ctx, &palette, shown.attributions);
        if let Some(corners) = shown.box_zoom {
            box_zoom(ctx, &palette, corners);
        }
        actions
    }

    fn top_left_bar(&mut self, ctx: &egui::Context, palette: &Palette, shown: &Shown<'_>) {
        layer("top-left-bar", Align2::LEFT_TOP, vec2(GAP, GAP)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                // Style picker button
                let style_resp = palette
                    .control()
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(124.0);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let name = style_name(shown.style, shown.style_name, shown.lab.active.as_ref());
                                ui.label(RichText::new(name).size(14.0).strong());
                                let detail = if shown.loading {
                                    "Loading…"
                                } else if shown.lab.active.as_ref().is_some_and(|p| p.owns_style) {
                                    "Lab probe style"
                                } else if shown.style.provider == name {
                                    ""
                                } else {
                                    shown.style.provider.as_str()
                                };
                                if !detail.is_empty() {
                                    ui.label(RichText::new(detail).size(12.0).color(palette.muted));
                                }
                            });
                            let (chevron, _) = ui.allocate_exact_size(vec2(16.0, 30.0), Sense::hover());
                            let c = chevron.right_center() - vec2(6.0, 0.0);
                            ui.painter().add(Shape::line(
                                vec![c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)],
                                Stroke::new(1.6, palette.muted),
                            ));
                        });
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if style_resp.clicked() {
                    self.styles_open = !self.styles_open;
                    self.about_open = false;
                }

                // Lab drawer toggle button
                let active_probe = shown.lab.active.as_ref();
                let overlays_on = shown.lab.overlays.collision_boxes
                    || shown.lab.overlays.tile_boundaries
                    || shown.lab.overlays.tap_inspect;
                let has_active = active_probe.is_some() || overlays_on;
                let stroke = if self.lab_open || has_active {
                    Stroke::new(1.5, palette.accent)
                } else {
                    Stroke::new(1.0, palette.line)
                };
                let lab_resp = palette
                    .control()
                    .stroke(stroke)
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let title = active_probe.map_or("Lab", |probe| probe.title.as_str());
                            ui.label(RichText::new(title).size(14.0).strong().color(if has_active {
                                palette.accent
                            } else {
                                palette.ink
                            }));
                            let sub = if active_probe.is_some() {
                                "Active probe · L"
                            } else if overlays_on {
                                "Overlays on · L"
                            } else {
                                "Probes & tools · L"
                            };
                            ui.label(RichText::new(sub).size(12.0).color(palette.muted));
                        });
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if lab_resp.clicked() {
                    self.toggle_lab();
                }
            });
        });
    }

    fn style_list(&mut self, ctx: &egui::Context, palette: &Palette, shown: &Shown<'_>, actions: &mut Vec<Action>) {
        let max_height = (ctx.content_rect().height() - 120.0).max(160.0);
        layer("styles", Align2::LEFT_TOP, vec2(GAP, GAP + 52.0)).show(ctx, |ui| {
            palette.panel().show(ui, |ui| {
                ui.set_width(PANEL_WIDTH - 40.0);
                let mut groups: Vec<(&str, Vec<(usize, &StyleEntry)>)> = Vec::new();
                for (index, style) in shown.styles.iter().enumerate() {
                    let count = shown.styles.iter().filter(|other| other.provider == style.provider).count();
                    let heading = if count > 1 { style.provider.as_str() } else { "Other" };
                    if let Some((_, items)) = groups.iter_mut().find(|(name, _)| *name == heading) {
                        items.push((index, style));
                    } else {
                        groups.push((heading, vec![(index, style)]));
                    }
                }
                egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (group_index, (heading, items)) in groups.iter().enumerate() {
                        if group_index > 0 {
                            ui.add_space(6.0);
                        }
                        Frame::new().inner_margin(Margin::symmetric(10, 2)).show(ui, |ui| {
                            ui.label(RichText::new(heading.to_uppercase()).size(11.0).strong().color(palette.muted));
                        });
                        for &(index, style) in items {
                            let show_provider = *heading == "Other" && style.provider != style.name;
                            if style_row(ui, palette, style, show_provider, style == shown.style).clicked() {
                                self.styles_open = false;
                                actions.push(Action::PickStyle(index));
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                ui.separator();
                ui.label(
                    RichText::new("Or open any style with --style and its key or URL.").size(12.0).color(palette.muted),
                );
            });
        });
    }

    fn lab_drawer(&mut self, ctx: &egui::Context, palette: &Palette, shown: &Shown<'_>, actions: &mut Vec<Action>) {
        let max_height = (ctx.content_rect().height() - 120.0).max(200.0);
        layer("lab-drawer", Align2::LEFT_TOP, vec2(GAP, GAP + 52.0)).show(ctx, |ui| {
            palette.panel().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(LAB_WIDTH);

                // Global overlays strip
                ui.label(RichText::new("GLOBAL OVERLAYS").size(10.5).strong().color(palette.muted));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let mut collisions = shown.lab.overlays.collision_boxes;
                    if ui.checkbox(&mut collisions, "Collisions").changed() {
                        actions.push(Action::SetGlobalOverlay { id: "collision-boxes", on: collisions });
                    }
                    let mut tiles = shown.lab.overlays.tile_boundaries;
                    if ui.checkbox(&mut tiles, "Tile bounds").changed() {
                        actions.push(Action::SetGlobalOverlay { id: "tile-boundaries", on: tiles });
                    }
                    let mut inspect = shown.lab.overlays.tap_inspect;
                    if ui.checkbox(&mut inspect, "Tap inspect").changed() {
                        actions.push(Action::SetGlobalOverlay { id: "tap-inspect", on: inspect });
                    }
                });
                if let Some(readout) = &shown.lab.inspect_readout {
                    ui.add_space(4.0);
                    readout_box(ui, palette, readout);
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                egui::ScrollArea::vertical().id_salt("lab-scroll").max_height(max_height - 96.0).show(ui, |ui| {
                    ui.set_width(LAB_WIDTH - 4.0);
                    if let Some(active) = &shown.lab.active
                        && !self.browsing_probes
                    {
                        self.render_active_probe(ui, palette, active, actions);
                    } else {
                        self.render_probe_catalog(ui, palette, shown.lab, actions);
                    }
                });
            });
        });
    }

    fn render_probe_catalog(&mut self, ui: &mut Ui, palette: &Palette, lab: &LabSnapshot, actions: &mut Vec<Action>) {
        if let Some(active) = &lab.active {
            ui.horizontal(|ui| {
                if ui.button(format!("Resume: {}", active.title)).clicked() {
                    self.browsing_probes = false;
                }
                if ui.button("Exit probe").clicked() {
                    self.browsing_probes = false;
                    actions.push(Action::SelectProbe(None));
                }
            });
            ui.add_space(6.0);
        }

        let active_id = lab.active.as_ref().map(|p| p.id.as_str());
        for category in ProbeCategory::ALL {
            let items: Vec<_> = lab.probes.iter().filter(|p| p.category == category).collect();
            if items.is_empty() {
                continue;
            }
            ui.label(RichText::new(category.label().to_uppercase()).size(10.5).strong().color(palette.muted));
            ui.add_space(3.0);
            for item in items {
                let selected = active_id == Some(item.id.as_str());
                let inner = Frame::new()
                    .inner_margin(Margin::symmetric(8, 6))
                    .corner_radius(CornerRadius::same(6))
                    .fill(if selected { palette.hover } else { Color32::TRANSPARENT })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(&item.title).size(13.5).strong());
                        ui.add(egui::Label::new(RichText::new(&item.summary).size(11.5).color(palette.muted)).wrap());
                    });
                let rect = inner.response.rect;
                let response = inner.response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                if response.hovered() && !selected {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), palette.hover);
                }
                if selected {
                    let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
                    ui.painter().rect_filled(bar, CornerRadius::same(2), palette.accent);
                }
                if response.clicked() {
                    self.browsing_probes = false;
                    self.text_buffers.clear();
                    actions.push(Action::SelectProbe(Some(item.id.clone())));
                }
            }
            ui.add_space(8.0);
        }
    }

    fn render_active_probe(
        &mut self,
        ui: &mut Ui,
        palette: &Palette,
        probe: &ActiveProbeSnapshot,
        actions: &mut Vec<Action>,
    ) {
        ui.horizontal(|ui| {
            if ui.button("← Probes").clicked() {
                self.browsing_probes = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Exit").clicked() {
                    self.text_buffers.clear();
                    actions.push(Action::SelectProbe(None));
                }
            });
        });
        ui.add_space(6.0);
        ui.label(RichText::new(probe.category_label.to_uppercase()).size(10.5).strong().color(palette.accent));
        ui.label(RichText::new(&probe.title).size(16.0).strong());
        ui.add(egui::Label::new(RichText::new(&probe.summary).size(12.0).color(palette.muted)).wrap());
        ui.add_space(8.0);

        // Generic 7-primitive control renderer
        for control in &probe.controls {
            self.render_control(ui, palette, &probe.id, control, actions);
            ui.add_space(6.0);
        }

        // Nucleus-style manual verification checklist
        if !probe.checklist.is_empty() {
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("VERIFY").size(10.5).strong().color(palette.muted));
            ui.add_space(4.0);
            for (index, item) in probe.checklist.iter().enumerate() {
                let key = (probe.id.clone(), index);
                let mut checked = self.checked_items.contains(&key);
                if ui.checkbox(&mut checked, RichText::new(item).size(12.0)).changed() {
                    if checked {
                        self.checked_items.insert(key);
                    } else {
                        self.checked_items.remove(&key);
                    }
                }
            }
        }
    }

    fn render_control(
        &mut self,
        ui: &mut Ui,
        palette: &Palette,
        probe_id: &str,
        control: &Control,
        actions: &mut Vec<Action>,
    ) {
        let hint = control.hint.as_deref();
        match &control.kind {
            ControlKind::Toggle { value } => {
                let mut current = *value;
                let mut resp = ui.checkbox(&mut current, &control.label);
                if let Some(h) = hint {
                    resp = resp.on_hover_text(h);
                }
                if resp.changed() {
                    actions
                        .push(Action::SetProbeControl { id: control.id.clone(), value: ControlValue::Bool(current) });
                }
            }
            ControlKind::Slider { value, min, max, step, unit, display } => {
                ui.horizontal(|ui| {
                    ui.label(&control.label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let text = match display {
                            Some(formatted) => formatted.clone(),
                            None => format_slider_value(*value, *step, unit),
                        };
                        ui.label(RichText::new(text).monospace().size(11.5).color(palette.muted));
                    });
                });
                let mut current = *value;
                let slider = egui::Slider::new(&mut current, *min..=*max).step_by(*step).show_value(false);
                let resp = ui.add_sized([ui.available_width(), 20.0], slider);
                if resp.changed() {
                    actions
                        .push(Action::SetProbeControl { id: control.id.clone(), value: ControlValue::Number(current) });
                }
            }
            ControlKind::Choice { value, options } => {
                ui.label(RichText::new(&control.label).size(12.0).color(palette.muted));
                let selected_label =
                    options.iter().find(|opt| opt.value == *value).map_or(value.as_str(), |opt| opt.label.as_str());
                let mut picked = value.clone();
                egui::ComboBox::from_id_salt((probe_id, &control.id))
                    .width(ui.available_width())
                    .selected_text(selected_label)
                    .show_ui(ui, |ui| {
                        for opt in options {
                            ui.selectable_value(&mut picked, opt.value.clone(), &opt.label);
                        }
                    });
                if picked != *value {
                    actions
                        .push(Action::SetProbeControl { id: control.id.clone(), value: ControlValue::String(picked) });
                }
            }
            ControlKind::Button { style } => {
                let mut btn = egui::Button::new(&control.label).stroke(Stroke::new(1.0, palette.line));
                if *style == ButtonStyle::Primary {
                    btn = btn.fill(palette.accent.gamma_multiply(0.22));
                }
                if ui.add_sized([ui.available_width(), 28.0], btn).clicked() {
                    actions.push(Action::SetProbeControl { id: control.id.clone(), value: ControlValue::Trigger });
                }
            }
            ControlKind::Color { value, presets } => {
                ui.horizontal(|ui| {
                    ui.label(&control.label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(value).monospace().size(11.5).color(palette.muted));
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    for preset in presets {
                        let fill = Color32::from_hex(preset).unwrap_or(Color32::GRAY);
                        let active = preset.eq_ignore_ascii_case(value);
                        let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                        ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
                        let stroke =
                            if active { Stroke::new(2.0, palette.accent) } else { Stroke::new(1.0, palette.line) };
                        ui.painter().rect_stroke(rect, CornerRadius::same(4), stroke, StrokeKind::Inside);
                        if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(preset).clicked() && !active {
                            actions.push(Action::SetProbeControl {
                                id: control.id.clone(),
                                value: ControlValue::String(preset.clone()),
                            });
                        }
                    }
                });
            }
            ControlKind::Text { value, placeholder } => {
                ui.label(RichText::new(&control.label).size(12.0).color(palette.muted));
                let key = format!("{probe_id}:{}", control.id);
                let buf = self.text_buffers.entry(key).or_insert_with(|| value.clone());
                let resp =
                    ui.add_sized([ui.available_width(), 24.0], egui::TextEdit::singleline(buf).hint_text(placeholder));
                if resp.changed() {
                    actions.push(Action::SetProbeControl {
                        id: control.id.clone(),
                        value: ControlValue::String(buf.clone()),
                    });
                } else if !resp.has_focus() && *buf != *value {
                    *buf = value.clone();
                }
            }
            ControlKind::Readout { text } => {
                ui.label(RichText::new(&control.label).size(11.5).color(palette.muted));
                readout_box(ui, palette, text);
            }
        }
    }

    fn about_button(&mut self, ctx: &egui::Context, palette: &Palette) {
        layer("about-button", Align2::RIGHT_TOP, vec2(-GAP, GAP)).show(ctx, |ui| {
            palette.control().show(ui, |ui| {
                let response = icon_button(ui, palette, "About & gestures", |p, rect, palette| {
                    p.text(rect.center(), Align2::CENTER_CENTER, "?", egui::FontId::proportional(16.0), palette.ink);
                });
                if response.clicked() {
                    self.about_open = !self.about_open;
                    self.styles_open = false;
                }
            });
        });
    }
}

fn readout_box(ui: &mut Ui, palette: &Palette, text: &str) {
    Frame::new()
        .fill(palette.surface_alt)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).monospace().size(11.0)).wrap());
        });
}

fn format_slider_value(value: f64, step: f64, unit: &str) -> String {
    let decimals = if step >= 1.0 {
        0
    } else if step >= 0.1 {
        1
    } else {
        2
    };
    format!("{value:.decimals$}{unit}")
}

fn style_name<'a>(
    style: &'a StyleEntry,
    loaded_name: &'a str,
    active_probe: Option<&'a ActiveProbeSnapshot>,
) -> &'a str {
    if let Some(probe) = active_probe
        && probe.owns_style
    {
        return if loaded_name.is_empty() { probe.title.as_str() } else { loaded_name };
    }
    match (style.name.as_str(), loaded_name) {
        ("", "") => "Custom style",
        ("", name) | (name, _) => name,
    }
}

fn style_row(ui: &mut Ui, palette: &Palette, style: &StyleEntry, show_provider: bool, current: bool) -> Response {
    let inner =
        Frame::new().inner_margin(Margin::symmetric(10, 4)).corner_radius(CornerRadius::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(&style.name).size(14.0).strong());
            if show_provider {
                ui.label(RichText::new(&style.provider).size(12.0).color(palette.muted));
            }
        });
    let rect = inner.response.rect;
    let response = inner.response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if current || response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), palette.hover);
    }
    if current {
        let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        ui.painter().rect_filled(bar, CornerRadius::same(2), palette.accent);
    }
    response
}

const GESTURES: [(&str, &str); 6] = [
    ("Pan", "Drag, or the arrow keys"),
    ("Zoom", "Scroll, pinch, double-click, or + and −"),
    ("Zoom out", "Shift-double-click"),
    ("Zoom to a box", "Shift-drag"),
    ("Rotate and tilt", "Right-drag, Ctrl-drag, two fingers, or Shift and the arrow keys"),
    ("Toggle Lab", "L"),
];

fn about_panel(ctx: &egui::Context, palette: &Palette, shown: &Shown<'_>) {
    layer("about", Align2::RIGHT_TOP, vec2(-GAP, GAP + BUTTON + 8.0)).show(ctx, |ui| {
        palette.panel().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(PANEL_WIDTH);
            ui.label(RichText::new("mln-rs Lab").size(16.0).strong());
            let backends: Vec<&str> = Kind::ALL.iter().map(|kind| kind.name()).collect();
            ui.label(format!(
                "Interactive workbench for mln-rs plugins and APIs, drawing with {}.",
                backends.join(" or ")
            ));
            ui.add_space(8.0);
            egui::Grid::new("gestures").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                for (gesture, how) in GESTURES {
                    ui.label(RichText::new(gesture).strong());
                    ui.add(egui::Label::new(RichText::new(how).color(palette.muted)).wrap());
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            for line in shown.status {
                if !line.is_empty() {
                    ui.label(RichText::new(line).size(12.0).color(palette.muted));
                }
            }
            ui.add_space(4.0);
            ui.hyperlink_to("Source on GitHub", "https://github.com/maplibre/mln-rs");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(RichText::new("WebGPU logo by ").size(11.0).color(palette.muted));
                ui.hyperlink_to(RichText::new("W3C").size(11.0), "https://www.w3.org/2023/02/webgpu-logos.html");
                ui.label(RichText::new(", ").size(11.0).color(palette.muted));
                ui.hyperlink_to(RichText::new("CC BY 4.0").size(11.0), "https://creativecommons.org/licenses/by/4.0/");
            });
            #[cfg(not(target_vendor = "apple"))]
            ui.add(
                egui::Label::new(
                    RichText::new("Vulkan and the Vulkan logo are trademarks of the Khronos Group Inc.")
                        .size(11.0)
                        .color(palette.muted),
                )
                .wrap(),
            );
        });
    });
}

fn camera_controls(ctx: &egui::Context, palette: &Palette, shown: &Shown<'_>, actions: &mut Vec<Action>) {
    layer("camera", Align2::RIGHT_BOTTOM, vec2(-GAP, -(GAP + 26.0))).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.y = GAP;
        palette.control().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if icon_button(ui, palette, "Zoom in", |p, r, palette| plus_minus(p, r, palette.ink, true)).clicked() {
                actions.push(Action::ZoomIn);
            }
            let line = ui.cursor().min.y;
            ui.painter().hline(ui.min_rect().x_range(), line, Stroke::new(1.0, palette.line));
            if icon_button(ui, palette, "Zoom out", |p, r, palette| plus_minus(p, r, palette.ink, false)).clicked() {
                actions.push(Action::ZoomOut);
            }
        });
        palette.control().show(ui, |ui| {
            let (bearing, pitch) = (shown.bearing, shown.pitch);
            let compass =
                icon_button(ui, palette, "Reset north and tilt", |p, r, palette| needle(p, r, palette, bearing, pitch));
            if compass.clicked() {
                actions.push(Action::ResetNorth);
            }
        });
    });
}

fn plus_minus(p: &egui::Painter, rect: Rect, ink: Color32, plus: bool) {
    let c = rect.center();
    let stroke = Stroke::new(1.6, ink);
    p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], stroke);
    if plus {
        p.line_segment([c + vec2(0.0, -5.0), c + vec2(0.0, 5.0)], stroke);
    }
}

fn needle(p: &egui::Painter, rect: Rect, palette: &Palette, bearing: f64, pitch: f64) {
    let c = rect.center();
    let angle = (-bearing as f32).to_radians();
    let flatten = (pitch as f32 * 0.7).to_radians().cos();
    let at = |x: f32, y: f32| {
        let (x, y) = (x * angle.cos() - y * angle.sin(), x * angle.sin() + y * angle.cos());
        c + vec2(x, y * flatten)
    };
    p.add(Shape::convex_polygon(vec![at(0.0, -7.5), at(3.0, 0.0), at(-3.0, 0.0)], palette.north, Stroke::NONE));
    p.add(Shape::convex_polygon(vec![at(0.0, 7.5), at(3.0, 0.0), at(-3.0, 0.0)], palette.muted, Stroke::NONE));
}

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(String),
    Link { text: String, url: String },
}

fn backend_label(ctx: &egui::Context, palette: &Palette, backend: Kind, actions: &mut Vec<Action>) {
    let logo = match backend {
        #[cfg(target_os = "macos")]
        Kind::Metal => Some((egui::include_image!("../assets/metal.svg"), 18.0)),
        #[cfg(not(target_vendor = "apple"))]
        Kind::Vulkan => Some((egui::include_image!("../assets/vulkan.svg"), 22.4)),
        #[cfg(windows)]
        Kind::D3d12 => None,
        Kind::WebGpu => Some((egui::include_image!("../assets/webgpu.svg"), 18.0)),
        #[cfg(target_os = "linux")]
        Kind::OpenGl => Some((egui::include_image!("../assets/opengl.svg"), 43.2)),
    };
    let switchable = Kind::ALL.len() > 1;
    layer("backend", Align2::LEFT_BOTTOM, vec2(GAP, -GAP)).interactable(switchable).show(ctx, |ui| {
        let response = palette
            .control()
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some((logo, width)) = logo {
                        ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(width, 18.0)));
                    }
                    ui.add(
                        egui::Label::new(RichText::new(backend.name()).size(12.0).color(palette.ink)).selectable(false),
                    );
                });
            })
            .response;
        if switchable && response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(Action::SetBackend(backend.next()));
        }
    });
}

fn attribution(ctx: &egui::Context, palette: &Palette, attributions: &[String]) {
    let credits = credits(attributions);
    if credits.is_empty() {
        return;
    }
    layer("attribution", Align2::RIGHT_BOTTOM, vec2(-GAP, -GAP)).show(ctx, |ui| {
        Frame::new()
            .fill(palette.surface.gamma_multiply(0.85))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.horizontal(|ui| {
                    for (i, credit) in credits.iter().enumerate() {
                        if i > 0 {
                            ui.label(RichText::new(" ").size(11.0));
                        }
                        for piece in credit {
                            match piece {
                                Piece::Text(text) => {
                                    ui.label(RichText::new(text).size(11.0).color(palette.ink));
                                }
                                Piece::Link { text, url } => {
                                    ui.hyperlink_to(RichText::new(text).size(11.0).color(palette.ink).underline(), url);
                                }
                            }
                        }
                    }
                });
            });
    });
}

fn credits(attributions: &[String]) -> Vec<Vec<Piece>> {
    let all: Vec<(Vec<Piece>, String)> = attributions
        .iter()
        .map(|html| {
            let pieces = pieces(html);
            let text = pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Text(text) | Piece::Link { text, .. } => text.as_str(),
                })
                .collect::<String>()
                .trim()
                .to_owned();
            (pieces, text)
        })
        .collect();
    let repeated = |i: usize, text: &str| {
        all.iter()
            .enumerate()
            .any(|(j, (_, other))| j != i && other.contains(text) && (other.len() > text.len() || j < i))
    };
    all.iter()
        .enumerate()
        .filter(|(i, (_, text))| !text.is_empty() && !repeated(*i, text))
        .map(|(_, (pieces, _))| pieces.clone())
        .collect()
}

fn pieces(html: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut link: Option<String> = None;
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start..];
            break;
        };
        let tag = &rest[start + 1..start + end];
        rest = &rest[start + end + 1..];
        let name = tag.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if name == "a" {
            push_text(&mut pieces, &mut text, None);
            link = href(tag).filter(|url| url.starts_with("http://") || url.starts_with("https://"));
        } else if name == "/a" {
            push_text(&mut pieces, &mut text, link.take());
        }
    }
    text.push_str(rest);
    push_text(&mut pieces, &mut text, link);
    pieces
}

fn push_text(pieces: &mut Vec<Piece>, text: &mut String, url: Option<String>) {
    let decoded = decode_entities(&std::mem::take(text));
    if decoded.is_empty() {
        return;
    }
    match (url, pieces.last_mut()) {
        (Some(url), _) => pieces.push(Piece::Link { text: decoded, url }),
        (None, Some(Piece::Text(before))) => before.push_str(&decoded),
        (None, _) => pieces.push(Piece::Text(decoded)),
    }
}

fn href(tag: &str) -> Option<String> {
    let at = tag.find("href=")? + "href=".len();
    let value = &tag[at..];
    let quote = value.chars().next()?;
    let url = if quote == '"' || quote == '\'' {
        value[1..].split(quote).next()?
    } else {
        value.split_whitespace().next()?
    };
    Some(decode_entities(url))
}

fn decode_entities(text: &str) -> String {
    text.replace("&copy;", "©")
        .replace("&#169;", "©")
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// Whether `pos`, in the window's points, is over a control: a layer above
/// egui's background, which covers the window under the map's controls.
pub(crate) fn over_controls(ctx: &egui::Context, x: f32, y: f32) -> bool {
    ctx.layer_id_at(pos2(x, y)).is_some_and(|layer| layer.order != Order::Background)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_keep_text_and_web_links() {
        let html = r#"<a href="https://openfreemap.org" target="_blank">OpenFreeMap</a> <a href="https://www.openmaptiles.org/">&copy; OpenMapTiles</a> Data from <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a>"#;
        assert_eq!(
            pieces(html),
            vec![
                Piece::Link { text: "OpenFreeMap".into(), url: "https://openfreemap.org".into() },
                Piece::Text(" ".into()),
                Piece::Link { text: "© OpenMapTiles".into(), url: "https://www.openmaptiles.org/".into() },
                Piece::Text(" Data from ".into()),
                Piece::Link { text: "OpenStreetMap".into(), url: "https://www.openstreetmap.org/copyright".into() },
            ]
        );
        assert_eq!(pieces(r#"<a href="javascript:x">x</a> <b>y</b>"#), vec![Piece::Text("x y".into())]);
    }

    #[test]
    fn credits_leave_out_repeats() {
        let attributions = ["© OpenStreetMap contributors".to_owned(), "© OpenStreetMap contributors · ESA".to_owned()];
        assert_eq!(credits(&attributions), vec![vec![Piece::Text("© OpenStreetMap contributors · ESA".into())]]);
        let same = ["A".to_owned(), "A".to_owned()];
        assert_eq!(credits(&same).len(), 1);
    }
}
