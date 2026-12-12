use crate::geom::{pt, Point, Rect, Vector};
use crate::model::{metrics, tab_layout, Dock};
use crate::platform::PlatformCapabilities;

/// Which homes the record may have on this system, and where a throw sends it.
/// Pure geometry: no windows, no OS calls, so it is the same everywhere and easy to test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockingPolicy {
    pub capabilities: PlatformCapabilities,
    /// Disc radius.
    pub r: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Landing {
    Edge(Dock, f64),
    Free(Point),
}

impl DockingPolicy {
    pub fn new(capabilities: PlatformCapabilities) -> DockingPolicy {
        DockingPolicy { capabilities, r: metrics::DISC_RADIUS }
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
            Dock::Left | Dock::Right => self.can_tuck(),
            Dock::Menubar => self.can_live_in_menubar(),
        }
    }

    /// Held close enough to the menu bar that letting go drops it in.
    pub fn in_menubar_zone(&self, p: Point, menu_bar_bottom: Option<f64>) -> bool {
        match menu_bar_bottom {
            Some(bottom) if self.can_live_in_menubar() => p.y > bottom - self.r * 0.35,
            _ => false,
        }
    }

    /// Where a flick carries the record.
    pub fn projected(&self, c: Point, v: Vector) -> Point {
        pt(c.x + v.dx * 0.12, c.y + v.dy * 0.12)
    }

    /// After a throw that didn't end on the menu bar: tuck into an edge like Picture in Picture, or settle fully on screen.
    pub fn landing(&self, p: Point, vf: Rect) -> Landing {
        if self.can_tuck() {
            if p.x > vf.max_x() - self.r * 0.35 {
                return Landing::Edge(Dock::Right, p.y);
            }
            if p.x < vf.min_x() + self.r * 0.35 {
                return Landing::Edge(Dock::Left, p.y);
            }
        }
        Landing::Free(self.clamp_on_screen(p, vf, 24.0))
    }

    pub fn clamp_on_screen(&self, p: Point, vf: Rect, margin: f64) -> Point {
        let r = self.r;
        pt(
            p.x.max(vf.min_x() + r + margin).min(vf.max_x() - r - margin),
            p.y.max(vf.min_y() + r + margin).min(vf.max_y() - r - margin),
        )
    }

    /// Distance past the screen edge the record's centre goes when tucked; the tab's strip stays visible.
    pub fn hide_distance(&self) -> f64 {
        self.r + 44.0 * self.r / metrics::DISC_RADIUS
    }

    /// Window centre for a record tucked into `side` at height `y`.
    pub fn tucked_center(&self, side: Dock, y: f64, vf: Rect) -> Point {
        let h = tab_layout::HEIGHT / 2.0 * self.r / metrics::DISC_RADIUS;
        let ty = y.max(vf.min_y() + h + 12.0).min(vf.max_y() - h - 12.0);
        let right = side == Dock::Right;
        let edge_x = if right { vf.max_x() } else { vf.min_x() };
        pt(if right { edge_x + self.hide_distance() } else { edge_x - self.hide_distance() }, ty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1440.0, 875.0);

    #[test]
    fn everything_allowed_with_full_capabilities() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        assert!(p.allows(Dock::Free) && p.allows(Dock::Left) && p.allows(Dock::Right) && p.allows(Dock::Menubar));
    }

    #[test]
    fn plain_wayland_only_floats() {
        let mut caps = PlatformCapabilities::ALL;
        caps.free_placement = false;
        caps.offscreen_placement = false;
        let p = DockingPolicy::new(caps);
        assert!(p.allows(Dock::Free));
        assert!(!p.allows(Dock::Left) && !p.allows(Dock::Menubar));
        // A throw at the edge stays on screen instead of tucking.
        assert_eq!(p.landing(pt(2000.0, 400.0), SCREEN), Landing::Free(pt(1440.0 - 84.0 - 24.0, 400.0)));
        assert!(!p.in_menubar_zone(pt(100.0, 900.0), Some(875.0)));
    }

    #[test]
    fn throws_tuck_into_the_nearest_edge() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        assert_eq!(p.landing(pt(1420.0, 300.0), SCREEN), Landing::Edge(Dock::Right, 300.0));
        assert_eq!(p.landing(pt(10.0, 300.0), SCREEN), Landing::Edge(Dock::Left, 300.0));
        assert_eq!(p.landing(pt(700.0, 300.0), SCREEN), Landing::Free(pt(700.0, 300.0)));
    }

    #[test]
    fn tucked_record_hangs_past_the_edge() {
        let p = DockingPolicy::new(PlatformCapabilities::ALL);
        let c = p.tucked_center(Dock::Right, 2000.0, SCREEN);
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
