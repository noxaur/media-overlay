//! The app icon, drawn from the real disc (`MediaOverlay --render-icon out.png`, used by scripts/bundle.sh).
//!

use overlay_core::geom::{pt, Rect, Size};
use overlay_core::media::TrackInfo;
use overlay_core::{metrics, Model, Spring};

use crate::canvas::Canvas;
use crate::compose::{Compositor, FlatCompositor, LayerSpec, Transform3D};
use crate::paint::Color;
use crate::paint::Path;
use crate::scene::{disc, pose};

/// Draws the icon filling a `size`×`size` point square.
pub fn draw_app_icon(c: &mut dyn Canvas, size: f64) {
    let mut m = Model::default();
    m.info = TrackInfo::new("", "", None);
    m.dark = false;
    m.light = Default::default();
    m.disc_angle = -0.35;
    m.tilt_x = Spring::new(9.0);
    m.tilt_y = Spring::new(-7.0);
    let d = metrics::DISC_DIAMETER;
    let n = disc::surface_normal(m.tilt_x.x, m.tilt_y.x);
    let frame = d * 1.22;
    let center = pt(frame / 2.0, frame / 2.0);

    c.save();
    c.scale(size / frame, size / frame);
    let mut comp = FlatCompositor::new(&mut *c);

    let shadow = LayerSpec::new("icon-shadow", Rect::new(0.0, 0.0, frame, frame));
    comp.layer(&shadow, &mut |c| {
        let ellipse = Path::ellipse(Rect::from_center(pt(center.x + 4.0, center.y + 10.0), Size::new(d * 0.92, d * 0.9)));
        c.fill_blurred(&ellipse, Color::BLACK.opacity(0.32), 9.0);
    });

    let view = Size::new(d, d);
    // The flat compositor can only place a layer with an affine map; fit one to the whole disc rather than
    // to its centre, so the near side's perspective growth lands where SwiftUI puts it.
    let bounds = Rect::from_center(center, Size::new(d + 12.0, d + 12.0));
    let placed = pose(&m, center, view, 1.0, 1.0);
    let fit = placed.affine_fit(Rect::from_center(center, view));
    let flat = Transform3D { m: [[fit.a, fit.b, 0.0, 0.0], [fit.c, fit.d, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [fit.tx, fit.ty, 0.0, 1.0]] };
    let disc_layer = LayerSpec::new("icon-disc", bounds).transform(flat);
    comp.layer(&disc_layer, &mut |c| disc::draw_disc(c, &m, n, center, d));
    c.restore();
}
