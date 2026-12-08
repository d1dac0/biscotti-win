//! Auto-stop after sustained loopback silence.
//!
//! Mirrors the .NET behaviour in `docs/specs/controllable-recording-auto-stop.md`:
//! the heuristic arms only after meaningful system audio, waits five quiet
//! minutes, then shows a 30-second countdown. New output cancels the countdown,
//! "Keep recording" disables it for the rest of the session, and expiry asks
//! the shell to stop and process the meeting.
//!
//! The controller is timestamp-driven: callers inject [`Instant`]s, so every
//! transition is tested without waiting or audio hardware.

use std::time::{Duration, Instant};

/// Default quiet period before the countdown starts (five minutes).
pub const AUTO_STOP_SILENCE: Duration = Duration::from_secs(5 * 60);
/// Default countdown length (30 seconds).
pub const AUTO_STOP_COUNTDOWN: Duration = Duration::from_secs(30);

/// What the auto-stop heuristic is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStopState {
    /// No meaningful system audio seen yet, or auto-stop is off.
    Waiting,
    /// System audio was heard; watching for silence.
    Monitoring,
    /// Quiet long enough: the recording stops in `remaining`.
    CountingDown { remaining: Duration },
    /// "Keep recording" was chosen; no further countdown this recording.
    Kept,
    /// The countdown reached zero; the shell should stop and save.
    Expired,
}

impl AutoStopState {
    /// True while the 30-second countdown is on screen.
    pub fn is_counting_down(self) -> bool {
        matches!(self, Self::CountingDown { .. })
    }
}

/// Timestamp-driven auto-stop controller for the loopback channel.
#[derive(Debug, Clone)]
pub struct AutoStopController {
    silence: Duration,
    countdown: Duration,
    enabled: bool,
    kept: bool,
    expired: bool,
    last_activity: Option<Instant>,
}

impl Default for AutoStopController {
    fn default() -> Self {
        Self::new(AUTO_STOP_SILENCE, AUTO_STOP_COUNTDOWN)
    }
}

impl AutoStopController {
    /// Creates a controller with explicit timings (tests use short ones).
    pub fn new(silence: Duration, countdown: Duration) -> Self {
        Self {
            silence,
            countdown,
            enabled: true,
            kept: false,
            expired: false,
            last_activity: None,
        }
    }

    /// Turns the heuristic on or off. Re-enabling starts fresh: new output is
    /// required before a countdown can begin again.
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled && !self.enabled {
            self.last_activity = None;
        }
        self.enabled = enabled;
    }

    /// The saved preference is currently applied.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Disables the countdown for the remainder of this recording.
    pub fn keep_recording(&mut self) {
        self.kept = true;
    }

    /// Observes one loopback block. `meaningful` is the -40 dBFS verdict.
    pub fn observe(&mut self, meaningful: bool, now: Instant) {
        if meaningful {
            if !self.expired {
                self.last_activity = Some(now);
            }
            return;
        }
        if self.state(now) == AutoStopState::Expired {
            self.expired = true;
        }
    }

    /// Current state at `now`.
    pub fn state(&self, now: Instant) -> AutoStopState {
        if self.expired {
            return AutoStopState::Expired;
        }
        if self.kept {
            return AutoStopState::Kept;
        }
        if !self.enabled {
            return AutoStopState::Waiting;
        }
        let Some(last) = self.last_activity else {
            return AutoStopState::Waiting;
        };
        let quiet = now.saturating_duration_since(last);
        if quiet < self.silence {
            return AutoStopState::Monitoring;
        }
        let into_countdown = quiet - self.silence;
        if into_countdown >= self.countdown {
            AutoStopState::Expired
        } else {
            AutoStopState::CountingDown {
                remaining: self.countdown - into_countdown,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    fn short() -> AutoStopController {
        AutoStopController::new(Duration::from_millis(400), Duration::from_millis(100))
    }

    #[test]
    fn waits_until_system_audio_is_heard() {
        let base = Instant::now();
        let mut controller = short();
        assert_eq!(controller.state(at(base, 10_000)), AutoStopState::Waiting);
        controller.observe(false, at(base, 10_000));
        assert_eq!(controller.state(at(base, 10_000)), AutoStopState::Waiting);
    }

    #[test]
    fn arms_on_meaningful_output_then_counts_down() {
        let base = Instant::now();
        let mut controller = short();
        controller.observe(true, base);
        assert_eq!(controller.state(at(base, 399)), AutoStopState::Monitoring);
        assert_eq!(
            controller.state(at(base, 400)),
            AutoStopState::CountingDown {
                remaining: Duration::from_millis(100)
            }
        );
        assert_eq!(
            controller.state(at(base, 450)),
            AutoStopState::CountingDown {
                remaining: Duration::from_millis(50)
            }
        );
    }

    #[test]
    fn new_output_cancels_the_countdown() {
        let base = Instant::now();
        let mut controller = short();
        controller.observe(true, base);
        controller.observe(false, at(base, 450));
        assert!(controller.state(at(base, 450)).is_counting_down());
        controller.observe(true, at(base, 460));
        assert_eq!(controller.state(at(base, 460)), AutoStopState::Monitoring);
        assert_eq!(controller.state(at(base, 800)), AutoStopState::Monitoring);
    }

    #[test]
    fn keep_recording_ends_countdowns_for_the_session() {
        let base = Instant::now();
        let mut controller = short();
        controller.observe(true, base);
        controller.observe(false, at(base, 450));
        controller.keep_recording();
        assert_eq!(controller.state(at(base, 450)), AutoStopState::Kept);
        assert_eq!(controller.state(at(base, 10_000)), AutoStopState::Kept);
        controller.observe(true, at(base, 10_000));
        assert_eq!(controller.state(at(base, 20_000)), AutoStopState::Kept);
    }

    #[test]
    fn expiry_latches_even_if_audio_returns() {
        let base = Instant::now();
        let mut controller = short();
        controller.observe(true, base);
        controller.observe(false, at(base, 500));
        assert_eq!(controller.state(at(base, 500)), AutoStopState::Expired);
        controller.observe(true, at(base, 520));
        assert_eq!(controller.state(at(base, 600)), AutoStopState::Expired);
    }

    #[test]
    fn disabled_preference_waits_and_reenabling_needs_new_output() {
        let base = Instant::now();
        let mut controller = short();
        controller.observe(true, base);
        controller.set_enabled(false);
        assert_eq!(controller.state(at(base, 10_000)), AutoStopState::Waiting);
        controller.set_enabled(true);
        assert_eq!(controller.state(at(base, 10_000)), AutoStopState::Waiting);
        controller.observe(true, at(base, 10_000));
        assert_eq!(controller.state(at(base, 10_100)), AutoStopState::Monitoring);
    }

    #[test]
    fn countdown_boundaries_are_exact() {
        let base = Instant::now();
        let mut controller = short();
        controller.observe(true, base);
        assert_eq!(
            controller.state(at(base, 499)),
            AutoStopState::CountingDown {
                remaining: Duration::from_millis(1)
            }
        );
        assert_eq!(controller.state(at(base, 500)), AutoStopState::Expired);
    }
}
