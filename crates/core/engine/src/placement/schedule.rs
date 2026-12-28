//! The schedule of placements: when the next may run, how far the fade of
//! the current one has come, and the engine's half of each placement.

use std::sync::Arc;
use std::time::Duration;

use mln_style::constants::DEFAULT_TRANSITION_DURATION;
use mln_style::time::Instant;
use mln_style::{HostTransitionSettings, PropertyTransition};

use super::{CollisionIndex, PlacedSymbolData, TestedShape};
use crate::camera::View;
use crate::map::MapMode;
use crate::placement::Placed;
use crate::render::terrain::TerrainElevation;
use crate::render::update_parameters::UpdateParameters;

/// What of a placement's inputs the engine compares: the rest is each
/// participant's ([`Prepared::changed`](super::Prepared::changed)).
#[derive(Clone)]
pub(crate) struct PlacementInputs {
    mode: MapMode,
    view: View,
    transition: PropertyTransition,
    host_transition: HostTransitionSettings,
    /// The map's [`fade_duration`](crate::map::MapOptions::fade_duration).
    fade_duration: Option<Duration>,
    /// Whether what shows fades, or shows at once.
    fades: bool,
    cross_source_collisions: bool,
    /// The ground the marks stand on, where terrain draws.
    ground: PlacedGround,
}

/// Inputs that would place the same. The fade only times placements.
impl PartialEq for PlacementInputs {
    fn eq(&self, other: &Self) -> bool {
        self.mode == other.mode
            && self.view == other.view
            && self.transition == other.transition
            && self.host_transition == other.host_transition
            && self.cross_source_collisions == other.cross_source_collisions
            && self.ground == other.ground
    }
}

/// The ground a placement's marks stand on: the renderer's ground of the
/// frame, which is a new one once it draws a different surface, so it
/// equals only itself.
#[derive(Clone, Default)]
struct PlacedGround(Option<Arc<TerrainElevation>>);

impl PartialEq for PlacedGround {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl PlacementInputs {
    /// The inputs of placing at `update_parameters`, on `ground` where
    /// terrain draws.
    pub(crate) fn new(update_parameters: &UpdateParameters, ground: Option<&Arc<TerrainElevation>>) -> Self {
        PlacementInputs {
            mode: update_parameters.mode,
            view: update_parameters.view.clone(),
            transition: update_parameters.style.transition(),
            host_transition: update_parameters.style.host_transition_settings(),
            fade_duration: update_parameters.fade_duration,
            fades: update_parameters.fades,
            cross_source_collisions: update_parameters.cross_source_collisions,
            ground: PlacedGround(ground.cloned()),
        }
    }

    pub(crate) fn mode(&self) -> MapMode {
        self.mode
    }

    pub(crate) fn view(&self) -> &View {
        &self.view
    }

    pub(crate) fn ground(&self) -> Option<&TerrainElevation> {
        self.ground.0.as_deref()
    }

    /// Whether continuous placement for these inputs fades over a non-zero
    /// duration and may therefore span multiple frames without delaying a
    /// synchronous still or zero-fade update.
    pub(crate) fn can_pause(&self) -> bool {
        self.mode == MapMode::Continuous
            && self.fades
            && self.host_transition.placement_transitions
            && self.fade_duration != Some(Duration::ZERO)
    }
}

pub(crate) struct PlacementController {
    placement: PlacementState,
    /// The collision index of the last replaced or aborted placement, reused
    /// by the next placement to keep its grid allocations.
    spare_collision_index: Option<CollisionIndex>,
    commits: u64,
}

impl Default for PlacementController {
    fn default() -> Self {
        PlacementController::new()
    }
}

impl PlacementController {
    #[must_use]
    pub(crate) fn new() -> Self {
        PlacementController { placement: PlacementState::new_default(), spare_collision_index: None, commits: 0 }
    }

    /// Commits `placement`, recycling the replaced placement's collision index.
    pub(crate) fn set_placement(&mut self, placement: PlacementState) {
        let old = std::mem::replace(&mut self.placement, placement);
        self.spare_collision_index = Some(old.into_collision_index());
        self.commits += 1;
    }

    /// Takes the recycled collision index for a new placement, if any.
    pub(crate) fn take_spare_collision_index(&mut self) -> Option<CollisionIndex> {
        self.spare_collision_index.take()
    }

    /// Returns an aborted placement's collision index to the spare slot.
    pub(crate) fn recycle_collision_index(&mut self, index: CollisionIndex) {
        self.spare_collision_index = Some(index);
    }

    /// How many placements the controller has committed, each reset to the
    /// empty placement included.
    #[must_use]
    pub(crate) fn commits(&self) -> u64 {
        self.commits
    }

    /// Whether placing again from `inputs` would change the placement: they
    /// differ from the placement's own, or what it shows was still fading
    /// when it was made, which the first placement after the fade ends
    /// brings to its end. A participant says whether its own inputs
    /// changed.
    #[must_use]
    pub(crate) fn is_stale(&self, inputs: &PlacementInputs) -> bool {
        self.placement.inputs.as_ref() != Some(inputs) || !self.placement.settled
    }

    /// Commits the empty placement; returns whether a placement of anything
    /// was discarded.
    pub(crate) fn reset(&mut self) -> bool {
        let changed = self.placement.inputs.is_some();
        if changed {
            let old = std::mem::replace(&mut self.placement, PlacementState::new_default());
            self.spare_collision_index = Some(old.into_collision_index());
        }
        self.commits += 1;
        changed
    }

    #[must_use]
    pub(crate) fn placement(&self) -> &PlacementState {
        &self.placement
    }

    pub(crate) fn placement_mut(&mut self) -> &mut PlacementState {
        &mut self.placement
    }

    /// When the next placement from `inputs` may run: an update period at
    /// their zoom and fade duration, or `period_override` if it is shorter,
    /// after this one; `None` for at once, as where placements don't fade.
    #[must_use]
    pub(crate) fn next_placement_at(
        &self,
        inputs: &PlacementInputs,
        period_override: Option<Duration>,
    ) -> Option<Instant> {
        if !self.placement.transitions_enabled() {
            return None;
        }
        let update_period = self.placement.update_period(inputs.view.zoom() as f32, inputs.fade_duration);
        let update_period = period_override.map_or(update_period, |period| period.min(update_period));
        self.placement.commit_time?.checked_add(update_period)
    }

    /// Whether what shows still fades at `now`.
    #[must_use]
    pub(crate) fn has_transitions(&self, now: Option<Instant>) -> bool {
        self.placement.transitions_enabled() && self.placement.has_transitions(now)
    }
}

/// How long after `since` `now` is: zero if it is before, and
/// `Duration::MAX` without either time, as for a time long ago.
fn elapsed(now: Option<Instant>, since: Option<Instant>) -> Duration {
    match (now, since) {
        (Some(now), Some(since)) => now.saturating_duration_since(since),
        _ => Duration::MAX,
    }
}

/// The engine's half of a placement: its collision index, its records,
/// and its fade. Continuous mode fades from the placement before; static
/// and tile modes show what they place at once, and tile mode places across
/// its tile's borders.
pub(crate) struct PlacementState {
    /// What the placement places from; `None` for the empty placement.
    inputs: Option<PlacementInputs>,
    collision_index: CollisionIndex,

    transition: PropertyTransition,
    host_transition: HostTransitionSettings,

    /// When what shows last began to fade; `None` for long ago.
    fade_start_time: Option<Instant>,
    /// The time of the update that placed; `None` for long ago.
    commit_time: Option<Instant>,
    placement_zoom: f32,
    prev_zoom_out_fade: f32,

    /// Everything that shows was at the end of its fade when the placement
    /// was made.
    settled: bool,

    /// What a tile-mode placement placed, while it collects it.
    records: Option<Vec<PlacedSymbolData>>,
    /// The shapes the placement tested, while it records them: the
    /// placement alone holds them while it places.
    tested: Option<Arc<Vec<TestedShape>>>,
}

impl PlacementState {
    /// The initial placement of a `PlacementController`.
    #[must_use]
    pub(crate) fn new_default() -> Self {
        PlacementState::new(None, CollisionIndex::new(&View::default(), MapMode::Static))
    }

    fn new(inputs: Option<PlacementInputs>, collision_index: CollisionIndex) -> Self {
        PlacementState {
            collision_index,
            transition: inputs.as_ref().map_or_default(|inputs| inputs.transition),
            host_transition: inputs.as_ref().map_or_default(|inputs| inputs.host_transition),
            fade_start_time: None,
            commit_time: None,
            placement_zoom: inputs.as_ref().map_or(0.0, |inputs| inputs.view.zoom() as f32),
            prev_zoom_out_fade: 0.0,
            settled: false,
            records: None,
            tested: None,
            inputs,
        }
    }

    /// A new placement from `inputs`, at `time_point`, reusing `spare_index`'s
    /// grid allocations when available.
    pub(crate) fn create(
        inputs: PlacementInputs,
        time_point: Option<Instant>,
        spare_index: Option<CollisionIndex>,
    ) -> PlacementState {
        let collision_index = CollisionIndex::reusing(&inputs.view, inputs.mode, spare_index);
        PlacementState { commit_time: time_point, ..PlacementState::new(Some(inputs), collision_index) }
    }

    pub(crate) fn into_collision_index(self) -> CollisionIndex {
        self.collision_index
    }

    pub(crate) fn collision_index(&self) -> &CollisionIndex {
        &self.collision_index
    }

    /// The placement's index, and the ground its marks stand on, where
    /// terrain draws.
    pub(crate) fn index_and_ground(&mut self) -> (&mut CollisionIndex, Option<&TerrainElevation>) {
        (&mut self.collision_index, self.inputs.as_ref().and_then(PlacementInputs::ground))
    }

    /// The placement's index, its inputs, its records and the shapes it
    /// tested, while it places.
    pub(crate) fn placing(&mut self) -> Placing<'_> {
        Placing {
            index: &mut self.collision_index,
            inputs: self.inputs.as_ref(),
            records: self.records.as_mut(),
            tested: self.tested.as_mut().and_then(Arc::get_mut),
        }
    }

    /// How far the fade of `prev`, the placement this one replaces, had come
    /// at `commit_time`: 1 for a still image's.
    pub(crate) fn commit_fade(&mut self, prev: Option<&PlacementState>, commit_time: Option<Instant>) -> f32 {
        self.commit_time = commit_time;
        if self.mode() != MapMode::Continuous {
            return 1.0;
        }
        let Some(prev) = prev else {
            debug_assert!(false, "a continuous placement replaces one");
            return 1.0;
        };
        self.prev_zoom_out_fade = prev.zoom_out_fade(self.placement_zoom);
        prev.fade(self.commit_time)
    }

    /// Ends the commit of a placement that changed what shows as `placed`
    /// says: a continuous map's fade starts again where it changed.
    pub(crate) fn end_commit(&mut self, prev: Option<&PlacementState>, placed: Placed) {
        if self.mode() != MapMode::Continuous {
            self.fade_start_time = self.commit_time;
            return;
        }
        self.fade_start_time = if placed.changed { self.commit_time } else { prev.and_then(|p| p.fade_start_time) };
        self.settled = placed.settled;
    }

    fn mode(&self) -> MapMode {
        self.inputs.as_ref().map_or(MapMode::Continuous, |inputs| inputs.mode)
    }

    /// How far what shows has faded at `now`, from 0 to 1 and past it once
    /// it is done: always 1 where nothing fades.
    pub(crate) fn fade(&self, now: Option<Instant>) -> f32 {
        let duration = self.fade_duration();
        if self.transitions_enabled() && duration > Duration::ZERO {
            return elapsed(now, self.commit_time).div_duration_f32(duration) + self.prev_zoom_out_fade;
        }
        1.0
    }

    fn fade_duration(&self) -> Duration {
        match &self.inputs {
            Some(inputs) if !inputs.fades => Duration::ZERO,
            inputs => inputs
                .as_ref()
                .and_then(|inputs| inputs.fade_duration)
                .or(self.transition.duration)
                .unwrap_or(DEFAULT_TRANSITION_DURATION),
        }
    }

    /// How much quicker what shows fades, and placements run, while the map
    /// zooms out from the placement's zoom to `zoom`, where labels come to
    /// overlap quickly.
    fn zoom_out_fade(&self, zoom: f32) -> f32 {
        ((self.placement_zoom - zoom) / 1.5).max(0.0)
    }

    /// How long after this placement the next may run, at `zoom`, for the
    /// map's fade duration then.
    fn update_period(&self, zoom: f32, map_fade_duration: Option<Duration>) -> Duration {
        // The map's fade duration is the period. Without one, even with a
        // transition shorter than the default, placement waits for the
        // default before it runs again. Zooming out by 1.5 levels or more
        // brings the wait down to zero.
        let style_duration = self.transition.duration.unwrap_or(DEFAULT_TRANSITION_DURATION);
        let fade_duration = map_fade_duration.unwrap_or(style_duration.max(DEFAULT_TRANSITION_DURATION));
        fade_duration.mul_f64(f64::from(1.0 - self.zoom_out_fade(zoom)).max(0.0))
    }

    /// Whether what shows fades between placements: only in continuous
    /// mode, where the style enables placement transitions.
    fn transitions_enabled(&self) -> bool {
        self.mode() == MapMode::Continuous && self.host_transition.placement_transitions
    }

    /// Whether what shows still fades at `now`.
    fn has_transitions(&self, now: Option<Instant>) -> bool {
        self.transitions_enabled() && elapsed(now, self.fade_start_time) < self.fade_duration()
    }

    /// Collects the records of what a tile-mode placement places, or not.
    pub(crate) fn collect_records(&mut self, enable: bool) {
        self.records = (enable && self.mode() == MapMode::Tile).then(Vec::new);
    }

    /// What a tile-mode placement placed, while it collected it.
    pub(crate) fn records(&self) -> &[PlacedSymbolData] {
        self.records.as_deref().unwrap_or_default()
    }

    /// Records the shapes the placement tests, or not.
    pub(crate) fn record_tested(&mut self, enable: bool) {
        self.tested = enable.then(Arc::default);
    }

    /// The shapes the placement tested, if it recorded them.
    pub(crate) fn tested(&self) -> Option<&Arc<Vec<TestedShape>>> {
        self.tested.as_ref()
    }
}

/// What a placement changes while it places ([`PlacementState::placing`]).
pub(crate) struct Placing<'a> {
    pub(crate) index: &'a mut CollisionIndex,
    pub(crate) inputs: Option<&'a PlacementInputs>,
    pub(crate) records: Option<&'a mut Vec<PlacedSymbolData>>,
    pub(crate) tested: Option<&'a mut Vec<TestedShape>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> PlacementInputs {
        PlacementInputs {
            mode: MapMode::Continuous,
            view: View::default(),
            transition: PropertyTransition::default(),
            host_transition: HostTransitionSettings::default(),
            fade_duration: None,
            fades: true,
            cross_source_collisions: true,
            ground: PlacedGround::default(),
        }
    }

    /// The placement from `inputs` at `time`, after `controller`'s, which
    /// changed what shows and is settled as `placed` says.
    fn place(controller: &mut PlacementController, time: Instant, placed: Placed) {
        let spare = controller.take_spare_collision_index();
        let mut placement = PlacementState::create(inputs(), Some(time), spare);
        let prev = controller.placement();
        placement.commit_fade(Some(prev), Some(time));
        placement.end_commit(Some(prev), placed);
        controller.set_placement(placement);
    }

    /// The map's fade duration times the fade and the next placement,
    /// apart from the style's transition, down to none. Before the map
    /// fades, what shows shows at once, on the same schedule.
    #[test]
    fn the_maps_fade_duration_times_the_fade_and_the_next_placement() {
        let start = crate::tests::start_time();
        let fade_at_50ms = |fade_duration, fades| {
            let mut controller = PlacementController::new();
            let spare = controller.take_spare_collision_index();
            let inputs = PlacementInputs { fade_duration, fades, ..inputs() };
            let mut placement = PlacementState::create(inputs.clone(), Some(start), spare);
            let prev = controller.placement();
            placement.commit_fade(Some(prev), Some(start));
            placement.end_commit(Some(prev), Placed { changed: true, settled: false });
            controller.set_placement(placement);
            let period = controller.next_placement_at(&inputs, None).map(|at| at - start);
            // A shorter period overrides it; a longer one doesn't.
            let sooner = controller.next_placement_at(&inputs, Some(Duration::from_millis(30))).map(|at| at - start);
            assert_eq!(sooner, period.map(|period| period.min(Duration::from_millis(30))));
            (period, controller.placement().fade(Some(start + Duration::from_millis(50))))
        };
        let (period, fade) = fade_at_50ms(None, true);
        assert_eq!(period, Some(DEFAULT_TRANSITION_DURATION));
        assert!((fade - 1.0 / 6.0).abs() < 1e-6, "{fade}");
        let ms = Duration::from_millis;
        assert_eq!(fade_at_50ms(Some(ms(100)), true), (Some(ms(100)), 0.5));
        assert_eq!(fade_at_50ms(Some(Duration::ZERO), true), (Some(Duration::ZERO), 1.0));
        assert_eq!(fade_at_50ms(Some(ms(100)), false), (Some(ms(100)), 1.0));
        assert_eq!(fade_at_50ms(None, false), (Some(DEFAULT_TRANSITION_DURATION), 1.0));
    }

    #[test]
    fn a_placement_is_stale_until_one_after_its_fade() {
        let mut controller = PlacementController::new();
        assert!(controller.is_stale(&inputs()), "the empty placement");
        let start = crate::tests::start_time();
        let fading = Placed { changed: true, settled: false };
        place(&mut controller, start, fading);
        assert!(controller.is_stale(&inputs()), "fading in");
        assert!(controller.has_transitions(Some(start + Duration::from_millis(100))));
        place(&mut controller, start + Duration::from_secs(1), Placed::default());
        assert!(!controller.is_stale(&inputs()), "faded in");
        assert!(!controller.has_transitions(Some(start + Duration::from_secs(2))), "the fade started before");
        assert!(controller.reset());
        assert!(controller.is_stale(&inputs()), "the empty placement again");
    }
}
