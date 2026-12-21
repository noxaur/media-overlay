//! A display link can only deliver whole refreshes. Skip one per second,
//! carrying the fractional remainder across callbacks and screen changes.
use std::cell::Cell;

#[derive(Default)]
pub(crate) struct Cadence(Cell<f64>);

impl Cadence {
    pub fn due(&self, refresh_seconds: f64) -> bool {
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
        let frames = (0..hz).filter(|_| cadence.due(1.0 / hz as f64)).count();
        assert_eq!(frames, hz - 1);
    }
    let frames = (0..5994).filter(|_| cadence.due(1.0 / 59.94)).count();
    assert_eq!(frames, 5894);
}
