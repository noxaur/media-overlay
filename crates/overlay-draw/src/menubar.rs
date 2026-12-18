//! The record in the menu bar (or tray), and the dropdown card it opens into.

use std::f64::consts::PI;
use std::time::Instant;

use overlay_core::geom::{pt, Point, Rect, Size};
use overlay_core::metrics::{DISC_DIAMETER, MENUBAR_DISC, PANEL_DISC_INSET, PANEL_MARGIN, PANEL_WIDTH};
use overlay_core::{clock, smoothstep, Model};

use crate::canvas::{fill, fit_text, Canvas, Font};
use crate::compose::{Response, ViewEvent};
use crate::paint::{BlendMode, Color, FillRule, Paint, Path, StrokeStyle};
use crate::scene::cover::draw_cover;
use crate::sketch::{self, lap, Presses, Tween};
use overlay_core::tuning::{ENERGY, SPACING, WEIGHT, WOBBLE};

/// The status item's view, `metrics::MENUBAR_ITEM_WIDTH` × 22 points.
pub const ICON_SIZE: Size = Size::new(28.0, 22.0);

// MARK: icon

/// Inputs that change the icon between host redraws. The host owns appearance and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconState {
    opacity: f64,
    angle: f64,
    artwork: u64,
    bass: f64,
    weight: f64,
    // Only the sound ring follows the clock.
    ring: Option<(f64, f64, f64)>,
}

impl IconState {
    pub fn visible(m: &Model) -> Option<Self> {
        if m.menubar_icon_opacity <= 0.001 {
            return None;
        }
        let level = ENERGY.get() * m.analyzer.level as f64;
        Some(Self {
            opacity: m.menubar_icon_opacity,
            angle: m.disc_angle,
            artwork: crate::scene::cover::art_id(&m.info),
            bass: ENERGY.get() * m.analyzer.bass as f64,
            weight: WEIGHT.get(),
            ring: (level > 0.02).then(|| (m.t, level, WOBBLE.get())),
        })
    }
}

/// The record shrunk into the menu bar: the cover keeps spinning, and a pencil ring breathes with the music.
/// Draws into `size` (normally `ICON_SIZE`), with `model.menubar_icon_opacity` applied.
pub fn draw_icon(c: &mut dyn Canvas, m: &Model, size: Size, dark: bool) {
    let opacity = m.menubar_icon_opacity;
    if opacity <= 0.001 {
        return;
    }
    let d = MENUBAR_DISC;
    let ink = if dark { Color::WHITE } else { Color::BLACK };
    let level = ENERGY.get() * m.analyzer.level as f64;
    let bass = ENERGY.get() * m.analyzer.bass as f64;
    let centre = pt(size.width / 2.0, size.height / 2.0);

    let grouped = opacity < 0.999;
    if grouped {
        c.begin_layer(opacity, BlendMode::Normal);
    }

    // A loose loop around the record, only while there is sound.
    let loop_alpha = smoothstep(0.02, 0.12, level);
    if loop_alpha > 0.0 {
        let (rx, ry) = ((d + 3.0 + 3.0 * level) / 2.0, (d + 2.0 + 3.0 * level) / 2.0);
        // `Circle().trim(from: 0.04, to: 0.97)`: clockwise from three o'clock.
        let n = 96;
        let wobble = WOBBLE.get();
        let pts: Vec<Point> = (0..=n)
            .map(|i| {
                let a = 2.0 * PI * (0.04 + 0.93 * i as f64 / n as f64);
                let offset = wobble * 0.35 * (a * 5.0 + m.t).sin();
                pt((rx + offset) * a.cos(), (ry + offset) * a.sin())
            })
            .collect();
        c.save();
        c.translate(centre.x, centre.y);
        // Leave room for the full rotating stroke, including the round end caps.
        let width = 0.7 + 0.9 * level;
        let reach = rx.max(ry) + 0.35 * wobble + width * WEIGHT.get() / 2.0;
        let scale = (size.width.min(size.height) / (2.0 * reach)).min(1.0);
        c.scale(scale, scale);
        c.rotate(-m.t * 0.9);
        c.set_alpha(loop_alpha);
        sketch::stroke(c, &Path::polyline(&pts), width, ink.opacity(0.85));
        c.restore();
    }

    // The record: a ring cut out of the cover, so the hole shows through.
    let r = d / 2.0;
    c.save();
    c.translate(centre.x, centre.y);
    c.scale(1.0 + 0.05 * bass, 1.0 + 0.05 * bass);
    c.clip(&Path::ring(pt(0.0, 0.0), r, 0.24), FillRule::EvenOdd);
    c.save();
    c.rotate(m.disc_angle);
    draw_cover(c, &m.info, Rect::new(-r, -r, d, d), true);
    c.restore();
    sketch::stroke(c, &Path::circle(pt(0.0, 0.0), r - 0.25), 0.5, ink.opacity(0.3));
    c.restore();

    if grouped {
        c.end_layer();
    }
}

// MARK: panel

/// Model inputs for the card. Pointer events and the card's own animations
/// can also request a draw while these are unchanged.
#[derive(Debug, PartialEq)]
pub struct PanelState {
    title: String,
    artist: String,
    player: Option<String>,
    has_track: bool,
    playing: bool,
    position: f64,
    duration: f64,
    weight: f64,
    wobble: f64,
    spacing: f64,
}

impl PanelState {
    pub fn new(m: &Model) -> Self {
        Self {
            title: m.info.title.clone(),
            artist: m.info.artist.clone(),
            player: m.deck.media.app_name(),
            has_track: m.deck.media.has_track(),
            playing: m.deck.is_playing(),
            position: m.deck.position(),
            duration: m.deck.duration(),
            weight: WEIGHT.get(),
            wobble: WOBBLE.get(),
            spacing: SPACING.get(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Btn {
    /// The "…" that opens the record's context menu.
    More,
    Back,
    Play,
    Next,
    /// Brings the player forward.
    Open,
    Seek,
}

const PAD: f64 = PANEL_MARGIN;
const TITLE_H: f64 = 36.0;
const SEEK_H: f64 = 14.0;
/// One line of the 10 pt time labels.
const LABEL_H: f64 = 12.0;

/// Where everything sits in the card, from `Metrics`: record, title, seek bar, transport.
struct Geometry {
    title: Rect,
    seek: Rect,
    labels_top: f64,
    more: Rect,
    back: Rect,
    play: Rect,
    next: Rect,
    open: Rect,
}

fn geometry() -> Geometry {
    let title_top = PANEL_DISC_INSET + DISC_DIAMETER + PAD;
    let seek_top = title_top + TITLE_H + 12.0;
    let row = seek_top + SEEK_H + 4.0 + LABEL_H + 4.0;
    let inner = PANEL_WIDTH - 2.0 * PAD;
    let mid = PANEL_WIDTH / 2.0;
    Geometry {
        title: Rect::new(PAD, title_top, inner, TITLE_H),
        seek: Rect::new(PAD, seek_top, inner, SEEK_H),
        labels_top: seek_top + SEEK_H + 4.0,
        more: Rect::new(PAD, row, 32.0, 44.0),
        back: Rect::new(mid - 72.0, row, 48.0, 44.0),
        play: Rect::new(mid - 24.0, row, 48.0, 44.0),
        next: Rect::new(mid + 24.0, row, 48.0, 44.0),
        open: Rect::new(PANEL_WIDTH - PAD - 32.0, row, 32.0, 44.0),
    }
}

/// The dropdown under the menu bar icon (`metrics::PANEL_WIDTH` × `PANEL_HEIGHT`). The record floats in its own
/// window over the top of this card, so the card leaves room for it and then lists the track, a seek bar and the transport.
pub struct MenubarPanel {
    press: Presses<Btn>,
    /// The control the pointer went down on.
    down: Option<Btn>,
    /// Where the seek bar is being dragged to, in seconds.
    scrub: Option<f64>,
    /// The seek bar thickens while scrubbing.
    active: Tween,
    last: Option<Instant>,
}

impl Default for MenubarPanel {
    fn default() -> Self {
        MenubarPanel { press: Presses::default(), down: None, scrub: None, active: Tween::new(0.0), last: None }
    }
}

impl MenubarPanel {
    pub fn new() -> MenubarPanel {
        MenubarPanel::default()
    }

    pub fn size(&self) -> Size {
        Size::new(overlay_core::metrics::PANEL_WIDTH, overlay_core::metrics::PANEL_HEIGHT)
    }

    /// Whether something is still moving (a press springing back, the seek bar settling), so the host keeps redrawing.
    /// While the track plays the host redraws for the clock anyway.
    pub fn animating(&self) -> bool {
        !self.active.settled() || !self.press.settled()
    }

    /// Advances the animations by `dt` seconds (`draw` does this with the wall clock).
    pub fn step(&mut self, dt: f64) {
        self.active.go(if self.scrub.is_some() { 1.0 } else { 0.0 }, 0.12);
        self.active.step(dt);
        self.press.step(dt);
    }

    /// The control under `p`; None when it is dead (no track, no player).
    pub fn hit_test(&self, p: Point, m: &Model) -> Option<Btn> {
        let g = geometry();
        let media = &m.deck.media;
        let has_track = media.has_track();
        if g.more.contains(p) {
            return Some(Btn::More);
        }
        if has_track {
            if g.back.contains(p) {
                return Some(Btn::Back);
            }
            if g.play.contains(p) {
                return Some(Btn::Play);
            }
            if g.next.contains(p) {
                return Some(Btn::Next);
            }
            if g.seek.contains(p) {
                return Some(Btn::Seek);
            }
        }
        if media.app_name().is_some() && g.open.contains(p) {
            return Some(Btn::Open);
        }
        None
    }

    fn rect_of(b: Btn) -> Rect {
        let g = geometry();
        match b {
            Btn::More => g.more,
            Btn::Back => g.back,
            Btn::Play => g.play,
            Btn::Next => g.next,
            Btn::Open => g.open,
            Btn::Seek => g.seek,
        }
    }

    fn press_to(&mut self, b: Option<Btn>) {
        self.press.press(b.filter(|b| *b != Btn::Seek));
    }

    fn scrub_to(&mut self, x: f64, m: &Model) {
        let duration = m.deck.duration();
        if duration <= 0.0 {
            return;
        }
        let g = geometry().seek;
        self.scrub = Some(((x - g.x) / g.width).clamp(0.0, 1.0) * duration);
    }

    /// Draws the card's content over the platform's glass or frosted background (the host draws that).
    pub fn draw(&mut self, c: &mut dyn Canvas, m: &Model, dark: bool) {
        let dt = lap(&mut self.last);
        self.step(dt);

        let base = if dark { Color::WHITE } else { Color::BLACK };
        // `.primary` and `.secondary` label colours.
        let primary = base.opacity(0.85);
        let secondary = base.opacity(if dark { 0.55 } else { 0.5 });
        let size = self.size();
        let frame = Rect::new(4.0, 4.0, size.width - 8.0, size.height - 8.0);
        sketch::stroke(c, &sketch::sketch_box(frame, 18.0, 62, 0.9, 1), 1.1, base.opacity(0.35));
        let g = geometry();
        let deck = &m.deck;
        let has_track = deck.media.has_track();

        // Title and artist, centred in their 36 pt band.
        let title = if has_track { m.info.title.as_str() } else { "Nothing playing" };
        let sub = if has_track {
            Some(if m.info.artist.is_empty() { deck.media.app_name() } else { Some(m.info.artist.clone()) }).flatten()
        } else {
            None
        };
        let tf = Font::system(14.0, 600);
        let sf = Font::system(12.0, 400);
        let tm = c.measure_text(title, &tf);
        let sm = sub.as_ref().map(|s| c.measure_text(s, &sf));
        let block = tm.ascent + tm.descent + sm.map_or(0.0, |s| 2.0 + s.ascent + s.descent);
        let mut y = g.title.y + (g.title.height - block) / 2.0;
        // Shrunk or cut to fit the band, then centred on its middle.
        let centered = |c: &mut dyn Canvas, s: &str, f: &Font, baseline: f64, color: Color| {
            let (text, font) = fit_text(c, s, f, g.title.width, 1.0);
            let w = c.measure_text(&text, &font).width;
            c.draw_text(&text, &font, pt(g.title.mid_x() - w / 2.0, baseline), color);
        };
        centered(c, title, &tf, y + tm.ascent, if has_track { primary } else { secondary });
        y += tm.ascent + tm.descent + 2.0;
        if let (Some(s), Some(sm)) = (&sub, sm) {
            centered(c, s, &sf, y + sm.ascent, secondary);
        }

        self.draw_seek(c, m, &g, primary, secondary, has_track);

        // Transport and corner buttons.
        let playing = deck.is_playing();
        let dead = if has_track { 1.0 } else { 0.35 };
        self.button(c, Btn::Back, dead, |c, at| symbol(c, Sym::Backward, at, 15.0, primary));
        self.button(c, Btn::Play, dead, |c, at| symbol(c, if playing { Sym::Pause } else { Sym::Play }, at, 22.0, primary));
        self.button(c, Btn::Next, dead, |c, at| symbol(c, Sym::Forward, at, 15.0, primary));
        self.button(c, Btn::More, 1.0, |c, at| symbol(c, Sym::Ellipsis, at, 13.0, secondary));
        if deck.media.app_name().is_some() {
            self.button(c, Btn::Open, 1.0, |c, at| symbol(c, Sym::OpenApp, at, 13.0, secondary));
        }
    }

    /// A button's label, pressed in the way SwiftUI's `Press` style does: half-faded, a little smaller, springing.
    fn button(&self, c: &mut dyn Canvas, b: Btn, enabled: f64, label: impl FnOnce(&mut dyn Canvas, Point)) {
        let r = Self::rect_of(b);
        let p = self.press.get(&b);
        let (s, alpha) = (1.0 - 0.12 * p, (1.0 - 0.5 * p) * enabled);
        c.save();
        c.translate(r.mid_x(), r.mid_y());
        c.scale(s, s);
        if alpha < 0.999 {
            c.begin_layer(alpha.max(0.0), BlendMode::Normal);
        }
        label(c, pt(0.0, 0.0));
        if alpha < 0.999 {
            c.end_layer();
        }
        c.restore();
    }

    fn draw_seek(&self, c: &mut dyn Canvas, m: &Model, g: &Geometry, primary: Color, secondary: Color, has_track: bool) {
        let duration = m.deck.duration();
        let position = self.scrub.unwrap_or_else(|| m.deck.position());
        let fraction = if duration > 0.0 { (position / duration).clamp(0.0, 1.0) } else { 0.0 };
        let a = self.active.value();

        if !has_track {
            c.begin_layer(0.4, BlendMode::Normal);
        }
        let h = 5.0 + 2.0 * a;
        let w = g.seek.width;
        let rail = Rect::new(g.seek.x, g.seek.mid_y() - h / 2.0, w, h);
        sketch::track(c, rail, (w * fraction).max(5.0), primary.opacity(0.35), primary.opacity(0.7 + 0.2 * a), 88);

        let f = Font::system(10.0, 500).mono_digits();
        let met = c.measure_text("0", &f);
        let base = g.labels_top + (LABEL_H - (met.ascent + met.descent)) / 2.0 + met.ascent;
        c.draw_text(&clock(position), &f, pt(g.seek.x, base), secondary);
        if duration > 0.0 {
            let left = format!("-{}", clock((duration - position).max(0.0)));
            let lw = c.measure_text(&left, &f).width;
            c.draw_text(&left, &f, pt(g.seek.max_x() - lw, base), secondary);
        }
        if !has_track {
            c.end_layer();
        }
    }

    /// Handles a pointer event; transport buttons act on `m.deck`. Asks for the record's context menu with
    /// `Response::context_menu_at` (the "…" button).
    pub fn event(&mut self, e: ViewEvent, m: &mut Model) -> Response {
        match e {
            ViewEvent::Down(p) => {
                self.down = self.hit_test(p, m);
                if self.down == Some(Btn::Seek) {
                    self.scrub_to(p.x, m);
                }
                self.press_to(self.down);
                Response::redraw()
            }
            ViewEvent::Drag(p) => {
                match self.down {
                    Some(Btn::Seek) => self.scrub_to(p.x, m),
                    // Dragging off a button lets go of it.
                    Some(b) => self.press_to(if Self::rect_of(b).contains(p) { Some(b) } else { None }),
                    None => {}
                }
                Response::redraw()
            }
            ViewEvent::Up(p) => {
                let down = self.down.take();
                self.press_to(None);
                let mut r = Response::redraw();
                match down {
                    Some(Btn::Seek) => {
                        if let Some(t) = self.scrub.take() {
                            m.deck.seek_to(t);
                        }
                    }
                    Some(b) if Self::rect_of(b).contains(p) => match b {
                        Btn::Back => m.deck.previous(),
                        Btn::Play => m.deck.toggle_play(),
                        Btn::Next => m.deck.next(),
                        Btn::Open => m.deck.media.show_app(),
                        Btn::More => {
                            let r0 = Self::rect_of(Btn::More);
                            r.context_menu_at = Some(pt(r0.min_x(), r0.max_y()));
                        }
                        Btn::Seek => {}
                    },
                    _ => {}
                }
                r
            }
            ViewEvent::Cancel => {
                self.down = None;
                self.scrub = None;
                self.press_to(None);
                Response::redraw()
            }
            ViewEvent::Hover(_) => Response::default(),
        }
    }
}

// MARK: SF Symbols, as paths

#[derive(Clone, Copy)]
enum Sym {
    Backward,
    Play,
    Pause,
    Forward,
    Ellipsis,
    OpenApp,
}

/// Fills a triangle with softly rounded corners: pulled in by `r`, then stroked `2r` wide with round joins.
fn rounded_triangle(c: &mut dyn Canvas, p: [Point; 3], r: f64, col: Color) {
    let side = |a: Point, b: Point| a.distance(b);
    let (la, lb, lc) = (side(p[1], p[2]), side(p[0], p[2]), side(p[0], p[1]));
    let per = la + lb + lc;
    let inc = pt((la * p[0].x + lb * p[1].x + lc * p[2].x) / per, (la * p[0].y + lb * p[1].y + lc * p[2].y) / per);
    let area = ((p[1].x - p[0].x) * (p[2].y - p[0].y) - (p[2].x - p[0].x) * (p[1].y - p[0].y)).abs() / 2.0;
    let rho = 2.0 * area / per;
    let k = ((rho - r) / rho).max(0.1);
    let q: Vec<Point> = p.iter().map(|v| pt(inc.x + (v.x - inc.x) * k, inc.y + (v.y - inc.y) * k)).collect();
    let mut path = Path::polyline(&q);
    path.close();
    let paint = Paint::Solid(col);
    c.fill(&path, FillRule::NonZero, &paint);
    c.stroke(&path, &StrokeStyle::round(2.0 * r), &paint);
}

/// Draws an SF Symbol look-alike for font size `s` (medium weight) centred on `at`, in `color`.
/// Drawn opaque in a group, then composited at the colour's alpha, so overlaps don't darken.
fn symbol(c: &mut dyn Canvas, sym: Sym, at: Point, s: f64, color: Color) {
    c.save();
    c.translate(at.x, at.y);
    c.begin_layer(color.a, BlendMode::Normal);
    let solid = Color { a: 1.0, ..color };
    let s = s * WEIGHT.get().powf(0.16);
    match sym {
        Sym::Play => {
            let (w, h) = (0.70 * s, 0.82 * s);
            let x0 = -w / 2.0 + 0.04 * s;
            rounded_triangle(c, [pt(x0, -h / 2.0), pt(x0, h / 2.0), pt(x0 + w, 0.0)], 0.09 * s, solid);
        }
        Sym::Pause => {
            let (w, h, gap) = (0.23 * s, 0.80 * s, 0.20 * s);
            for x in [-gap / 2.0 - w, gap / 2.0] {
                fill(c, &Path::rounded_rect(Rect::new(x, -h / 2.0, w, h), 0.07 * s, false), solid);
            }
        }
        Sym::Backward | Sym::Forward => {
            let (w, h) = (0.62 * s, 0.82 * s);
            let dir = if matches!(sym, Sym::Forward) { 1.0 } else { -1.0 };
            let r = 0.075 * s;
            for i in 0..2 {
                // Two triangles nose to tail, the second starting where the first ends.
                let tail = (i as f64 - 0.5) * (w - 0.02 * s) * dir;
                let tip = tail + w * dir;
                rounded_triangle(c, [pt(tail, -h / 2.0), pt(tail, h / 2.0), pt(tip, 0.0)], r, solid);
            }
        }
        Sym::Ellipsis => {
            let (r, gap) = (0.11 * s, 0.38 * s);
            for i in -1..=1 {
                fill(c, &Path::circle(pt(i as f64 * gap, 0.0), r), solid);
            }
        }
        Sym::OpenApp => {
            // A rounded square with its top right corner opened, and an arrow leaving through the gap.
            let h = 0.92 * s;
            let (x0, y0, x1, y1) = (-h / 2.0, -h / 2.0 + 0.04 * s, h / 2.0, h / 2.0 + 0.04 * s);
            let r = 0.24 * s;
            let mut p = Path::new();
            p.move_to(pt(x0 + h * 0.5, y0));
            p.line_to(pt(x0 + r, y0));
            p.add_arc(pt(x0 + r, y0 + r), r, -PI / 2.0, -PI);
            p.line_to(pt(x0, y1 - r));
            p.add_arc(pt(x0 + r, y1 - r), r, PI, PI / 2.0);
            p.line_to(pt(x1 - r, y1));
            p.add_arc(pt(x1 - r, y1 - r), r, PI / 2.0, 0.0);
            p.line_to(pt(x1, y0 + h * 0.5));
            let line = StrokeStyle::round(0.09 * s);
            c.stroke(&p, &line, &Paint::Solid(solid));
            let (ax, ay) = (x1 + 0.02 * s, y0 - 0.02 * s);
            let mut arrow = Path::new();
            arrow.move_to(pt(ax - 0.52 * s, ay + 0.52 * s));
            arrow.line_to(pt(ax, ay));
            arrow.move_to(pt(ax - 0.34 * s, ay));
            arrow.line_to(pt(ax, ay));
            arrow.line_to(pt(ax, ay + 0.34 * s));
            c.stroke(&arrow, &line, &Paint::Solid(solid));
        }
    }
    c.end_layer();
    c.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_core::{MediaController, SilentAudio, TrackInfo};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    struct Fake {
        title: &'static str,
        app: Option<&'static str>,
        duration: f64,
        log: RefCell<Vec<String>>,
        elapsed: Cell<f64>,
    }

    impl MediaController for Fake {
        fn info(&self) -> TrackInfo {
            TrackInfo::new(self.title, "Artist", None)
        }
        fn app_name(&self) -> Option<String> {
            self.app.map(str::to_string)
        }
        fn is_playing(&self) -> bool {
            true
        }
        fn duration(&self) -> f64 {
            self.duration
        }
        fn elapsed(&self) -> f64 {
            self.elapsed.get()
        }
        fn toggle(&self) {
            self.log.borrow_mut().push("toggle".into());
        }
        fn next(&self) {
            self.log.borrow_mut().push("next".into());
        }
        fn previous(&self) {
            self.log.borrow_mut().push("previous".into());
        }
        fn seek(&self, s: f64) {
            self.log.borrow_mut().push(format!("seek {s:.1}"));
        }
        fn show_app(&self) {
            self.log.borrow_mut().push("show".into());
        }
    }

    fn model(title: &'static str, app: Option<&'static str>) -> (Model, Rc<Fake>) {
        let f = Rc::new(Fake { title, app, duration: 200.0, log: RefCell::new(vec![]), elapsed: Cell::new(30.0) });
        (Model::new(f.clone(), Rc::new(SilentAudio)), f)
    }

    fn tap(p: &mut MenubarPanel, m: &mut Model, at: Point) -> Response {
        p.event(ViewEvent::Down(at), m);
        p.event(ViewEvent::Up(at), m)
    }

    #[test]
    fn icon_follows_motion_and_clears_when_hidden() {
        let (mut m, _) = model("Song", None);
        m.menubar_icon_opacity = 1.0;
        let still = IconState::visible(&m).unwrap();
        m.t += 1.0;
        assert_eq!(IconState::visible(&m), Some(still));
        m.disc_angle += 0.01;
        assert_ne!(IconState::visible(&m), Some(still));
        m.analyzer.level = 0.5;
        let ring = IconState::visible(&m);
        m.t += 0.01;
        assert_ne!(IconState::visible(&m), ring);
        m.menubar_icon_opacity = 0.0;
        assert_eq!(IconState::visible(&m), None);
    }

    #[test]
    fn panel_tracks_seeks_and_metadata_but_ignores_disc_motion() {
        let (mut m, player) = model("Song", None);
        let initial = PanelState::new(&m);
        m.disc_angle += 1.0;
        assert_eq!(PanelState::new(&m), initial);
        player.elapsed.set(30.01);
        let sought = PanelState::new(&m);
        assert_ne!(sought, initial);
        m.info.artist.push('!');
        assert_ne!(PanelState::new(&m), sought);
    }

    #[test]
    fn cancelled_scrub_does_not_seek_on_drag_end() {
        let (mut m, f) = model("Song", None);
        let mut panel = MenubarPanel::new();
        let at = geometry().seek.center();
        panel.event(ViewEvent::Down(at), &mut m);
        panel.event(ViewEvent::Cancel, &mut m);
        panel.event(ViewEvent::Up(at), &mut m);
        assert!(panel.scrub.is_none());
        assert!(f.log.borrow().is_empty());
    }

    #[test]
    fn transport_buttons_act_on_the_deck() {
        let (mut m, f) = model("Song", Some("Player"));
        let mut p = MenubarPanel::new();
        let g = geometry();
        tap(&mut p, &mut m, g.back.center());
        tap(&mut p, &mut m, g.play.center());
        tap(&mut p, &mut m, g.next.center());
        tap(&mut p, &mut m, g.open.center());
        assert_eq!(*f.log.borrow(), ["previous", "toggle", "next", "show"]);
    }

    #[test]
    fn buttons_sit_inside_the_card() {
        let g = geometry();
        let size = MenubarPanel::new().size();
        for r in [g.more, g.back, g.play, g.next, g.open, g.seek] {
            assert!(r.min_x() >= PAD - 1e-9 && r.max_x() <= size.width - PAD + 1e-9, "{r:?}");
            assert!(r.max_y() <= size.height + 6.0, "{r:?}");
        }
        // The play button is centred.
        assert!((g.play.mid_x() - size.width / 2.0).abs() < 1e-9);
    }

    #[test]
    fn release_off_the_button_does_nothing() {
        let (mut m, f) = model("Song", None);
        let mut p = MenubarPanel::new();
        let g = geometry();
        p.event(ViewEvent::Down(g.play.center()), &mut m);
        p.event(ViewEvent::Drag(pt(5.0, 5.0)), &mut m);
        p.event(ViewEvent::Up(pt(5.0, 5.0)), &mut m);
        assert!(f.log.borrow().is_empty());
    }

    #[test]
    fn more_asks_for_the_context_menu() {
        let (mut m, _) = model("Song", None);
        let mut p = MenubarPanel::new();
        let g = geometry();
        let r = tap(&mut p, &mut m, g.more.center());
        let at = r.context_menu_at.expect("menu");
        assert!(g.more.contains(pt(at.x, at.y - 1.0)));
        // It works with nothing playing, too.
        let (mut m, _) = model("Nothing playing", None);
        assert!(tap(&mut p, &mut m, g.more.center()).context_menu_at.is_some());
    }

    #[test]
    fn nothing_playing_disables_the_rest() {
        let (mut m, f) = model("Nothing playing", Some("Player"));
        let mut p = MenubarPanel::new();
        let g = geometry();
        for r in [g.back, g.play, g.next, g.seek] {
            assert_eq!(p.hit_test(r.center(), &m), None);
            tap(&mut p, &mut m, r.center());
        }
        assert!(f.log.borrow().is_empty());
    }

    #[test]
    fn open_button_needs_a_player() {
        let (m, _) = model("Song", None);
        let p = MenubarPanel::new();
        assert_eq!(p.hit_test(geometry().open.center(), &m), None);
    }

    #[test]
    fn scrubbing_seeks_on_release() {
        let (mut m, f) = model("Song", None);
        let mut p = MenubarPanel::new();
        let g = geometry().seek;
        p.event(ViewEvent::Down(pt(g.x + g.width * 0.25, g.mid_y())), &mut m);
        assert_eq!(p.scrub, Some(50.0));
        // Past either end clamps, and the pointer may leave the bar sideways while dragging.
        p.event(ViewEvent::Drag(pt(g.max_x() + 80.0, g.mid_y() + 60.0)), &mut m);
        assert_eq!(p.scrub, Some(200.0));
        p.event(ViewEvent::Drag(pt(g.x + g.width * 0.5, 0.0)), &mut m);
        assert!(f.log.borrow().is_empty(), "nothing is sent until the finger lifts");
        p.event(ViewEvent::Up(pt(g.x + g.width * 0.5, 0.0)), &mut m);
        assert_eq!(*f.log.borrow(), ["seek 100.0"]);
        assert_eq!(p.scrub, None);
    }

    #[test]
    fn press_springs_back() {
        let (mut m, _) = model("Song", None);
        let mut p = MenubarPanel::new();
        let g = geometry();
        p.event(ViewEvent::Down(g.next.center()), &mut m);
        p.step(0.1);
        assert!(p.press.get(&Btn::Next) > 0.3 && p.animating());
        p.event(ViewEvent::Up(g.next.center()), &mut m);
        for _ in 0..120 {
            p.step(1.0 / 60.0);
        }
        assert!(!p.animating());
    }
}
