//! The hand-drawn settings page: feature flags as pencil toggles on sketchbook paper.
//!
//! The page is laid out in `layout()` (shared by drawing and hit testing); animations (the marker colouring a
//! toggle in, the knob rolling, the reset glyph popping in, button presses) live in the view and advance in
//! `draw`. Redraw while `animating()`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use overlay_core::geom::{pt, Rect, Size};
use overlay_core::{FeatureFlag, FeatureFlags};

use crate::canvas::{fit_text, Canvas, Font};
use crate::compose::{Response, View, ViewEvent};
use crate::paint::{BlendMode, Color, FillRule, Paint, Path, StrokeStyle};
use crate::sketch::{self, Palette, Spr, Tween};

pub const WIDTH: f64 = 340.0;
/// Space the window's title bar takes above the page (the traffic lights float over it).
pub const TITLE_BAR: f64 = 28.0;
const PAD_X: f64 = 20.0;
const PAD_TOP: f64 = 34.0;
const PAD_BOTTOM: f64 = 16.0;
const ROW_H: f64 = 46.0;
const TOGGLE_W: f64 = 48.0;
const TOGGLE_H: f64 = 28.0;

/// A control that can be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hit {
    /// The flag's title: tapping it flips the flag, too. The index counts rows top to bottom.
    Text(usize),
    /// The little loop that puts a changed flag back.
    Reset(usize),
    Toggle(usize),
    ResetAll,
}

struct RowLayout {
    flag: FeatureFlag,
    seed: u64,
    enabled: bool,
    locked: bool,
    on: bool,
    changed: bool,
    rect: Rect,
    text: Rect,
    reset: Rect,
    toggle: Rect,
}

struct SectionLayout {
    title: String,
    title_top: f64,
    frame: Rect,
    seed: u64,
    enabled: bool,
}

struct Layout {
    heading_top: f64,
    underline: Rect,
    sections: Vec<SectionLayout>,
    rows: Vec<RowLayout>,
    reset_all: Rect,
    reset_all_frame: Rect,
    any_changed: bool,
    size: Size,
}

/// What a row shows, animated.
struct RowAnim {
    on: bool,
    changed: bool,
    hatch: Tween,
    knob: Spr,
    reset: Tween,
}

pub struct SettingsView {
    pub flags: Rc<FeatureFlags>,
    rows: HashMap<&'static str, RowAnim>,
    press: HashMap<Hit, Spr>,
    down: Option<Hit>,
    last: Option<Instant>,
    /// Width of "Reset all" in the hand font, measured at the first draw (a guess until then).
    reset_text_w: Cell<f64>,
}

impl SettingsView {
    pub fn new(flags: Rc<FeatureFlags>) -> SettingsView {
        let mut v = SettingsView {
            flags,
            rows: HashMap::new(),
            press: HashMap::new(),
            down: None,
            last: None,
            reset_text_w: Cell::new(68.0),
        };
        // Start at rest, showing the flags as they are.
        v.sync();
        v
    }

    /// Whether something is still moving, so the host keeps redrawing.
    pub fn animating(&self) -> bool {
        self.rows.values().any(|r| !r.hatch.settled() || !r.reset.settled() || !r.knob.settled())
            || self.press.values().any(|s| !s.settled())
    }

    /// Advances every animation by `dt` seconds (`draw` does this with the wall clock).
    pub fn step(&mut self, dt: f64) {
        for r in self.rows.values_mut() {
            r.hatch.step(dt);
            r.reset.step(dt);
            r.knob.step(dt);
        }
        for s in self.press.values_mut() {
            s.step(dt);
        }
        self.press.retain(|_, s| !(s.settled() && s.target == 0.0));
    }

    /// The tooltip for what is under `p`, if any.
    pub fn tooltip_at(&self, p: overlay_core::Point) -> Option<String> {
        let lay = self.layout();
        for r in &lay.rows {
            if !r.rect.contains(p) {
                continue;
            }
            if !r.enabled {
                return Some(format!("Only on {}", r.flag.platform_label()));
            }
            if r.changed && r.reset.contains(p) {
                return Some(format!("Back to {}", if r.flag.default_value { "on" } else { "off" }));
            }
            if r.locked && r.toggle.contains(p) {
                return Some(format!("Set by MO_FLAG_{} for this run", r.flag.id));
            }
        }
        None
    }

    /// What a press at `p` would land on.
    pub fn hit_test(&self, p: overlay_core::Point) -> Option<Hit> {
        let lay = self.layout();
        for (i, r) in lay.rows.iter().enumerate() {
            if !r.enabled {
                continue;
            }
            if !r.locked && r.toggle.contains(p) {
                return Some(Hit::Toggle(i));
            }
            if r.changed && r.reset.contains(p) {
                return Some(Hit::Reset(i));
            }
            if !r.locked && r.text.contains(p) {
                return Some(Hit::Text(i));
            }
        }
        (lay.any_changed && lay.reset_all_frame.contains(p)).then_some(Hit::ResetAll)
    }

    // MARK: layout

    fn layout(&self) -> Layout {
        let flags = &self.flags;
        let here = flags.available();
        let agnostic: Vec<FeatureFlag> = here.iter().copied().filter(|f| f.is_platform_agnostic()).collect();
        let native: Vec<FeatureFlag> = here.iter().copied().filter(|f| !f.is_platform_agnostic()).collect();
        let elsewhere = flags.elsewhere();

        let mut lists: Vec<(String, Vec<FeatureFlag>, u64, bool)> = Vec::new();
        if !agnostic.is_empty() {
            lists.push(("Everywhere".into(), agnostic, 11, true));
        }
        if !native.is_empty() {
            lists.push((flags.platform.name().into(), native, 23, true));
        }
        if !elsewhere.is_empty() {
            let label = overlay_core::PlatformKind::ALL
                .iter()
                .filter(|k| **k != flags.platform && elsewhere.iter().any(|f| f.platforms.contains(k)))
                .map(|k| k.name())
                .collect::<Vec<_>>()
                .join(" and ");
            lists.push((format!("Only on {label}"), elsewhere, 37, false));
        }

        let heading_top = TITLE_BAR + PAD_TOP;
        let heading_h = sketch::hand_line_height(26.0);
        let underline = Rect::new(PAD_X, heading_top + heading_h + 2.0, 128.0, 4.0);
        let mut y = underline.max_y() + 20.0;

        let box_w = WIDTH - 2.0 * PAD_X;
        let mut sections = Vec::new();
        let mut rows = Vec::new();
        for (title, list, seed, enabled) in lists {
            let title_top = y;
            y += sketch::hand_line_height(15.0) + 6.0;
            let frame = Rect::new(PAD_X, y, box_w, 8.0 + ROW_H * list.len() as f64);
            for (i, f) in list.iter().enumerate() {
                let rect = Rect::new(frame.x + 14.0, frame.y + 4.0 + ROW_H * i as f64, box_w - 28.0, ROW_H);
                let toggle = Rect::new(rect.max_x() - (TOGGLE_W + 4.0), rect.y + 1.0, TOGGLE_W + 4.0, 44.0);
                let reset = Rect::new(toggle.x - 6.0 - 32.0, rect.y + 1.0, 32.0, 44.0);
                let changed = enabled && flags.is_changed(*f);
                let text_end = if changed { reset.x } else { toggle.x } - 6.0;
                rows.push(RowLayout {
                    flag: *f,
                    seed: seed.wrapping_add((i as u64).wrapping_mul(13)),
                    enabled,
                    locked: flags.is_locked(*f),
                    on: if enabled { flags.is_on(*f) } else { f.default_value },
                    changed,
                    rect,
                    text: Rect::new(rect.x, rect.y, text_end - rect.x, ROW_H),
                    reset,
                    toggle,
                });
            }
            y += frame.height + 18.0;
            sections.push(SectionLayout { title, title_top, frame, seed, enabled });
        }

        let bw = self.reset_text_w.get() + 28.0;
        let reset_all_frame = Rect::new(WIDTH - PAD_X - bw, y, bw, 44.0);
        let reset_all = Rect::new(reset_all_frame.x, y + 6.0, bw, 32.0);
        y += 44.0 + PAD_BOTTOM;

        Layout {
            heading_top,
            underline,
            sections,
            rows,
            reset_all,
            reset_all_frame,
            any_changed: flags.any_changed(),
            size: Size::new(WIDTH, y.ceil()),
        }
    }

    // MARK: animation state

    /// Points the animations at what the flags say now.
    fn sync(&mut self) {
        let lay = self.layout();
        for r in &lay.rows {
            let a = self.rows.entry(r.flag.id).or_insert_with(|| RowAnim {
                on: r.on,
                changed: r.changed,
                hatch: Tween::new(if r.on { 1.0 } else { 0.0 }),
                knob: Spr::new(if r.on { 1.0 } else { 0.0 }, 0.34, 0.72),
                reset: Tween::new(if r.changed { 1.0 } else { 0.0 }),
            });
            if a.on != r.on {
                a.on = r.on;
                a.hatch.go(if r.on { 1.0 } else { 0.0 }, if r.on { 0.38 } else { 0.2 });
                a.knob.target = if r.on { 1.0 } else { 0.0 };
            }
            if a.changed != r.changed {
                a.changed = r.changed;
                a.reset.go(if r.changed { 1.0 } else { 0.0 }, 0.18);
            }
        }
    }

    fn press_to(&mut self, hit: Option<Hit>) {
        for s in self.press.values_mut() {
            s.target = 0.0;
        }
        if let Some(h) = hit {
            if !matches!(h, Hit::Text(_)) {
                self.press.entry(h).or_insert_with(|| Spr::new(0.0, 0.2, 0.65)).target = 1.0;
            }
        }
    }

    fn press_scale(&self, h: Hit) -> f64 {
        1.0 - 0.08 * self.press.get(&h).map_or(0.0, |s| s.x)
    }

    fn fire(&mut self, hit: Hit) {
        let lay = self.layout();
        match hit {
            Hit::Text(i) | Hit::Toggle(i) => self.flags.toggle(lay.rows[i].flag),
            Hit::Reset(i) => self.flags.reset(lay.rows[i].flag),
            Hit::ResetAll => self.flags.reset_all(),
        }
        self.sync();
    }

    fn done(&self) -> Response {
        Response::redraw()
    }
}

impl View for SettingsView {
    /// The page's real size: what the content adds up to, the title bar included; the window fits itself to it.
    fn size(&self) -> Size {
        self.layout().size
    }

    fn draw(&mut self, c: &mut dyn Canvas, dark: bool) {
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f64().min(0.1));
        self.last = Some(now);
        self.sync();
        self.step(dt);

        let pal = Palette::of(dark);
        // Measure "Reset all" once, so its box fits the word.
        let w = c.measure_text("Reset all", &Font::hand(16.0)).width;
        if w > 0.0 && (w - self.reset_text_w.get()).abs() > 0.01 {
            self.reset_text_w.set(w);
        }
        let lay = self.layout();

        c.fill(&Path::rect(Rect::new(0.0, 0.0, lay.size.width, lay.size.height)), FillRule::NonZero, &Paint::Solid(pal.paper));

        // Heading.
        let base = sketch::hand_baseline(lay.heading_top, 26.0);
        c.draw_text("Feature flags", &Font::hand(26.0), pt(PAD_X, base), pal.ink);
        c.fill(&sketch::underline(lay.underline, 3), FillRule::NonZero, &Paint::Solid(pal.marker));

        let pen = |w: f64| StrokeStyle::round(w);

        for s in &lay.sections {
            c.draw_text(&s.title, &Font::hand(15.0), pt(PAD_X + 4.0, sketch::hand_baseline(s.title_top, 15.0)), pal.faint);
            let outline = sketch::sketch_box(s.frame, 14.0, s.seed, 1.3, 1);
            c.stroke(&outline, &pen(1.2), &Paint::Solid(pal.ink.opacity(if s.enabled { 0.45 } else { 0.2 })));
        }

        for (i, r) in lay.rows.iter().enumerate() {
            if !r.enabled {
                c.begin_layer(0.4, BlendMode::Normal);
            }
            let cy = r.rect.mid_y();

            // Title: tail-truncated to what the controls leave.
            let font = Font::hand(18.0);
            let (text, f) = fit_text(c, r.flag.title, &font, r.text.width, 1.0);
            let base = cy - sketch::hand_line_height(18.0) / 2.0 + sketch::HAND_ASCENT * 18.0;
            c.draw_text(&text, &f, pt(r.text.x, base), pal.ink);

            let anim = &self.rows[r.flag.id];

            // The reset loop pops in and out with the flag changing.
            let vis = anim.reset.value();
            if vis > 0.01 {
                let centre = r.reset.center();
                let s = (0.6 + 0.4 * vis) * self.press_scale(Hit::Reset(i));
                c.save();
                c.translate(centre.x, centre.y);
                c.scale(s, s);
                c.set_alpha(vis);
                let glyph = sketch::reset_glyph(Rect::new(-6.5, -6.5, 13.0, 13.0));
                c.stroke(&glyph, &pen(1.5), &Paint::Solid(pal.faint));
                c.restore();
            }

            let centre = r.toggle.center();
            let s = self.press_scale(Hit::Toggle(i));
            c.save();
            c.translate(centre.x, centre.y);
            c.scale(s, s);
            draw_toggle(c, &pal, r.on, r.seed, anim.hatch.value(), anim.knob.x);
            c.restore();

            if !r.enabled {
                c.end_layer();
            }
        }

        // Reset all.
        let b = lay.reset_all;
        let s = self.press_scale(Hit::ResetAll);
        let centre = lay.reset_all_frame.center();
        c.save();
        c.translate(centre.x, centre.y);
        c.scale(s, s);
        c.translate(-centre.x, -centre.y);
        if !lay.any_changed {
            c.set_alpha(0.35);
        }
        c.stroke(&sketch::sketch_box(b, 9.0, 5, 0.9, 2), &pen(1.3), &Paint::Solid(pal.ink));
        let base = b.mid_y() - sketch::hand_line_height(16.0) / 2.0 + sketch::HAND_ASCENT * 16.0;
        c.draw_text("Reset all", &Font::hand(16.0), pt(b.x + 14.0, base), pal.ink);
        c.restore();
    }

    fn event(&mut self, e: ViewEvent) -> Response {
        match e {
            ViewEvent::Down(p) => {
                self.down = self.hit_test(p);
                self.press_to(self.down);
            }
            ViewEvent::Drag(p) => {
                // Dragging off a button lets go of it, like SwiftUI's.
                let inside = self.down.is_some() && self.hit_test(p) == self.down;
                self.press_to(if inside { self.down } else { None });
            }
            ViewEvent::Up(p) => {
                let down = self.down.take();
                self.press_to(None);
                if let Some(h) = down {
                    if self.hit_test(p) == Some(h) {
                        self.fire(h);
                    }
                }
            }
            ViewEvent::Hover(_) => return Response::default(),
        }
        self.done()
    }
}

/// A switch drawn in pen, centred on the origin: an outlined pill that gets coloured in with marker when on,
/// and a little record for a knob that rolls across. `hatch` (0...1) is how much is coloured in, `knob` how far it has rolled.
fn draw_toggle(c: &mut dyn Canvas, pal: &Palette, on: bool, seed: u64, hatch: f64, knob: f64) {
    let (w, h) = (TOGGLE_W, TOGGLE_H);
    let frame = Rect::new(-w / 2.0, -h / 2.0, w, h);
    let k = h - 8.0;
    let travel = w - k - 8.0;

    if hatch > 0.001 {
        c.save();
        c.clip(&Path::rounded_rect(frame.inset(2.5, 2.5), (h - 5.0) / 2.0, false), FillRule::NonZero);
        let pts = sketch::hatch(frame.inset(2.5, 2.5), 4.2, seed);
        c.stroke(&sketch::trimmed(&pts, hatch), &StrokeStyle::round(2.1), &Paint::Solid(pal.marker));
        c.restore();
    }

    // Redrawn whenever it flips, like crossing out and drawing it again.
    let outline = sketch::sketch_box(frame, h / 2.0, seed.wrapping_add(on as u64), 0.8, 2);
    c.stroke(&outline, &StrokeStyle::round(1.4), &Paint::Solid(pal.ink.opacity(if on { 1.0 } else { 0.7 })));

    // The record, rolling as it goes.
    c.save();
    c.translate(frame.x + 4.0 + knob * travel + k / 2.0, 0.0);
    c.rotate(knob * travel / (k / 2.0));
    let r = k / 2.0;
    c.fill(&Path::circle(pt(0.0, 0.0), r), FillRule::NonZero, &Paint::Solid(pal.ink));
    c.stroke(&Path::circle(pt(0.0, 0.0), r - 3.5), &StrokeStyle::new(0.7), &Paint::Solid(pal.paper.opacity(0.18)));
    let label: Color = if on { pal.marker } else { pal.paper.opacity(0.85) };
    c.fill(&Path::circle(pt(0.0, 0.0), r - 6.2), FillRule::NonZero, &Paint::Solid(label));
    // A mark on the label, so you can see it roll.
    c.fill(&Path::rounded_rect(Rect::new(-0.6, -2.6 - 1.5, 1.2, 3.0), 0.6, false), FillRule::NonZero, &Paint::Solid(pal.ink.opacity(0.8)));
    c.fill(&Path::circle(pt(0.0, 0.0), 0.8), FillRule::NonZero, &Paint::Solid(pal.ink));
    c.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_core::{MemoryPreferences, PlatformKind};
    use std::collections::HashMap;

    fn view(env: &[(&str, &str)]) -> SettingsView {
        let env: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let flags = FeatureFlags::with(Rc::new(MemoryPreferences::new()), PlatformKind::MacOS, FeatureFlag::ALL.to_vec(), &env);
        SettingsView::new(Rc::new(flags))
    }

    fn row(v: &SettingsView, f: FeatureFlag) -> RowLayout {
        v.layout().rows.into_iter().find(|r| r.flag == f).unwrap()
    }

    fn click(v: &mut SettingsView, p: overlay_core::Point) {
        v.event(ViewEvent::Down(p));
        v.event(ViewEvent::Up(p));
    }

    #[test]
    fn page_size_matches_swiftui() {
        // Three sections (2 + 4 + 1 rows) plus the title bar: SwiftUI's window came out 340 x 656. The error
        // records and built-in record art flags added a row each since, each one row (46) taller.
        assert_eq!(view(&[]).size(), Size::new(340.0, 656.0 + 2.0 * 46.0));
    }

    #[test]
    fn toggle_flips_the_flag() {
        let mut v = view(&[]);
        let r = row(&v, FeatureFlag::SCRIBBLE);
        assert!(v.flags.is_on(FeatureFlag::SCRIBBLE));
        click(&mut v, r.toggle.center());
        assert!(!v.flags.is_on(FeatureFlag::SCRIBBLE));
        assert!(v.animating(), "the hatching should be fading out");
    }

    #[test]
    fn title_flips_it_too() {
        let mut v = view(&[]);
        let r = row(&v, FeatureFlag::SCROLL_TO_WIND);
        click(&mut v, pt(r.text.x + 5.0, r.rect.mid_y()));
        assert!(!v.flags.is_on(FeatureFlag::SCROLL_TO_WIND));
    }

    #[test]
    fn release_elsewhere_cancels() {
        let mut v = view(&[]);
        let r = row(&v, FeatureFlag::SCRIBBLE);
        v.event(ViewEvent::Down(r.toggle.center()));
        v.event(ViewEvent::Drag(pt(5.0, 5.0)));
        v.event(ViewEvent::Up(pt(5.0, 5.0)));
        assert!(v.flags.is_on(FeatureFlag::SCRIBBLE));
    }

    #[test]
    fn reset_glyph_only_when_changed() {
        let mut v = view(&[]);
        let r = row(&v, FeatureFlag::PICTURE_DISC);
        assert_eq!(v.hit_test(r.reset.center()), Some(Hit::Text(v.layout().rows.iter().position(|x| x.flag == r.flag).unwrap())));
        click(&mut v, r.toggle.center());
        assert!(v.flags.is_changed(FeatureFlag::PICTURE_DISC));
        let r = row(&v, FeatureFlag::PICTURE_DISC);
        assert!(matches!(v.hit_test(r.reset.center()), Some(Hit::Reset(_))));
        click(&mut v, r.reset.center());
        assert!(!v.flags.is_changed(FeatureFlag::PICTURE_DISC) && !v.flags.is_on(FeatureFlag::PICTURE_DISC));
        // The title lost no room it didn't have: the toggle still sits where it was.
        assert_eq!(row(&v, FeatureFlag::PICTURE_DISC).toggle, r.toggle);
    }

    #[test]
    fn reset_all_needs_a_change() {
        let mut v = view(&[]);
        let b = v.layout().reset_all_frame;
        assert_eq!(v.hit_test(b.center()), None);
        v.flags.set(FeatureFlag::SCRIBBLE, false);
        v.flags.set(FeatureFlag::VINYL, false);
        assert_eq!(v.hit_test(b.center()), Some(Hit::ResetAll));
        click(&mut v, b.center());
        assert!(!v.flags.any_changed());
        assert!(v.flags.is_on(FeatureFlag::SCRIBBLE) && v.flags.is_on(FeatureFlag::VINYL));
    }

    #[test]
    fn locked_and_elsewhere_rows_do_nothing() {
        let mut v = view(&[("MO_FLAG_scribble", "1")]);
        let r = row(&v, FeatureFlag::SCRIBBLE);
        assert_eq!(v.hit_test(r.toggle.center()), None);
        assert_eq!(v.tooltip_at(r.toggle.center()).unwrap(), "Set by MO_FLAG_scribble for this run");
        let e = row(&v, FeatureFlag::HYPRLAND_RULES);
        assert!(!e.enabled);
        assert_eq!(v.hit_test(e.toggle.center()), None);
        click(&mut v, e.toggle.center());
        assert!(!v.flags.is_on(FeatureFlag::HYPRLAND_RULES));
        assert_eq!(v.tooltip_at(e.rect.center()).unwrap(), "Only on Linux");
    }

    #[test]
    fn press_animates_then_settles() {
        let mut v = view(&[]);
        let r = row(&v, FeatureFlag::SCRIBBLE);
        v.event(ViewEvent::Down(r.toggle.center()));
        v.step(0.1);
        assert!(v.press_scale(v.down.unwrap()) < 1.0);
        v.event(ViewEvent::Up(pt(0.0, 0.0)));
        for _ in 0..120 {
            v.step(1.0 / 60.0);
        }
        assert!(!v.animating());
    }
}
