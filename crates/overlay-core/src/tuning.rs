//! Live session values shared by the model and all drawn surfaces. Each parameter owns
//! its range and default so that the editor and the renderers cannot drift apart.
use rune_core::Live;
use std::sync::LazyLock;

pub struct Parameter {
    min: f32,
    max: f32,
    default: f32,
    value: Live<f32>,
}

impl Parameter {
    fn new(min: f32, max: f32, default: f32) -> Self {
        Self { min, max, default, value: Live::new(default) }
    }

    pub fn get(&self) -> f64 {
        self.value.get().into()
    }

    pub fn set_fraction(&self, fraction: f64) {
        if !fraction.is_finite() {
            return;
        }
        let value = self.min + fraction.clamp(0.0, 1.0) as f32 * (self.max - self.min);
        self.value.set((value * 100.0).round() / 100.0);
    }

    pub fn fraction(&self) -> f64 {
        ((self.value.get() - self.min) / (self.max - self.min)).into()
    }

    pub fn reset(&self) {
        self.value.set(self.default);
    }
}

pub static WEIGHT: LazyLock<Parameter> = LazyLock::new(|| Parameter::new(0.3, 3.0, 1.30));
pub static ENERGY: LazyLock<Parameter> = LazyLock::new(|| Parameter::new(0.0, 1.2, 1.20));
pub static WOBBLE: LazyLock<Parameter> = LazyLock::new(|| Parameter::new(0.0, 2.0, 1.48));
pub static SPACING: LazyLock<Parameter> = LazyLock::new(|| Parameter::new(2.0, 8.0, 5.0));
pub static BOUNCE: LazyLock<Parameter> = LazyLock::new(|| Parameter::new(0.0, 0.6, 0.28));

/// Keep each interaction's original damping at the default setting.
pub fn damping(base: f64) -> f64 {
    (base + f64::from(BOUNCE.default) - BOUNCE.get()).clamp(0.35, 1.0)
}
