//! Coverage that repeats from frame to frame is computed once.
//!
//! Most of a scene is the same shapes in the same places every frame (the grooves, the record's shadow,
//! the clip to the disc); only their colours move. So coverage (before colour) is kept, keyed by everything
//! that decides it: the path, the transform, the fill rule or pen, and the clip rectangle. A shape is only
//! kept the second time it is seen, so one-off shapes never push useful ones out, and the oldest entries go
//! once the cache passes its byte budget.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use overlay_draw::{Affine, FillRule, Path, PathEl, StrokeStyle};

use crate::raster::IRect;

/// A run of pixels in one row at one coverage.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub y: i32,
    pub x0: i32,
    pub x1: i32,
    pub cov: f32,
}

/// Coverage for every pixel of `rect`, row by row.
pub struct Dense {
    pub rect: IRect,
    pub a: Vec<f32>,
    /// Unique per mask, so a clip inside a cached clip can be keyed by it.
    pub id: u64,
    /// Where in each row there is anything, so painting skips the empty rest.
    pub runs: Runs,
}

impl Dense {
    pub fn new(rect: IRect, a: Vec<f32>) -> Dense {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let w = rect.width().max(0) as usize;
        let runs = Runs::of(w, rect.height().max(0) as usize, |i| a[i] > 0.0);
        Dense { rect, a, id: NEXT.fetch_add(1, Ordering::Relaxed), runs }
    }
}

/// The stretches of each row that hold anything, as offsets from the row's start. A blurred ring or a
/// picture with transparent margins is mostly nothing; painting it only visits these.
#[derive(Clone, Default)]
pub struct Runs {
    /// Row `y`'s stretches are `segs[start[y]..start[y + 1]]`.
    start: Vec<u32>,
    segs: Vec<(u32, u32)>,
}

impl Runs {
    /// Gaps shorter than this are bridged: a few empty pixels cost less than another stretch.
    const BRIDGE: usize = 16;

    pub fn of(w: usize, h: usize, full: impl Fn(usize) -> bool) -> Runs {
        let mut r = Runs { start: Vec::with_capacity(h + 1), segs: Vec::new() };
        for y in 0..h {
            r.start.push(r.segs.len() as u32);
            let row = y * w;
            let mut x = 0;
            while x < w {
                if !full(row + x) {
                    x += 1;
                    continue;
                }
                let x0 = x;
                let mut end = x + 1;
                let mut gap = 0;
                x += 1;
                while x < w && gap < Self::BRIDGE {
                    if full(row + x) {
                        end = x + 1;
                        gap = 0;
                    } else {
                        gap += 1;
                    }
                    x += 1;
                }
                r.segs.push((x0 as u32, end as u32));
                x = end;
            }
        }
        r.start.push(r.segs.len() as u32);
        r
    }

    /// Row `y`'s stretches, as `[x0, x1)` offsets.
    #[inline]
    pub fn row(&self, y: usize) -> &[(u32, u32)] {
        &self.segs[self.start[y] as usize..self.start[y + 1] as usize]
    }

    fn bytes(&self) -> usize {
        self.start.len() * 4 + self.segs.len() * 8
    }
}

#[derive(Clone)]
pub enum Entry {
    Spans(Rc<Vec<Span>>),
    Dense(Rc<Dense>),
    /// A finished picture (premultiplied RGBA), for `Canvas::cached`.
    Picture(Rc<crate::canvas::Surface>),
}

impl Entry {
    fn bytes(&self) -> usize {
        match self {
            Entry::Spans(s) => s.len() * std::mem::size_of::<Span>() + 64,
            Entry::Dense(d) => d.a.len() * 4 + d.runs.bytes() + 64,
            Entry::Picture(p) => p.px.len() + p.runs.as_ref().map_or(0, |r| r.bytes()) + 64,
        }
    }
}

pub enum Lookup {
    Hit(Entry),
    /// Seen before: worth keeping this time.
    Keep,
    /// First sight: just draw it.
    Pass,
}

const BUDGET: usize = 24 << 20;
const SEEN: usize = 8192;

#[derive(Default)]
struct Cache {
    map: HashMap<u64, Entry>,
    order: VecDeque<u64>,
    bytes: usize,
    seen: HashSet<u64>,
    seen_order: VecDeque<u64>,
    hits: u64,
    keeps: u64,
    passes: u64,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Hits, second sightings (kept), first sightings, and bytes held: for tuning.
pub fn stats() -> (u64, u64, u64, usize) {
    CACHE.with(|c| {
        let c = c.borrow();
        (c.hits, c.keeps, c.passes, c.bytes)
    })
}

pub fn lookup(key: u64) -> Lookup {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(e) = c.map.get(&key) {
            let e = e.clone();
            c.hits += 1;
            return Lookup::Hit(e);
        }
        if c.seen.contains(&key) {
            c.keeps += 1;
            return Lookup::Keep;
        }
        c.passes += 1;
        c.seen.insert(key);
        c.seen_order.push_back(key);
        while c.seen_order.len() > SEEN {
            let old = c.seen_order.pop_front().unwrap();
            c.seen.remove(&old);
        }
        Lookup::Pass
    })
}

pub fn store(key: u64, e: Entry) {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let b = e.bytes();
        if b > BUDGET / 4 {
            return;
        }
        if let Some(old) = c.map.insert(key, e) {
            c.bytes -= old.bytes();
        } else {
            c.order.push_back(key);
        }
        c.bytes += b;
        while c.bytes > BUDGET {
            let Some(k) = c.order.pop_front() else { break };
            if let Some(old) = c.map.remove(&k) {
                c.bytes -= old.bytes();
            }
        }
    })
}

/// A fast 64-bit hash over the numbers that decide a shape's coverage.
pub struct Key(u64);

impl Key {
    pub fn new(tag: u64) -> Key {
        let mut k = Key(0x9E37_79B9_7F4A_7C15);
        k.u(tag);
        k
    }
    #[inline]
    pub fn u(&mut self, v: u64) -> &mut Self {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517C_C1B7_2722_0A95);
        self
    }
    #[inline]
    pub fn f(&mut self, v: f64) -> &mut Self {
        self.u(v.to_bits())
    }
    pub fn path(&mut self, p: &Path) -> &mut Self {
        self.u(p.els.len() as u64);
        for e in &p.els {
            match *e {
                PathEl::MoveTo(a) => self.u(1).f(a.x).f(a.y),
                PathEl::LineTo(a) => self.u(2).f(a.x).f(a.y),
                PathEl::QuadTo(a, b) => self.u(3).f(a.x).f(a.y).f(b.x).f(b.y),
                PathEl::CubicTo(a, b, c) => self.u(4).f(a.x).f(a.y).f(b.x).f(b.y).f(c.x).f(c.y),
                PathEl::Close => self.u(5),
            };
        }
        self
    }
    pub fn affine(&mut self, t: &Affine) -> &mut Self {
        self.f(t.a).f(t.b).f(t.c).f(t.d).f(t.tx).f(t.ty)
    }
    pub fn rect(&mut self, r: &IRect) -> &mut Self {
        self.u(((r.x0 as u32 as u64) << 32) | r.y0 as u32 as u64).u(((r.x1 as u32 as u64) << 32) | r.y1 as u32 as u64)
    }
    pub fn rule(&mut self, r: FillRule) -> &mut Self {
        self.u(r as u64 + 11)
    }
    pub fn pen(&mut self, s: &StrokeStyle) -> &mut Self {
        self.f(s.width).u(s.cap as u64).u(s.join as u64 + 7);
        if let Some((d, phase)) = &s.dash {
            self.f(*phase);
            for v in d {
                self.f(*v);
            }
        }
        self
    }
    pub fn finish(&self) -> u64 {
        self.0
    }
}
