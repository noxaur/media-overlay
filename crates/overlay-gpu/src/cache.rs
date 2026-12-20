//! What the renderer keeps on the GPU between frames: uploaded pictures, `Canvas::cached` pictures,
//! blurred shapes, and scratch targets for layers and blurs. Anything not used for a while is let go.

use std::collections::HashMap;
use std::rc::Rc;

use overlay_draw::Image;
use crate::irect::IRect;

use crate::device::Gpu;
use crate::frame::{Encoder, Mark, Recording, Step};
use crate::mem::{Buffer, Kind, Texture};
use crate::pipes::Pipes;

/// Keep a short window for reuse across repaints. Once a layer is painted it owns
/// its pixels, so it no longer needs the source uploads or scratch targets.
const KEEP_FRAMES: u64 = 8;
/// Kept pictures and blurs may use this much memory; past it the least recently used go first.
const PICTURE_BUDGET: u64 = 96 << 20;
/// Uploaded pictures may use this much memory.
const IMAGE_BUDGET: u64 = 24 << 20;
/// Free targets kept for reuse, at most.
const POOL_BUDGET: u64 = 12 << 20;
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
    /// Runs snapshots (pictures a scene reads back) in submissions of their own, made when first needed.
    side: Option<Encoder>,
    pipes: Rc<Pipes>,
    pub frame: u64,
    images: HashMap<u64, Entry<Rc<Texture>>>,
    /// `Canvas::cached` pictures and blurred shapes, by what they are and how they look.
    pictures: HashMap<(Cache, u64), Entry<Picture>>,
    /// Free RGBA16F and R16F targets, and the frame each was given back.
    pool: Vec<(Rc<Texture>, u64)>,
    /// Scratch targets handed out this frame (not to be handed out again until it ends).
    lent: Vec<Rc<Texture>>,
    /// Vinyl tables already in this frame's words, by table id.
    pub tables: HashMap<u64, u32>,
    /// Uploads recorded this frame and not yet run, so a snapshot drawn in its own submission can run them too.
    pending: HashMap<u64, Option<Rc<Buffer>>>,
    /// Whether drawing goes to a snapshot's own submission just now.
    pub nested: bool,
    /// Entries made this frame, whose drawing is recorded but hasn't run: taken back if the recording is
    /// thrown away, and not handed to a snapshot (which runs before them).
    fresh: Vec<(Cache, u64)>,
    warned: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cache {
    Image,
    Picture,
    Blur,
}

fn upload_step(staging: &Option<Rc<Buffer>>, tex: &Rc<Texture>) -> Step {
    match staging {
        Some(buf) => Step::Upload(buf.clone(), tex.clone()),
        None => Step::Mips(tex.clone()),
    }
}

impl Resources {
    pub fn new(gpu: &Rc<Gpu>, pipes: &Rc<Pipes>) -> Resources {
        Resources {
            gpu: gpu.clone(),
            side: None,
            pipes: pipes.clone(),
            frame: 0,
            images: HashMap::new(),
            pictures: HashMap::new(),
            pool: Vec::new(),
            lent: Vec::new(),
            tables: HashMap::new(),
            pending: HashMap::new(),
            nested: false,
            fresh: Vec::new(),
            warned: false,
        }
    }

    /// A zoom change invalidates scale-dependent masks and drawings. Keep source
    /// images and anything already recorded for another view in this batch.
    pub fn discard_previous_scale(&mut self) {
        self.pictures.retain(|_, e| e.used == self.frame);
        self.pool.clear();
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
        self.images.retain(|_, e| f.saturating_sub(e.used) <= KEEP_FRAMES);
        // Uploaded pictures past their budget go too, least recently used first.
        let mut held: u64 = self.images.values().map(|e| e.value.allocation).sum();
        while held > IMAGE_BUDGET {
            let Some((k, _)) = self.images.iter().filter(|(_, e)| e.used < f).map(|(k, e)| (*k, e.used)).min_by_key(|(_, u)| *u) else { break };
            if let Some(e) = self.images.remove(&k) {
                held -= e.value.allocation;
            }
        }
        // Pictures not asked for lately, then the least recently used past the budget, go back to the pool.
        let mut freed = Vec::new();
        self.pictures.retain(|_, e| {
            let keep = f.saturating_sub(e.used) <= KEEP_FRAMES;
            if !keep {
                freed.push(e.value.tex.clone());
            }
            keep
        });
        let bytes = |t: &Texture| t.allocation;
        let mut total: u64 = self.pictures.values().map(|e| bytes(&e.value.tex)).sum();
        while total > PICTURE_BUDGET {
            let Some((_, k)) = self.pictures.iter().map(|(k, e)| (e.used, *k)).min() else { break };
            if let Some(e) = self.pictures.remove(&k) {
                total -= bytes(&e.value.tex);
                freed.push(e.value.tex);
            }
        }
        for t in freed {
            self.give(t);
        }
        // Free targets age out even when the pool is below budget.
        self.pool.retain(|(_, at)| f.saturating_sub(*at) <= KEEP_FRAMES);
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
            if kind == Cache::Image {
                self.images.remove(&key);
                self.pending.remove(&key);
            } else {
                self.pictures.remove(&(kind, key));
            }
        }
    }

    /// Takes back everything recorded since `mark` and `journal` were taken: the recording was thrown away,
    /// and with it the entries it made and the vinyl tables it wrote.
    pub fn rewind(&mut self, rec: &mut Recording, mark: Mark, journal: usize) {
        rec.rewind(mark);
        self.forget_since(journal);
        self.tables.retain(|_, at| *at < mark.words as u32);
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
        if Rc::strong_count(&t) == 1 && t.mips == 1 && matches!(t.format, ash::vk::Format::R16G16B16A16_SFLOAT | ash::vk::Format::R16_SFLOAT) {
            self.pool.push((t, self.frame));
        }
    }

    /// An RGBA16F target at least `w × h` (its contents are whatever they were: clear it before drawing).
    pub fn target(&mut self, w: u32, h: u32) -> Result<Rc<Texture>, String> {
        self.pooled(w, h, Kind::Target)
    }

    pub fn supports_ink(&self) -> bool {
        self.pipes.ink != ash::vk::Pipeline::null()
    }

    pub fn mask(&mut self, w: u32, h: u32, scratch: bool) -> Result<Rc<Texture>, String> {
        let kind = if self.pipes.mask_fill == ash::vk::Pipeline::null() { Kind::Target } else { Kind::Mask };
        let t = self.pooled(w, h, kind)?;
        if scratch {
            self.lent.push(t.clone());
        }
        Ok(t)
    }

    fn pooled(&mut self, w: u32, h: u32, kind: Kind) -> Result<Rc<Texture>, String> {
        let (w, h) = (w.max(1).div_ceil(STEP) * STEP, h.max(1).div_ceil(STEP) * STEP);
        let best = self
            .pool
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| {
                (t.format == ash::vk::Format::R16_SFLOAT) == (kind == Kind::Mask)
                    && t.width >= w && t.height >= h && t.width <= w + w / 2 + STEP && t.height <= h + h / 2 + STEP
            })
            .min_by_key(|(_, (t, _))| t.width * t.height)
            .map(|(i, _)| i);
        match best {
            Some(i) => Ok(self.pool.swap_remove(i).0),
            None => Texture::new(&self.gpu, w, h, kind, false),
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
                if let Some(staging) = self.pending.get(&image.id) {
                    // The outer recording has not run. Direct uploads already have
                    // level zero, but the snapshot still needs the full mip chain.
                    rec.steps.push(upload_step(staging, &e.value));
                }
            }
            return Some(e.value.clone());
        }
        if image.width > 8192 || image.height > 8192 || image.pixels.len() != (image.width * image.height * 4) as usize {
            return None;
        }
        let tex = Texture::new(&self.gpu, image.width, image.height, Kind::Picture, true).ok()?;
        let staging = if tex.host_write(&image.pixels) {
            None
        } else {
            let buf = Rc::new(Buffer::new(&self.gpu, image.pixels.len() as u64, ash::vk::BufferUsageFlags::TRANSFER_SRC).ok()?);
            buf.write(0, &image.pixels);
            Some(buf)
        };
        rec.steps.push(upload_step(&staging, &tex));
        if !self.nested {
            self.pending.insert(image.id, staging);
        }
        self.images.insert(image.id, Entry { value: tex.clone(), used: f });
        self.fresh.push((Cache::Image, image.id));
        Some(tex)
    }

    /// The kept picture of `kind` (`Picture` or `Blur`) for `key`, if there is one.
    pub fn picture(&mut self, kind: Cache, key: u64) -> Option<Picture> {
        if self.nested && self.is_fresh(kind, key) {
            return None;
        }
        let f = self.frame;
        self.pictures.get_mut(&(kind, key)).map(|e| {
            e.used = f;
            e.value.clone()
        })
    }

    pub fn keep_picture(&mut self, kind: Cache, key: u64, p: Picture) {
        self.pictures.insert((kind, key), Entry { value: p, used: self.frame });
        if !self.nested {
            self.fresh.push((kind, key));
        }
    }

    pub fn side(&mut self) -> Option<&mut Encoder> {
        if self.side.is_none() {
            self.side = Encoder::new(&self.gpu, &self.pipes).ok();
        }
        self.side.as_mut()
    }

    /// Says once that a blend mode isn't drawn as asked.
    pub fn warn_blend(&mut self, what: &str) {
        if !self.warned {
            self.warned = true;
            eprintln!("overlay-gpu: {what} is drawn as normal blending");
        }
    }
}

#[test]
fn cold_uploads_and_scratch_expire_while_recent_targets_are_reused() {
    let gpu = Rc::new(Gpu::new().unwrap());
    let pipes = Rc::new(Pipes::new(&gpu).unwrap());
    let mut res = Resources::new(&gpu, &pipes);
    let mut encoder = Encoder::new(&gpu, &pipes).unwrap();
    let mut rec = encoder.recording();
    let image = Image::from_premultiplied(32, 32, vec![0; 32 * 32 * 4]);
    let upload = Rc::downgrade(&res.image(&image, &mut rec).unwrap());
    let scratch = Rc::downgrade(&res.scratch(32, 32).unwrap());
    let held = res.scratch(32, 32).unwrap();
    encoder.run(rec).unwrap();
    res.end_frame();
    assert_eq!(res.pool.len(), 1, "a target still held by the caller cannot return to the pool");
    assert!(Rc::ptr_eq(&res.scratch(32, 32).unwrap(), &scratch.upgrade().unwrap()));
    drop(held);
    for _ in 0..=KEEP_FRAMES {
        res.end_frame();
    }
    assert!(upload.upgrade().is_none());
    assert!(scratch.upgrade().is_some());
    res.end_frame();
    assert!(scratch.upgrade().is_none());
}
