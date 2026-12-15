//! Shared inputs for the Vulkan and macOS software renderer examples.
use std::rc::Rc;
use overlay_core::{Model, NullMedia, SilentAudio, Vector};

pub fn model() -> Model {
    let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    m.apply_style_flags();
    if std::env::var_os("MO_PICTURE").is_some() {
        m.picture_disc = true;
    }
    for _ in 0..30 {
        m.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    if let Ok(value) = std::env::var("MO_CUE") {
        m.record = overlay_core::RecordState::MUSIC;
        m.light = overlay_core::Lighting::default();
        m.info = overlay_core::media::TrackInfo::new("Northern Lights", "Solstice", None);
        m.arm_travel.x = overlay_core::turntable::stylus(value.parse().expect("MO_CUE is a fraction"));
        m.arm_lift.x = 0.0;
        m.output_level = Some(0.66);
        m.knob.x = 0.66;
    }
    if let Ok(side) = std::env::var("MO_SIDE") {
        m.deck_angle.x = side.parse::<f64>().expect("MO_SIDE is in degrees").to_radians();
    }
    if std::env::var("MO_WALL").as_deref() == Ok("1") {
        m.dock = overlay_core::Dock::Mounted;
    }
    if let Ok(t) = std::env::var("MO_TILT") {
        let v: Vec<f64> = t.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 2 {
            m.tilt_x.x = v[0];
            m.tilt_y.x = v[1];
        }
    }
    m
}
