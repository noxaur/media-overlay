//! What the renderer keeps on the GPU between frames: uploaded pictures, `Canvas::cached` pictures,
//! blurred shapes, and scratch targets for layers and blurs. Anything not used for a while is let go.

use std::collections::HashMap;
use std::rc::Rc;

use overlay_draw::Image;
use crate::irect::IRect;

use crate::device::Gpu;
use crate::frame::{Mark, Recording, Step};
use crate::mem::{Buffer, Kind, Texture};

/// Frames an unused picture is kept for. Pictures are keyed by how they look; one that wasn't asked for
/// in a few frames has usually been replaced by a new one (the deck tilting, a blur growing).
const KEEP_FRAMES: u64 = 8;
/// Uploaded images (cover art) stay longer: making them again means another upload.
const KEEP_IMAGES: u64 = 600;
/// Kept pictures and blurs may use this much memory; past it the least recently used go first.
const PICTURE_BUDGET: u64 = 96 << 20;
/// Uploaded pictures may use this much memory.
const IMAGE_BUDGET: u64 = 128 << 20;
/// Free targets kept for reuse, at most.
const POOL_BUDGET: u64 = 64 << 20;
/// Targets are made in steps of this many pixels, so similar sizes share them.
const STEP: u32 = 32;

struct Entry<T> {
    value: T,
    used: u64,
}

/// A drawing kept as a texture, and where its pixels sit relative to the transform it was drawn under.
#[derive(Clone)]
pub struct Picture {
    pub tex: Rc<Texture>,
    pub rect: IRect,
}

pub struct Resources {
    pub gpu: Rc<Gpu>,
    /// Whether Multiply and Copy have their dual-source pipelines.
    pub dual_source: bool,
    pub frame: u64,
    images: HashMap<u64, Entry<Rc<Texture>>>,
    pictures: HashMap<u64, Entry<Picture>>,
    blurs: HashMap<u64, Entry<Picture>>,
    /// Free RGBA16F targets, and the frame each was given back.
    pool: Vec<(Rc<Texture>, u64)>,
    /// Scratch targets handed out this frame (not to be handed out again until it ends).
    lent: Vec<Rc<Texture>>,
    /// Vinyl tables already in this frame's words, by table id.
    pub tables: HashMap<u64, u32>,
    /// Uploads recorded this frame and not yet run, so a snapshot drawn in its own submission can run them too.
    pending: HashMap<u64, (Rc<Buffer>, Rc<Texture>)>,
    /// Whether drawing goes to a snapshot's own submission just now.
    pub nested: bool,
    /// Entries made this frame, whose drawing is recorded but hasn't run: taken back if the recording is
    /// thrown away, and not handed to a snapshot (which runs before them).
    fresh: Vec<(Cache, u64)>,
    warned: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cache {
    Image,
    Picture,
    Blur,
}

impl Resources {
    pub fn new(gpu: &Rc<Gpu>, dual_source: bool) -> Resources {
        Resources {
            gpu: gpu.clone(),
            dual_source,
            frame: 0,
            images: HashMap::new(),
            pictures: HashMap::new(),
            blurs: HashMap::new(),
            pool: Vec::new(),
            lent: Vec::new(),
            tables: HashMap::new(),
            pending: HashMap::new(),
            nested: false,
            fresh: Vec::new(),
            warned: false,
        }
    }

    /// Call once the frame's commands have run: scratch comes back, and old entries go.
    pub fn end_frame(&mut self) {
        let f = self.frame;
        let lent = std::mem::take(&mut self.lent);
        for t in lent {
            self.give(t);
        }
        self.tables.clear();
        self.pending.clear();
        self.fresh.clear();
        self.images.retain(|_, e| f.saturating_sub(e.used) <= KEEP_IMAGES);
        // Uploaded pictures past their budget go too, least recently used first.
        let mut held: u64 = self.images.values().map(|e| e.value.width as u64 * e.value.height as u64 * 4).sum();
        while held > IMAGE_BUDGET {
            let Some((k, _)) = self.images.iter().map(|(k, e)| (*k, e.used)).min_by_key(|(_, u)| *u) else { break };
            if let Some(e) = self.images.remove(&k) {
                held -= e.value.width as u64 * e.value.height as u64 * 4;
            }
        }
        // Pictures not asked for lately, then the least recently used past the budget, go back to the pool.
        let mut freed = Vec::new();
        for map in [&mut self.pictures, &mut self.blurs] {
            map.retain(|_, e| {
                let keep = f.saturating_sub(e.used) <= KEEP_FRAMES;
                if !keep {
                    freed.push(e.value.tex.clone());
                }
                keep
            });
        }
        let bytes = |t: &Texture| t.width as u64 * t.height as u64 * 8;
        let mut total: u64 = self.pictures.values().chain(self.blurs.values()).map(|e| bytes(&e.value.tex)).sum();
        while total > PICTURE_BUDGET {
            let oldest = self.pictures.iter().map(|(k, e)| (e.used, *k, false)).chain(self.blurs.iter().map(|(k, e)| (e.used, *k, true))).min();
            let Some((_, k, blur)) = oldest else { break };
            let e = if blur { self.blurs.remove(&k) } else { self.pictures.remove(&k) };
            if let Some(e) = e {
                total -= bytes(&e.value.tex);
                freed.push(e.value.tex);
            }
        }
        for t in freed {
            self.give(t);
        }
        // Free targets not taken again for a second go, and the pool never holds more than its budget.
        self.pool.retain(|(_, at)| f.saturating_sub(*at) <= 60);
        self.pool.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
        let mut held = 0;
        self.pool.retain(|(t, _)| {
            held += bytes(t);
            held <= POOL_BUDGET
        });
        self.frame += 1;
    }

    /// How many entries were made so far this frame (see `forget_since`).
    pub fn journal(&self) -> usize {
        self.fresh.len()
    }

    /// Takes back the entries made since `journal` said `n`: what would have drawn them was thrown away.
    pub fn forget_since(&mut self, n: usize) {
        for (kind, key) in self.fresh.drain(n.min(self.fresh.len())..) {
            match kind {
                Cache::Image => {
                    self.images.remove(&key);
                    self.pending.remove(&key);
                }
                Cache::Picture => {
                    self.pictures.remove(&key);
                }
                Cache::Blur => {
                    self.blurs.remove(&key);
                }
            }
        }
    }

    /// Takes back everything recorded since `mark` and `journal` were taken: the recording was thrown away,
    /// and with it the entries it made and the vinyl tables it wrote.
    pub fn rewind(&mut self, rec: &mut Recording, mark: Mark, journal: usize) {
        rec.rewind(mark);
        self.forget_since(journal);
        self.tables.retain(|_, at| *at < mark.words());
    }

    /// A frame recorded but never run: everything it made is taken back, and its scratch returned.
    pub fn abandon(&mut self) {
        self.forget_since(0);
        self.end_frame();
    }

    fn is_fresh(&self, kind: Cache, key: u64) -> bool {
        self.fresh.contains(&(kind, key))
    }

    /// Gives a target no one holds any more back to the pool.
    fn give(&mut self, t: Rc<Texture>) {
        if Rc::strong_count(&t) == 1 && t.mips == 1 && t.format == ash::vk::Format::R16G16B16A16_SFLOAT {
            self.pool.push((t, self.frame));
        }
    }

    /// An RGBA16F target at least `w × h` (its contents are whatever they were: clear it before drawing).
    pub fn target(&mut self, w: u32, h: u32) -> Result<Rc<Texture>, String> {
        let (w, h) = (w.max(1).div_ceil(STEP) * STEP, h.max(1).div_ceil(STEP) * STEP);
        let best = self
            .pool
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| t.width >= w && t.height >= h && t.width <= w + w / 2 + STEP && t.height <= h + h / 2 + STEP)
            .min_by_key(|(_, (t, _))| t.width * t.height)
            .map(|(i, _)| i);
        match best {
            Some(i) => Ok(self.pool.swap_remove(i).0),
            None => Texture::new(&self.gpu, w, h, Kind::Target, false),
        }
    }

    /// A target for this frame only.
    pub fn scratch(&mut self, w: u32, h: u32) -> Result<Rc<Texture>, String> {
        let t = self.target(w, h)?;
        self.lent.push(t.clone());
        Ok(t)
    }

    /// The GPU copy of `image`, uploading it (with its mips) on first use.
    pub fn image(&mut self, image: &Image, rec: &mut Recording) -> Option<Rc<Texture>> {
        let f = self.frame;
        if let Some(e) = self.images.get_mut(&image.id) {
            e.used = f;
            if self.nested {
                if let Some((buf, tex)) = self.pending.get(&image.id) {
                    // Recorded for the frame, which hasn't run yet: the snapshot uploads it first.
                    rec.steps.push(Step::Upload(buf.clone(), tex.clone()));
                }
            }
            return Some(e.value.clone());
        }
        if image.width > 8192 || image.height > 8192 || image.pixels.len() != (image.width * image.height * 4) as usize {
            return None;
        }
        let tex = Texture::new(&self.gpu, image.width, image.height, Kind::Picture, true).ok()?;
        let buf = Rc::new(Buffer::new(&self.gpu, image.pixels.len() as u64, ash::vk::BufferUsageFlags::TRANSFER_SRC).ok()?);
        buf.write(0, &image.pixels);
        rec.steps.push(Step::Upload(buf.clone(), tex.clone()));
        if !self.nested {
            self.pending.insert(image.id, (buf, tex.clone()));
        }
        self.images.insert(image.id, Entry { value: tex.clone(), used: f });
        self.fresh.push((Cache::Image, image.id));
        Some(tex)
    }

    pub fn picture(&mut self, key: u64) -> Option<Picture> {
        if self.nested && self.is_fresh(Cache::Picture, key) {
            return None;
        }
        let f = self.frame;
        self.pictures.get_mut(&key).map(|e| {
            e.used = f;
            e.value.clone()
        })
    }

    pub fn keep_picture(&mut self, key: u64, p: Picture) {
        self.pictures.insert(key, Entry { value: p, used: self.frame });
        if !self.nested {
            self.fresh.push((Cache::Picture, key));
        }
    }

    pub fn blur(&mut self, key: u64) -> Option<Picture> {
        if self.nested && self.is_fresh(Cache::Blur, key) {
            return None;
        }
        let f = self.frame;
        self.blurs.get_mut(&key).map(|e| {
            e.used = f;
            e.value.clone()
        })
    }

    pub fn keep_blur(&mut self, key: u64, p: Picture) {
        self.blurs.insert(key, Entry { value: p, used: self.frame });
        if !self.nested {
            self.fresh.push((Cache::Blur, key));
        }
    }

    /// Says once that a blend mode isn't drawn as asked.
    pub fn warn_blend(&mut self, what: &str) {
        if !self.warned {
            self.warned = true;
            eprintln!("overlay-gpu: {what} is drawn as normal blending");
        }
    }
}
