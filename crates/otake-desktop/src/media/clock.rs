//! Where playback is, in seconds of the file. A player with sound takes its
//! position from the samples the output has played; one without sound runs
//! on this wall clock. Both stay pure so the rules can be tested without a
//! device or a window.

use std::time::Instant;

/// The wall clock of a player: it runs from the moment it starts until it
/// stops, from wherever it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    base: f64,
    running_since: Option<Instant>,
}

impl Clock {
    pub fn new(at: f64) -> Clock {
        Clock {
            base: at,
            running_since: None,
        }
    }

    /// The position at `now`.
    pub fn at(&self, now: Instant) -> f64 {
        match self.running_since {
            Some(since) => self.base + now.saturating_duration_since(since).as_secs_f64(),
            None => self.base,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running_since.is_some()
    }

    pub fn start(&mut self, now: Instant) {
        if self.running_since.is_none() {
            self.running_since = Some(now);
        }
    }

    pub fn stop(&mut self, now: Instant) {
        self.base = self.at(now);
        self.running_since = None;
    }

    /// Jump to `to`, still running if it was running.
    pub fn seek(&mut self, to: f64, now: Instant) {
        self.base = to;
        if self.is_running() {
            self.running_since = Some(now);
        }
    }
}

/// The position of a sound output that has played `frames` sample frames
/// since it started at `base`.
pub fn sound_position(base: f64, frames: u64, rate: u32) -> f64 {
    base + frames as f64 / f64::from(rate.max(1))
}

/// The number of the video frame that is due at `position`, counting from
/// the first frame at `base`.
pub fn frame_due(position: f64, base: f64, fps: f64) -> u64 {
    ((position - base) * fps).floor().max(0.0) as u64
}

/// Playback is over at the end of the file, or, when there are streams to
/// play, when all of them have run out before it. `streams` is `None` when
/// there are none, as for a file whose sound has no device to play it.
pub fn has_ended(position: f64, duration: f64, streams: Option<bool>) -> bool {
    position >= duration || streams == Some(true)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_stopped_clock_stays_where_it_was() {
        let t0 = Instant::now();
        let clock = Clock::new(12.5);
        assert_eq!(clock.at(t0 + Duration::from_secs(30)), 12.5);
    }

    #[test]
    fn a_running_clock_moves_with_time_until_it_stops() {
        let t0 = Instant::now();
        let mut clock = Clock::new(10.0);
        clock.start(t0);
        assert!(clock.is_running());
        assert!((clock.at(t0 + Duration::from_millis(2500)) - 12.5).abs() < 1e-9);

        clock.stop(t0 + Duration::from_secs(4));
        assert!(!clock.is_running());
        assert!((clock.at(t0 + Duration::from_secs(100)) - 14.0).abs() < 1e-9);
    }

    #[test]
    fn starting_twice_does_not_restart_the_run() {
        let t0 = Instant::now();
        let mut clock = Clock::new(0.0);
        clock.start(t0);
        clock.start(t0 + Duration::from_secs(5));
        assert!((clock.at(t0 + Duration::from_secs(6)) - 6.0).abs() < 1e-9);
    }

    #[test]
    fn a_seek_keeps_the_run_state() {
        let t0 = Instant::now();
        let mut paused = Clock::new(0.0);
        paused.seek(42.0, t0);
        assert_eq!(paused.at(t0 + Duration::from_secs(1)), 42.0);

        let mut running = Clock::new(0.0);
        running.start(t0);
        running.seek(42.0, t0 + Duration::from_secs(3));
        assert!((running.at(t0 + Duration::from_secs(4)) - 43.0).abs() < 1e-9);
    }

    #[test]
    fn sound_position_counts_frames_at_the_rate() {
        assert_eq!(sound_position(5.0, 0, 48_000), 5.0);
        assert!((sound_position(5.0, 24_000, 48_000) - 5.5).abs() < 1e-9);
        assert!((sound_position(0.0, 44_100, 44_100) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_due_frame_follows_the_position() {
        // 25 frames a second from 10 s: frame 0 is due at 10 s, frame 25 at 11 s.
        assert_eq!(frame_due(10.0, 10.0, 25.0), 0);
        assert_eq!(frame_due(10.039, 10.0, 25.0), 0);
        assert_eq!(frame_due(10.05, 10.0, 25.0), 1);
        assert_eq!(frame_due(11.0, 10.0, 25.0), 25);
        // Before the first frame, nothing is due yet.
        assert_eq!(frame_due(9.0, 10.0, 25.0), 0);
    }

    #[test]
    fn playback_ends_at_the_duration_or_when_the_streams_run_out() {
        assert!(has_ended(60.0, 60.0, None));
        assert!(!has_ended(59.0, 60.0, None));
        assert!(has_ended(59.0, 60.0, Some(true)));
        assert!(!has_ended(59.0, 60.0, Some(false)));
    }
}
