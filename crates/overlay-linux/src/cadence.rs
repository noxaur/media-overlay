//! Monotonic overlay deadlines, independent of the compositor's whole-refresh callbacks.
use std::time::Duration;

fn display_period(millihz: i32) -> Duration {
    // Wayland reports zero when the mode is unknown. Assume 60 Hz until it arrives.
    let hz = if millihz > 1000 {
        f64::from(millihz) / 1000.0
    } else {
        60.0
    };
    Duration::from_secs_f64(1.0 / (hz - 1.0))
}

#[derive(Default)]
pub(crate) struct Cadence {
    refresh: Option<i32>,
    quiet: bool,
    deadline: Option<Duration>,
    last_frame: Option<Duration>,
}

impl Cadence {
    pub fn update(&mut self, refresh: Option<i32>, quiet: bool) {
        if self.refresh != refresh || self.quiet != quiet {
            self.deadline = None;
        }
        self.refresh = refresh;
        self.quiet = quiet;
    }

    /// Only a hidden overlay needs its timer advanced by an external event.
    pub fn wake(&mut self) -> bool {
        if self.refresh.is_some() {
            return false;
        }
        if self.quiet {
            self.last_frame = None;
        }
        self.deadline = None;
        true
    }

    pub fn next_delay(&mut self, now: Duration) -> Duration {
        let period = match self.refresh {
            Some(rate) => display_period(rate),
            None if self.quiet => Duration::from_millis(200),
            None => Duration::from_millis(40),
        };
        // Carry timer rounding and drawing time forward. After a stall, drop missed
        // frames instead of scheduling a burst of overdue paints.
        let start = self.last_frame.unwrap_or(now);
        let mut due = self.deadline.unwrap_or(start) + period;
        if due <= start {
            due = start + period;
        }
        self.deadline = Some(due);
        due.saturating_sub(now)
    }

    /// The core limits a simulation step to 50 ms. Slow displays
    /// can need several steps per paint. Never replay an idle gap or suspension.
    pub fn steps(&mut self, now: Duration) -> impl Iterator<Item = f64> + use<> {
        let mut steps = 1;
        let mut span = 0.0;
        if let Some(last) = self.last_frame {
            let dt = now - last;
            if !self.quiet && dt <= Duration::from_millis(150) {
                span = dt.as_secs_f64();
                steps = (span / 0.05).ceil().max(1.0) as u32;
            }
        }
        self.last_frame = Some(now);
        (0..steps)
            .rev()
            .map(move |i| now.as_secs_f64() - span * f64::from(i) / f64::from(steps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_fractional_and_high_refresh_modes() {
        for (rate, fps) in [
            (60_000, 59.),
            (59_940, 58.94),
            (144_000, 143.),
            (240_000, 239.),
            (0, 59.),
            (-1, 59.),
        ] {
            assert_eq!(display_period(rate), Duration::from_secs_f64(1.0 / fps));
        }
    }

    #[test]
    fn millisecond_timer_and_render_cost_do_not_accumulate_drift() {
        for hz in [60, 120, 144, 240] {
            let mut c = Cadence::default();
            let mut now = Duration::ZERO;
            for _ in 0..(hz - 1) {
                c.steps(now).count();
                c.update(Some(hz * 1000), false);
                assert!(!c.wake());
                now += Duration::from_millis(2);
                let delay = c.next_delay(now);
                now += Duration::from_millis(delay.as_nanos().div_ceil(1_000_000) as u64);
            }
            assert!(now.abs_diff(Duration::from_secs(1)) <= Duration::from_millis(1));
        }
    }

    #[test]
    fn monitor_changes_and_stalls_reset_the_deadline() {
        let mut c = Cadence::default();
        c.steps(Duration::ZERO).count();
        c.update(Some(60_000), false);
        c.next_delay(Duration::ZERO);
        for time in [Duration::from_millis(17), Duration::from_secs(2)] {
            c.steps(time).count();
            c.update(Some(144_000), false);
            assert_eq!(c.next_delay(time), display_period(144_000));
        }
    }

    #[test]
    fn hidden_tray_sleeps_and_wakes_without_replaying_idle_time() {
        let mut c = Cadence::default();
        c.steps(Duration::ZERO).count();
        c.update(None, false);
        assert_eq!(c.next_delay(Duration::ZERO), Duration::from_millis(40));
        c.update(None, true);
        assert_eq!(c.next_delay(Duration::ZERO), Duration::from_millis(200));
        assert!(c.wake());
        assert_eq!(c.steps(Duration::from_millis(100)).count(), 1);
    }

    #[test]
    fn slow_paints_preserve_model_time_without_replaying_sleep() {
        let mut c = Cadence::default();
        c.steps(Duration::ZERO).count();
        assert_eq!(
            c.steps(Duration::from_millis(100)).collect::<Vec<_>>(),
            [0.05, 0.1]
        );
        assert_eq!(c.steps(Duration::from_secs(10)).collect::<Vec<_>>(), [10.]);
    }
}
