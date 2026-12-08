//! Design-time renders of the vinyl: a single snapshot (`MediaOverlay --render-vinyl`) and a filmstrip of the
//! arm's cue sequence (`--render-vinyl-motion`). Both draw onto a `Canvas`, so any backend can write the PNG.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use overlay_core::geom::{pt, Size, Vector};
use overlay_core::media::{Artwork, MediaController, TrackInfo};
use overlay_core::{v3, Lighting, Model, SilentAudio, Spring};

use super::{draw_vinyl_assembly, ASSEMBLY_SIZE};
use crate::canvas::{Canvas, Font};
use crate::compose::Transform3D;
use crate::paint::{Color, FillRule, Path};

/// What `--render-vinyl` sets up. `from_args` reads the CLI's `[angleDegrees progress lift tiltX tiltY]`
/// and the `MO_PICTURE`, `MO_ART`, `MO_DARK` environment variables; the rest are for extra test cases.
#[derive(Clone, Debug)]
pub struct SnapshotOptions {
    /// Where the deck sits around the record (degrees, counter-clockwise; 90 = on top).
    pub angle_deg: f64,
    /// How far into the song the stylus is (0...1).
    pub progress: f64,
    pub lift: f64,
    pub tilt_x: f64,
    pub tilt_y: f64,
    pub picture_disc: bool,
    /// Encoded cover art.
    pub art: Option<Vec<u8>>,
    pub dark: bool,
    /// The system volume the dial follows; `None` makes the dial a start/stop switch (following `dial_turn`).
    pub output_level: Option<f64>,
    /// The dial's position (0...1), when it follows the volume.
    pub knob: f64,
    /// The dial's position as a start/stop switch.
    pub dial_turn: f64,
    pub pressed_key: Option<usize>,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        SnapshotOptions {
            angle_deg: 90.0,
            progress: 0.3,
            lift: 0.0,
            tilt_x: 4.0,
            tilt_y: -3.0,
            picture_disc: false,
            art: None,
            dark: false,
            output_level: Some(0.6),
            knob: 0.6,
            dial_turn: 1.0,
            pressed_key: None,
        }
    }
}

impl SnapshotOptions {
    pub fn from_args(args: &[String]) -> SnapshotOptions {
        let num = |i: usize| args.get(i).and_then(|s| s.parse::<f64>().ok());
        let d = SnapshotOptions::default();
        SnapshotOptions {
            angle_deg: num(0).unwrap_or(d.angle_deg),
            progress: num(1).unwrap_or(d.progress),
            lift: num(2).unwrap_or(d.lift),
            tilt_x: num(3).unwrap_or(d.tilt_x),
            tilt_y: num(4).unwrap_or(d.tilt_y),
            picture_disc: std::env::var_os("MO_PICTURE").is_some(),
            art: std::env::var("MO_ART").ok().and_then(|p| std::fs::read(p).ok()),
            dark: std::env::var_os("MO_DARK").is_some(),
            ..d
        }
    }

    pub fn model(&self) -> Model {
        let mut m = Model::default();
        m.info = TrackInfo::new("", "", None);
        m.light = Lighting::default();
        m.disc_angle = 0.4;
        m.deck_angle = Spring::new(self.angle_deg.to_radians());
        m.arm_travel = Spring::new(overlay_core::turntable::stylus(self.progress));
        m.arm_lift = Spring::new(self.lift);
        m.dial_turn = Spring::new(self.dial_turn);
        m.picture_disc = self.picture_disc;
        m.output_level = self.output_level;
        if let Some(art) = &self.art {
            m.info = TrackInfo::new("Test cover", "Snapshot", Some(Artwork::new(art.clone())));
        }
        m.knob = Spring::new(self.knob);
        m.tilt_x = Spring::new(self.tilt_x);
        m.tilt_y = Spring::new(self.tilt_y);
        m.pressed_deck_button = self.pressed_key;
        m
    }
}

fn rect_path(w: f64, h: f64) -> Path {
    Path::rect(overlay_core::geom::Rect::new(0.0, 0.0, w, h))
}

/// The snapshot's size in points.
pub const SNAPSHOT_SIZE: f64 = ASSEMBLY_SIZE;

/// One tilted assembly on a flat backdrop, `SNAPSHOT_SIZE` points square.
pub fn draw_vinyl_snapshot(c: &mut dyn Canvas, o: &SnapshotOptions) {
    let m = o.model();
    let (rx, ry) = (m.tilt_x.x.to_radians(), m.tilt_y.x.to_radians());
    let n = v3(ry.sin(), rx.sin(), rx.cos() * ry.cos());
    let s = ASSEMBLY_SIZE;
    let back = if o.dark { Color::white(0.07, 1.0) } else { Color::rgb(0.86, 0.87, 0.89) };
    c.fill(&rect_path(s, s), FillRule::NonZero, &back.into());
    let center = pt(s / 2.0, s / 2.0);
    c.save();
    // rotation3DEffect with perspective 0.45, approximated by the affine map that matches at the centre.
    let t = Transform3D::swiftui_rotation(rx.hypot(ry), rx, ry, 0.45, center, Size::new(s, s));
    c.concat(t.affine_at(center));
    draw_vinyl_assembly(c, &m, n, center);
    c.restore();
}

// MARK: filmstrip

struct FakeMedia {
    info: RefCell<TrackInfo>,
    playing: Cell<bool>,
    duration: f64,
    elapsed: Cell<f64>,
}

impl MediaController for FakeMedia {
    fn info(&self) -> TrackInfo {
        self.info.borrow().clone()
    }
    fn app_name(&self) -> Option<String> {
        None
    }
    fn is_playing(&self) -> bool {
        self.playing.get()
    }
    fn duration(&self) -> f64 {
        self.duration
    }
    fn elapsed(&self) -> f64 {
        self.elapsed.get()
    }
    fn toggle(&self) {
        self.playing.set(!self.playing.get())
    }
    fn next(&self) {}
    fn previous(&self) {}
    fn seek(&self, seconds: f64) {
        self.elapsed.set(seconds)
    }
    fn show_app(&self) {}
}

struct Frame {
    travel: f64,
    lift: f64,
    dial: f64,
    angle: f64,
    label: String,
}

const CELL: f64 = 170.0;
const COLS: usize = 7;
const LABEL_H: f64 = 10.0;
const FRAMES: usize = 21;

/// The filmstrip's size in points.
pub fn motion_strip_size() -> (f64, f64) {
    let rows = FRAMES.div_ceil(COLS) as f64;
    (16.0 + COLS as f64 * CELL + (COLS as f64 - 1.0) * 6.0, 16.0 + rows * (CELL + 2.0 + LABEL_H) + (rows - 1.0) * 6.0)
}

/// Runs the real model through a cue sequence (nothing, playing, paused, playing) and draws the arm's springs
/// as a filmstrip, `motion_strip_size()` big. Returns the summary line the CLI prints.
pub fn draw_vinyl_motion_strip(c: &mut dyn Canvas) -> String {
    let media = Rc::new(FakeMedia { info: RefCell::new(TrackInfo::nothing()), playing: Cell::new(false), duration: 200.0, elapsed: Cell::new(64.0) });
    let mut model = Model::new(media.clone(), Rc::new(SilentAudio));
    model.light = Lighting::default();
    let dt = 1.0 / 60.0;
    let mut frames = Vec::new();
    let (mut max_lift, mut min_lift) = (-1.0f64, 2.0f64);
    let (mut last_travel, mut reversals, mut last_dir) = (model.arm_travel.x, 0, 0.0f64);
    for i in 0..=300 {
        let t = i as f64 * dt;
        if i == 15 {
            *media.info.borrow_mut() = TrackInfo::new("Song", "Artist", None);
            model.info = media.info();
            media.playing.set(true);
        }
        if i == 150 {
            media.playing.set(false);
        }
        if i == 225 {
            media.playing.set(true);
        }
        if media.playing.get() {
            media.elapsed.set(media.elapsed.get() + dt);
        }
        model.tick(dt, Vector::ZERO, None, None);
        max_lift = max_lift.max(model.arm_lift.x);
        min_lift = min_lift.min(model.arm_lift.x);
        let d = model.arm_travel.x - last_travel;
        if d.abs() > 1e-4 {
            let s = if d > 0.0 { 1.0 } else { -1.0 };
            if last_dir != 0.0 && s != last_dir {
                reversals += 1;
            }
            last_dir = s;
        }
        last_travel = model.arm_travel.x;
        if i % 15 == 0 {
            let state = if i < 15 {
                "no track"
            } else if i < 150 {
                "play"
            } else if i < 225 {
                "pause"
            } else {
                "play"
            };
            frames.push(Frame {
                travel: model.arm_travel.x,
                lift: model.arm_lift.x,
                dial: model.dial_turn.x,
                angle: model.disc_angle,
                label: format!("{:.2}s {} lift {:.2}", t, state, model.arm_lift.x),
            });
        }
    }
    let report = format!(
        "arm lift range {:.3}…{:.3} (outside 0…1 would be overshoot); travel direction reversals: {}",
        min_lift, max_lift, reversals
    );

    let (w, h) = motion_strip_size();
    c.fill(&rect_path(w, h), FillRule::NonZero, &Color::rgb(0.86, 0.87, 0.89).into());
    let font = Font::system(8.0, 500).mono_digits();
    let n = overlay_core::Vec3 { x: 0.0, y: 0.0, z: 1.0 };
    for (k, f) in frames.iter().enumerate() {
        let (row, col) = (k / COLS, k % COLS);
        let x0 = 8.0 + col as f64 * (CELL + 6.0);
        let y0 = 8.0 + row as f64 * (CELL + 2.0 + LABEL_H + 6.0);
        let mut m = Model::default();
        m.info = TrackInfo::new("Song", "Artist", None);
        m.light = Lighting::default();
        m.arm_travel = Spring::new(f.travel);
        m.arm_lift = Spring::new(f.lift);
        m.dial_turn = Spring::new(f.dial);
        m.disc_angle = f.angle;
        c.save();
        c.clip(&Path::rect(overlay_core::geom::Rect::new(x0, y0, CELL, CELL)), FillRule::NonZero);
        draw_vinyl_assembly(c, &m, n, pt(x0 + CELL / 2.0 - 40.0, y0 + CELL / 2.0 + 60.0));
        c.restore();
        let tm = c.measure_text(&f.label, &font);
        c.draw_text(&f.label, &font, pt(x0 + (CELL - tm.width) / 2.0, y0 + CELL + 2.0 + (LABEL_H + tm.ascent - tm.descent) / 2.0), Color::BLACK.opacity(0.7));
    }
    report
}
