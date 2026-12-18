use std::cell::OnceCell;

use crate::{Model, OutputVolume, Platform};

pub(super) struct VolumeKnob {
    device: OnceCell<Option<Box<dyn OutputVolume>>>,
    last_read: f64,
    // Keep fractional turns across steps on devices that round the requested level.
    last_turn: Option<(f64, f64)>,
}

impl VolumeKnob {
    pub(super) fn new() -> Self {
        Self { device: OnceCell::new(), last_read: -1.0, last_turn: None }
    }

    fn device(&self, platform: &dyn Platform) -> Option<&dyn OutputVolume> {
        self.device.get_or_init(|| platform.make_volume()).as_deref()
    }

    pub(super) fn poll(&mut self, platform: &dyn Platform, model: &mut Model, now: f64, held: bool) {
        if !model.vinyl || now - self.last_read <= 0.3 {
            return;
        }
        self.last_read = now;
        if !held {
            model.output_level = self.device(platform).and_then(OutputVolume::level);
        }
    }

    pub(super) fn turn(&mut self, platform: &dyn Platform, model: &mut Model, now: f64, delta: f64) {
        let Some(device) = self.device(platform) else { return };
        let base = self.last_turn
            .and_then(|(level, at)| (now - at < 0.4).then_some(level))
            .or_else(|| device.level())
            .unwrap_or(model.knob.x);
        let requested = (base + delta).clamp(0.0, 1.0);
        device.set(requested);
        model.output_level = device.level();
        self.last_turn = Some((requested, now));
    }
}
