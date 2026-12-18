use std::f64::consts::{FRAC_PI_2, PI};

use crate::geom::{pt, Point, Rect, Vector};
use crate::model::{metrics, tab_layout, Dock, Side};
use crate::platform::PlatformCapabilities;
use crate::turntable;

/// Resolves docking targets in screen coordinates using the platform’s placement capabilities.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockingPolicy {
    pub capabilities: PlatformCapabilities,
    pub disc_radius: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub dock: Dock,
    pub center: Point,
    pub angle: Option<f64>,
}

// Depth in unscaled player coordinates, measured from the flush cabinet.
const SNAP: f64 = 12.0;
const HIDDEN: f64 = 24.0;
const COMPACT: f64 = 64.0;
// The rim meets the bezel and the arm emerges from behind it.
const HIDDEN_SHIFT: f64 = turntable::BODY_OUTER - turntable::PLATTER_RADIUS;

impl DockingPolicy {
    pub fn new(capabilities: PlatformCapabilities) -> DockingPolicy {
        DockingPolicy { capabilities, disc_radius: metrics::DISC_RADIUS }
    }

    /// Edge tucking slides the window past the screen edge, so it needs both kinds of placement.
    pub fn can_tuck(&self) -> bool {
        self.capabilities.free_placement && self.capabilities.offscreen_placement
    }

    /// The menu bar home needs a status item and a way to hang the record right under it.
    pub fn can_live_in_menubar(&self) -> bool {
        self.capabilities.status_area && self.capabilities.free_placement
    }

    pub fn allows(&self, dock: Dock) -> bool {
        match dock {
            Dock::Free => true,
            Dock::Mounted => self.capabilities.free_placement,
            Dock::Hidden | Dock::Compact => self.can_tuck(),
            Dock::Menubar => self.can_live_in_menubar(),
        }
    }

    /// Held close enough to the menu bar that letting go drops it in.
    pub fn in_menubar_zone(&self, p: Point, menu_bar_bottom: Option<f64>) -> bool {
        match menu_bar_bottom {
            Some(bottom) if self.can_live_in_menubar() => p.y > bottom - self.disc_radius * 0.35,
            _ => false,
        }
    }

    pub fn projected(&self, c: Point, v: Vector) -> Point {
        pt(c.x + v.dx * 0.12, c.y + v.dy * 0.12)
    }

    /// Reconstruct the projected spindle when picking up a collapsed player.
    pub(crate) fn pickup_depth(&self, dock: Dock) -> f64 {
        let depth = match dock {
            Dock::Hidden => (HIDDEN + COMPACT) / 2.0,
            Dock::Compact => COMPACT + SNAP,
            _ => return 0.0,
        };
        (depth - HIDDEN_SHIFT) * self.disc_radius / metrics::DISC_RADIUS
    }

    /// Only the projected cabinet selects the state. Side edges own the corners.
    pub fn landing(&self, p: Point, vf: Rect, vinyl: bool) -> Landing {
        let scale = self.disc_radius / metrics::DISC_RADIUS;
        let reach = turntable::BODY_OUTER * scale;
        let side = Side::nearest(p, vf);
        let center = self.clamp_on_screen(p, vf, 24.0);
        let free = Landing { dock: Dock::Free, center, angle: None };
        if !self.capabilities.free_placement {
            return free;
        }
        let wall = side.edge(vf) - side.sign() * reach;
        let depth = side.sign() * (p.x - wall) / scale;
        let (y, sign) = if p.y < vf.mid_y() { (vf.min_y() + reach, -1.) } else { (vf.max_y() - reach, 1.) };
        let dock = match (vinyl, self.can_tuck()) {
            (false, true) if (p.x - side.edge(vf)) * side.sign() > -self.disc_radius * 0.35 => Dock::Compact,
            (false, _) => return free,
            (_, true) if depth >= COMPACT => Dock::Compact,
            (_, true) if depth >= HIDDEN => Dock::Hidden,
            _ if depth >= -SNAP => Dock::Mounted,
            _ if sign * (p.y - y) >= -SNAP * scale =>
                return Landing { dock: Dock::Mounted, center: pt(center.x, y), angle: Some(sign * FRAC_PI_2) },
            _ => return free,
        };
        self.at_side(dock, side, p.y, vf, vinyl)
    }

    pub(crate) fn at_side(&self, dock: Dock, side: Side, y: f64, vf: Rect, vinyl: bool) -> Landing {
        let scale = self.disc_radius / metrics::DISC_RADIUS;
        let margin = if dock == Dock::Compact { tab_layout::HEIGHT * scale / 2.0 + 12.0 } else { self.disc_radius + 24.0 };
        let y = y.max(vf.min_y() + margin).min(vf.max_y() - margin);
        let reach = match dock {
            Dock::Mounted => turntable::BODY_OUTER * scale,
            Dock::Compact if !vinyl => -self.hide_distance(),
            _ => turntable::PLATTER_RADIUS * scale,
        };
        let center = pt(side.edge(vf) - side.sign() * reach, y);
        let angle = vinyl.then_some(if side == Side::Right { 0. } else { PI });
        Landing { dock, center, angle }
    }

    pub fn clamp_on_screen(&self, p: Point, vf: Rect, margin: f64) -> Point {
        let radius = self.disc_radius;
        pt(
            p.x.max(vf.min_x() + radius + margin).min(vf.max_x() - radius - margin),
            p.y.max(vf.min_y() + radius + margin).min(vf.max_y() - radius - margin),
        )
    }

    /// Distance past the screen edge the record's centre goes when tucked; the tab's strip stays visible.
    pub fn hide_distance(&self) -> f64 {
        self.disc_radius + 44.0 * self.disc_radius / metrics::DISC_RADIUS
    }
}

impl Side {
    pub(crate) fn nearest(p: Point, vf: Rect) -> Self {
        if p.x < vf.mid_x() { Self::Left } else { Self::Right }
    }

    pub(crate) fn edge(self, vf: Rect) -> f64 {
        if self == Self::Right { vf.max_x() } else { vf.min_x() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1440.0, 875.0);

    #[test]
    fn side_depth_scales_with_the_cabinet_in_both_directions() {
        let mut policy = DockingPolicy::new(PlatformCapabilities::ALL);
        for scale in [0.5, 1., 1.25, 2.] {
            policy.disc_radius = metrics::DISC_RADIUS * scale;
            for sign in [-1., 1.] {
                let x = SCREEN.mid_x() + sign * SCREEN.width / 2. - sign * turntable::BODY_OUTER * scale;
                let land = |d: f64| policy.landing(pt(x + sign * scale * d, 400.), SCREEN, true).dock;
                assert_eq!(land(-13.), Dock::Free);
                assert_eq!(land(23.), Dock::Mounted);
                assert_eq!(land(24.), Dock::Hidden);
                assert_eq!(land(63.), Dock::Hidden);
                assert_eq!(land(64.), Dock::Compact);
            }
        }
    }

    #[test]
    fn deep_push_still_mounts_when_tabs_are_unavailable() {
        let mut policy = DockingPolicy::new(PlatformCapabilities::ALL);
        policy.capabilities.offscreen_placement = false;
        assert_eq!(policy.landing(pt(5., 400.), SCREEN, true).dock, Dock::Mounted);
    }

    #[test]
    fn everything_allowed_with_full_capabilities() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        assert!(p.allows(Dock::Free) && p.allows(Dock::Mounted) && p.allows(Dock::Hidden) && p.allows(Dock::Compact) && p.allows(Dock::Menubar));
    }

    #[test]
    fn plain_wayland_only_floats() {
        let mut caps = PlatformCapabilities::ALL;
        caps.free_placement = false;
        caps.offscreen_placement = false;
        let p = DockingPolicy::new(caps);
        assert!(p.allows(Dock::Free));
        assert!(!p.allows(Dock::Compact) && !p.allows(Dock::Menubar));
        // A throw at the edge stays on screen instead of tucking.
        assert_eq!(p.landing(pt(2000.0, 400.0), SCREEN, false).center, pt(1440.0 - 84.0 - 24.0, 400.0));
        assert!(!p.in_menubar_zone(pt(100.0, 900.0), Some(875.0)));
    }

    #[test]
    fn throws_tuck_into_the_nearest_edge() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        assert_eq!(p.landing(pt(1420.0, 300.0), SCREEN, false).center.x, 1440. + p.hide_distance());
        assert_eq!(p.landing(pt(10.0, 300.0), SCREEN, false).center.x, -p.hide_distance());
        assert_eq!(p.landing(pt(700.0, 300.0), SCREEN, false).center, pt(700.0, 300.0));
    }

    #[test]
    fn tucked_record_hangs_past_the_edge() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        let c = p.at_side(Dock::Compact, Side::Right, 2000.0, SCREEN, false).center;
        assert_eq!(c.x, 1440.0 + p.hide_distance());
        assert_eq!(c.y, 875.0 - tab_layout::HEIGHT / 2.0 - 12.0);
    }

    #[test]
    fn menubar_zone_is_just_under_the_bar() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        assert!(p.in_menubar_zone(pt(500.0, 860.0), Some(875.0)));
        assert!(!p.in_menubar_zone(pt(500.0, 700.0), Some(875.0)));
        assert!(!p.in_menubar_zone(pt(500.0, 860.0), None));
    }
}
