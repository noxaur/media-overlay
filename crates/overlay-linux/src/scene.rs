//! The overlay as GTK shows it. `SceneWidget` shows one render node: normally a single texture, the frame
//! overlay-gpu finished (see `gpu`).
//!
//! `GskCompositor` is the CPU fallback (no Vulkan, or `MO_RENDERER=cpu`): each scene layer is drawn once
//! into a texture by overlay-raster and kept, and GTK's renderer places it with a real 4×4 transform every
//! frame. A frame that changes nothing isn't handed to the compositor either way.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use overlay_core::geom::pt;
use overlay_draw::{Canvas, Color, Compositor, FillRule, LayerSpec, Paint, Path, PathEl, Transform3D};
use overlay_raster::RasterCanvas;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SceneWidget {
        pub node: RefCell<Option<gsk::RenderNode>>,
        pub size: Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SceneWidget {
        const NAME: &'static str = "MediaOverlayScene";
        type Type = super::SceneWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SceneWidget {}

    impl WidgetImpl for SceneWidget {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (w, h) = self.size.get();
            let v = if orientation == gtk4::Orientation::Horizontal { w } else { h };
            (v, v, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            if let Some(node) = self.node.borrow().as_ref() {
                snapshot.append_node(node);
            }
        }
    }
}

glib::wrapper! {
    /// A widget that shows one render node: the scene as the compositor last built it.
    pub struct SceneWidget(ObjectSubclass<imp::SceneWidget>) @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl SceneWidget {
    pub fn new(width: i32, height: i32) -> SceneWidget {
        let w: SceneWidget = glib::Object::new();
        w.imp().size.set((width, height));
        w.set_size_request(width, height);
        w
    }

    pub fn show_node(&self, node: gsk::RenderNode) {
        *self.imp().node.borrow_mut() = Some(node);
        self.queue_draw();
    }

    /// Shows a finished picture drawn at `scale` pixels per point, from the widget's top left.
    pub fn show_texture(&self, texture: &gdk::Texture, scale: f64) {
        let snap = gtk4::Snapshot::new();
        let (w, h) = (texture.width() as f64 / scale, texture.height() as f64 / scale);
        snap.append_texture(texture, &graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
        if let Some(node) = snap.to_node() {
            self.show_node(node);
        }
    }
}

/// What was last made of one layer: its pixels, as a texture the renderer keeps on the GPU.
struct Cached {
    texture: gdk::Texture,
    /// The caller's content key, when it gave one.
    key: Option<u64>,
    /// Size and scale the pixels were drawn for.
    drawn_for: (f64, f64, f64),
    /// Hash of the pixels, to reuse the texture when a layer without a key is drawn the same again.
    pixels: u64,
}

/// The layers' textures, kept from frame to frame.
#[derive(Default)]
pub struct LayerCache {
    layers: HashMap<&'static str, Cached>,
    last_print: u64,
    stats: Stats,
}

impl LayerCache {
    pub fn new() -> LayerCache {
        LayerCache::default()
    }
}

/// With `MO_FRAME_STATS` set: how many frames were built and how long layer drawing took, every two seconds.
#[derive(Default)]
struct Stats {
    since: Option<std::time::Instant>,
    frames: u32,
    changed: u32,
    drawn: HashMap<&'static str, (u32, f64)>,
}

fn stats_on() -> bool {
    thread_local!(static ON: bool = std::env::var_os("MO_FRAME_STATS").is_some());
    ON.with(|on| *on)
}

/// Builds one frame as a render node, reusing the cache.
pub struct GskCompositor<'a> {
    cache: &'a mut LayerCache,
    snapshot: gtk4::Snapshot,
    scale: f64,
    /// Everything that decides how the frame looks, to tell whether it changed.
    print: u64,
}

fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0100_0000_01B3).rotate_left(5)
}

fn hash_f64s(mut h: u64, values: impl IntoIterator<Item = f64>) -> u64 {
    for v in values {
        h = mix(h, v.to_bits());
    }
    h
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    // FNV over 8-byte words: fast enough for a layer, and an equal drawing hashes equal.
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    let (words, rest) = bytes.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes(*w)).wrapping_mul(0x0100_0000_01B3);
        h ^= h >> 29;
    }
    for b in rest {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01B3);
    }
    h
}

impl<'a> GskCompositor<'a> {
    pub fn new(cache: &'a mut LayerCache, scale: f64) -> GskCompositor<'a> {
        GskCompositor { cache, snapshot: gtk4::Snapshot::new(), scale: scale.max(1.0), print: 0xCBF2_9CE4_8422_2325 }
    }

    /// The frame, and whether it differs from the last one.
    pub fn finish(self) -> Option<gsk::RenderNode> {
        let GskCompositor { cache, snapshot, print, .. } = self;
        let changed = print != cache.last_print;
        cache.last_print = print;
        if stats_on() {
            let s = &mut cache.stats;
            let start = *s.since.get_or_insert_with(std::time::Instant::now);
            s.frames += 1;
            s.changed += u32::from(changed);
            if start.elapsed().as_secs_f64() >= 2.0 {
                let span = start.elapsed().as_secs_f64();
                let mut line = format!("frames {:.0}/s, shown {:.0}/s", f64::from(s.frames) / span, f64::from(s.changed) / span);
                for (id, (n, ms)) in s.drawn.iter() {
                    line += &format!("  {id}: {:.0}/s {:.2} ms", f64::from(*n) / span, ms / f64::from(*n));
                }
                eprintln!("scene {line}");
                *s = Stats { since: Some(std::time::Instant::now()), ..Stats::default() };
            }
        }
        if changed {
            snapshot.to_node()
        } else {
            None
        }
    }
}

fn matrix(t: &Transform3D) -> graphene::Matrix {
    let m = &t.m;
    // graphene, like CATransform3D, multiplies row vectors: the translation sits in the fourth row.
    let mut v = [0f32; 16];
    for (i, row) in m.iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            v[i * 4 + j] = *x as f32;
        }
    }
    graphene::Matrix::from_float(v)
}

fn texture_of(canvas: RasterCanvas, want_hash: bool) -> (gdk::Texture, u32, u32, u64) {
    let (w, h) = (canvas.pixel_width(), canvas.pixel_height());
    let pixels = canvas.into_image().pixels;
    let bytes = std::sync::Arc::try_unwrap(pixels).unwrap_or_else(|shared| shared.as_ref().clone());
    let hash = if want_hash { hash_bytes(&bytes) } else { 0 };
    // overlay-raster's pixels are premultiplied RGBA.
    let texture =
        gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &glib::Bytes::from_owned(bytes), w as usize * 4);
    (texture.upcast(), w, h, hash)
}

impl Compositor for GskCompositor<'_> {
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let b = spec.bounds;
        if spec.opacity <= 0.001 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        let scale = self.scale;
        let drawn_for = (b.width, b.height, scale);
        let cached = self.cache.layers.get(spec.id);
        let reuse = spec.content_key.is_some() && cached.is_some_and(|c| c.key == spec.content_key && c.drawn_for == drawn_for);
        let (mut changed, mut w_px, mut h_px) = (false, 0u32, 0u32);
        if !reuse {
            let t0 = std::time::Instant::now();
            let mut c = RasterCanvas::new(b.width.ceil().max(1.0), b.height.ceil().max(1.0), scale);
            c.translate(-b.x, -b.y);
            draw(&mut c);
            let (texture, w, h, pixels) = texture_of(c, spec.content_key.is_none());
            (w_px, h_px) = (w, h);
            // The same drawing again (a layer with no key, or a key that moved for nothing): keep the old texture.
            match self.cache.layers.get_mut(spec.id) {
                Some(old) if spec.content_key.is_none() && old.pixels == pixels && old.drawn_for == drawn_for => old.key = None,
                _ => {
                    self.cache.layers.insert(spec.id, Cached { texture, key: spec.content_key, drawn_for, pixels });
                    changed = true;
                }
            }
            if stats_on() {
                let e = self.cache.stats.drawn.entry(spec.id).or_insert((0, 0.0));
                e.0 += 1;
                e.1 += t0.elapsed().as_secs_f64() * 1000.0;
            }
        }
        let cached = &self.cache.layers[spec.id];
        if w_px == 0 {
            w_px = cached.texture.width() as u32;
            h_px = cached.texture.height() as u32;
        }
        // The layer's own pixels, shown 1:1 from its corner, then moved by its transform.
        let rect = graphene::Rect::new(b.x as f32, b.y as f32, (f64::from(w_px) / scale) as f32, (f64::from(h_px) / scale) as f32);
        let mut h = mix(self.print, u64::from(changed) << 1);
        h = hash_f64s(h, [b.x, b.y, b.width, b.height, spec.opacity]);
        h = hash_f64s(h, spec.transform.m.iter().flatten().copied());
        h = mix(h, cached.pixels);
        h = mix(h, cached.key.unwrap_or(0));
        self.print = h;

        let snap = &self.snapshot;
        snap.save();
        snap.transform(Some(&gsk::Transform::new().matrix(&matrix(&spec.transform))));
        let faded = spec.opacity < 0.999;
        if faded {
            snap.push_opacity(spec.opacity);
        }
        snap.append_texture(&cached.texture, &rect);
        if faded {
            snap.pop();
        }
        snap.restore();
    }

    /// Outlines that moved are drawn again; ones that didn't keep their picture.
    fn shapes(&mut self, spec: &LayerSpec, shapes: &[(Path, Color)]) {
        // Only as big as the outlines are: a ring's box is much smaller than the room its loudest loop could take.
        let (mut lo, mut hi) = (pt(f64::MAX, f64::MAX), pt(f64::MIN, f64::MIN));
        for (path, _) in shapes {
            for el in &path.els {
                let ps: &[overlay_core::geom::Point] = match el {
                    PathEl::MoveTo(p) | PathEl::LineTo(p) => std::slice::from_ref(p),
                    PathEl::QuadTo(a, b) => &[*a, *b],
                    PathEl::CubicTo(a, b, c) => &[*a, *b, *c],
                    PathEl::Close => &[],
                };
                for p in ps {
                    (lo, hi) = (pt(lo.x.min(p.x), lo.y.min(p.y)), pt(hi.x.max(p.x), hi.y.max(p.y)));
                }
            }
        }
        let mut bounds = spec.bounds;
        if lo.x <= hi.x {
            let (x0, y0) = ((lo.x - 2.0).floor().max(bounds.min_x()), (lo.y - 2.0).floor().max(bounds.min_y()));
            let (x1, y1) = ((hi.x + 2.0).ceil().min(bounds.max_x()), (hi.y + 2.0).ceil().min(bounds.max_y()));
            if x1 > x0 && y1 > y0 {
                bounds = overlay_core::geom::Rect::new(x0, y0, x1 - x0, y1 - y0);
            }
        }
        let spec = LayerSpec { bounds, content_key: Some(GskCompositor::shapes_key(shapes)), ..spec.clone() };
        self.layer(&spec, &mut |c| {
            for (path, color) in shapes {
                c.fill(path, FillRule::NonZero, &Paint::Solid(*color));
            }
        });
    }
}

impl GskCompositor<'_> {
    /// A key for outlines and their colours: equal shapes are equal pictures.
    fn shapes_key(shapes: &[(Path, Color)]) -> u64 {
        let mut h = 0x9E37_79B9_7F4A_7C15u64;
        for (path, color) in shapes {
            h = hash_f64s(h, [color.r, color.g, color.b, color.a]);
            for el in &path.els {
                let (tag, pts): (u64, [Option<overlay_core::geom::Point>; 3]) = match *el {
                    PathEl::MoveTo(p) => (1, [Some(p), None, None]),
                    PathEl::LineTo(p) => (2, [Some(p), None, None]),
                    PathEl::QuadTo(c, p) => (3, [Some(c), Some(p), None]),
                    PathEl::CubicTo(a, b, p) => (4, [Some(a), Some(b), Some(p)]),
                    PathEl::Close => (5, [None, None, None]),
                };
                h = mix(h, tag);
                h = hash_f64s(h, pts.into_iter().flatten().flat_map(|p| [p.x, p.y]));
            }
        }
        h
    }
}
