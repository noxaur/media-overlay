//! A display link can only deliver whole refreshes. Skip one per second,
//! carrying the fractional remainder across callbacks and screen changes.
use std::cell::Cell;

#[derive(Default)]
pub(crate) struct Cadence(Cell<f64>);

impl Cadence {
    pub fn due(&self, timestamp: f64, target: f64) -> bool {
        // The display link's nominal duration can differ from its current interval.
        let refresh_seconds = target - timestamp;
        let phase = self.0.get() + refresh_seconds;
        if phase >= 0.5 {
            self.0.set(phase - 1.0);
            false
        } else {
            self.0.set(phase);
            true
        }
    }
}

#[test]
fn skips_one_refresh_per_second_across_screen_changes() {
    let cadence = Cadence::default();
    for hz in [60, 120, 144, 240] {
        let frames = (0..hz).filter(|_| cadence.due(0.0, 1.0 / hz as f64)).count();
        assert_eq!(frames, hz - 1);
    }
    let frames = (0..5994).filter(|_| cadence.due(0.0, 1.0 / 59.94)).count();
    assert_eq!(frames, 5894);
}

#[test]
fn follows_changes_in_callback_rate_on_one_display() {
    let cadence = Cadence::default();
    let mut now = 1000.0;
    for hz in [120, 60, 120] {
        let mut frames = 0;
        for _ in 0..hz {
            let target = now + 1.0 / f64::from(hz);
            frames += i32::from(cadence.due(now, target));
            now = target;
        }
        assert_eq!(frames, hz - 1);
    }
}
