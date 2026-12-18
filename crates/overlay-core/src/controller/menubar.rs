use super::{with, OverlayController};
use crate::model::metrics;
use crate::{
    pt, Display, Dock, FeatureFlag, FeatureFlags, InputRef, OverlayInputHandler, Platform, Point, Spring,
    StatusAreaItem, StatusPanel, SurfaceLevel, Token,
};

pub(super) const MENUBAR_KEY: &str = "livesInMenubar";

#[derive(PartialEq)]
struct PanelStyle {
    card: bool,
    liquid_glass: bool,
}

impl PanelStyle {
    fn read(flags: &FeatureFlags) -> Self {
        Self { card: flags.is_on(FeatureFlag::MENUBAR_CARD), liquid_glass: flags.is_on(FeatureFlag::LIQUID_GLASS) }
    }

    fn build(&self, platform: &dyn Platform, input: InputRef) -> Option<Box<dyn StatusPanel>> {
        if !self.card {
            return None;
        }
        let panel = platform.make_status_panel()?;
        panel.set_input(input);
        Some(panel)
    }
}

enum Dropdown {
    Closed,
    Open { _click_away: Option<Token> },
}

pub(super) struct MenuBar {
    dropdown: Dropdown,
    panel: Option<Box<dyn StatusPanel>>,
    item: Box<dyn StatusAreaItem>,
    style: PanelStyle,
    closed_by_click_away_at: f64,
}

impl MenuBar {
    fn install(controller: &OverlayController) -> Option<Self> {
        let item = controller.platform.make_status_item()?;
        let weak = controller.me.clone();
        item.set_on_click(Box::new(move || with(&weak, OverlayController::menubar_clicked)));
        let weak = controller.me.clone();
        item.set_on_context_menu(Box::new(move || {
            let mut entries = Vec::new();
            with(&weak, |controller| entries = controller.context_menu());
            entries
        }));
        let style = PanelStyle::read(&controller.model.flags);
        let panel = style.build(controller.platform.as_ref(), controller.me.clone());
        Some(Self { dropdown: Dropdown::Closed, panel, item, style, closed_by_click_away_at: -1.0 })
    }

    pub(super) fn anchor(&self) -> Option<Point> {
        self.item.anchor()
    }

    pub(super) fn is_open(&self) -> bool {
        matches!(self.dropdown, Dropdown::Open { .. })
    }

    fn accepts_click(&self, now: f64) -> bool {
        now - self.closed_by_click_away_at > 0.35
    }

    pub(super) fn highlight(&self, armed: bool) {
        self.item.set_highlighted(armed);
    }

    pub(super) fn fold_panel(&self) {
        if let Some(panel) = &self.panel {
            if panel.is_visible() {
                panel.hide();
            }
        }
    }

    fn close(&mut self) {
        self.dropdown = Dropdown::Closed;
        self.highlight(false);
        if let Some(panel) = &self.panel {
            panel.hide();
        }
    }

    fn show(&self, anchor: Point, display: Display, radius: f64) -> Point {
        self.highlight(true);
        let frame = display.visible_frame;
        let bottom = display.menu_bar_bottom.unwrap_or(frame.max_y());
        if let Some(panel) = &self.panel {
            let half = metrics::PANEL_WIDTH / 2.0;
            let x = anchor.x.max(frame.min_x() + half + 8.0).min(frame.max_x() - half - 8.0);
            let top = bottom - metrics::PANEL_GAP;
            panel.show(pt(x, top));
            pt(x, top - metrics::PANEL_DISC_INSET - radius)
        } else {
            let x = anchor.x.max(frame.min_x() + radius + 24.0).min(frame.max_x() - radius - 24.0);
            pt(x, bottom - radius - 36.0)
        }
    }
}

impl OverlayController {
    pub(super) fn menubar_open(&self) -> bool {
        self.menubar.as_ref().is_some_and(MenuBar::is_open)
    }

    /// Click-away suppression uses frame time, so finish that interval before stopping the clock.
    pub fn menu_idle(&self) -> bool {
        self.menubar.as_ref().is_some_and(|bar| !bar.is_open() && bar.accepts_click(self.now))
            && self.scroll_release_at == 0.0
            && !self.model.icon_animating()
    }

    pub fn status_panel_visible(&self) -> bool {
        self.menubar_open() && self.menubar.as_ref().and_then(|bar| bar.panel.as_ref()).is_some_and(|panel| panel.is_visible())
    }

    pub(super) fn enter_menubar(&mut self, animated: bool) {
        if !self.policy.can_live_in_menubar() {
            return;
        }
        if self.menubar.is_none() {
            let Some(bar) = MenuBar::install(self) else { return };
            self.menubar = Some(bar);
        }
        self.model.dock = Dock::Menubar;
        self.sync_scale();
        self.close_to_menubar();
        self.surface.set_level(SurfaceLevel::AboveMenus);
        self.platform.preferences().set(MENUBAR_KEY, Some(true));
        if !animated {
            self.model.menubar.x = 1.0;
            self.model.menubar_icon_opacity = 1.0;
            self.surface.hide();
        }
    }

    pub(super) fn leave_menubar(&mut self) {
        if let Some(mut bar) = self.menubar.take() {
            if !self.surface.is_visible() {
                if let Some(anchor) = bar.anchor() {
                    self.cx = Spring::new(anchor.x);
                    self.cy = Spring::new(anchor.y);
                    self.place();
                }
            }
            bar.close();
        }
        self.model.dock = Dock::Free;
        self.sync_scale();
        self.model.menubar_goal = 0.0;
        self.surface.set_level(SurfaceLevel::Floating);
        self.platform.preferences().set(MENUBAR_KEY, Some(false));
        if !self.surface.is_visible() {
            self.surface.show();
        }
    }

    fn menubar_clicked(&mut self) {
        let Some(bar) = &self.menubar else { return };
        if bar.is_open() {
            self.close_to_menubar();
        } else if bar.accepts_click(self.now) {
            // The click that dismissed the dropdown may also reach the icon.
            self.open_from_menubar();
        }
    }

    pub(super) fn open_from_menubar(&mut self) {
        if self.model.dock != Dock::Menubar {
            return;
        }
        let Some(bar) = &mut self.menubar else { return };
        let Some(anchor) = bar.anchor() else { return };
        let Some(display) = self.platform.display_at(anchor) else { return };
        self.model.menubar_goal = 0.0;
        self.target = bar.show(anchor, display, self.policy.disc_radius);
        if !self.surface.is_visible() {
            self.cx = Spring::new(anchor.x);
            self.cy = Spring::new(anchor.y);
            self.place();
            self.surface.show();
        }
        let weak = self.me.clone();
        if let Some(bar) = &mut self.menubar {
            // Unregister the previous monitor before installing its replacement.
            bar.dropdown = Dropdown::Closed;
            let monitor = self.platform.monitor_clicks_elsewhere(Box::new(move || {
                with(&weak, |controller| {
                    if controller.over_status_icon(controller.platform.mouse_location()) {
                        return;
                    }
                    if let Some(bar) = &mut controller.menubar {
                        bar.closed_by_click_away_at = controller.now;
                    }
                    controller.close_to_menubar();
                })
            }));
            bar.dropdown = Dropdown::Open { _click_away: monitor };
        }
    }

    pub(super) fn close_to_menubar(&mut self) {
        if self.model.dock != Dock::Menubar {
            return;
        }
        let Some(bar) = &mut self.menubar else { return };
        self.model.menubar_goal = 1.0;
        bar.close();
        if let Some(anchor) = bar.anchor() {
            self.target = anchor;
        }
    }

    pub(super) fn refresh_panel(&mut self) {
        let Some(bar) = &self.menubar else { return };
        let style = PanelStyle::read(&self.model.flags);
        if bar.style == style {
            return;
        }
        self.close_to_menubar();
        if let Some(bar) = &mut self.menubar {
            bar.panel = style.build(self.platform.as_ref(), self.me.clone());
            bar.style = style;
        }
    }

    pub fn toggle_menubar(&mut self) {
        if self.model.dock == Dock::Menubar {
            self.leave_menubar();
            let c = self.center();
            if let Some(vf) = self.platform.display_at(c).map(|d| d.visible_frame) {
                let r = self.policy.disc_radius;
                self.target = pt(c.x.max(vf.min_x() + r + 24.0).min(vf.max_x() - r - 24.0), vf.max_y() - r - 90.0);
            }
        } else if self.policy.can_live_in_menubar() {
            self.enter_menubar(true);
        }
    }
}
