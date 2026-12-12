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
        w.resize(width, height);
        w
    }

    pub fn resize(&self, width: i32, height: i32) {
        self.imp().size.set((width, height));
        self.set_size_request(width, height);
    }

    /// Lets go of the picture, so nothing old is shown when the widget is shown again.
    pub fn clear(&self) {
        if self.imp().node.borrow_mut().take().is_some() {
            self.queue_draw();
        }
    }

    /// Shows a finished picture drawn at `scale` pixels per point, from the widget's top left.
    pub fn show_texture(&self, texture: &gdk::Texture, scale: f64) {
        let snap = gtk4::Snapshot::new();
        let (w, h) = (texture.width() as f64 / scale, texture.height() as f64 / scale);
        snap.append_texture(texture, &graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
        if let Some(node) = snap.to_node() {
            *self.imp().node.borrow_mut() = Some(node);
            self.queue_draw();
        }
    }
}
