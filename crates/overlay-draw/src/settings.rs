//! The hand-drawn settings page: feature flags as pencil toggles on sketchbook paper.
//!
//! The page is laid out in `layout()` (shared by drawing and hit testing); animations (the marker colouring a
//! toggle in, the knob rolling, the reset glyph popping in, button presses) live in the view and advance in
//! `draw`. Redraw while `animating()`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use overlay_core::geom::{pt, Rect, Size};
use overlay_core::{FeatureFlag, FeatureFlags};

use crate::canvas::{fill, fit_text, stroke, Canvas, Font};
use crate::compose::{Response, View, ViewEvent};
use crate::paint::{Color, FillRule, Paint, Path, StrokeStyle};
use crate::sketch::{self, lap, Palette, Presses, Spr, Tween};

pub const WIDTH: f64 = 340.0;
/// Space the window's title bar takes above the page (the traffic lights float over it).
const TITLE_BAR: f64 = 28.0;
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
    ScaleDown,
    ScaleReset,
    ScaleUp,
    ResetAll,
}

#[derive(Clone)]
struct RowLayout {
    flag: FeatureFlag,
    seed: u64,
    on: bool,
    changed: bool,
    rect: Rect,
    text: Rect,
    reset: Rect,
    toggle: Rect,
}

struct SectionLayout {
    title: &'static str,
    title_top: f64,
    frame: Rect,
    seed: u64,
}

struct Layout {
    heading_top: f64,
    underline: Rect,
    sections: Vec<SectionLayout>,
    rows: Vec<RowLayout>,
    scale_row: Rect,
    scale_controls: [(Hit, Rect); 3],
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
    press: Presses<Hit>,
    down: Option<Hit>,
    last: Option<Instant>,
    /// Width of "Reset all" in the hand font, measured at the first draw (a guess until then).
    reset_text_w: Cell<f64>,
    /// The layout for what the flags and `reset_text_w` were when it was made (see `flag_state`).
    cached: RefCell<Option<(u64, Rc<Layout>)>>,
}

impl SettingsView {
    pub fn new(flags: Rc<FeatureFlags>) -> SettingsView {
        let mut v = SettingsView {
            flags,
            rows: HashMap::new(),
            press: Presses::default(),
            down: None,
            last: None,
            reset_text_w: Cell::new(68.0),
            cached: RefCell::new(None),
        };
        // Start at rest, showing the flags as they are.
        v.sync();
        v
    }

    /// Whether something is still moving, so the host keeps redrawing.
    pub fn animating(&self) -> bool {
        self.rows.values().any(|r| !r.hatch.settled() || !r.reset.settled() || !r.knob.settled())
            || !self.press.settled()
    }

    /// Advances every animation by `dt` seconds (`draw` does this with the wall clock).
    pub fn step(&mut self, dt: f64) {
        for r in self.rows.values_mut() {
            r.hatch.step(dt);
            r.reset.step(dt);
            r.knob.step(dt);
        }
        self.press.step(dt);
    }

    /// What a press at `p` would land on.
    pub fn hit_test(&self, p: overlay_core::Point) -> Option<Hit> {
        let lay = self.layout();
        for (hit, rect) in lay.scale_controls {
            if rect.contains(p) {
                return Some(hit);
            }
        }
        for (i, r) in lay.rows.iter().enumerate() {
            if r.toggle.contains(p) {
                return Some(Hit::Toggle(i));
            }
            if r.changed && r.reset.contains(p) {
                return Some(Hit::Reset(i));
            }
            if r.text.contains(p) {
                return Some(Hit::Text(i));
            }
        }
        (lay.any_changed && lay.reset_all_frame.contains(p)).then_some(Hit::ResetAll)
    }

    // MARK: layout

    /// Everything the layout depends on, folded to a number: each flag's state and the width of "Reset all".
    fn flag_state(&self) -> u64 {
        let bits = FeatureFlag::ALL.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, f| {
            let (on, changed, locked) = (self.flags.is_on(*f), self.flags.is_changed(*f), self.flags.is_locked(*f));
            (h ^ ((on as u64) << 2 | (changed as u64) << 1 | locked as u64)).wrapping_mul(0x0100_0000_01B3)
        });
        bits ^ (self.flags.scale_percent() as u64) ^ self.reset_text_w.get().to_bits().rotate_left(17)
    }

    /// The page's layout, kept until a flag or the text width changes (it is asked for several times a frame).
    fn layout(&self) -> Rc<Layout> {
        let state = self.flag_state();
        let mut cached = self.cached.borrow_mut();
        match &*cached {
            Some((s, lay)) if *s == state => lay.clone(),
            _ => {
                let lay = Rc::new(self.build_layout());
                *cached = Some((state, lay.clone()));
                lay
            }
        }
    }

    fn build_layout(&self) -> Layout {
        let flags = &self.flags;
        let available: Vec<_> = flags.settings().collect();
        let (record, desktop): (Vec<_>, Vec<_>) = available.iter().copied()
            .filter(|&f| flags.visible(f))
            .partition(FeatureFlag::is_platform_agnostic);
        let lists = [("Record", record, 11u64), ("Desktop", desktop, 23)];

        let heading_top = TITLE_BAR + PAD_TOP;
        let heading_h = sketch::hand_line_height(26.0);
        let underline = Rect::new(PAD_X, heading_top + heading_h + 2.0, 86.0, 4.0);
        let mut y = underline.max_y() + 20.0;

        let box_w = WIDTH - 2.0 * PAD_X;
        let scale_row = Rect::new(PAD_X + 14.0, y, box_w - 28.0, ROW_H);
        let right = scale_row.max_x();
        let scale_controls = [
            (Hit::ScaleDown, Rect::new(right - 144.0, y, 40.0, ROW_H)),
            (Hit::ScaleReset, Rect::new(right - 104.0, y, 64.0, ROW_H)),
            (Hit::ScaleUp, Rect::new(right - 40.0, y, 40.0, ROW_H)),
        ];
        y += ROW_H + 8.0;
        let mut sections = Vec::new();
        let mut rows = Vec::new();
        for (title, list, seed) in lists {
            if list.is_empty() {
                continue;
            }
            let title_top = y;
            y += sketch::hand_line_height(15.0) + 6.0;
            let frame = Rect::new(PAD_X, y, box_w, 8.0 + ROW_H * list.len() as f64);
            for (i, f) in list.iter().enumerate() {
                let rect = Rect::new(frame.x + 14.0, frame.y + 4.0 + ROW_H * i as f64, box_w - 28.0, ROW_H);
                let toggle = Rect::new(rect.max_x() - (TOGGLE_W + 4.0), rect.y + 1.0, TOGGLE_W + 4.0, 44.0);
                let reset = Rect::new(toggle.x - 6.0 - 32.0, rect.y + 1.0, 32.0, 44.0);
                let changed = flags.is_changed(*f);
                let text_end = if changed { reset.x } else { toggle.x } - 6.0;
                rows.push(RowLayout {
                    flag: *f,
                    seed: seed.wrapping_add((i as u64).wrapping_mul(13)),
                    on: flags.is_on(*f),
                    changed,
                    rect,
                    text: Rect::new(rect.x, rect.y, text_end - rect.x, ROW_H),
                    reset,
                    toggle,
                });
            }
            y += frame.height + 18.0;
            sections.push(SectionLayout { title, title_top, frame, seed });
        }

        // The hosts size the window once. Leave room for rows a parent switch can reveal.
        let hidden = available.len() - rows.len();
        y += ROW_H * hidden as f64;
        let bw = self.reset_text_w.get() + 28.0;
        let reset_all_frame = Rect::new(WIDTH - PAD_X - bw, y, bw, 44.0);
        let reset_all = Rect::new(reset_all_frame.x, y + 6.0, bw, 32.0);
        y += 44.0 + PAD_BOTTOM;

        Layout {
            heading_top,
            underline,
            sections,
            scale_row,
            scale_controls,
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
        self.press.press(hit.filter(|h| !matches!(h, Hit::Text(_))));
    }

    fn press_scale(&self, h: Hit) -> f64 {
        1.0 - 0.08 * self.press.get(&h)
    }

    fn fire(&mut self, hit: Hit) {
        let lay = self.layout();
        match hit {
            Hit::Text(i) | Hit::Toggle(i) => self.flags.toggle(lay.rows[i].flag),
            Hit::Reset(i) => self.flags.reset(lay.rows[i].flag),
            Hit::ScaleDown => self.flags.set_scale_percent(self.flags.scale_percent() - FeatureFlags::SCALE_STEP),
            Hit::ScaleUp => self.flags.set_scale_percent(self.flags.scale_percent() + FeatureFlags::SCALE_STEP),
            Hit::ScaleReset => self.flags.set_scale_percent(100),
            Hit::ResetAll => self.flags.reset_all(),
        }
        self.sync();
    }

}

impl View for SettingsView {
    /// The page's real size: what the content adds up to, the title bar included; the window fits itself to it.
    fn size(&self) -> Size {
        self.layout().size
    }

    fn draw(&mut self, c: &mut dyn Canvas, dark: bool) {
        self.sync();
        let dt = lap(&mut self.last);
        self.step(dt);

        let pal = Palette::of(dark);
        // Measure "Reset all" once, so its box fits the word.
        let w = c.measure_text("Reset all", &Font::hand(16.0)).width;
        if w > 0.0 && (w - self.reset_text_w.get()).abs() > 0.01 {
            self.reset_text_w.set(w);
        }
        let lay = self.layout();

        fill(c, &Path::rect(Rect::new(0.0, 0.0, lay.size.width, lay.size.height)), pal.paper);

        // Heading.
        let base = sketch::hand_baseline(lay.heading_top, 26.0);
        c.draw_text("Settings", &Font::hand(26.0), pt(PAD_X, base), pal.ink);
        fill(c, &sketch::underline(lay.underline, 3), pal.marker);

        let pen = |w: f64| StrokeStyle::round(w);

        let percent = self.flags.scale_percent();
        let font = Font::hand(18.0);
        let baseline = sketch::hand_baseline(lay.scale_row.mid_y() - sketch::hand_line_height(18.0) / 2.0, 18.0);
        c.draw_text("Overlay scale", &font, pt(lay.scale_row.x, baseline), pal.ink);
        for (hit, rect) in lay.scale_controls {
            let s = self.press_scale(hit);
            c.save();
            c.translate(rect.mid_x(), rect.mid_y());
            c.scale(s, s);
            if hit == Hit::ScaleReset {
                let text = format!("{percent}%");
                let width = c.measure_text(&text, &font).width;
                c.draw_text(&text, &font, pt(-width / 2.0, baseline - rect.mid_y()), pal.ink);
            } else {
                let plus = hit == Hit::ScaleUp;
                if percent == (if plus { FeatureFlags::MAX_SCALE } else { FeatureFlags::MIN_SCALE }) {
                    c.set_alpha(0.35);
                }
                let outline = sketch::sketch_box(Rect::new(-15.0, -15.0, 30.0, 30.0), 9.0, 47, 0.8, 1);
                c.stroke(&outline, &pen(1.3), &Paint::Solid(pal.ink));
                let mut glyph = Path::new();
                glyph.move_to(pt(-6.0, 0.0)).line_to(pt(6.0, 0.0));
                if plus {
                    glyph.move_to(pt(0.0, -6.0)).line_to(pt(0.0, 6.0));
                }
                c.stroke(&glyph, &pen(2.0), &Paint::Solid(pal.ink));
            }
            c.restore();
        }

        for s in &lay.sections {
            c.draw_text(s.title, &Font::hand(15.0), pt(PAD_X + 4.0, sketch::hand_baseline(s.title_top, 15.0)), pal.faint);
            let outline = sketch::sketch_box(s.frame, 14.0, s.seed, 1.3, 1);
            c.stroke(&outline, &pen(1.2), &Paint::Solid(pal.ink.opacity(0.45)));
        }

        for (i, r) in lay.rows.iter().enumerate() {
            let cy = r.rect.mid_y();

            // Title: tail-truncated to what the controls leave.
            let font = Font::hand(18.0);
            let (text, f) = fit_text(c, r.flag.title_on(self.flags.platform), &font, r.text.width, 1.0);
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
        Response::redraw()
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
    fill(c, &Path::circle(pt(0.0, 0.0), r), pal.ink);
    stroke(c, &Path::circle(pt(0.0, 0.0), r - 3.5), 0.7, pal.paper.opacity(0.18));
    let label: Color = if on { pal.marker } else { pal.paper.opacity(0.85) };
    fill(c, &Path::circle(pt(0.0, 0.0), r - 6.2), label);
    // A mark on the label, so you can see it roll.
    fill(c, &Path::rounded_rect(Rect::new(-0.6, -2.6 - 1.5, 1.2, 3.0), 0.6, false), pal.ink.opacity(0.8));
    fill(c, &Path::circle(pt(0.0, 0.0), 0.8), pal.ink);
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
        v.layout().rows.iter().find(|r| r.flag == f).unwrap().clone()
    }

    fn click(v: &mut SettingsView, p: overlay_core::Point) {
        v.event(ViewEvent::Down(p));
        v.event(ViewEvent::Up(p));
    }

    #[test]
    fn child_options_follow_their_parent_without_resizing_the_window() {
        let v = view(&[]);
        let size = v.size();
        for (parent, child) in [(FeatureFlag::VINYL, FeatureFlag::PICTURE_DISC), (FeatureFlag::MENUBAR_CARD, FeatureFlag::LIQUID_GLASS)] {
            v.flags.set(parent, false);
            assert!(!v.layout().rows.iter().any(|r| r.flag == child));
            assert_eq!(v.size(), size);
            v.flags.set(parent, true);
            assert!(v.layout().rows.iter().any(|r| r.flag == child));
        }
    }

    #[test]
    fn scale_buttons_and_resets_share_the_saved_value() {
        let mut v = view(&[]);
        let [(_, minus), (_, reset), (_, plus)] = v.layout().scale_controls;
        click(&mut v, plus.center());
        assert_eq!(v.flags.scale_percent(), 105);
        assert!(v.layout().any_changed);
        click(&mut v, reset.center());
        assert_eq!(v.flags.scale_percent(), 100);
        click(&mut v, minus.center());
        assert_eq!(v.flags.scale_percent(), 95);
        let all = v.layout().reset_all.center();
        click(&mut v, all);
        assert_eq!(v.flags.scale_percent(), 100);
        assert!(!v.layout().any_changed);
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
        assert!(!v.flags.is_changed(FeatureFlag::PICTURE_DISC) && v.flags.is_on(FeatureFlag::PICTURE_DISC));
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
    fn only_editable_settings_appear() {
        let v = view(&[("MO_FLAG_scribble", "1")]);
        assert!(v.layout().rows.iter().all(|r| !matches!(r.flag, FeatureFlag::SCRIBBLE | FeatureFlag::HYPRLAND_RULES)));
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
