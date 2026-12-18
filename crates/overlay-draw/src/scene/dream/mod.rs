//! Dream pressings: the record art kept from `docs/error-textures`, each run through a shader of its own
//! (letterpress relief, liquid glass, a tape delay of the label...). One per error state and one for
//! playing, in 21 styles.
//!
//! The art is generated SVG with web fonts, which only a browser draws faithfully, so each record comes
//! as a raster made ahead of time (`assets/records`, by `raster.mjs`) and the style's shader lights,
//! warps and animates it. The shaders live in `overlay-gpu/shaders/dream/`; `styles.rs` and those are
//! generated together from `docs/error-textures/dream.js`, so edit that and run `build.mjs`.

use std::rc::Rc;

use overlay_core::geom::{pt, Point};

use crate::canvas::{Canvas, Image};
use crate::scene::{mix, Lru};
use crate::paint::{CustomPaint, DreamMaterial, FillRule, Material, Paint, Path, SpanShader};

mod styles;
pub use styles::{STATES, STYLES};

/// A kept style: its shader, what it is called, and how it moves.
#[derive(Debug)]
pub struct DreamStyle {
    pub id: &'static str,
    /// The style's name in the gallery ("Big number") and what its shader makes of it ("Deep cut").
    pub name: &'static str,
    pub dream: &'static str,
    /// The transition the shader runs when the record changes state.
    pub transition: u32,
    /// How fast it turns on its own, radians a second, negative clockwise (0 for those meant to be read).
    pub spin: f32,
    /// The state that shows it off best.
    pub state: &'static str,
}

/// A state a record can show, and its colour.
#[derive(Debug)]
pub struct DreamState {
    pub id: &'static str,
    pub code: &'static str,
    pub title: &'static str,
    pub accent: [f32; 3],
}

pub fn style(id: &str) -> Option<&'static DreamStyle> {
    STYLES.iter().find(|s| s.id == id)
}

pub fn state(id: &str) -> Option<&'static DreamState> {
    STATES.iter().find(|s| s.id == id)
}

/// Two 512² records cover both sides of a transition. Promote the current
/// record on hits so an incoming state never evicts the one still fading out.
pub fn record(style_id: &str, state_id: &str) -> Option<Image> {
    static CACHE: Lru<(&str, &str), Image> = Lru::new(2);
    let key = (style(style_id)?.id, state(state_id)?.id);
    if let Some(img) = CACHE.get(&key) {
        return Some(img);
    }
    let img = Image::decode(styles::raster(key.0, key.1)?)?;
    CACHE.put(key, img.clone());
    Some(img)
}

/// Two records side by side, the way the shader reads a transition from one to the other. Kept for the
/// pair last asked for, so a transition builds it once.
static ATLAS: Lru<(&str, &str, &str), Image> = Lru::new(1);

/// The disc may be hidden for the last frame of a transition, or the
/// next visible frame may show music without drawing any pressing.
pub(super) fn begin_frame(record: overlay_core::trouble::RecordState, time: f64) {
    if record.now.is_none() || record.before.is_none() || record.progress(time) >= 1.0 {
        ATLAS.clear();
    }
}

fn pair(a: &Image, b: &Image) -> Image {
    let (w, h) = (a.width.max(b.width), a.height.max(b.height));
    let mut px = vec![0u8; (w * 2 * h * 4) as usize];
    for (img, x0) in [(a, 0), (b, w)] {
        for y in 0..img.height.min(h) {
            let src = &img.pixels[(y * img.width * 4) as usize..((y + 1) * img.width * 4) as usize];
            let at = ((y * w * 2 + x0) * 4) as usize;
            px[at..at + src.len()].copy_from_slice(src);
        }
    }
    Image::from_premultiplied(w * 2, h, px)
}

/// One record as a style's shader draws it.
#[derive(Clone, Debug)]
pub struct Pressing {
    pub style: &'static DreamStyle,
    pub state: &'static DreamState,
    /// The state it is changing from, and how far the change has got (0...1).
    pub from: Option<&'static DreamState>,
    pub mix: f64,
    /// Seconds, for the shader's own motion.
    pub time: f64,
    /// How far the record has turned and how fast, radians clockwise on screen.
    pub spin: f64,
    pub spin_velocity: f64,
    /// The disc's tilt (radians about y, about x) and the light's direction across it (screen x, y).
    pub tilt: (f64, f64),
    pub light_dir: (f64, f64),
    /// How much the pointer is over the record (0...1), and where, in disc units with y up.
    pub hover: f64,
    pub pointer: (f64, f64),
}

impl Pressing {
    /// A style in its best state, still, lit from the top left.
    pub fn new(style: &'static DreamStyle) -> Pressing {
        Pressing {
            style,
            state: state(style.state).unwrap_or(&STATES[0]),
            from: None,
            mix: 0.0,
            time: 0.0,
            spin: 0.0,
            spin_velocity: -style.spin as f64,
            tilt: (0.0, 0.0),
            light_dir: (-0.66, -0.75),
            hover: 0.0,
            pointer: (0.0, 0.0),
        }
    }
}

fn pressing_image(p: &Pressing) -> Option<(Image, bool)> {
    // Look up the finished atlas first. A second pressing in the same
    // scene can displace a source record while the transition is running.
    if let Some(from) = p.from.filter(|f| f.id != p.state.id && p.mix < 1.0) {
        let key = (p.style.id, from.id, p.state.id);
        if let Some(img) = ATLAS.get(&key) {
            return Some((img, true));
        }
        if let Some(a) = record(p.style.id, from.id) {
            let b = record(p.style.id, p.state.id)?;
            let img = pair(&a, &b);
            ATLAS.put(key, img.clone());
            return Some((img, true));
        }
    }
    Some((record(p.style.id, p.state.id)?, false))
}

/// Draws `p` as a disc of `radius` around `center`. Nothing is drawn when its record is missing.
pub fn draw_pressing(c: &mut dyn Canvas, p: &Pressing, center: Point, radius: f64) {
    let Some(index) = STYLES.iter().position(|s| s.id == p.style.id) else { return };
    let Some((image, atlas)) = pressing_image(p) else { return };
    let f = |v: f64| v as f32;
    let material = DreamMaterial {
        style: index,
        record: image,
        atlas,
        center: [f(center.x), f(center.y)],
        radius: f(radius),
        time: f(p.time),
        mix: if atlas { f(p.mix.max(0.0)) } else { 0.0 },
        transition: p.style.transition,
        spin: f(p.spin),
        spin_velocity: f(p.spin_velocity),
        tilt: [f(p.tilt.0), f(p.tilt.1)],
        light_dir: [f(p.light_dir.0), f(p.light_dir.1)],
        accent: p.state.accent,
        hover: f(p.hover),
        pointer: [f(p.pointer.0), f(p.pointer.1)],
        seed: seed(p.style.id),
    };
    let shader = Dream { material };
    c.fill(&Path::circle(center, radius), FillRule::NonZero, &Paint::Custom(CustomPaint(Rc::new(shader))));
}

fn seed(id: &str) -> f32 {
    let h = id.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    h as f32 / u32::MAX as f32
}

/// The pressing as a paint. A renderer that can run its shader (overlay-gpu) does; anything else gets the
/// record itself, turned, so it is never blank.
struct Dream {
    material: DreamMaterial,
}

impl SpanShader for Dream {
    fn shade(&self, start: Point, step: (f64, f64), out: &mut [[f32; 4]]) {
        let m = &self.material;
        let img = &m.record;
        let w = if m.atlas { img.width / 2 } else { img.width };
        let x0 = if m.atlas && m.mix >= 0.5 { w } else { 0 };
        let (s, c) = (m.spin as f64).sin_cos();
        for (i, o) in out.iter_mut().enumerate() {
            let p = pt(start.x + step.0 * i as f64, start.y + step.1 * i as f64);
            let (dx, dy) = ((p.x - m.center[0] as f64) / m.radius as f64, (p.y - m.center[1] as f64) / m.radius as f64);
            if dx * dx + dy * dy > 1.0 {
                *o = [0.0; 4];
                continue;
            }
            // Undo the turn, then disc units to the raster (radius 1 is 196 of its 400).
            let (u, v) = (c * dx + s * dy, -s * dx + c * dy);
            let px = (((0.5 + u * 0.49) * w as f64) as u32).min(w - 1) + x0;
            let py = (((0.5 + v * 0.49) * img.height as f64) as u32).min(img.height - 1);
            let at = ((py * img.width + px) * 4) as usize;
            *o = [0, 1, 2, 3].map(|k| img.pixels[at + k] as f32 / 255.0);
        }
    }

    fn key(&self) -> Option<u64> {
        let m = &self.material;
        let floats = [m.center[0], m.center[1], m.radius, m.time, m.mix, m.spin, m.spin_velocity, m.tilt[0], m.tilt[1]]
            .into_iter()
            .chain([m.light_dir[0], m.light_dir[1], m.hover, m.pointer[0], m.pointer[1]]);
        Some(floats.fold(mix(m.record.id, m.style as u64), |h, v| mix(h, v.to_bits() as u64)))
    }

    fn material(&self) -> Option<Material> {
        Some(Material::Dream(self.material.clone()))
    }
}

/// The style a showing of an error state is pressed in: a random one, drawn afresh each time the state
/// starts showing (`since` names the showing) and different on every launch, but steady while it shows.
/// MO_DREAM=<style> presses everything in one style instead.
pub fn style_for(state: &str, since: f64) -> &'static DreamStyle {
    use std::sync::OnceLock;
    static ONE: OnceLock<Option<&'static DreamStyle>> = OnceLock::new();
    static LAUNCH: OnceLock<u64> = OnceLock::new();
    if let Some(s) = ONE.get_or_init(|| std::env::var("MO_DREAM").ok().and_then(|id| style(&id))) {
        return s;
    }
    let launch = *LAUNCH.get_or_init(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9E37_79B9)
    });
    let mut h = launch ^ since.to_bits().rotate_left(17);
    for b in state.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
    }
    // SplitMix64's finaliser, so neighbouring showings land far apart.
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    &STYLES[(h % STYLES.len() as u64) as usize]
}

/// One error record to draw, and how opaque.
pub struct Shown {
    pub pressing: Pressing,
    pub alpha: f64,
}

/// What the record shows for the model's error state (`Model::record`): nothing while the music shows;
/// one pressing, or while it changes, two (a transition in one style is the shader's own; between styles
/// or to and from the music, they cross-fade). `opaque` says the music's record can't be seen at all.
pub fn shown(m: &overlay_core::Model) -> (Vec<Shown>, bool) {
    let rs = m.record;
    let p = rs.progress(m.t);
    // Standing still, the record mustn't follow the drift either, or it would be drawn again every frame.
    let still = m.record_still();
    let light = m.light.direction;
    let angle = (-light.y).atan2(light.x);
    let pressing = |id: &str, since: f64| -> Option<Pressing> {
        let st = state(id)?;
        let style = style_for(id, since);
        // The record keeps the music's turn and adds its style's own slow spin.
        let rate = -style.spin as f64;
        Some(Pressing {
            style,
            state: st,
            from: None,
            mix: 0.0,
            time: m.record_clock,
            spin: m.disc_angle + rate * m.record_clock,
            spin_velocity: rate,
            tilt: if still { (0.0, 0.0) } else { (m.tilt_y.x.to_radians(), m.tilt_x.x.to_radians()) },
            light_dir: (angle.cos(), angle.sin()),
            hover: if still { 0.0 } else { m.hover_amount.x },
            pointer: (0.0, 0.0),
        })
    };
    let now = rs.now.and_then(|id| pressing(id, rs.since));
    let before = if p < 1.0 { rs.before.and_then(|id| pressing(id, rs.before_since)) } else { None };
    match (before, now) {
        (Some(b), Some(n)) if std::ptr::eq(b.style, n.style) => {
            (vec![Shown { pressing: Pressing { from: Some(b.state), mix: p, ..n }, alpha: 1.0 }], true)
        }
        (Some(b), Some(n)) => (vec![Shown { pressing: b, alpha: 1.0 }, Shown { pressing: n, alpha: p }], true),
        (None, Some(n)) => {
            let from_music = rs.before.is_none() && p < 1.0;
            (vec![Shown { pressing: n, alpha: if from_music { p } else { 1.0 } }], !from_music)
        }
        (Some(b), None) => (vec![Shown { pressing: b, alpha: 1.0 - p }], false),
        (None, None) => (Vec::new(), false),
    }
}

/// How much of the music's record the error records hide, 0...1: what lies on top of the record (its
/// paper label's shading) fades by as much, so it never snaps off at the end of a change.
pub fn cover(m: &overlay_core::Model) -> f64 {
    let (shown, opaque) = shown(m);
    if opaque {
        1.0
    } else {
        shown.iter().map(|s| s.alpha).fold(0.0, f64::max)
    }
}

/// Draws what `shown` gave, as a disc of `radius` around `center`.
pub fn draw_shown(c: &mut dyn Canvas, shown: &[Shown], center: Point, radius: f64) {
    for s in shown {
        if s.alpha <= 0.001 {
            continue;
        }
        c.save();
        c.set_alpha(if s.alpha < 0.999 { s.alpha } else { 1.0 });
        draw_pressing(c, &s.pressing, center, radius);
        c.restore();
    }
}

#[test]
fn transitions_reuse_both_records_and_release_old_pixels() {
    use std::sync::Arc;

    let mut history: Vec<std::sync::Weak<_>> = Vec::new();
    for style in STYLES.iter().take(3).cycle().take(6) {
        let mut p = Pressing { state: &STATES[1], from: Some(&STATES[0]), ..Pressing::new(style) };
        let (atlas, paired) = pressing_image(&p).unwrap();
        assert!(paired);
        let a = record(style.id, STATES[0].id).unwrap();
        let b = record(style.id, STATES[1].id).unwrap();
        assert_ne!(a.id, b.id);
        for frame in 0..30 {
            p.mix = frame as f64 / 30.0;
            assert_eq!(pressing_image(&p).unwrap().0.id, atlas.id);
        }
        assert!(history.iter().all(|old| old.upgrade().is_none()));
        history.extend([Arc::downgrade(&a.pixels), Arc::downgrade(&b.pixels)]);
        let pixels = Arc::downgrade(&atlas.pixels);
        drop(atlas);
        p.mix = 1.0;
        let (current, paired) = pressing_image(&p).unwrap();
        assert!(!paired);
        assert_eq!(current.id, b.id);
        begin_frame(overlay_core::trouble::RecordState::MUSIC, 1.0);
        assert!(pixels.upgrade().is_none());
    }
    let transition = Pressing { state: &STATES[1], from: Some(&STATES[0]), ..Pressing::new(&STYLES[0]) };
    let steady = Pressing::new(&STYLES[1]);
    let atlas = pressing_image(&transition).unwrap().0;
    let other = pressing_image(&steady).unwrap().0;
    for _ in 0..30 {
        assert_eq!(pressing_image(&transition).unwrap().0.id, atlas.id);
        assert_eq!(pressing_image(&steady).unwrap().0.id, other.id);
    }
    let pixels = Arc::downgrade(&atlas.pixels);
    drop(atlas);
    // Compact before the transition finishes, then return straight to music.
    begin_frame(overlay_core::trouble::RecordState::MUSIC, 2.0);
    assert!(pixels.upgrade().is_none());
    assert!(record("missing", "playing").is_none());
}
