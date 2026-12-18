//! The overlay as GTK shows it: `SceneWidget` shows one render node, a single texture, the frame overlay-gpu
//! finished (see `gpu`). A frame that changes nothing isn't handed to GTK at all.

use std::cell::{Cell, RefCell};

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SceneWidget {
        pub node: RefCell<Option<(gsk::RenderNode, i32, i32)>>,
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
            if let Some((node, width, height)) = self.node.borrow().as_ref() {
                // A resized overlay can still be waiting on the GPU. Fit the last
                // picture to the current window until its replacement arrives.
                let (w, h) = self.size.get();
                if (w, h) == (*width, *height) {
                    snapshot.append_node(node);
                } else {
                    snapshot.save();
                    snapshot.scale(w as f32 / *width as f32, h as f32 / *height as f32);
                    snapshot.append_node(node);
                    snapshot.restore();
                }
            } else {
                // An empty snapshot can leave the previous buffer on screen during a drag.
                let (w, h) = self.size.get();
                snapshot.append_color(&gdk::RGBA::TRANSPARENT, &graphene::Rect::new(0., 0., w as f32, h as f32));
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
        w.resize(width, height);
        w
    }

    pub fn resize(&self, width: i32, height: i32) {
        self.imp().size.set((width, height));
        self.set_size_request(width, height);
        self.queue_draw();
    }

    /// Transfer the last rendered frame between windows without waiting for another GPU frame.
    pub fn move_picture_to(&self, other: &SceneWidget) {
        other.imp().node.replace(self.imp().node.take());
        other.queue_draw();
        self.queue_draw();
    }

    /// Lets go of the picture, so nothing old is shown when the widget is shown again.
    pub fn clear(&self) {
        if self.imp().node.borrow_mut().take().is_some() {
            self.queue_draw();
        }
    }

    /// Shows a finished picture drawn at `scale` pixels per point, from the widget's top left.
    pub fn show_texture(&self, texture: &gdk::Texture, origin: (u32, u32), scale: f64) {
        let snap = gtk4::Snapshot::new();
        let [x, y, w, h] = placement(origin, (texture.width(), texture.height()), scale);
        snap.append_texture(texture, &graphene::Rect::new(x, y, w, h));
        if let Some(node) = snap.to_node() {
            let (width, height) = self.imp().size.get();
            *self.imp().node.borrow_mut() = Some((node, width, height));
            self.queue_draw();
        }
    }
}

// Keep the fractional position. Rounding to widget points shifts the sampling grid.
fn placement((x, y): (u32, u32), (w, h): (i32, i32), scale: f64) -> [f32; 4] {
    [x as f64, y as f64, w as f64, h as f64].map(|v| (v / scale) as f32)
}

#[test]
fn cropped_texture_follows_full_frame_through_fractional_scale_and_zoom() {
    let scale = 1.25 * 1.5 / 1.5;
    assert_eq!(placement((31, 49), (256, 128), scale), [24.8, 39.2, 204.8, 102.4]);
    assert_eq!(placement((0, 0), (800, 600), scale), [0., 0., 640., 480.]);
}
