//! A renderer's placements: its participants, the frame's placing layers,
//! and the frame's steps, which `placement`'s comment lists.

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use mln_style::expression::EvaluationContext;
use mln_style::layer::{ErasedLayerStyle, layer_type_name};
use mln_style::property::value::PropertyValue;
use mln_style::time::Instant;

use super::index::{CollisionGroups, Collisions};
use super::schedule::{PlacementState, Placing};
use super::{
    CollectCx, CollisionGroup, CommitCx, LaidBuckets, PlaceCx, PlaceStep, Placed, PlacedSymbolData, Placement,
    PlacementController, PlacementInputs, PlacingLayer, PrepareCx, Prepared, TestedShape, UpdateCx,
};

/// Per-frame CPU budget for an in-progress continuous placement. Placement
/// always makes forward progress each frame, pausing after this budget elapses
/// and resuming on the next frame so heavy symbol passes do not stall a single
/// frame.
const CONTINUOUS_PLACEMENT_BUDGET: Duration = Duration::from_millis(2);
use crate::Registry;
use crate::camera::View;
use crate::layer::layer_drawing::ChangedBuckets;
use crate::layer::layer_type::EvaluatedLayer;
use crate::layer::render_layer::{FrameSourceTiles, Layer, RenderLayer};
use crate::map::MapMode;
use crate::placement::CollisionIndex;
use crate::render::terrain::TerrainElevation;
use crate::render::update_parameters::UpdateParameters;
use crate::worker::job::SourceKey;

/// A [`Placement`] of any layer type, as the engine calls it.
pub(crate) trait ErasedPlacement {
    /// The name of the participant's layer type.
    fn layer_type(&self) -> &str;
    /// [`Placement::begin_frame`].
    fn begin_frame(&mut self);
    /// [`Placement::collect`] of `layer`, a layer of the participant's
    /// type, from the tiles its update found in `tiles`, those of its
    /// source `source`. Returns whether the layer places.
    fn collect(
        &mut self,
        key: usize,
        layer: &dyn RenderLayer,
        tiles: Option<FrameSourceTiles<'_>>,
        source: Option<SourceKey>,
    ) -> bool;
    fn prepare(&mut self, layers: &[PlacingLayer], cx: &mut PrepareCx<'_>) -> Prepared;
    fn begin(&mut self, cx: &mut PlaceCx<'_>);
    fn place_crossing(&mut self, layers: &[PlacingLayer], cx: &mut PlaceCx<'_>);
    fn place(&mut self, layer: &PlacingLayer, cx: &mut PlaceCx<'_>) -> PlaceStep;
    fn commit(&mut self, cx: &mut CommitCx<'_>) -> Placed;
    fn abort(&mut self);
    fn update(&mut self, cx: &mut UpdateCx<'_>);
    fn forget_buckets(&mut self);
    fn forget_placement(&mut self);
    fn handle_wrap_jump(&mut self, wrap_delta: i16);
    fn as_any(&self) -> &dyn Any;
}

/// A new participant of `P`'s type, as the engine calls it.
pub(crate) fn participant<P: Placement>() -> Box<dyn ErasedPlacement> {
    Box::new(P::default())
}

impl<P: Placement> ErasedPlacement for P {
    fn layer_type(&self) -> &str {
        layer_type_name::<<P::Layer as Layer>::Style>()
    }

    fn begin_frame(&mut self) {
        Placement::begin_frame(self);
    }

    fn collect(
        &mut self,
        key: usize,
        layer: &dyn RenderLayer,
        tiles: Option<FrameSourceTiles<'_>>,
        source: Option<SourceKey>,
    ) -> bool {
        let base = layer.base();
        let any: &dyn Any = &*base.evaluated_properties;
        let Some(values) = any.downcast_ref::<EvaluatedLayer<<P::Layer as Layer>::Style>>() else {
            debug_assert!(false, "a layer of another type than its participant's");
            return false;
        };
        let tiles =
            tiles.map_or_default(|tiles| tiles.at::<P::Layer>(tiles.found(base.found()), &base.style.base().id));
        Placement::collect(self, &CollectCx { key, values, source }, &tiles)
    }

    fn prepare(&mut self, layers: &[PlacingLayer], cx: &mut PrepareCx<'_>) -> Prepared {
        Placement::prepare(self, layers, cx)
    }

    fn begin(&mut self, cx: &mut PlaceCx<'_>) {
        Placement::begin(self, cx);
    }

    fn place_crossing(&mut self, layers: &[PlacingLayer], cx: &mut PlaceCx<'_>) {
        Placement::place_crossing(self, layers, cx);
    }

    fn place(&mut self, layer: &PlacingLayer, cx: &mut PlaceCx<'_>) -> PlaceStep {
        Placement::place(self, layer, cx)
    }

    fn commit(&mut self, cx: &mut CommitCx<'_>) -> Placed {
        Placement::commit(self, cx)
    }

    fn abort(&mut self) {
        Placement::abort(self);
    }

    fn update(&mut self, cx: &mut UpdateCx<'_>) {
        Placement::update(self, cx);
    }

    fn forget_buckets(&mut self) {
        Placement::forget_buckets(self);
    }

    fn forget_placement(&mut self) {
        Placement::forget_placement(self);
    }

    fn handle_wrap_jump(&mut self, wrap_delta: i16) {
        Placement::handle_wrap_jump(self, wrap_delta);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A layer that places in the frame.
struct FrameLayer {
    /// The layer's participant, by its index.
    participant: usize,
    /// What the participant collected the layer by.
    key: usize,
    /// The layer's style, which says what collision groups it is in.
    style: Arc<dyn ErasedLayerStyle>,
}

/// What a frame's placement step did.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedFrame {
    /// Whether the frame placed, or dropped the placement.
    pub(crate) changed: bool,
    /// Whether a budgeted continuous placement paused and needs the next frame
    /// to resume.
    pub(crate) in_progress: bool,
    /// How far what shows has faded, which the frame's shaders fade on by.
    pub(crate) fade: f32,
    /// When the frame should draw again for a placement the schedule held
    /// back.
    pub(crate) repaint_at: Option<Instant>,
}

/// A continuous placement paused between frames while it works through its
/// snapshotted layer order within the per-frame budget.
struct PendingPlacement {
    placement: PlacementState,
    order: Vec<(usize, PlacingLayer)>,
    groups: Vec<CollisionGroup>,
    next_layer: usize,
}

/// A renderer's placements: one participant of each placing layer type in
/// its registry, the schedule, and the frame's placing layers.
pub(crate) struct Placements {
    controller: PlacementController,
    /// A continuous placement spanning multiple frames; while present,
    /// `controller` keeps the last committed placement active for drawing and
    /// queries.
    pending: Option<PendingPlacement>,
    participants: Vec<Box<dyn ErasedPlacement>>,
    /// The frame's placing layers, bottom to top.
    layers: Vec<FrameLayer>,
    /// The frame's placing layers in the order they place, topmost first,
    /// each with its participant.
    order: Vec<(usize, PlacingLayer)>,
    /// The frame's placing layers as each participant gets them, by
    /// participant, bottom to top.
    placing: Vec<Vec<PlacingLayer>>,
    /// Which of the collision groups of the frame's placing layers collide.
    collisions: Collisions,
    /// The collision groups of the layers the current placement placed, in
    /// the order they placed.
    placed_groups: Vec<CollisionGroup>,
    /// Whether tile-mode placements record what they place.
    collect_records: bool,
    /// Whether placements record the shapes they test.
    record_tested: bool,
}

impl Placements {
    /// The placements of a renderer of `registry`.
    pub(crate) fn new(registry: &Registry) -> Self {
        Placements::with_participants(
            registry.placing_types().map(super::super::registry::PlacementFactory::make).collect(),
        )
    }

    fn with_participants(participants: Vec<Box<dyn ErasedPlacement>>) -> Self {
        Placements {
            controller: PlacementController::new(),
            pending: None,
            placing: participants.iter().map(|_| Vec::new()).collect(),
            participants,
            layers: Vec::new(),
            order: Vec::new(),
            collisions: Collisions::default(),
            placed_groups: Vec::new(),
            collect_records: false,
            record_tested: false,
        }
    }

    /// Begins a frame: no layer places yet.
    pub(crate) fn begin_frame(&mut self) {
        self.layers.clear();
        for participant in &mut self.participants {
            participant.begin_frame();
        }
    }

    /// Returns the index of the participant registered for `layer_type`, if any.
    #[must_use]
    pub(crate) fn participant_of(&self, layer_type: &str) -> Option<usize> {
        self.participants.iter().position(|participant| participant.layer_type() == layer_type)
    }

    /// Collects `layer`, the frame's layer at `key`, into the participant at
    /// `participant`, once its update found its tiles in `tiles`, those of its
    /// source `source`.
    pub(crate) fn collect_for(
        &mut self,
        participant: usize,
        key: usize,
        layer: &dyn RenderLayer,
        tiles: Option<FrameSourceTiles<'_>>,
        source: Option<SourceKey>,
    ) {
        if self.participants[participant].collect(key, layer, tiles, source) {
            self.layers.push(FrameLayer { participant, key, style: Arc::clone(&layer.base().style) });
        }
    }

    /// The frame's placement step, at `update_parameters`, on `ground`
    /// where terrain draws: places when the schedule says so, of the
    /// buckets of `buckets`, whose sources hold tiles that wait for
    /// placement to fade them out where `fading_tiles`.
    pub(crate) fn place(
        &mut self,
        update_parameters: &UpdateParameters,
        ground: Option<&Arc<TerrainElevation>>,
        buckets: &dyn LaidBuckets,
        fading_tiles: bool,
    ) -> PlacedFrame {
        self.order_layers(update_parameters);
        let view = &update_parameters.view;
        let mut prepared = Prepared::default();
        for (participant, layers) in self.participants.iter_mut().zip(&self.placing) {
            let mut cx = PrepareCx { view, ground: ground.map(|ground| &**ground), buckets };
            let participant = participant.prepare(layers, &mut cx);
            prepared.added |= participant.added;
            prepared.changed |= participant.changed;
        }

        let time = update_parameters.time_point;
        let inputs = PlacementInputs::new(update_parameters, ground);
        let mut placed = PlacedFrame { changed: false, in_progress: false, fade: 1.0, repaint_at: None };
        if update_parameters.mode == MapMode::Continuous {
            let mut empty_participant_in_pending = false;
            for (index, (participant, layers)) in self.participants.iter_mut().zip(&self.placing).enumerate() {
                if layers.is_empty() {
                    if self.pending.as_ref().is_some_and(|p| p.order.iter().any(|&(p_idx, _)| p_idx == index)) {
                        empty_participant_in_pending = true;
                    }
                    participant.forget_buckets();
                    participant.forget_placement();
                }
            }
            if empty_participant_in_pending {
                self.abort_pending();
            }
            if self.layers.is_empty() {
                self.abort_pending();
                // Nothing places: drop the placement and its query data.
                placed.changed = self.controller.reset();
                return placed;
            }
            let deadline = (time.is_some() && inputs.can_pause()).then(|| Instant::now() + CONTINUOUS_PLACEMENT_BUDGET);
            // If an existing pending placement didn't record tested shapes and
            // a debug layer now asks for them, restart with recording on.
            if self.record_tested && self.pending.as_ref().is_some_and(|p| p.placement.tested().is_none()) {
                self.abort_pending();
            }
            if self.pending.is_none() {
                // Placement runs again, at most once per update period, when it
                // would place differently, and while the sources hold tiles that
                // wait for placements to fade them out. Until it may, the frame
                // says when, rather than asking for frames that would show the
                // same. In a flat view, new items show soon; a tilted view
                // places less often, for speed: its new items are mostly far
                // away.
                let period_override = (prepared.added && view.pitch() == 0.0).then_some(Prepared::SOON);
                // A placement that didn't record the shapes it tested places
                // again for a layer that reads them.
                let unrecorded = self.record_tested && self.controller.placement().tested().is_none();
                let stale = self.controller.is_stale(&inputs)
                    || prepared.changed
                    || fading_tiles
                    || unrecorded
                    || self.regrouped();
                let next_placement_at = self.controller.next_placement_at(&inputs, period_override);
                let due = match (next_placement_at, time) {
                    (Some(at), Some(now)) => now >= at,
                    _ => true,
                };
                if stale && due {
                    self.start_pending(inputs.clone(), time, buckets, deadline);
                } else if stale {
                    placed.repaint_at = next_placement_at;
                }
            }
            if self.pending.is_some() {
                if self.advance_pending(buckets, time, deadline) {
                    placed.changed = true;
                    // A placement whose symbols haven't reached the end of
                    // their fade places again once due, so the frame says when.
                    if self.controller.is_stale(&inputs) {
                        placed.repaint_at = self.controller.next_placement_at(&inputs, None);
                    }
                } else {
                    placed.in_progress = true;
                }
            }
            placed.fade = self.controller.placement().fade(time);
        } else {
            self.abort_pending();
            if self.layers.is_empty() {
                // Nothing to place: drop the earlier image's placement, so
                // queries don't find what it placed.
                placed.changed = self.controller.reset();
                for participant in &mut self.participants {
                    participant.forget_placement();
                }
            } else {
                let spare = self.controller.take_spare_collision_index();
                let mut placement = PlacementState::create(inputs, time, spare);
                placement.collect_records(self.collect_records);
                placement.record_tested(self.record_tested);
                let placement = self.run(placement, buckets);
                self.controller.set_placement(placement);
                placed.changed = true;
            }
            for participant in &mut self.participants {
                participant.forget_buckets();
            }
        }
        placed
    }

    /// Orders the frame's placing layers: their positions, topmost first,
    /// and their collision groups.
    fn order_layers(&mut self, update_parameters: &UpdateParameters) {
        let layers = self.layers.iter().map(|layer| (layer.participant, layer.key, &*layer.style));
        order_layers(layers, update_parameters, &mut self.order, &mut self.collisions);
        for layers in &mut self.placing {
            layers.clear();
        }
        for &(participant, layer) in self.order.iter().rev() {
            self.placing[participant].push(layer);
        }
    }

    /// Whether the frame's placing layers are in other collision groups
    /// than the current placement placed them in, or the groups collide
    /// otherwise.
    fn regrouped(&self) -> bool {
        self.collisions != *self.controller.placement().collision_index().collisions()
            || !self.order.iter().map(|(_, layer)| layer.group).eq(self.placed_groups.iter().copied())
    }

    /// Starts a new continuous placement, initializing its collision index and
    /// participants.
    fn start_pending(
        &mut self,
        inputs: PlacementInputs,
        time: Option<Instant>,
        buckets: &dyn LaidBuckets,
        deadline: Option<Instant>,
    ) {
        let spare = self.controller.take_spare_collision_index();
        let mut placement = PlacementState::create(inputs, time, spare);
        placement.record_tested(self.record_tested);
        {
            let Placing { index, inputs, records, tested } = placement.placing();
            if let Some(inputs) = inputs {
                index.set_collisions(&self.collisions);
                let mut cx = PlaceCx {
                    index,
                    view: inputs.view(),
                    mode: inputs.mode(),
                    ground: inputs.ground(),
                    buckets,
                    records,
                    tested,
                    deadline,
                };
                for participant in &mut self.participants {
                    participant.begin(&mut cx);
                }
            }
        }
        let groups = self.order.iter().map(|(_, layer)| layer.group).collect();
        self.pending = Some(PendingPlacement { placement, order: self.order.clone(), groups, next_layer: 0 });
    }

    /// Advances the in-progress continuous placement up to `deadline`. Returns
    /// `true` once all layers finish and the placement commits.
    fn advance_pending(&mut self, buckets: &dyn LaidBuckets, time: Option<Instant>, deadline: Option<Instant>) -> bool {
        let Some(mut pending) = self.pending.take() else {
            return false;
        };
        let mut paused = false;
        {
            let Placing { index, inputs, records, tested } = pending.placement.placing();
            if let Some(inputs) = inputs {
                let mut cx = PlaceCx {
                    index,
                    view: inputs.view(),
                    mode: inputs.mode(),
                    ground: inputs.ground(),
                    buckets,
                    records,
                    tested,
                    deadline,
                };
                while pending.next_layer < pending.order.len() {
                    let (participant, layer) = pending.order[pending.next_layer];
                    match self.participants[participant].place(&layer, &mut cx) {
                        PlaceStep::Complete => {
                            pending.next_layer += 1;
                            if cx.should_pause() {
                                paused = true;
                                break;
                            }
                        }
                        PlaceStep::Paused => {
                            paused = true;
                            break;
                        }
                    }
                }
            }
        }
        if paused {
            self.pending = Some(pending);
            return false;
        }
        let prev = self.controller.placement();
        let fade = pending.placement.commit_fade(Some(prev), time);
        let mut placed = Placed::default();
        for participant in &mut self.participants {
            let mut cx = CommitCx { mode: MapMode::Continuous, fade, buckets };
            placed |= participant.commit(&mut cx);
        }
        pending.placement.end_commit(Some(prev), placed);
        self.placed_groups = pending.groups;
        self.controller.set_placement(pending.placement);
        true
    }

    /// Discards any paused continuous placement, recycling its collision index.
    fn abort_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        self.controller.recycle_collision_index(pending.placement.into_collision_index());
        for participant in &mut self.participants {
            participant.abort();
        }
    }

    /// [`run`] of the renderer's participants.
    fn run(&mut self, placement: PlacementState, buckets: &dyn LaidBuckets) -> PlacementState {
        let mut participants: Vec<&mut dyn ErasedPlacement> = self
            .participants
            .iter_mut()
            .map(|participant| -> &mut dyn ErasedPlacement { &mut **participant })
            .collect();
        self.placed_groups.clear();
        self.placed_groups.extend(self.order.iter().map(|(_, layer)| layer.group));
        run(placement, None, &mut participants, &self.order, &self.placing, &self.collisions, buckets)
    }

    /// Brings the buckets of the frame's layers to the current placement:
    /// the frame `placed` or dropped it, if it did. The buckets whose
    /// vertices changed go in `changed`.
    pub(crate) fn update(
        &mut self,
        view: &View,
        mode: MapMode,
        placed: bool,
        buckets: &dyn LaidBuckets,
        changed: &mut ChangedBuckets,
    ) {
        let (index, ground) = self.controller.placement_mut().index_and_ground();
        for participant in &mut self.participants {
            let mut cx = UpdateCx { view, mode, placed, ground, index: &mut *index, buckets, changed: &mut *changed };
            participant.update(&mut cx);
        }
    }

    /// Shifts wrap-keyed placement state across all participants when the
    /// camera's longitude wraps across the antimeridian.
    pub(crate) fn handle_wrap_jump(&mut self, wrap_delta: i16) {
        self.abort_pending();
        for participant in &mut self.participants {
            participant.handle_wrap_jump(wrap_delta);
        }
    }

    /// Returns the participant of type `P`, if registered.
    pub(crate) fn get<P: Placement>(&self) -> Option<&P> {
        self.participants.iter().find_map(|p| p.as_any().downcast_ref::<P>())
    }

    /// Returns the participant registered for `layer_type`, if any.
    pub(crate) fn get_by_layer_type(&self, layer_type: &str) -> Option<&dyn Any> {
        self.participants.iter().find(|p| p.layer_type() == layer_type).map(|p| p.as_any())
    }

    /// Forgets what the participants keep of the renderer's buckets, which
    /// went.
    pub(crate) fn forget_buckets(&mut self) {
        self.abort_pending();
        for participant in &mut self.participants {
            participant.forget_buckets();
            participant.forget_placement();
        }
    }

    /// The current placement's index, which queries read.
    pub(crate) fn index(&self) -> &CollisionIndex {
        self.controller.placement().collision_index()
    }

    /// How many placements the renderer has committed, each reset to the
    /// empty placement included.
    pub(crate) fn commits(&self) -> u64 {
        self.controller.commits()
    }

    /// Whether what shows still fades at `now`.
    pub(crate) fn has_transitions(&self, now: Option<Instant>) -> bool {
        self.controller.has_transitions(now)
    }

    /// Has tile-mode placements record what they place, or stop.
    pub(crate) fn collect_placed_symbol_data(&mut self, enable: bool) {
        self.collect_records = enable;
    }

    /// What the current tile-mode placement placed, while placements
    /// record it.
    pub(crate) fn placed_symbols_data(&self) -> &[PlacedSymbolData] {
        self.controller.placement().records()
    }

    /// Has placements record the shapes they test, or stop.
    pub(crate) fn record_tested(&mut self, enable: bool) {
        self.record_tested = enable;
    }

    /// The shapes the current placement tested, while placements record
    /// them.
    pub(crate) fn tested(&self) -> Option<Arc<Vec<TestedShape>>> {
        self.controller.placement().tested().filter(|_| self.record_tested).cloned()
    }
}

/// Resolves a layer's `collision_groups` property at `context`, borrowing
/// constants without allocating and falling back to `None` (the default group)
/// when undefined or when expression evaluation fails.
fn resolve_collision_groups<'a>(
    value: Option<&'a PropertyValue<Vec<String>>>,
    context: &EvaluationContext<'_>,
) -> Option<Cow<'a, [String]>> {
    match value {
        None | Some(PropertyValue::Undefined) => None,
        Some(PropertyValue::Constant(groups)) => Some(Cow::Borrowed(groups.as_slice())),
        Some(PropertyValue::Expression(expr)) => expr.try_evaluate(context).map(Cow::Owned),
    }
}

/// Puts `layers`, a frame's placing layers bottom to top, each by its
/// participant, its key and its style, in `order` in the order they place,
/// topmost first, each with its participant, its position and its
/// collision groups, and writes which of those collide to `collisions`.
fn order_layers<'a>(
    layers: impl DoubleEndedIterator<Item = (usize, usize, &'a dyn ErasedLayerStyle)> + ExactSizeIterator,
    update_parameters: &UpdateParameters,
    order: &mut Vec<(usize, PlacingLayer)>,
    collisions: &mut Collisions,
) {
    order.clear();
    let context = EvaluationContext::new(update_parameters.view.zoom())
        .with_global_state(Some(update_parameters.style.global_state()));
    let mut groups = CollisionGroups::new(update_parameters.cross_source_collisions);
    for (position, (participant, key, style)) in layers.rev().enumerate() {
        let named = resolve_collision_groups(style.collision_groups(), &context);
        let group = groups.get(&style.base().source, named);
        order.push((participant, PlacingLayer { key, position, group }));
    }
    groups.collisions(collisions);
}

/// Places `placement`: each of `participants` begins it, places its
/// layers' items, topmost layer first by `order`, after the crossing round
/// in tile mode with its layers of `placing`, and commits it. The layers'
/// collision groups collide as `collisions` says.
fn run(
    mut placement: PlacementState,
    prev: Option<&PlacementState>,
    participants: &mut [&mut dyn ErasedPlacement],
    order: &[(usize, PlacingLayer)],
    placing: &[Vec<PlacingLayer>],
    collisions: &Collisions,
    buckets: &dyn LaidBuckets,
) -> PlacementState {
    let Placing { index, inputs, records, tested } = placement.placing();
    let Some(inputs) = inputs else {
        return placement;
    };
    index.set_collisions(collisions);
    let mode = inputs.mode();
    let view = inputs.view();
    {
        let mut cx = PlaceCx { index, view, mode, ground: inputs.ground(), buckets, records, tested, deadline: None };
        for participant in participants.iter_mut() {
            participant.begin(&mut cx);
        }
        if mode == MapMode::Tile {
            for (participant, layers) in participants.iter_mut().zip(placing) {
                if !layers.is_empty() {
                    participant.place_crossing(layers, &mut cx);
                }
            }
        }
        for (participant, layer) in order {
            let _ = participants[*participant].place(layer, &mut cx);
        }
    }

    let fade = placement.commit_fade(prev, None);
    let mut placed = Placed::default();
    for participant in participants.iter_mut() {
        let mut cx = CommitCx { mode, fade, buckets };
        placed |= participant.commit(&mut cx);
    }
    placement.end_commit(prev, placed);
    placement
}

/// A frame's placing layers, bottom to top, as a participant alone gets
/// them, and which of their collision groups collide.
#[cfg(feature = "bench")]
pub struct PlacingLayers {
    layers: Vec<PlacingLayer>,
    collisions: Collisions,
}

#[cfg(feature = "bench")]
impl std::ops::Deref for PlacingLayers {
    type Target = [PlacingLayer];

    fn deref(&self) -> &[PlacingLayer] {
        &self.layers
    }
}

/// The placing layers of `layers`, bottom to top, each by its key and its
/// style, at `update_parameters`.
#[cfg(feature = "bench")]
pub(crate) fn placing_layers(
    layers: &[(usize, Arc<dyn ErasedLayerStyle>)],
    update_parameters: &UpdateParameters,
) -> PlacingLayers {
    let mut order = Vec::new();
    let mut collisions = Collisions::default();
    let layers = layers.iter().map(|(key, style)| (0, *key, &**style));
    order_layers(layers, update_parameters, &mut order, &mut collisions);
    PlacingLayers { layers: order.into_iter().rev().map(|(_, layer)| layer).collect(), collisions }
}

/// A placement of `layers`, the placing layers of `participant` alone,
/// which the benchmarks prepared from `buckets`, in a continuous map after
/// one that placed nothing.
#[cfg(feature = "bench")]
pub(crate) fn place_alone(
    participant: &mut dyn ErasedPlacement,
    layers: &PlacingLayers,
    update_parameters: &UpdateParameters,
    buckets: &dyn LaidBuckets,
) {
    let order: Vec<(usize, PlacingLayer)> = layers.iter().rev().map(|layer| (0, *layer)).collect();
    let inputs = PlacementInputs::new(update_parameters, None);
    let prev = PlacementState::new_default();
    let placement = PlacementState::create(inputs, update_parameters.time_point, None);
    run(placement, Some(&prev), &mut [participant], &order, &[layers.to_vec()], &layers.collisions, buckets);
}

#[cfg(test)]
mod tests {
    use mln_style::Style;
    use mln_style::color::Color;
    use mln_style::layer::LayerStyle;
    use mln_style::layers::Symbol;
    use mln_style::subdivision_granularity::SubdivisionGranularitySetting;

    use super::*;
    use crate::draw::identity::SimpleIdentity;
    use crate::layer::bucket::ErasedBucket;
    use crate::map::TerrainOptions;
    use crate::placement::BucketKey;
    use crate::render::update_parameters::{HostExpressionEpochs, UpdateId};

    struct EmptyBuckets;
    impl LaidBuckets for EmptyBuckets {
        fn id(&self, _key: &BucketKey) -> Option<SimpleIdentity> {
            None
        }
        fn bucket(&self, _key: &BucketKey) -> Option<&dyn ErasedBucket> {
            None
        }
    }

    struct PausingParticipant {
        pauses_remaining: usize,
        aborts: usize,
        commits: usize,
    }

    impl ErasedPlacement for PausingParticipant {
        fn layer_type(&self) -> &'static str {
            "symbol"
        }
        fn begin_frame(&mut self) {}
        fn collect(
            &mut self,
            _key: usize,
            _layer: &dyn RenderLayer,
            _tiles: Option<FrameSourceTiles<'_>>,
            _source: Option<SourceKey>,
        ) -> bool {
            false
        }
        fn prepare(&mut self, _layers: &[PlacingLayer], _cx: &mut PrepareCx<'_>) -> Prepared {
            Prepared::default()
        }
        fn begin(&mut self, _cx: &mut PlaceCx<'_>) {}
        fn place_crossing(&mut self, _layers: &[PlacingLayer], _cx: &mut PlaceCx<'_>) {}
        fn place(&mut self, _layer: &PlacingLayer, _cx: &mut PlaceCx<'_>) -> PlaceStep {
            if self.pauses_remaining > 0 {
                self.pauses_remaining -= 1;
                PlaceStep::Paused
            } else {
                PlaceStep::Complete
            }
        }
        fn commit(&mut self, _cx: &mut CommitCx<'_>) -> Placed {
            self.commits += 1;
            Placed { changed: true, settled: true }
        }
        fn abort(&mut self) {
            self.aborts += 1;
        }
        fn update(&mut self, _cx: &mut UpdateCx<'_>) {}
        fn forget_buckets(&mut self) {}
        fn forget_placement(&mut self) {}
        fn handle_wrap_jump(&mut self, _wrap_delta: i16) {}
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn update_params(mode: MapMode, time: Option<Instant>) -> UpdateParameters {
        UpdateParameters {
            style_loaded: true,
            mode,
            pixel_ratio: 1.0,
            time_point: time,
            view: View::default(),
            min_zoom: 0.0,
            max_zoom: 22.0,
            camera_moving: false,
            style: Arc::new(Style::new(Arc::clone(crate::tests::registry().style()))),
            image_frames: Arc::default(),
            image_source_frames: Arc::default(),
            font_faces: None,
            sprite_loaded: true,
            feature_states: Arc::default(),
            file_source: None,
            prefetch_zoom_delta: 0,
            still_image: None,
            update_id: UpdateId::default(),
            cross_source_collisions: true,
            fade_duration: Some(Duration::from_millis(300)),
            fades: true,
            terrain: TerrainOptions::default(),
            elevation: None,
            tile_lod_zoom_tolerance: 0.0,
            tile_lod_zoom_shift: 0.0,
            subdivision_granularity: SubdivisionGranularitySetting::default(),
            host_expression_epochs: Arc::new(HostExpressionEpochs::default()),
            clear_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            antialiasing_sample_count: 1,
        }
    }

    #[test]
    fn continuous_placement_pauses_resumes_and_aborts_cleanly() {
        let mut placements = Placements::with_participants(vec![Box::new(PausingParticipant {
            pauses_remaining: 1,
            aborts: 0,
            commits: 0,
        })]);
        let style: Arc<dyn ErasedLayerStyle> = Arc::new(LayerStyle::<Symbol>::new("s".to_owned(), "src".to_owned()));
        let start = crate::tests::start_time();
        let params = update_params(MapMode::Continuous, Some(start));

        // Frame 1: pauses mid-layer without committing.
        placements.layers.push(FrameLayer { participant: 0, key: 0, style: Arc::clone(&style) });
        let first = placements.place(&params, None, &EmptyBuckets, false);
        assert!(!first.changed);
        assert!(first.in_progress);
        assert_eq!(placements.commits(), 0);

        // Frame 2: resumes and commits.
        let second = placements.place(&params, None, &EmptyBuckets, false);
        assert!(second.changed);
        assert!(!second.in_progress);
        assert_eq!(placements.commits(), 1);

        // Start a paused placement, then abort via mode switch to Static.
        let later = update_params(MapMode::Continuous, Some(start + Duration::from_secs(1)));
        let mut placements = Placements::with_participants(vec![Box::new(PausingParticipant {
            pauses_remaining: 2,
            aborts: 0,
            commits: 0,
        })]);
        placements.layers.push(FrameLayer { participant: 0, key: 0, style });
        let paused = placements.place(&later, None, &EmptyBuckets, false);
        assert!(paused.in_progress);
        assert_eq!(placements.commits(), 0);

        let static_params = update_params(MapMode::Static, None);
        let static_frame = placements.place(&static_params, None, &EmptyBuckets, false);
        assert!(static_frame.changed);
        assert!(!static_frame.in_progress);
        assert_eq!(placements.commits(), 1);
        let participant = placements.participants[0].as_any().downcast_ref::<PausingParticipant>().unwrap();
        assert_eq!(participant.aborts, 1);
        assert_eq!(participant.commits, 1);
    }
}
