use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use overlay_core::media::epoch_now;
use overlay_core::*;

struct FakeMedia {
    info: RefCell<TrackInfo>,
    playing: Cell<bool>,
    duration: Cell<f64>,
    elapsed: Cell<f64>,
    seeks: RefCell<Vec<f64>>,
    toggles: Cell<usize>,
}

impl FakeMedia {
    fn new() -> Rc<FakeMedia> {
        Rc::new(FakeMedia {
            info: RefCell::new(TrackInfo::nothing()),
            playing: Cell::new(true),
            duration: Cell::new(200.0),
            elapsed: Cell::new(50.0),
            seeks: RefCell::new(vec![]),
            toggles: Cell::new(0),
        })
    }
}

impl MediaController for FakeMedia {
    fn info(&self) -> TrackInfo {
        self.info.borrow().clone()
    }
    fn app_name(&self) -> Option<String> {
        Some("Fake".into())
    }
    fn is_playing(&self) -> bool {
        self.playing.get()
    }
    fn duration(&self) -> f64 {
        self.duration.get()
    }
    fn elapsed(&self) -> f64 {
        self.elapsed.get()
    }
    fn toggle(&self) {
        self.toggles.set(self.toggles.get() + 1)
    }
    fn next(&self) {}
    fn previous(&self) {}
    fn seek(&self, seconds: f64) {
        self.seeks.borrow_mut().push(seconds)
    }
    fn show_app(&self) {}
}

#[test]
fn hand_on_the_record_winds_the_track() {
    let media = FakeMedia::new();
    let mut deck = Deck::new(media.clone());
    deck.grab();
    deck.turn(2.0 * PI); // one full turn forward
    deck.release();
    assert_eq!(*media.seeks.borrow().last().unwrap(), 50.0 + Deck::SECONDS_PER_TURN);
}

#[test]
fn model_follows_track_changes() {
    let media = FakeMedia::new();
    let mut model = Model::new(media.clone(), Rc::new(SilentAudio));
    *media.info.borrow_mut() = TrackInfo::new("Song", "Band", None);
    model.tick(1.0 / 60.0, Vector::ZERO, None, None);
    assert_eq!(model.info.title, "Song");
    assert!(model.disc_angle > 0.0); // playing, so the record turns
}

#[test]
fn stylus_stays_in_the_groove_through_a_short_track() {
    let media = FakeMedia::new();
    media.duration.set(15.0);
    media.elapsed.set(0.0);
    *media.info.borrow_mut() = TrackInfo::new("Short", "Band", None);
    let mut model = Model::new(media.clone(), Rc::new(SilentAudio));
    model.vinyl = true;
    model.arm_travel.x = turntable::stylus(0.0);
    model.arm_lift.x = 0.0; // already playing
    let dt = 1.0 / 60.0;
    let mut highest: f64 = 0.0;
    for i in 0..(14.0 / dt) as usize {
        media.elapsed.set(i as f64 * dt);
        model.tick(dt, Vector::ZERO, None, None);
        highest = highest.max(model.arm_lift.x);
    }
    assert!(highest < 0.05, "{highest}"); // a fast glide isn't a jump: the arm stays down
}

#[test]
fn clock_extrapolates_while_playing() {
    let mut c = PlaybackClock::new();
    c.duration = 100.0;
    c.report(10.0, Some(epoch_now() - 2.0));
    assert_eq!(c.elapsed(), 10.0);
    c.playing = true;
    assert!((c.elapsed() - 12.0).abs() < 0.1);
    assert_eq!(c.clamp_seek(500.0), 99.5);
}

#[test]
fn tab_hit_testing() {
    use tab_layout::Item;
    assert_eq!(tab_layout::item_at_y(0.0), Some(Item::Play));
    assert_eq!(tab_layout::item_at_y(-58.0), Some(Item::Disc));
    assert_eq!(tab_layout::item_at_y(45.0), None);
}

// MARK: turntable

#[test]
fn local_and_screen_round_trip() {
    for angle in [0.0, PI / 2.0, PI, -PI / 2.0, 0.7] {
        let p = turntable::local(turntable::screen(31.0, 112.0, angle), angle);
        assert!((p.along - 31.0).abs() < 1e-9 && (p.out - 112.0).abs() < 1e-9);
    }
}

#[test]
fn body_on_top_sits_above_the_record() {
    let v = turntable::screen(0.0, turntable::BODY_MID, PI / 2.0);
    assert!(v.dx.abs() < 1e-9 && v.dy > 0.0);
    const { assert!(turntable::BODY_INNER > metrics::DISC_RADIUS && turntable::BODY_OUTER > turntable::BODY_INNER) };
    assert!(turntable::hits_body(v, PI / 2.0));
    assert!(!turntable::hits_body(v, 0.0));
}

#[test]
fn arm_tracks_the_pressing_and_inverts_pointer_motion_on_every_side() {
    use turntable::*;
    let parked = pickup(arm_angle(REST));
    assert!((parked.out - PIVOT.out).abs() < 1e-8);
    for angle in [0.0, PI / 2.0, PI, -PI / 2.0, 0.7] {
        let bearing = screen(PIVOT.along, PIVOT.out, angle);
        assert!(hits_body(bearing, angle));
        assert!(!hits_arm(bearing, angle, REST));
        assert!(hits_arm(screen(0., PIVOT.out, angle), angle, REST));
        for i in 0..=100 {
            let radius = stylus(i as f64 / 100.);
            let head = pickup(arm_angle(radius));
            assert!((head.along.hypot(head.out) - radius).abs() < 1e-8);
            assert!(hits_arm(screen(head.along, head.out, angle), angle, radius));
            assert!(!hits_arm(Vector::ZERO, angle, radius));
            assert!(!hits_arm(bearing, angle, radius));
            let delta = screen(head.along - parked.along, head.out - parked.out, angle);
            assert!((cue_radius(REST, delta, angle) - radius).abs() < 1e-8);
        }
    }
}

#[test]
fn motor_sits_clear_of_the_platter() {
    let d = turntable::PULLEY_ALONG.hypot(turntable::PULLEY_OUT);
    assert!(d - turntable::PULLEY_RADIUS > turntable::PLATTER_RADIUS);
    assert!(turntable::hits_pulley(turntable::screen(turntable::PULLEY_ALONG, turntable::PULLEY_OUT, 0.0), 0.0));
}

#[test]
fn front_buttons_are_separate_targets() {
    use turntable::*;
    for i in 0..2 {
        let v = screen(button_along(i), DIAL_OUT, PI / 2.0);
        assert_eq!(button(v, PI / 2.0), Some(i));
    }
    assert_eq!(button(screen(0.0, DIAL_OUT, PI / 2.0), PI / 2.0), None);
    // The parked headshell must remain draggable beside Next.
    assert_eq!(button(screen(PIVOT.along + REACH, PIVOT.out, PI / 2.0), PI / 2.0), None);
}

#[test]
fn dial_sits_inside_its_pocket() {
    use turntable::*;
    const { assert!(DIAL_OUT - DIAL_RADIUS > BODY_INNER) };
    const { assert!(DIAL_OUT + DIAL_RADIUS < BODY_OUTER) };
}

#[test]
fn stiff_spring_stays_stable_on_slow_frames() {
    let mut sp = Spring::new(0.0);
    let mut peak: f64 = 0.0;
    for _ in 0..60 {
        sp.step(5.0, 1.0 / 20.0, 30.0, 1.0);
        peak = peak.max(sp.x.abs());
    }
    assert!(peak <= 5.0001);
    assert!((sp.x - 5.0).abs() < 0.01);
}

#[test]
fn arm_drop_boundary_sits_between_outer_groove_and_rim() {
    use turntable::*;
    const { assert!(DROP_LIMIT > GROOVE_OUTER) };
    const { assert!(DROP_LIMIT < metrics::DISC_RADIUS) };
    const { assert!(REST > DROP_LIMIT) };
}

#[test]
fn progress_maps_across_the_grooves() {
    assert!((turntable::progress(turntable::stylus(0.25)) - 0.25).abs() < 1e-9);
    assert!(turntable::stylus(0.0) > turntable::stylus(1.0));
}

// MARK: controller, on a fake platform

struct FakeSurface {
    visible: Cell<bool>,
    through: Cell<bool>,
    origin: Cell<Point>,
    scale: Cell<f64>,
}

impl OverlaySurface for FakeSurface {
    fn set_input(&self, _input: InputRef) {}
    fn is_visible(&self) -> bool {
        self.visible.get()
    }
    fn passes_clicks_through(&self) -> bool {
        self.through.get()
    }
    fn set_passes_clicks_through(&self, on: bool) {
        self.through.set(on)
    }
    fn set_level(&self, _level: SurfaceLevel) {}
    fn prefers_dark(&self) -> bool {
        false
    }
    fn set_scale(&self, scale: f64) {
        self.scale.set(scale);
    }
    fn set_origin(&self, p: Point) {
        self.origin.set(p)
    }
    fn show(&self) {
        self.visible.set(true)
    }
    fn hide(&self) {
        self.visible.set(false)
    }
    fn set_cursor(&self, _c: PointerCursor) {}
}

type Tick = Box<dyn FnMut(f64)>;

struct FakePlatform {
    settings: Cell<bool>,
    second_display: Cell<Option<Rect>>,
    mouse: Cell<Point>,
    prefs: Rc<MemoryPreferences>,
    tick: RefCell<Option<Tick>>,
}

impl Platform for FakePlatform {
    fn has_settings(&self) -> bool {
        self.settings.get()
    }
    fn capabilities(&self) -> PlatformCapabilities {
        let mut c = PlatformCapabilities::ALL;
        c.status_area = false;
        c
    }
    fn displays(&self) -> Vec<Display> {
        let f = Rect::new(0.0, 0.0, 1440.0, 900.0);
        let mut screens = vec![Display { frame: f, visible_frame: Rect::new(0.0, 0.0, 1440.0, 875.0), menu_bar_bottom: Some(875.0) }];
        if let Some(frame) = self.second_display.get() {
            screens.push(Display { frame, visible_frame: frame, menu_bar_bottom: None });
        }
        screens
    }
    fn mouse_location(&self) -> Point {
        self.mouse.get()
    }
    fn preferences(&self) -> Rc<dyn PreferenceStore> {
        self.prefs.clone()
    }
    fn make_media(&self) -> Rc<dyn MediaController> {
        Rc::new(NullMedia)
    }
    fn make_audio(&self) -> Rc<dyn AudioSource> {
        Rc::new(SilentAudio)
    }
    fn make_status_item(&self) -> Option<Box<dyn StatusAreaItem>> {
        None
    }
    fn monitor_clicks_elsewhere(&self, _handler: Box<dyn Fn()>) -> Option<Token> {
        None
    }
    fn start_frame_clock(&self, tick: Box<dyn FnMut(f64)>) {
        *self.tick.borrow_mut() = Some(tick);
    }
    fn run_after(&self, _delay: f64, f: Box<dyn FnOnce()>) {
        f()
    }
    fn quit(&self) {}
}

fn rig() -> (ControllerRef, Rc<FakePlatform>, Rc<FakeSurface>, Rc<FakeMedia>) {
    let platform = Rc::new(FakePlatform { second_display: Cell::new(None), settings: Cell::new(true), mouse: Cell::new(Point::ZERO), prefs: Rc::new(MemoryPreferences::new()), tick: RefCell::new(None) });
    let surface = Rc::new(FakeSurface {
        visible: Cell::new(false),
        through: Cell::new(false),
        origin: Cell::new(Point::ZERO),
        scale: Cell::new(1.0),
    });
    let media = FakeMedia::new();
    let mut model = Model::new(media.clone(), Rc::new(SilentAudio));
    model.flags = Rc::new(FeatureFlags::with(platform.prefs.clone(), PlatformKind::MacOS, FeatureFlag::ALL.to_vec(), &Default::default()));
    let c = OverlayController::new(model, platform.clone(), surface.clone());
    (c, platform, surface, media)
}

fn run_frames(p: &FakePlatform, from: f64, n: usize) -> f64 {
    let mut t = from;
    for _ in 0..n {
        t += 1.0 / 60.0;
        (p.tick.borrow_mut().as_mut().unwrap())(t);
    }
    t
}

#[test]
fn controller_starts_visible_near_the_right_edge() {
    let (c, p, s, _) = rig();
    assert!(s.visible.get());
    run_frames(&p, 0.0, 5);
    let center = c.borrow().center();
    assert!(center.x > 1200.0 && center.x < 1440.0);
    // The pointer is far away: clicks fall through.
    assert!(s.through.get());
}

#[test]
fn clicking_the_label_toggles_play_and_flicking_tucks_it() {
    let (c, p, _s, media) = rig();
    run_frames(&p, 0.0, 2);
    let center = c.borrow().center();
    let on_label = pt(center.x - 60.0, center.y - 20.0); // inside the label ring, clear of the deck on top
    {
        let mut c = c.borrow_mut();
        c.pointer_down(PointerEvent { location: on_label, timestamp: 1.0, alt_held: false });
        c.pointer_up(PointerEvent { location: on_label, timestamp: 1.05, alt_held: false });
    }
    assert_eq!(media.toggles.get(), 1);

    // Pick it up by the hub and throw it right.
    {
        let mut c = c.borrow_mut();
        c.pointer_down(PointerEvent { location: center, timestamp: 2.0, alt_held: false });
        for i in 1..=5 {
            let q = pt(center.x + 40.0 * i as f64, center.y);
            c.pointer_dragged(PointerEvent { location: q, timestamp: 2.0 + 0.01 * i as f64, alt_held: false });
        }
        c.pointer_up(PointerEvent { location: pt(center.x + 200.0, center.y), timestamp: 2.06, alt_held: false });
    }
    assert_eq!(c.borrow().model.dock, Dock::Right);
}

#[test]
fn context_menu_keeps_track_metadata_and_settings_out_of_the_action_list() {
    let (c, p, _, media) = rig();
    *media.info.borrow_mut() = TrackInfo::new("A very long title ".repeat(60), "Artist", None);
    run_frames(&p, 0.0, 1);
    let menu = c.borrow_mut().context_menu();
    let titles: Vec<_> = menu.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["Pause", "Previous track", "Next track", "Switch to Fake", "", "Tuck into edge", "", "Settings…", "Quit"]);
    menu[0].activate();
    assert_eq!(media.toggles.get(), 1);
}

#[test]
fn fallback_menu_shows_each_setting_once_and_respects_dependencies() {
    let (c, p, _, _) = rig();
    p.settings.set(false);
    run_frames(&p, 0.0, 1);
    let menu = c.borrow_mut().context_menu();
    assert!(!menu.iter().any(|e| e.title == "Next track"));
    let mut vinyl = menu.iter().filter(|e| e.shortcut.as_deref() == Some("v"));
    let item = vinyl.next().unwrap();
    assert!(item.checked && vinyl.next().is_none());
    item.activate();
    run_frames(&p, 1.0, 1);
    assert!(!c.borrow().model.vinyl);
    assert!(!c.borrow_mut().context_menu().iter().any(|e| e.title == "Picture disc"));
}

#[test]
fn desktop_without_a_status_area_has_no_card_settings() {
    let (_, p, _, _) = rig();
    let flags = FeatureFlags::for_platform(&*p);
    assert!(!flags.available().contains(&FeatureFlag::MENUBAR_CARD));
    assert!(!flags.is_on(FeatureFlag::LIQUID_GLASS));
}

#[test]
fn menu_without_a_player_starts_with_overlay_actions() {
    let (c, _, _, _) = rig();
    c.borrow_mut().model.deck.media = Rc::new(NullMedia);
    let menu = c.borrow_mut().context_menu();
    assert_eq!(menu[0].title, "Tuck into edge");
    assert!(!menu.iter().any(|e| e.shortcut.as_deref() == Some("d")));
}

#[test]
fn picture_disc_starts_on_and_remembers_the_shortcut_choice() {
    let (c, p, _, _) = rig();
    run_frames(&p, 0.0, 1);
    let mut c = c.borrow_mut();
    assert!(c.model.picture_disc);
    assert!(c.key(KeyPress::Character("p".into())));
    assert!(!c.model.picture_disc);
    assert_eq!(p.prefs.value("flag.pictureDisc"), Some(false));
    c.toggle_vinyl();
    c.toggle_vinyl();
    assert!(!c.model.picture_disc);
    assert!(c.key(KeyPress::Character("p".into())));
    assert!(c.model.picture_disc);
    assert_eq!(p.prefs.value("flag.pictureDisc"), None);
}


#[test]
fn hardware_clicks_leave_playback_alone() {
    use turntable::*;
    let (controller, _, _, media) = rig();
    let mut c = controller.borrow_mut();
    for (x, y) in [(DIAL_ALONG, DIAL_OUT), (PULLEY_ALONG, PULLEY_OUT), (PIVOT.along + REACH, PIVOT.out)] {
        let location = pt(c.center().x + x, c.center().y + y);
        assert!(c.hit(location));
        c.pointer_down(PointerEvent { location, timestamp: 1., alt_held: false });
        c.pointer_up(PointerEvent { location, timestamp: 1.1, alt_held: false });
    }
    assert_eq!(media.toggles.get(), 0);
    assert!(media.seeks.borrow().is_empty());
}

#[test]
fn cueing_a_paused_record_preserves_pause_and_empty_space_cancels() {
    use turntable::*;
    let (controller, platform, _, media) = rig();
    media.playing.set(false);
    *media.info.borrow_mut() = TrackInfo::new("Song", "Band", None);
    run_frames(&platform, 0., 120);
    let mut c = controller.borrow_mut();
    let center = c.center();
    let event = |radius, timestamp| {
        let head = pickup(arm_angle(radius));
        PointerEvent { location: pt(center.x + head.along, center.y + head.out), timestamp, alt_held: false }
    };
    for target in [(DROP_LIMIT + REST) / 2., stylus(0.7)] {
        let from = c.model.arm_travel.x;
        c.pointer_down(event(from, 3.));
        c.pointer_dragged(event(target, 3.2));
        c.pointer_up(event(target, 3.3));
    }
    let seeks = media.seeks.borrow();
    assert_eq!(seeks.len(), 1);
    assert!((seeks[0] - 140.).abs() < 0.01);
    assert_eq!(media.toggles.get(), 0);
    assert!(!c.model.arm_parked);
}

#[test]
fn wall_mounts_on_all_sides_and_releases_without_starting_music() {
    for target in [pt(90., 400.), pt(1350., 400.), pt(720., 90.), pt(720., 785.)] {
        let (controller, platform, _, media) = rig();
        media.playing.set(false);
        let mut time = run_frames(&platform, 0., 5);
        for (location, mounted) in [(target, true), (pt(720., 450.), false)] {
            {
                let mut c = controller.borrow_mut();
                let start = c.center();
                c.pointer_down(PointerEvent { location: start, timestamp: time, alt_held: false });
                c.pointer_dragged(PointerEvent { location, timestamp: time + 2., alt_held: false });
                c.pointer_up(PointerEvent { location, timestamp: time + 2.1, alt_held: false });
            }
            time = run_frames(&platform, time + 2.1, 120);
            let c = controller.borrow();
            assert_eq!(c.model.dock, Dock::Free);
            assert_eq!(c.model.wall_mounted, mounted);
            assert_eq!(media.toggles.get(), 0);
            if mounted {
                assert!(c.model.arm_travel.x < turntable::DROP_LIMIT);
            }
        }
    }
}

#[test]
fn shift_scroll_resizes_without_seeking_and_remembers_the_scale() {
    let (c, p, surface, _) = rig();
    let flags = c.borrow().model.flags.clone();
    let wheel = ScrollEvent { dx: 0.0, dy: 1.0, precise: false, shift_held: true };
    c.borrow_mut().scrolled(wheel);
    run_frames(&p, 0.0, 1);
    assert_eq!(surface.scale.get(), 1.05);
    assert!(!c.borrow().model.hand_on);
    assert_eq!(FeatureFlags::new(p.prefs.clone()).scale_percent(), 105);

    flags.set(FeatureFlag::SCROLL_TO_WIND, false);
    let swipe = ScrollEvent { dx: -12.0, dy: 0.5, precise: true, shift_held: true };
    c.borrow_mut().scrolled(swipe);
    assert_eq!(flags.scale_percent(), 105);
    c.borrow_mut().scrolled(swipe);
    assert_eq!(flags.scale_percent(), 100);
    assert_eq!(p.prefs.integer("overlayScale"), None);

    flags.reset_all();
    c.borrow_mut().scrolled(ScrollEvent { shift_held: false, ..wheel });
    assert!(c.borrow().model.hand_on);
    assert_eq!(flags.scale_percent(), 100);
}

#[test]
fn scaled_deck_buttons_disc_and_tab_follow_their_drawn_positions() {
    let (c, p, surface, _) = rig();
    let flags = c.borrow().model.flags.clone();
    flags.set_scale_percent(300);
    let t = run_frames(&p, 0.0, 90);
    assert_eq!(surface.scale.get(), 2.0);
    let center = c.borrow().center();
    let angle = c.borrow().model.deck_angle.x;
    let key = center + turntable::screen(turntable::button_along(1), turntable::DIAL_OUT, angle) * 2.0;
    assert!(c.borrow().hit(key));
    let press = PointerEvent { location: key, timestamp: t, alt_held: false };
    c.borrow_mut().pointer_down(press);
    assert_eq!(c.borrow().model.pressed_deck_button, Some(1));
    c.borrow_mut().pointer_up(press);

    flags.set(FeatureFlag::VINYL, false);
    let t = run_frames(&p, t, 2);
    assert!(c.borrow().hit(center + vec2(-150.0, 0.0)));
    c.borrow_mut().toggle_stash();
    let t = run_frames(&p, t, 90);
    assert!(c.borrow().hit(pt(1430.0, center.y)));
    flags.set_scale_percent(0);
    run_frames(&p, t, 90);
    assert_eq!(surface.scale.get(), 0.5);
    assert!(c.borrow().hit(pt(1430.0, center.y)));
    assert!(!c.borrow().hit(pt(1410.0, center.y)));
}

#[test]
fn resizing_during_a_tuck_keeps_the_tab_on_its_original_monitor() {
    let (c, p, _, _) = rig();
    p.second_display.set(Some(Rect::new(1440.0, 0.0, 1440.0, 900.0)));
    let center = c.borrow().center();
    let mut e = PointerEvent { location: center, timestamp: 1.0, alt_held: true };
    c.borrow_mut().pointer_down(e);
    e.location.x = 1438.0;
    e.timestamp += 0.01;
    c.borrow_mut().pointer_dragged(e);
    c.borrow_mut().pointer_up(e);
    let mut t = 0.0;
    for _ in 0..60 {
        t = run_frames(&p, t, 1);
        let x = c.borrow().center().x;
        if x > 1440.0 + c.borrow().policy.hide_distance() + 1.0 {
            break;
        }
    }
    assert!(c.borrow().center().x > 1440.0 + c.borrow().policy.hide_distance() + 1.0);
    c.borrow_mut().scrolled(ScrollEvent { dx: 0.0, dy: 1.0, precise: false, shift_held: true });
    run_frames(&p, t, 90);
    assert!(c.borrow().hit(pt(1430.0, center.y)));
}

#[test]
fn dragging_a_scaled_tab_to_a_stacked_monitor_uses_the_drop_position() {
    let (c, p, _, _) = rig();
    p.second_display.set(Some(Rect::new(0.0, 900.0, 1440.0, 900.0)));
    c.borrow().model.flags.set_scale_percent(150);
    let t = run_frames(&p, 0.0, 2);
    c.borrow_mut().toggle_stash();
    let t = run_frames(&p, t, 90);
    let mut e = PointerEvent { location: pt(1430.0, c.borrow().center().y), timestamp: t, alt_held: false };
    c.borrow_mut().pointer_down(e);
    e.location.y = 1200.0;
    e.timestamp += 0.5;
    c.borrow_mut().pointer_dragged(e);
    c.borrow_mut().pointer_up(e);
    run_frames(&p, t, 90);
    assert!(c.borrow().hit(e.location));
}

#[test]
fn wall_scaling_keeps_the_platter_flush_on_every_frame() {
    for (location, normal) in [
        (pt(1350., 400.), vec2(1., 0.)),
        (pt(90., 400.), vec2(-1., 0.)),
        (pt(720., 90.), vec2(0., -1.)),
        (pt(720., 785.), vec2(0., 1.)),
    ] {
        let (c, p, surface, _) = rig();
        let start = c.borrow().center();
        c.borrow_mut().pointer_down(PointerEvent { location: start, timestamp: 1., alt_held: false });
        c.borrow_mut().pointer_dragged(PointerEvent { location, timestamp: 3., alt_held: false });
        c.borrow_mut().pointer_up(PointerEvent { location, timestamp: 3.1, alt_held: false });
        let mut t = run_frames(&p, 3.1, 180);
        assert!(c.borrow().model.wall_mounted);
        let pivot = c.borrow().center() + normal * turntable::PLATTER_RADIUS;
        // A press can arrive between Shift-scroll and the frame that applies the new scale.
        c.borrow_mut().scrolled(ScrollEvent { dx: 0., dy: 1., precise: false, shift_held: true });
        let press = PointerEvent { location: c.borrow().center(), timestamp: t, alt_held: false };
        c.borrow_mut().pointer_down(press);
        t = run_frames(&p, t, 1);
        c.borrow_mut().pointer_dragged(PointerEvent { timestamp: t, ..press });
        c.borrow_mut().pointer_up(PointerEvent { timestamp: t, ..press });
        assert!((c.borrow().center() + normal * (turntable::PLATTER_RADIUS * 1.05)).distance(pivot) < 0.001);

        // A stationary hand on the platter must not turn it as its centre moves.
        let label = c.borrow().center() + turntable::screen(-45., 30., c.borrow().model.deck_angle_goal);
        let hand = PointerEvent { location: label, timestamp: t, alt_held: false };
        c.borrow_mut().scrolled(ScrollEvent { dx: 0., dy: 1., precise: false, shift_held: true });
        c.borrow_mut().pointer_down(hand);
        assert!(c.borrow().model.hand_on);
        let position = c.borrow().model.deck.position();
        t = run_frames(&p, t, 1);
        c.borrow_mut().pointer_dragged(PointerEvent { timestamp: t, ..hand });
        assert_eq!(c.borrow().model.deck.position(), position);
        c.borrow_mut().pointer_up(PointerEvent { timestamp: t, ..hand });

        for percent in [150, 200, 50, 100] {
            c.borrow().model.flags.set_scale_percent(percent);
            t = run_frames(&p, t, 1);
            let rim = c.borrow().center() + normal * (turntable::PLATTER_RADIUS * surface.scale.get());
            assert!(rim.distance(pivot) < 0.001, "{percent}%: {rim:?} moved from {pivot:?}");
        }
    }
}
