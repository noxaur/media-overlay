//! A transparent layer owns input and placement. A synchronized subsurface shows
//! the cropped image, so its buffer can be passed straight to the compositor.
use crate::runtime::Client;
use overlay_gpu::Presented;
use smithay_client_toolkit::compositor::Region;
use std::{
    cell::Cell,
    collections::HashMap,
    os::fd::AsFd,
    rc::{Rc, Weak},
};
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_shm::Format, wl_subsurface::WlSubsurface, wl_surface::WlSurface};
use wayland_protocols::wp::{
    linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1},
    viewporter::client::wp_viewport::WpViewport,
};

pub(crate) struct Scene {
    parent: WlSurface,
    child: WlSurface,
    sub: WlSubsurface,
    viewport: WpViewport,
    generation: Cell<u64>,
}
impl Drop for Scene {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.sub.destroy();
        self.child.destroy();
    }
}
impl Scene {
    pub fn new(c: &Client, parent: &WlSurface) -> Rc<Self> {
        let (sub, child) = c.subs.create_subsurface(parent.clone(), &c.qh);
        let region = Region::new(&c.compositor).unwrap();
        child.set_input_region(Some(region.wl_region()));
        let viewport = c.viewport.get_viewport(&child, &c.qh, ());
        Rc::new(Self { parent: parent.clone(), child, sub, viewport, generation: Cell::new(0) })
    }
    pub fn clear(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.child.attach(None, 0, 0);
        self.commit();
    }
    pub fn show(self: &Rc<Self>, c: &Client, image: Rc<Presented>, size: (i32, i32), opacity: f64) {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        match image.as_ref() {
            Presented::Pixels(img) => {
                let (w, h) = (img.width as i32, img.height as i32);
                let mut pool = c.pool.borrow_mut();
                let direct = c.shm_rgba.get() && opacity == 1.0;
                let format = if direct { Format::Abgr8888 } else { Format::Argb8888 };
                let Ok((b, data)) = pool.create_buffer(w, h, w * 4, format) else { return };
                if direct {
                    // SlotPool can pad the allocation past the final row.
                    data[..img.pixels.len()].copy_from_slice(&img.pixels);
                } else {
                    rgba_to_argb(&img.pixels, data, opacity);
                }
                self.sub.set_position(0, 0);
                self.viewport.set_destination(size.0, size.1);
                if b.attach_to(&self.child).is_ok() {
                    self.commit()
                }
            }
            Presented::Dmabuf(f) => {
                let Some(dma) = &c.dma else { return };
                let p = dma.create_params(&c.qh, ());
                p.add(f.fd.as_fd(), 0, f.offset as u32, f.stride as u32, (f.modifier >> 32) as u32, f.modifier as u32);
                p.create(f.width as i32, f.height as i32, f.fourcc, Flags::empty());
                c.imports.borrow_mut().pending.insert(p, Pending { scene: Rc::downgrade(self), image, generation, size });
            }
        }
        c.flush();
    }
    fn commit(&self) {
        self.child.damage(0, 0, i32::MAX, i32::MAX);
        self.child.commit();
        self.parent.commit();
    }
}
fn rgba_to_argb(src: &[u8], dst: &mut [u8], opacity: f64) {
    let a = (opacity * 255.).round() as u16;
    for (s, d) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
        let mut pixel = [s[2], s[1], s[0], s[3]];
        if a < 255 {
            for v in &mut pixel {
                *v = ((*v as u16 * a + 127) / 255) as u8;
            }
        }
        d.copy_from_slice(&u32::from_le_bytes(pixel).to_ne_bytes());
    }
}
struct Pending {
    scene: Weak<Scene>,
    image: Rc<Presented>,
    generation: u64,
    size: (i32, i32),
}
#[derive(Default)]
pub(crate) struct Imports {
    pending: HashMap<ZwpLinuxBufferParamsV1, Pending>,
    // A buffer may outlive the surface, or even the renderer that allocated it.
    busy: HashMap<WlBuffer, Rc<Presented>>,
}
impl Imports {
    pub fn created(&mut self, p: &ZwpLinuxBufferParamsV1, b: WlBuffer) {
        if let Some(req) = self.pending.remove(p) {
            if let Some(scene) = req.scene.upgrade().filter(|s| s.generation.get() == req.generation) {
                let Presented::Dmabuf(f) = req.image.as_ref() else { unreachable!() };
                let r = &f.region;
                let (x, w) = placement(r.x, f.width, r.width, req.size.0);
                let (y, h) = placement(r.y, f.height, r.height, req.size.1);
                scene.sub.set_position(x, y);
                scene.viewport.set_destination(w, h);
                scene.child.attach(Some(&b), 0, 0);
                scene.commit();
                self.busy.insert(b, req.image);
                return;
            }
        }
        b.destroy();
    }
    pub fn failed(&mut self, p: &ZwpLinuxBufferParamsV1) {
        self.pending.remove(p);
        crate::gpu::import_failed();
    }
    pub fn released(&mut self, b: &WlBuffer) {
        self.busy.remove(b);
        b.destroy();
    }
}
fn placement(origin: u32, length: u32, full: u32, logical: i32) -> (i32, i32) {
    let edge = |x: u32| (x as f64 * logical as f64 / full as f64).round() as i32;
    let start = edge(origin);
    (start, (edge(origin + length) - start).max(1))
}
#[test]
fn cropped_edges_align_at_fractional_scale() {
    assert_eq!(placement(30, 300, 800, 640), (24, 240));
    assert_eq!(placement(31, 769, 800, 640), (25, 615));
}
#[test]
fn fade_scales_premultiplied_color_and_alpha() {
    let mut pixel = [0; 4];
    rgba_to_argb(&[120, 80, 40, 160], &mut pixel, 0.5);
    assert_eq!(u32::from_ne_bytes(pixel), 0x503c2814);
}
