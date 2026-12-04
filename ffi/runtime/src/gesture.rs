//! Gesture recognizers bound to a map: the inputs a host forwards move the
//! map's camera, and each call reports what the host must do next.

use mln_engine::geo::ScreenCoordinate;
use mln_engine::gestures::{GestureEvent, GestureOptions, GestureRecognizer, Input, NextTick};
use mln_style::error::Error;

/// A gesture recognizer that moves a map's camera.
///
/// Calls run on the caller's thread; the camera moves they make go to the map
/// as commands.
#[derive(Debug)]
pub struct Recognizer {
    gestures: GestureRecognizer<mln_runtime::Map>,
}

/// What a call to a [`Recognizer`] did, and what the host does next.
#[derive(Clone, Debug, PartialEq)]
pub struct GestureOutcome {
    /// Whether the recognizer used the input. A tick always reports `false`.
    pub handled: bool,
    /// When the host calls [`Recognizer::tick`] next, if at all.
    pub next_tick: Option<NextTick>,
    /// The corners of the box that a box zoom under way covers.
    pub box_zoom: Option<[ScreenCoordinate; 2]>,
    /// Whether a pointer gesture has crossed its thresholds and drives the
    /// camera or a box zoom, so the host may claim the pointers.
    pub pointer_gesture_active: bool,
    /// The taps, long presses and notches recognized since the last call.
    pub events: Vec<GestureEvent>,
}

impl Recognizer {
    /// A recognizer that moves `map` with `options`, which must be in range.
    ///
    /// # Errors
    ///
    /// An invalid argument when an option is out of range.
    pub fn new(map: mln_runtime::Map, options: GestureOptions) -> Result<Self, Error> {
        let gestures = GestureRecognizer::with_options(map, options).map_err(options_error)?;
        Ok(Recognizer { gestures })
    }

    /// The recognizer's options.
    #[must_use]
    pub fn options(&self) -> &GestureOptions {
        self.gestures.options()
    }

    /// Replaces the recognizer's options, which must be in range.
    ///
    /// # Errors
    ///
    /// An invalid argument when an option is out of range, leaving the
    /// options as they were.
    pub fn set_options(&mut self, options: GestureOptions) -> Result<(), Error> {
        self.gestures.set_options(options).map_err(options_error)
    }

    /// Handles `input` at `time`, in milliseconds on the inputs' clock.
    pub fn handle(&mut self, input: Input, time: f64) -> GestureOutcome {
        let handled = self.gestures.handle(input, time);
        let next_tick = self.gestures.next_tick();
        self.outcome(handled, next_tick)
    }

    /// Times long presses, taps and eases at `time`, in milliseconds on the
    /// inputs' clock: the host calls it when an outcome's `next_tick` says.
    pub fn tick(&mut self, time: f64) -> GestureOutcome {
        let next_tick = self.gestures.tick(time);
        self.outcome(false, next_tick)
    }

    fn outcome(&mut self, handled: bool, next_tick: Option<NextTick>) -> GestureOutcome {
        let events = self.gestures.take_events();
        GestureOutcome {
            handled,
            next_tick,
            box_zoom: self.gestures.box_zoom(),
            pointer_gesture_active: self.gestures.pointer_gesture_active(),
            events,
        }
    }
}

fn options_error(error: impl std::fmt::Display) -> Error {
    Error::invalid_argument(error.to_string())
}
