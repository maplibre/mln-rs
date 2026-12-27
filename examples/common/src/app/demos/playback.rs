//! Video time comes from the primary decoder. Buffering must freeze overlays,
//! and scrubbing must update them even while the decoder is paused.
use std::time::Duration;

use crate::app::{Scene, Ui};

pub(super) struct Playback {
    pub(super) playing: bool,
    pub(super) position: f64,
    duration: f64,
    generation: u64,
}

impl Playback {
    pub(super) fn new(duration: f64) -> Self {
        Self { playing: true, position: 0.0, duration, generation: 0 }
    }

    pub(super) fn attach(&mut self, cx: &mut Scene<'_>, sources: impl IntoIterator<Item = &'static str>) {
        self.generation = 0;
        for source in sources {
            if !self.playing {
                cx.video_pause(source);
            }
            if !self.playing || self.position > 0.0 {
                cx.video_seek(source, Duration::from_secs_f64(self.position));
            }
            if self.playing {
                cx.video_play(source);
            }
        }
    }

    /// Advances the scene on each frame but publishes timeline changes at 5 Hz.
    pub(super) fn advance(&mut self, cx: &Scene<'_>, source: &str) -> bool {
        let Some((generation, time)) = cx.video_frame_time(source) else { return false };
        if generation == self.generation {
            return false;
        }
        self.generation = generation;
        let previous = self.position;
        self.position = time.min(self.duration);
        (previous * 5.0).floor() != (self.position * 5.0).floor()
    }

    pub(super) fn ui(
        &mut self,
        ui: &mut Ui<'_>,
        sources: impl IntoIterator<Item = &'static str>,
        mut moved: impl FnMut(f64, &mut Scene<'_>),
    ) {
        let mut sources = sources.into_iter().peekable();
        let Some(&primary) = sources.peek() else { return };
        if let Some((playing, cx)) = ui.play("playback", "Play", "Pause", self.playing) {
            self.playing = playing;
            if !playing {
                self.advance(cx, primary);
                moved(self.position, cx);
            }
            for source in sources {
                if playing {
                    cx.video_play(source);
                } else {
                    cx.video_pause(source);
                }
            }
        } else if let Some((position, cx)) = ui.slider_display(
            "timeline",
            "Timeline",
            self.position,
            0.0..=self.duration,
            0.1,
            format!("{:.1} s", self.position),
        ) {
            self.position = position;
            self.generation = cx.video_frame_generation(primary);
            for source in sources {
                cx.video_seek(source, Duration::from_secs_f64(position));
            }
            moved(position, cx);
        }
    }
}
