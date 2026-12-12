//! Session-only editor for the shared live parameters.
use super::*;
use overlay_core::tuning::{Parameter, BOUNCE, ENERGY, SPACING, WEIGHT, WOBBLE};
use std::sync::LazyLock;

pub const WIDTH_EXTRA: f64 = 246.0;
const LEFT: f64 = WIDTH + 24.0;
const TRACK: f64 = 196.0;
pub const BUTTON: Rect = Rect::new(194.0, 31.0, 75.0, 36.0);
pub const CLOSE: Rect = Rect::new(278.0, 28.0, 42.0, 42.0);
pub const RESET: Rect = Rect::new(LEFT, 372.0, TRACK, 40.0);

const SLIDERS: [(&str, &LazyLock<Parameter>); 5] = [
    ("Scribble weight", &WEIGHT),
    ("Audio response", &ENERGY),
    ("Pen wobble", &WOBBLE),
    ("Hatch spacing", &SPACING),
    ("Spring bounce", &BOUNCE),
];

pub struct Studio {
    pub enabled: bool,
    pub open: bool,
    reveal: Animated<f32>,
    sample: Animated<f32>,
}

impl Studio {
    pub fn new() -> Self {
        let open = std::env::var("MO_TUNE").as_deref() == Ok("1");
        Self {
            enabled: cfg!(debug_assertions) || open,
            open,
            reveal: Animated::new(open as u8 as f32),
            sample: Animated::new(1.0),
        }
    }

    pub fn toggle(&mut self, now: f64) {
        self.open = !self.open;
        self.reveal.set(0.0);
        self.reveal.animate_to(1.0, Spring::new(0.32, BOUNCE.get() as f32), now);
    }

    pub fn animating(&self, now: f64) -> bool {
        self.open && (!self.reveal.is_settled(now) || !self.sample.is_settled(now))
    }

    fn track(i: usize) -> Rect {
        Rect::new(LEFT, 105.0 + 53.0 * i as f64, TRACK, 26.0)
    }

    pub fn hit(&self, p: overlay_core::Point) -> Option<Hit> {
        if CLOSE.contains(p) {
            return Some(Hit::Close);
        }
        if self.enabled && BUTTON.contains(p) {
            return Some(Hit::Studio);
        }
        if self.open {
            if RESET.contains(p) {
                return Some(Hit::Defaults);
            }
            for i in 0..SLIDERS.len() {
                if Self::track(i).inset(-8.0, -3.0).contains(p) {
                    return Some(Hit::Slider(i));
                }
            }
        }
        None
    }

    pub fn slide(&self, i: usize, x: f64) {
        SLIDERS[i].1.set_fraction((x - LEFT) / TRACK);
    }

    pub fn preview(&mut self, now: f64) {
        self.sample.animate_to(1.0 - self.sample.target(), Spring::new(0.48, BOUNCE.get() as f32), now);
    }

    pub fn reset(&self) {
        for (_, value) in SLIDERS {
            value.reset();
        }
    }

    pub fn draw(&self, c: &mut dyn Canvas, pal: &Palette, height: f64, now: f64, press: &Presses<Hit>) {
        let pressed = |c: &mut dyn Canvas, hit: Hit, rect: Rect| {
            let scale = 1.0 - 0.08 * press.get(&hit);
            c.save();
            c.translate(rect.mid_x(), rect.mid_y());
            c.scale(scale, scale);
            c.translate(-rect.mid_x(), -rect.mid_y());
        };
        pressed(c, Hit::Close, CLOSE);
        let x = CLOSE.mid_x();
        let y = CLOSE.mid_y();
        stroke(c, &sketch::sketch_box(CLOSE.inset(8.0, 8.0), 13.0, 17, 0.75, 2), 1.1, pal.ink);
        for d in [-5.0, 5.0] {
            stroke(c, &Path::polyline(&[pt(x - 5.0, y - d), pt(x + 5.0, y + d)]), 1.8, pal.ink);
        }
        c.restore();
        if !self.enabled {
            return;
        }
        pressed(c, Hit::Studio, BUTTON);
        let button = sketch::sketch_box(BUTTON.inset(3.0, 4.0), 9.0, 7, 0.7, 1);
        if self.open {
            fill(c, &button, pal.marker);
        }
        stroke(c, &button, 1.2, pal.ink);
        sketch::lettering(
            c,
            if self.open { "Hide ‹" } else { "Tune ›" },
            &Font::hand(15.0),
            pt(BUTTON.x + 15.0, y + 5.0),
            if self.open { Color::hex(0x242424) } else { pal.ink },
        );
        c.restore();
        if !self.open {
            return;
        }
        let t = self.reveal.sample(now) as f64;
        c.save();
        c.set_alpha(t.min(1.0));
        c.translate(12.0 * (1.0 - t), 0.0);
        paper(c, pal, Rect::new(WIDTH + 3.0, 6.0, WIDTH_EXTRA - 10.0, height - 13.0));
        sketch::lettering(c, "Sketch tools", &Font::hand(22.0), pt(LEFT, 52.0), pal.ink);
        fill(c, &sketch::underline(Rect::new(LEFT, 59.0, 130.0, 4.0), 19), pal.marker);
        for (i, (name, value)) in SLIDERS.iter().enumerate() {
            let r = Self::track(i);
            let label = format!("{:.2}", value.get());
            let font = Font::hand(14.0);
            let width = c.measure_text(&label, &font).width;
            let y = r.mid_y();
            let x = LEFT + TRACK * value.fraction();
            sketch::lettering(c, name, &Font::hand(15.0), pt(LEFT, y - 17.0), pal.ink);
            sketch::lettering(c, &label, &font, pt(r.max_x() - width - 3.0, y - 17.0), pal.ink);
            sketch::track(c, Rect::new(LEFT, y - 3.0, TRACK, 6.0), x - LEFT, pal.faint, pal.marker, i as u64);
            fill(c, &Path::circle(pt(x, y), 7.0 + 2.0 * press.get(&Hit::Slider(i))), pal.ink);
            fill(c, &Path::circle(pt(x, y), 2.6), pal.marker);
        }
        pressed(c, Hit::Defaults, RESET);
        stroke(c, &sketch::sketch_box(RESET.inset(0.0, 3.0), 10.0, 72, 0.9, 1), 1.3, pal.ink);
        sketch::lettering(c, "Restore defaults", &Font::hand(16.0), pt(LEFT + 34.0, RESET.mid_y() + 5.0), pal.ink);
        c.restore();
        // A synthetic signal stays visible even when playback is paused.
        let y = (RESET.max_y() + height) * 0.5;
        let energy = ENERGY.get();
        let wobble = WOBBLE.get();
        let points: Vec<_> = (0..=120)
            .map(|i| {
                let u = i as f64 / 120.0;
                let wave = (u * 81.0).sin() + 0.45 * wobble * (u * 131.0).sin();
                pt(LEFT + TRACK * u, y + (2.0 + energy * 11.0) * wave * (u * std::f64::consts::PI).sin())
            })
            .collect();
        stroke(c, &Path::polyline(&points), 1.3, pal.ink.opacity(0.65));
        let centre = pt(LEFT + 46.0 + (TRACK - 92.0) * self.sample.sample(now) as f64, y);
        fill(c, &Path::circle(centre, 16.0), pal.ink);
        stroke(c, &Path::circle(centre, 12.0), 0.9, pal.paper.opacity(0.4));
        fill(c, &Path::circle(centre, 6.0), pal.marker);
        fill(c, &Path::circle(centre, 1.5), pal.ink);
        c.restore();
    }
}
