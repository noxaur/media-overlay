use std::f64::consts::PI;

use super::{Drag, Grab, OverlayController};
use crate::math::remainder;
use crate::model::{metrics, tab_layout};
use crate::turntable::{self, DeckKey};
use crate::{
    pt, Dock, FeatureFlag, KeyPress, MenuEntry, OverlayInputHandler, PointerCursor, PointerEvent, ScrollEvent, Spring, Vector,
};

impl OverlayController {
    /// End an interrupted gesture without clicking, seeking or throwing the window.
    pub fn cancel_pointer(&mut self) {
        let drag = std::mem::take(&mut self.drag);
        match drag.grab {
            Grab::Platter { .. } => {
                self.model.deck.cancel_scrub();
                self.model.hand_on = false;
            }
            Grab::Window { .. } => {
                if self.model.dock == Dock::Free {
                    self.target = self.center();
                    self.cx.v = 0.0;
                    self.cy.v = 0.0;
                    self.model.menubar_goal = 0.0;
                }
                if let Some(bar) = &self.menubar {
                    bar.highlight(false);
                }
            }
            Grab::Arm { .. } => self.model.arm_held = None,
            Grab::DeckButton { .. } => self.model.pressed_deck_button = None,
            Grab::Tab { .. } => self.model.pressed_button = None,
            Grab::DeckBody { .. } => {
                let quarter = PI / 2.0;
                self.model.deck_angle_goal = (self.model.deck_angle_goal / quarter).round() * quarter;
            }
            Grab::None | Grab::Volume { .. } | Grab::Pulley => {}
        }
        self.surface.set_cursor(PointerCursor::Arrow);
    }
}

impl OverlayInputHandler for OverlayController {
    fn accepts_spotify_drops(&self) -> bool {
        self.model.flags.is_on(FeatureFlag::SPOTIFY_DROPS)
    }

    fn drop_spotify(&mut self, item: crate::spotify::SpotifyDrop) -> bool {
        if !self.accepts_spotify_drops() {
            return false;
        }
        self.model.deck.media.play_spotify(item);
        true
    }

    fn pointer_down(&mut self, event: PointerEvent) {
        let point = event.location;
        let center = self.center();
        let local = self.local(point - center);
        let distance = local.length();
        let radius = metrics::DISC_RADIUS;
        self.drag = Drag::begin(event);
        if self.model.dock == Dock::Compact {
            let item = self.tab_item(point);
            self.drag.grab = Grab::Tab { side: self.model.tab_side, start_center: self.target, item };
            if let Some(item) = item {
                self.model.pressed_button = Some(item as i32);
            }
            return;
        }
        if self.deck_shown() && !event.alt_held {
            let a = self.model.deck_angle.x;
            if self.model.dock.has_cabinet() {
                if let Some((slot, key)) = self.deck_button(local) {
                    self.drag.grab = Grab::DeckButton { slot, key };
                    self.model.pressed_deck_button = Some(slot);
                    return;
                }
                if turntable::hits_dial(local, a) {
                    self.drag.grab = Grab::Volume { last_y: point.y };
                    self.surface.set_cursor(PointerCursor::Grabbing);
                    return;
                }
                if turntable::hits_pulley(local, a) {
                    self.drag.grab = Grab::Pulley;
                    return;
                }
            }
            if turntable::hits_arm(local, a, self.model.arm_travel.x) {
                // Keep the grab point where it is on the arm, so taking hold doesn't move the stylus.
                self.drag.grab = Grab::Arm { start: self.model.arm_travel.x };
                self.model.arm_held = Some(self.model.arm_travel.x);
                // Let go of a scroll wind first, so its delayed seek can't undo the cue.
                self.release_scroll_wind();
                self.surface.set_cursor(PointerCursor::Grabbing);
                return;
            }
            if self.model.dock == Dock::Free && turntable::hits_body(local, a) {
                self.drag.grab = Grab::DeckBody { offset: self.model.deck_angle_goal - local.dy.atan2(local.dx) };
                self.surface.set_cursor(PointerCursor::Grabbing);
                return;
            }
        }
        if event.alt_held || distance < radius * 0.40 || distance > radius {
            // Pick up a docked player relative to its wall, even if the previous
            // transition is still settling when a second press arrives.
            let mounted = self.model.dock.is_mounted();
            let mut anchor = if mounted { self.target } else { center };
            anchor.x += self.model.deck_angle_goal.cos() * self.policy.pickup_depth(self.model.dock);
            self.drag.grab = Grab::Window { offset: anchor - point, mounted };
        } else {
            self.drag.grab = Grab::platter(local);
            self.model.deck.grab();
            self.model.hand_on = true;
        }
        self.surface.set_cursor(PointerCursor::Grabbing);
    }

    fn pointer_dragged(&mut self, event: PointerEvent) {
        let point = event.location;
        self.drag.sample(event);
        let local = self.local(point - self.center());
        match self.drag.grab {
            Grab::Window { offset, mounted } => {
                if !self.drag.moved {
                    return;
                }
                let raw = point + offset;
                let armed = !mounted && self.in_menubar_zone(raw);
                self.model.menubar_goal = if armed { 0.45 } else { 0.0 };
                if let Some(bar) = &self.menubar {
                    bar.highlight(armed);
                }
                if self.model.vinyl && self.model.dock != Dock::Menubar && !armed {
                    if let Some(display) = self.platform.display_at(raw) {
                        self.drag_edge(raw, display.visible_frame);
                        return;
                    }
                }
                if self.model.dock != Dock::Menubar {
                    self.model.dock = Dock::Free;
                }
                let velocity = if self.model.vinyl { Vector::ZERO } else { self.drag.velocity };
                self.cx = Spring { x: raw.x, v: velocity.dx };
                self.cy = Spring { x: raw.y, v: velocity.dy };
                if let Some(bar) = &self.menubar {
                    if bar.is_open() && raw.distance(self.target) > 90.0 {
                        bar.fold_panel();
                    }
                }
                self.place();
            }
            Grab::Platter { last_angle, .. } => {
                let a = local.dy.atan2(local.dx);
                let delta = remainder(a - last_angle, 2.0 * PI);
                // Screen angles grow counter-clockwise; the record plays forward clockwise.
                self.model.deck.turn(-delta);
                self.drag.grab = Grab::Platter { last_angle: a, press: local };
            }
            Grab::Arm { start } => {
                let a = turntable::cue_radius(start, self.local(point - self.drag.origin), self.model.deck_angle.x);
                self.model.arm_held = Some(a);
            }
            Grab::DeckBody { offset } => {
                let goal = local.dy.atan2(local.dx) + offset;
                // Keep the angle continuous so it never spins the long way round.
                self.model.deck_angle_goal = goal + 2.0 * PI * ((self.model.deck_angle_goal - goal) / (2.0 * PI)).round();
            }
            Grab::Pulley => {}
            Grab::Volume { last_y } => {
                if self.drag.moved {
                    self.volume.turn(self.platform.as_ref(), &mut self.model, self.now, (point.y - last_y) / 100.0);
                    self.drag.grab = Grab::Volume { last_y: point.y };
                }
            }
            Grab::DeckButton { slot, .. } => {
                self.model.pressed_deck_button = self.deck_button(local).map(|(s, _)| s).filter(|&s| s == slot);
            }
            Grab::Tab { side, start_center, .. } if self.drag.moved => {
                self.model.pressed_button = None;
                self.surface.set_cursor(PointerCursor::Grabbing);
                let raw = pt(start_center.x, start_center.y + point.y - self.drag.origin.y);
                if self.model.vinyl {
                    let x = start_center.x + side.sign() * self.policy.pickup_depth(Dock::Compact) + point.x - self.drag.origin.x;
                    if let Some(display) = self.platform.display_at(point) {
                        self.drag_edge(pt(x, raw.y), display.visible_frame);
                    }
                } else {
                    self.cy.x = raw.y;
                    self.cy.v = self.drag.velocity.dy;
                    self.place();
                }
            }
            Grab::Tab { .. } | Grab::None => {}
        }
    }

    fn pointer_up(&mut self, event: PointerEvent) {
        let point = event.location;
        if self.drag.throw_expired(event.timestamp) && !self.model.vinyl {
            self.drag.velocity = Vector::ZERO;
            self.cx.v = 0.0;
            self.cy.v = 0.0;
        }
        if self.drag.needs_final_sample(point) {
            self.pointer_dragged(event);
        }
        let Drag { grab, moved, velocity, origin, .. } = std::mem::take(&mut self.drag);

        match grab {
            Grab::Platter { .. } => {
                self.model.deck.release();
                self.model.hand_on = false;
                if !moved {
                    self.model.deck.toggle_play();
                }
            }
            Grab::Window { .. } => {
                if !moved {
                    self.model.deck.toggle_play();
                } else if !self.model.vinyl || self.model.dock == Dock::Menubar || self.model.menubar_goal > 0.0 {
                    self.settle(velocity);
                }
            }
            Grab::Arm { .. } => {
                let a = self.model.arm_held.unwrap_or(self.model.arm_travel.x);
                self.model.arm_held = None;
                if moved && a >= turntable::REST - 5.0 {
                    self.model.arm_parked = true;
                    if self.model.deck.is_playing() {
                        self.model.deck.toggle_play();
                    }
                } else if moved && a <= turntable::DROP_LIMIT {
                    let from_rest = self.model.arm_parked;
                    self.model.arm_parked = false;
                    let duration = self.model.deck.duration();
                    if duration > 0.0 {
                        self.model.deck.seek_to(turntable::progress(a.min(turntable::GROOVE_OUTER)) * duration);
                    }
                    if from_rest && !self.model.deck.is_playing() {
                        self.model.deck.toggle_play();
                    }
                }
            }
            Grab::DeckBody { .. } => {
                let quarter_turn = PI / 2.0;
                self.model.deck_angle_goal = (self.model.deck_angle_goal / quarter_turn).round() * quarter_turn;
            }
            Grab::Pulley | Grab::Volume { .. } => {}
            Grab::DeckButton { slot, key } => {
                self.model.pressed_deck_button = None;
                // Released over the same slot, and the key is still on the cabinet (the heart can vanish mid-press).
                // The player may have changed since the last frame: Spotify must still be the one `show_app` reaches.
                let row = self.model.deck_keys();
                let live = key != DeckKey::Spotify || self.model.deck.media.is_spotify();
                if self.deck_button(self.local(point - self.center())).is_some_and(|(s, _)| s == slot) && row.contains(key) && live {
                    match key {
                        DeckKey::Spotify => self.model.deck.media.show_app(),
                        DeckKey::Heart => self.model.deck.media.toggle_like(),
                        DeckKey::Previous => self.model.deck.previous(),
                        DeckKey::Next => self.model.deck.next(),
                    }
                }
            }
            Grab::Tab { side, item, .. } => {
                self.model.pressed_button = None;
                if let Some(item) = item {
                    if !moved && self.tab_item(point) == Some(item) {
                        match item {
                            tab_layout::Item::Back => self.model.deck.previous(),
                            tab_layout::Item::Play | tab_layout::Item::Disc => self.model.deck.toggle_play(),
                            tab_layout::Item::Forward => self.model.deck.next(),
                        }
                        self.surface.set_cursor(PointerCursor::Arrow);
                        return;
                    }
                }
                if moved && !self.model.vinyl {
                    // The CD has no cabinet and still pulls straight out to floating.
                    let inward = side.sign() * (origin.x - point.x);
                    if inward >= 40.0 {
                        self.unstash();
                    } else if let Some(display) = self.tab_display(self.center()) {
                        self.stash(side, self.cy.x, display.visible_frame);
                    }
                }
            }
            Grab::None => {}
        }
        self.surface.set_cursor(PointerCursor::Arrow);
    }

    fn scrolled(&mut self, event: ScrollEvent) {
        if event.shift_held {
            if self.model.dock == Dock::Menubar || self.drag.active() {
                return;
            }
            // Shift can redirect wheel ticks to the horizontal axis. Accumulate fine
            // trackpad deltas so a swipe and a wheel both resize in 5% steps.
            if self.now - self.last_zoom > 0.25 {
                self.zoom_scroll = 0.0;
            }
            self.last_zoom = self.now;
            let delta = if event.dx.abs() > event.dy.abs() { event.dx } else { event.dy };
            self.zoom_scroll += if event.precise { delta / 24.0 } else { delta };
            let steps = self.zoom_scroll.trunc().clamp(-30.0, 30.0) as i32;
            self.zoom_scroll = self.zoom_scroll.fract();
            self.model.flags.set_scale_percent(self.model.flags.scale_percent() + crate::FeatureFlags::SCALE_STEP * steps);
            return;
        }
        if self.model.dock == Dock::Compact {
            return;
        }
        let mouse = self.platform.mouse_location();
        if self.model.vinyl
            && self.model.dock.has_cabinet()
            && self.model.deck_presence.x > 0.5
            && turntable::hits_dial(self.local(mouse - self.center()), self.model.deck_angle.x)
        {
            let multiplier = if event.precise { 1.0 } else { 8.0 };
            self.volume.turn(self.platform.as_ref(), &mut self.model, self.now, (event.dy * multiplier - event.dx * multiplier) * 0.006);
            return;
        }
        if !self.model.flags.is_on(FeatureFlag::SCROLL_TO_WIND) {
            return;
        }
        if matches!(self.drag.grab, Grab::Arm { .. }) {
            return; // momentum scrolling mustn't wind the record under a held arm
        }
        let multiplier = if event.precise { 1.0 } else { 8.0 };
        let (dx, dy) = (event.dx * multiplier, event.dy * multiplier);
        let amount = (if dx.abs() > dy.abs() { -dx } else { dy }) * 0.012;
        if !self.model.hand_on {
            self.model.deck.grab();
            self.model.hand_on = true;
        }
        self.model.deck.turn(amount);
        self.scroll_release_at = self.now + 0.14;
    }

    fn key(&mut self, k: KeyPress) -> bool {
        match k {
            KeyPress::Space => self.model.deck.toggle_play(),
            KeyPress::Escape if self.model.dock == Dock::Menubar => self.close_to_menubar(),
            KeyPress::Escape => return false,
            KeyPress::Left => self.model.deck.seek_by(-5.0),
            KeyPress::Right => self.model.deck.seek_by(5.0),
            KeyPress::Character(c) => match c.as_str() {
                "d" => self.model.toggle_day_cycle(),
                "h" => self.toggle_stash(),
                "m" => self.toggle_menubar(),
                "v" => self.toggle_vinyl(),
                "p" if self.model.vinyl => self.toggle_picture_disc(),
                "q" => self.platform.quit(),
                "," if self.platform.has_settings() => {
                    // Opening a window may spin the event loop; do it outside this borrow.
                    let platform = self.platform.clone();
                    self.platform.run_after(0.0, Box::new(move || platform.open_settings()));
                }
                _ => return false,
            },
        }
        true
    }

    fn context_menu(&mut self) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        let media = &self.model.deck.media;
        if media.has_player() || media.has_track() {
            let player = media.clone();
            entries.push(MenuEntry::action(if media.is_playing() { "Pause" } else { "Play" }, move || player.toggle()).shortcut(" "));
            if media.has_track() {
                let player = media.clone();
                entries.push(MenuEntry::action("Previous track", move || player.previous()));
                let player = media.clone();
                entries.push(MenuEntry::action("Next track", move || player.next()));
            }
            if let Some(app) = media.app_name() {
                let media = media.clone();
                entries.push(MenuEntry::action(format!("Switch to {app}"), move || media.show_app()));
            }
            entries.push(MenuEntry::separator());
        }

        let placement_start = entries.len();
        if self.model.dock != Dock::Menubar && self.policy.can_tuck() {
            let title = match (self.model.vinyl, self.model.dock == Dock::Compact) {
                (true, true) => "Mount player",
                (true, false) => "Compact player",
                (false, true) => "Restore overlay",
                (false, false) => "Tuck into edge",
            };
            entries.push(self.entry(title, Self::toggle_stash).shortcut("h"));
        }
        if self.model.dock.is_mounted() {
            entries.push(self.entry("Detach from edge", Self::detach));
        }
        if self.policy.can_live_in_menubar() {
            let home = self.platform.status_area_name();
            let title = if self.model.dock == Dock::Menubar { format!("Move out of {home}") } else { format!("Keep in {home}") };
            entries.push(self.entry(title, Self::toggle_menubar).shortcut("m"));
        }
        if entries.len() > placement_start {
            entries.push(MenuEntry::separator());
        }
        if self.platform.has_settings() {
            let platform = self.platform.clone();
            entries.push(MenuEntry::action("Settings…", move || platform.open_settings()).shortcut(","));
        } else {
            let flags = &self.model.flags;
            let start = entries.len();
            for f in flags.settings().filter(|&f| flags.visible(f)) {
                let settings = flags.clone();
                let mut item = MenuEntry::action(f.title_on(flags.platform), move || settings.toggle(f)).checked(flags.is_on(f));
                if f == FeatureFlag::VINYL {
                    item = item.shortcut("v");
                } else if f == FeatureFlag::PICTURE_DISC {
                    item = item.shortcut("p");
                }
                entries.push(item);
            }
            if flags.any_changed() {
                let flags = flags.clone();
                entries.push(MenuEntry::action("Reset all", move || flags.reset_all()));
            }
            if entries.len() > start {
                entries.push(MenuEntry::separator());
            }
        }
        let platform = self.platform.clone();
        entries.push(MenuEntry::action("Quit", move || platform.quit()).shortcut("q"));
        entries
    }
}
