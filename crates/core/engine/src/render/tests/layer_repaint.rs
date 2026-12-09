//! Frame clock propagation to `Layer::evaluate` and `Layer::prepare`, and
//! continuous / scheduled layer repaint signaling (`Evaluation::repaint`).

use std::sync::Arc;
use std::time::Duration;

use mln_style::layer::{LayerStyle, LayerTypeInfo, NoProperties, SourceKind, StyleLayerType};
use mln_style::size::Size;
use mln_style::time::Instant;
use mln_style::types::VisibilityType;
use mln_style::{Edit, Layer as StyleLayer, Style};
use parking_lot::Mutex;

use super::{TestRenderer, update_parameters};
use crate::RegistryBuilder;
use crate::camera::transform::Transform;
use crate::camera::{CameraOptions, ConstrainMode};
use crate::draw::draws::Draws;
use crate::layer::{EvaluateCx, Evaluation, FrameTile, Layer, LayerValues, NoTiles, PrepareCx};
use crate::map::MapMode;
use crate::render::events::{RendererEvent, Repaint};
use crate::render::update_parameters::UpdateParameters;

/// What the test layer's `evaluate` returns next, based on the frame's time.
#[derive(Clone, Copy, Default)]
enum RepaintPlan {
    /// Default `Evaluation::TRANSLUCENT` with no repaint requested.
    #[default]
    Idle,
    /// Requests `Repaint::Now` while `time_point < until`, then stops.
    ContinuousUntil(Instant),
    /// Requests `Repaint::At(at)` while `time_point < at`, then stops.
    ScheduledAt(Instant),
    /// Always returns the given `Evaluation`.
    Fixed(Evaluation),
}

#[derive(Default)]
struct ProbeState {
    plan: RepaintPlan,
    evaluate_times: Vec<Option<Instant>>,
    prepare_times: Vec<Option<Instant>>,
}

#[derive(Clone, Default)]
struct ProbeHandle(Arc<Mutex<ProbeState>>);

struct ProbeStyle;

impl StyleLayerType for ProbeStyle {
    const INFO: LayerTypeInfo = LayerTypeInfo { name: "test.probe", source: SourceKind::None, from_json: false };

    type LayoutProperties = NoProperties;
    type PaintProperties = NoProperties;
    type Extra = ProbeHandle;
}

struct ProbeLayer {
    state: ProbeHandle,
}

impl Layer for ProbeLayer {
    type Style = ProbeStyle;
    type Input = NoTiles;
    type Tile = ();

    fn new(values: &LayerValues<Self::Style>) -> Self {
        ProbeLayer { state: values.style.extra.clone() }
    }

    fn evaluate(&mut self, cx: EvaluateCx<'_, Self>) -> Evaluation {
        let now = cx.time_point();
        let mut state = self.state.0.lock();
        state.evaluate_times.push(now);
        match state.plan {
            RepaintPlan::Idle => Evaluation::TRANSLUCENT,
            RepaintPlan::ContinuousUntil(until) => {
                let repaint = if now.is_some_and(|now| now < until) { Repaint::Now } else { Repaint::Idle };
                Evaluation { repaint, ..Evaluation::TRANSLUCENT }
            }
            RepaintPlan::ScheduledAt(at) => {
                let repaint = if now.is_some_and(|now| now < at) { Repaint::At(at) } else { Repaint::Idle };
                Evaluation { repaint, ..Evaluation::TRANSLUCENT }
            }
            RepaintPlan::Fixed(eval) => eval,
        }
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, '_, Self>, _tiles: &[FrameTile<'_, Self>], _out: &mut Draws) {
        assert_eq!(cx.frame.time_point, cx.frame.time_point());
        self.state.0.lock().prepare_times.push(cx.frame.time_point());
    }
}

/// A minimal layer that relies on the default `Layer::evaluate` implementation.
struct DefaultEvalStyle;

impl StyleLayerType for DefaultEvalStyle {
    const INFO: LayerTypeInfo = LayerTypeInfo { name: "test.default-eval", source: SourceKind::None, from_json: false };

    type LayoutProperties = NoProperties;
    type PaintProperties = NoProperties;
    type Extra = ();
}

struct DefaultEvalLayer;

impl Layer for DefaultEvalLayer {
    type Style = DefaultEvalStyle;
    type Input = NoTiles;
    type Tile = ();

    fn new(_values: &LayerValues<Self::Style>) -> Self {
        DefaultEvalLayer
    }
}

struct Harness {
    registry: Arc<crate::Registry>,
    renderer: TestRenderer,
    transform: Transform,
    style: Style,
}

impl Harness {
    fn new() -> Self {
        let mut builder = RegistryBuilder::new();
        mln_style::expression::functions::register_builtin_functions(builder.functions_mut()).unwrap();
        builder.add_layer_type::<ProbeLayer>().unwrap();
        builder.add_layer_type::<DefaultEvalLayer>().unwrap();
        let registry = builder.build();
        let renderer = TestRenderer::with_registry(Size::new(64, 64), Arc::clone(&registry), &crate::tests::pool());
        let mut transform = Transform::new(ConstrainMode::HeightOnly);
        transform.resize(Size::new(64, 64)).unwrap();
        let style = Style::new(Arc::clone(registry.style()));
        Harness { registry, renderer, transform, style }
    }

    fn add_probe(
        &mut self,
        id: &str,
        plan: RepaintPlan,
        visibility: VisibilityType,
        min_zoom: f64,
        max_zoom: f64,
    ) -> ProbeHandle {
        let handle = ProbeHandle(Arc::new(Mutex::new(ProbeState { plan, ..Default::default() })));
        let mut layer_style = LayerStyle::<ProbeStyle>::new(id.to_owned(), String::new());
        layer_style.extra = handle.clone();
        let mut layer = StyleLayer::from_style(Arc::new(layer_style), Arc::clone(self.registry.style().functions()));
        layer.set_visibility(visibility);
        layer.set_min_zoom(min_zoom);
        layer.set_max_zoom(max_zoom);
        self.style.apply(Edit::AddLayer { layer, before: None }).unwrap();
        handle
    }

    fn set_visibility(&mut self, id: &str, visibility: VisibilityType) {
        let json = match visibility {
            VisibilityType::Visible => r#""visible""#,
            VisibilityType::None => r#""none""#,
        };
        self.style.set_layer_property_json(id, "visibility", json).unwrap();
    }

    fn frame(&mut self, mode: MapMode, time_point: Option<Instant>) -> Repaint {
        let parameters = UpdateParameters {
            time_point,
            fade_duration: Some(Duration::ZERO),
            ..update_parameters(Arc::new(self.style.clone()), self.transform.view().clone(), mode)
        };
        self.renderer
            .frame(&Arc::new(parameters))
            .into_iter()
            .find_map(|event| match event {
                RendererEvent::RenderFrameFinished { repaint, error, .. } => {
                    assert!(error.is_none(), "frame failed: {error:?}");
                    Some(repaint)
                }
                _ => None,
            })
            .expect("the frame's report")
    }
}

#[test]
fn custom_layer_receives_frame_time_point_in_evaluate_and_prepare() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let t1 = start + Duration::from_millis(16);
    let probe = harness.add_probe(
        "probe",
        RepaintPlan::ContinuousUntil(t1 + Duration::from_millis(16)),
        VisibilityType::Visible,
        0.0,
        24.0,
    );

    harness.frame(MapMode::Continuous, Some(start));
    harness.frame(MapMode::Continuous, Some(t1));
    // Static mode has no frame clock; the layer re-evaluates with `None`.
    assert_eq!(harness.frame(MapMode::Static, None), Repaint::Idle);

    let state = probe.0.lock();
    assert_eq!(state.evaluate_times, vec![Some(start), Some(t1), None]);
    assert_eq!(state.prepare_times, vec![Some(start), Some(t1), None]);
}

#[test]
fn continuous_needs_repaint_drives_frames_until_layer_stops() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let end = start + Duration::from_millis(100);
    let probe = harness.add_probe("anim", RepaintPlan::ContinuousUntil(end), VisibilityType::Visible, 0.0, 24.0);

    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Now);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start + Duration::from_millis(50))), Repaint::Now);
    assert_eq!(harness.frame(MapMode::Continuous, Some(end)), Repaint::Idle);

    // Once the layer stops asking for repaints, subsequent frames do not
    // re-evaluate it and the map remains idle.
    let eval_count_at_end = probe.0.lock().evaluate_times.len();
    assert_eq!(eval_count_at_end, 3);
    assert_eq!(harness.frame(MapMode::Continuous, Some(end + Duration::from_millis(50))), Repaint::Idle);
    assert_eq!(probe.0.lock().evaluate_times.len(), eval_count_at_end);
}

#[test]
fn scheduled_repaint_at_waits_until_deadline_then_reevaluates() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let due = start + Duration::from_millis(200);
    let probe = harness.add_probe("blink", RepaintPlan::ScheduledAt(due), VisibilityType::Visible, 0.0, 24.0);

    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::At(due));
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start)]);

    // An earlier frame before the deadline preserves the instant without
    // re-evaluating the layer.
    assert_eq!(harness.frame(MapMode::Continuous, Some(start + Duration::from_millis(50))), Repaint::At(due));
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start)]);

    // At the deadline, the layer re-evaluates and clears the instant.
    assert_eq!(harness.frame(MapMode::Continuous, Some(due)), Repaint::Idle);
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start), Some(due)]);

    // Subsequent frames stay idle.
    assert_eq!(harness.frame(MapMode::Continuous, Some(due + Duration::from_millis(50))), Repaint::Idle);
    assert_eq!(probe.0.lock().evaluate_times, vec![Some(start), Some(due)]);
}

#[test]
fn hidden_out_of_zoom_and_static_layers_do_not_request_repaints() {
    let mut harness = Harness::new();
    let start = crate::tests::start_time();
    let due = start + Duration::from_millis(100);
    let always_repaint = Evaluation { repaint: Repaint::Now, ..Evaluation::TRANSLUCENT };
    let always_scheduled = Evaluation { repaint: Repaint::At(due), ..Evaluation::TRANSLUCENT };

    // Hidden layer does not request repaints until made visible.
    harness.add_probe("hidden", RepaintPlan::Fixed(always_repaint), VisibilityType::None, 0.0, 24.0);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);

    harness.set_visibility("hidden", VisibilityType::Visible);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Now);
    harness.set_visibility("hidden", VisibilityType::None);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);

    // Layer outside its zoom range does not request repaints until in range.
    let ranged = harness.add_probe("ranged", RepaintPlan::Fixed(always_scheduled), VisibilityType::Visible, 5.0, 24.0);
    harness.transform.jump_to(&CameraOptions { zoom: Some(2.0), ..Default::default() });
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);

    harness.transform.jump_to(&CameraOptions { zoom: Some(6.0), ..Default::default() });
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::At(due));

    // Static mode never requests repaints even for visible layers in range.
    harness.set_visibility("hidden", VisibilityType::Visible);
    assert_eq!(harness.frame(MapMode::Static, None), Repaint::Idle);
    assert!(ranged.0.lock().evaluate_times.last().is_some_and(Option::is_none));
}

#[test]
fn default_evaluation_leaves_idle_map_without_repaint() {
    let mut harness = Harness::new();
    let layer_style = LayerStyle::<DefaultEvalStyle>::new("idle".to_owned(), String::new());
    let layer = StyleLayer::from_style(Arc::new(layer_style), Arc::clone(harness.registry.style().functions()));
    harness.style.apply(Edit::AddLayer { layer, before: None }).unwrap();

    let start = crate::tests::start_time();
    assert_eq!(harness.frame(MapMode::Continuous, Some(start)), Repaint::Idle);
    assert_eq!(harness.frame(MapMode::Continuous, Some(start + Duration::from_millis(16))), Repaint::Idle);
}
