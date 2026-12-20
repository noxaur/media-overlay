//! Display pacing and the slower clocks used when the layer surface doesn't need frames.
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pace {
    #[default]
    Playback,
    Steady,
    Interaction,
    Settled,
    Tray,
    QuietTray,
}

#[derive(Clone, Copy)]
pub(crate) enum Motion {
    Idle,
    Animating,
    Steady,
}

impl Pace {
    pub fn uses_display(self) -> bool {
        matches!(self, Self::Playback | Self::Steady | Self::Interaction)
    }

    fn hz(self) -> f64 {
        match self {
            Self::Interaction => 120.0,
            Self::Playback => 60.0,
            Self::Steady => 30.0,
            // Leave headroom under the controller's 50 ms maximum step.
            Self::Tray => 25.0,
            // Overlap the 42.7 ms monitor windows at 48 kHz without painting.
            Self::Settled => 30.0,
            Self::QuietTray => 5.0,
        }
    }

    pub fn period(self, cap: f64) -> Duration {
        Duration::from_secs_f64(1.0 / self.hz().min(cap))
    }
}

#[derive(Default)]
pub(crate) struct Cadence {
    pub pace: Pace,
    interactive_until: Duration,
    settle_after: Duration,
    phase: Option<Duration>,
    last_frame: Option<Duration>,
}

impl Cadence {
    pub fn interact(&mut self, now: Duration) {
        self.interactive_until = now + Duration::from_millis(750);
        self.wake(now);
        self.pace = Pace::Interaction;
    }

    pub fn wake(&mut self, now: Duration) {
        self.settle_after = now + Duration::from_millis(1500);
        if matches!(self.pace, Pace::Settled | Pace::QuietTray) {
            // A new event cannot have affected the model before it arrived.
            self.last_frame = None;
            self.phase = None;
        }
        if self.pace != Pace::Interaction {
            self.pace = Pace::Playback;
        }
    }

    pub fn update(&mut self, now: Duration, visible: bool, motion: Motion, menu_idle: bool) {
        self.pace = if !visible {
            if menu_idle {
                Pace::QuietTray
            } else {
                Pace::Tray
            }
        } else if now < self.interactive_until {
            Pace::Interaction
        } else if now < self.settle_after {
            Pace::Playback
        } else {
            match motion {
                Motion::Idle => Pace::Settled,
                Motion::Animating => Pace::Playback,
                Motion::Steady => Pace::Steady,
            }
        };
    }

    /// Prefer a constant whole number of refreshes. Refresh intervals use integer microseconds:
    /// even 240.001 Hz may read as 4166 µs. Allow 0.1% for nominal display rates.
    fn divisor(&self, micros: i64, cap: f64) -> u32 {
        let hz = 1_000_000.0 / micros as f64;
        let minimum = (hz / (cap.min(120.0) * 1.001)).ceil();
        let preferred = if matches!(self.pace, Pace::Playback | Pace::Steady) {
            // The same tolerance around half-divisors prevents 90 Hz
            // alternating between one and two refreshes as timings round.
            (hz * 1.001 / self.pace.hz()).round()
        } else {
            1.0
        };
        preferred.max(minimum).max(1.0) as u32
    }

    /// An external event can advance the next timer, up to the current cap.
    pub fn remaining(&self, now: Duration, cap: f64) -> Duration {
        let Some(last) = self.last_frame else {
            return Duration::ZERO;
        };
        self.pace.period(cap).saturating_sub(now - last)
    }

    pub fn vsync(&mut self, micros: i64, now: Duration, cap: f64) -> bool {
        let Some(last) = self.last_frame else {
            self.phase = Some(now);
            return true;
        };
        let (target, tolerance) = if micros > 0 {
            let interval = Duration::from_micros(micros as u64);
            (interval * self.divisor(micros, cap), interval / 2)
        } else {
            (self.pace.period(cap), Duration::from_millis(1))
        };
        // Wayland can deliver callbacks in bursts, even more often than the display
        // refreshes. Follow a monotonic grid of whole refresh intervals and pick
        // the nearest callback. Carry timing error forward instead of drifting.
        let due = self.phase.unwrap_or(last) + target;
        if now + tolerance < due || now - last < target / 2 {
            return false;
        }
        // A stalled display or an idle probe must not create a catch-up burst.
        self.phase = Some(if now > due + tolerance { now } else { due });
        true
    }

    /// The core limits a simulation step to 50 ms. Low caps and slow displays
    /// can need several steps per paint. Never replay an idle gap or suspension.
    pub fn steps(&mut self, now: Duration) -> impl Iterator<Item = f64> + use<> {
        let mut steps = 1;
        let mut span = 0.0;
        if let Some(last) = self.last_frame {
            let dt = now - last;
            if self.pace != Pace::Settled && self.pace != Pace::QuietTray && dt <= Duration::from_millis(150) {
                span = dt.as_secs_f64();
                steps = (span / 0.05).ceil().max(1.0) as u32;
            }
        }
        self.presented(now);
        (0..steps)
            .rev()
            .map(move |i| now.as_secs_f64() - span * f64::from(i) / f64::from(steps))
    }

    fn presented(&mut self, now: Duration) {
        self.last_frame = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Duration as D;

    #[test]
    fn settled_probes_catch_a_short_tone_between_frames() {
        struct Monitor(usize);
        impl overlay_core::AudioSource for Monitor {
            fn sample_rate(&self) -> f64 { 48_000. }
            fn latest_samples(&self, dst: &mut [f32]) {
                for (age, sample) in dst.iter_mut().rev().enumerate() {
                    // A 20 ms tone starts 10 ms after the previous probe.
                    let t = self.0.saturating_sub(age);
                    *sample = if (480..1440).contains(&t) { 0.1 * (t as f32 * 0.13).sin() } else { 0.00001 };
                }
            }
        }
        let mut analyzer = overlay_core::Analyzer::new();
        let dt = Pace::Settled.period(120.).as_secs_f64();
        analyzer.update(&Monitor(0), dt);
        analyzer.update(&Monitor((dt * 48_000.).round() as usize), dt);
        assert!(analyzer.level > 0.01, "missed the tone at {dt} s");
    }

    #[test]
    fn steady_playback_follows_whole_refreshes_and_fallback_clock() {
        for (micros, every) in [(16683, 2), (11111, 3), (8333, 4), (6944, 5), (4167, 8)] {
            let mut c = Cadence::default();
            c.update(D::ZERO, true, Motion::Steady, false);
            assert!(c.pace.uses_display());
            c.presented(D::ZERO);
            assert_eq!(c.remaining(D::ZERO, 120.), D::from_nanos(33_333_333));
            for tick in 1..=240 {
                let now = D::from_micros(tick * micros);
                let due = c.vsync(micros as i64, now, 120.);
                assert_eq!(due, tick % every == 0, "{micros} tick {tick}");
                if due {
                    assert_eq!(c.steps(now).collect::<Vec<_>>(), [now.as_secs_f64()]);
                }
            }
        }
    }

    #[test]
    fn media_wake_accelerates_steady_playback_without_resetting_time() {
        let mut c = Cadence::default();
        c.update(D::ZERO, true, Motion::Steady, false);
        c.presented(D::ZERO);
        let now = D::from_millis(17);
        assert!(!c.vsync(0, now, 120.));
        c.wake(now);
        assert!(c.vsync(0, now, 120.));
        assert_eq!(c.steps(now).collect::<Vec<_>>(), [0.017]);
        c.update(D::from_secs(1), true, Motion::Steady, false);
        assert_eq!(c.pace, Pace::Playback);
        c.update(D::from_secs(2), true, Motion::Steady, false);
        assert_eq!(c.pace, Pace::Steady);
    }

    #[test]
    fn input_and_transitions_interrupt_steady_playback() {
        let mut c = Cadence::default();
        c.update(D::ZERO, true, Motion::Steady, false);
        c.presented(D::ZERO);
        assert!(!c.vsync(4167, D::from_micros(4167), 120.));
        c.interact(D::from_millis(5));
        assert!(c.vsync(4167, D::from_micros(8334), 120.));
        for (ms, motion, pace) in [
            (750, Motion::Steady, Pace::Interaction),
            (1000, Motion::Steady, Pace::Playback),
            (1505, Motion::Steady, Pace::Steady),
            (1600, Motion::Animating, Pace::Playback),
            (1700, Motion::Idle, Pace::Settled),
        ] {
            c.update(D::from_millis(ms), true, motion, false);
            assert_eq!(c.pace, pace);
        }
    }

    #[test]
    fn refresh_divisors_are_even_at_fractional_rates_and_caps() {
        for (micros, cap, playing, interactive) in [
            (4166, 120., 4, 2),
            (4167, 120., 4, 2), // 240.001, rounded in either direction
            (4171, 120., 4, 2), // 239.76
            (8333, 120., 2, 1),
            (16683, 120., 1, 1),
            (6944, 120., 2, 2),
            (5556, 120., 3, 2),
            (4166, 60., 4, 4),
            (4166, 30., 8, 8),
            (4166, 90., 4, 3),
            (4000, 120., 4, 3),
            (4166, 240., 4, 2),
        ] {
            for (pace, every) in [(Pace::Playback, playing), (Pace::Interaction, interactive)] {
                let mut c = Cadence {
                    pace,
                    ..Default::default()
                };
                c.presented(D::ZERO);
                for tick in 1..=240 {
                    let now = D::from_micros(tick * micros);
                    let due = c.vsync(micros as i64, now, cap);
                    assert_eq!(due, tick % every == 0, "{pace:?} {micros} {cap} tick {tick}");
                    if due {
                        c.presented(now);
                    }
                }
            }
        }
    }

    #[test]
    fn fractional_ninety_hz_keeps_the_same_divider() {
        let mut c = Cadence::default();
        c.presented(D::ZERO);
        for tick in 1..=90 {
            let micros = 11111 + tick % 2;
            let now = D::from_micros((tick * 11111) as u64);
            assert_eq!(c.vsync(micros, now, 120.), tick % 2 == 0);
            if tick % 2 == 0 {
                c.presented(now);
            }
        }
    }

    #[test]
    fn waking_does_not_simulate_time_before_the_event() {
        for pace in [Pace::QuietTray, Pace::Settled] {
            let mut c = Cadence {
                pace,
                ..Default::default()
            };
            c.presented(D::from_secs(1));
            c.wake(D::from_millis(1120));
            assert_eq!(c.steps(D::from_millis(1120)).collect::<Vec<_>>(), [1.12]);
        }
    }

    #[test]
    fn extra_callbacks_do_not_raise_playback_rate_or_break_the_cap() {
        for (cap, expected) in [(120., 60), (30., 30)] {
            let mut c = Cadence::default();
            c.presented(D::ZERO);
            let mut frames = 0;
            // Four callbacks per 14 ms used to push a nominal 60 Hz clock past 70.
            for tick in 1..=2857 {
                let now = D::from_micros(tick * 3500);
                if c.vsync(4167, now, cap) {
                    frames += 1;
                    c.presented(now);
                }
            }
            assert_eq!(frames, expected * 10);
        }
    }

    #[test]
    fn input_accelerates_without_restarting_the_divider() {
        let mut c = Cadence::default();
        c.presented(D::ZERO);
        assert!(!c.vsync(4167, D::from_micros(4167), 120.));
        c.interact(D::from_millis(5));
        c.interact(D::from_millis(6));
        assert!(c.vsync(4167, D::from_micros(8334), 120.));
        c.update(D::from_millis(751), true, Motion::Idle, false);
        assert_eq!(c.pace, Pace::Interaction);
        c.update(D::from_secs(1), true, Motion::Idle, false);
        assert_eq!(c.pace, Pace::Playback);
        c.update(D::from_secs(2), true, Motion::Animating, false);
        assert_eq!(c.pace, Pace::Playback);
        c.update(D::from_secs(3), true, Motion::Idle, false);
        assert_eq!(c.pace, Pace::Settled);
        c.wake(D::from_secs(4));
        assert!(c.vsync(4167, D::from_secs(4), 120.));
        assert_eq!(c.pace, Pace::Playback);
    }

    #[test]
    fn hiding_overrides_input_until_the_surface_reopens() {
        let mut c = Cadence::default();
        c.interact(D::ZERO);
        c.update(D::ZERO, false, Motion::Idle, false);
        assert_eq!(c.pace, Pace::Tray);
        assert_eq!(c.pace.period(120.), D::from_millis(40));
        c.update(D::from_secs(1), false, Motion::Idle, true);
        assert_eq!(c.pace, Pace::QuietTray);
        assert!(!c.pace.uses_display());
        c.update(D::from_secs(2), false, Motion::Idle, false);
        assert_eq!(c.pace, Pace::Tray);
        c.interact(D::from_secs(3));
        c.update(D::from_secs(3), true, Motion::Idle, false);
        assert_eq!(c.pace, Pace::Interaction);
    }

    #[test]
    fn fallback_and_unknown_refresh_honor_the_cap() {
        let mut c = Cadence::default();
        c.presented(D::ZERO);
        assert_eq!(c.remaining(D::from_millis(10), 10.), D::from_millis(90));
        assert!(!c.vsync(0, D::from_millis(50), 10.));
        assert!(c.vsync(0, D::from_millis(100), 10.));
        c.presented(D::from_millis(100));
        assert!(!c.vsync(16667, D::from_millis(101), 120.));
        assert!(c.vsync(16667, D::from_millis(118), 120.));
    }

    #[test]
    fn slow_paints_preserve_model_time_without_replaying_sleep() {
        let mut c = Cadence::default();
        c.presented(D::ZERO);
        assert_eq!(c.steps(D::from_millis(100)).collect::<Vec<_>>(), [0.05, 0.1]);
        assert_eq!(c.steps(D::from_secs(10)).collect::<Vec<_>>(), [10.]);
        c.pace = Pace::Settled;
        assert_eq!(c.steps(D::from_millis(10100)).count(), 1);
    }
}
