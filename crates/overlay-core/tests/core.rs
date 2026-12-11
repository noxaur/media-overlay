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
    const { assert!(turntable::BODY_INNER < metrics::DISC_RADIUS && turntable::BODY_OUTER > metrics::DISC_RADIUS) };
    assert!(turntable::hits_body(v, PI / 2.0));
    assert!(!turntable::hits_body(v, 0.0));
}

#[test]
fn arm_is_grabbable_at_its_headshell() {
    let s = turntable::stylus(0.4);
    assert!(turntable::hits_arm(turntable::screen(s, 0.0, 0.0), 0.0, s));
    assert!(!turntable::hits_arm(Vector::ZERO, 0.0, s));
}

#[test]
fn motor_sits_clear_of_the_platter() {
    let d = turntable::KNOB_ALONG.hypot(turntable::KNOB_OUT);
    assert!(d - turntable::KNOB_RADIUS > turntable::PLATTER_RADIUS);
    assert!(turntable::hits_knob(turntable::screen(turntable::KNOB_ALONG, turntable::KNOB_OUT, 0.0), 0.0));
}

#[test]
fn front_buttons_are_separate_targets() {
    use turntable::*;
    for i in 0..2 {
        let v = screen(button_along(i), BODY_INNER + 1.8 + KEY_LIFT + KEY_HEIGHT / 2.0, PI / 2.0);
        assert_eq!(button(v, PI / 2.0), Some(i));
    }
    assert_eq!(button(screen(0.0, BODY_INNER + 1.8 + KEY_LIFT, PI / 2.0), PI / 2.0), None);
    // The parked carriage, in the slot below the keys, is still the arm's, not a key.
    assert_eq!(button(screen(CARRIAGE_REST, BODY_INNER, PI / 2.0), PI / 2.0), None);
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
        vec![Display { frame: f, visible_frame: Rect::new(0.0, 0.0, 1440.0, 875.0), menu_bar_bottom: Some(875.0) }]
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
    let platform = Rc::new(FakePlatform { settings: Cell::new(true), mouse: Cell::new(Point::ZERO), prefs: Rc::new(MemoryPreferences::new()), tick: RefCell::new(None) });
    let surface = Rc::new(FakeSurface {
        visible: Cell::new(false),
        through: Cell::new(false),
        origin: Cell::new(Point::ZERO),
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
