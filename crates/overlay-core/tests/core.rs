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
    likes_enabled: Cell<bool>,
    spotify: Cell<bool>,
    access_requests: Cell<usize>,
    actions: RefCell<Vec<&'static str>>,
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
            likes_enabled: Cell::new(false),
            spotify: Cell::new(false),
            access_requests: Cell::new(0),
            actions: RefCell::new(vec![]),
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
    fn next(&self) {
        self.actions.borrow_mut().push("next")
    }
    fn previous(&self) {
        self.actions.borrow_mut().push("previous")
    }
    fn request_like_access(&self) {
        self.access_requests.set(self.access_requests.get() + 1);
    }
    fn can_toggle_like(&self) -> bool {
        self.likes_enabled.get()
    }
    fn toggle_like(&self) {
        self.actions.borrow_mut().push("like")
    }
    fn seek(&self, seconds: f64) {
        self.seeks.borrow_mut().push(seconds)
    }
    fn play_spotify(&self, item: spotify::SpotifyDrop) {
        assert_eq!(item.resolve().as_deref(), Some("spotify:artist:1VfZ7ea6UA8spw6YSbNGYM"));
        self.actions.borrow_mut().push("play Spotify");
    }
    fn show_app(&self) {
        self.actions.borrow_mut().push("open")
    }
    fn is_spotify(&self) -> bool {
        self.spotify.get()
    }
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
    let full = KeyRow::new(&[DeckKey::Spotify, DeckKey::Heart]);
    let order = [DeckKey::Next, DeckKey::Previous, DeckKey::Heart, DeckKey::Spotify];
    for (slot, key) in order.into_iter().enumerate() {
        let v = screen(slot_along(slot), DIAL_OUT, PI / 2.0);
        assert_eq!(button(v, PI / 2.0, &full), Some((slot, key)));
    }
    let plain = KeyRow::new(&[]);
    assert_eq!(button(screen(slot_along(2), DIAL_OUT, PI / 2.0), PI / 2.0, &plain), None);
    // The parked headshell must remain draggable beside Next.
    assert_eq!(button(screen(PIVOT.along + REACH, PIVOT.out, PI / 2.0), PI / 2.0, &full), None);
}

#[test]
fn extra_keys_fit_between_the_grille_and_the_bearing() {
    use turntable::*;
    // The volume grille sits about 61 drawing units toward the dial; the last key's edge stays clear of it.
    assert!(slot_along(MAX_KEYS - 1) - KEY_WIDTH / 2.0 > -50.0 * UNIT);
    assert!(slot_along(0) + KEY_WIDTH / 2.0 < PIVOT.along.abs());
}

#[test]
fn keys_follow_screen_reading_order_with_optional_keys_first() {
    use turntable::*;
    let sub = |a: Vector, b: Vector| vec2(a.dx - b.dx, a.dy - b.dy);
    let row = KeyRow::new(&[DeckKey::Spotify, DeckKey::Heart]);
    for step in -64..64 {
        // Avoid the exact diagonals, where the reading direction hands over.
        let angle = (step as f64 + 0.37) * PI / 32.0;
        let at = |key| screen(slot_along(row.slot_of(key, angle).unwrap()), DIAL_OUT, angle);
        // Screen reading order: left to right on a level cabinet, top to bottom on an upright one (y up).
        let first = |a: Vector, b: Vector| {
            let d = sub(b, a);
            if legend_turn(angle) % 2 == 1 { d.dx > 0.0 } else { d.dy < 0.0 }
        };
        assert!(first(at(DeckKey::Spotify), at(DeckKey::Heart)), "angle {angle}: Spotify after the heart");
        assert!(first(at(DeckKey::Heart), at(DeckKey::Previous)), "angle {angle}: heart after previous");
        assert!(first(at(DeckKey::Previous), at(DeckKey::Next)), "angle {angle}: next before previous");
    }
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

struct FakeSurface {
    visible: Cell<bool>,
    through: Cell<bool>,
    origin: Cell<Point>,
    display_point: Cell<Point>,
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
    fn set_origin(&self, p: Point, display_point: Point) {
        self.display_point.set(display_point);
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

#[derive(Default)]
struct FakeStatus {
    click: RefCell<Option<Box<dyn Fn()>>>,
    highlighted: Cell<bool>,
}

struct FakeItem(Rc<FakeStatus>);

impl StatusAreaItem for FakeItem {
    fn anchor(&self) -> Option<Point> {
        Some(pt(720., 890.))
    }
    fn set_highlighted(&self, on: bool) {
        self.0.highlighted.set(on);
    }
    fn set_on_click(&self, click: Box<dyn Fn()>) {
        *self.0.click.borrow_mut() = Some(click);
    }
    fn set_on_context_menu(&self, _: Box<dyn Fn() -> Vec<MenuEntry>>) {}
}

struct SteppedVolume(Rc<Cell<f64>>);

impl OutputVolume for SteppedVolume {
    fn level(&self) -> Option<f64> {
        Some(self.0.get())
    }
    fn set(&self, level: f64) {
        self.0.set((level * 10.).round() / 10.);
    }
}

#[derive(Default)]
struct FakePlatform {
    status: Rc<FakeStatus>,
    pointer_reads: Cell<usize>,
    display_reads: Cell<usize>,
    click_away: RefCell<Option<Box<dyn Fn()>>>,
    monitor: RefCell<std::rc::Weak<()>>,
    volume_requests: Cell<usize>,
    volume: RefCell<Option<Rc<Cell<f64>>>>,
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
        self.display_reads.set(self.display_reads.get() + 1);
        let f = Rect::new(0.0, 0.0, 1440.0, 900.0);
        let mut screens = vec![Display { frame: f, visible_frame: Rect::new(0.0, 0.0, 1440.0, 875.0), menu_bar_bottom: Some(875.0) }];
        if let Some(frame) = self.second_display.get() {
            screens.push(Display { frame, visible_frame: frame, menu_bar_bottom: None });
        }
        screens
    }
    fn mouse_location(&self) -> Point {
        self.pointer_reads.set(self.pointer_reads.get() + 1);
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
    fn make_volume(&self) -> Option<Box<dyn OutputVolume>> {
        self.volume_requests.set(self.volume_requests.get() + 1);
        Some(Box::new(SteppedVolume(self.volume.borrow().clone()?)))
    }
    fn make_status_item(&self) -> Option<Box<dyn StatusAreaItem>> {
        Some(Box::new(FakeItem(self.status.clone())))
    }
    fn monitor_clicks_elsewhere(&self, handler: Box<dyn Fn()>) -> Option<Token> {
        let token = Rc::new(());
        self.monitor.replace(Rc::downgrade(&token));
        self.click_away.replace(Some(handler));
        Some(Box::new(token))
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
    let platform = Rc::new(FakePlatform { settings: Cell::new(true), ..Default::default() });
    let surface = Rc::new(FakeSurface {
        visible: Cell::new(false),
        through: Cell::new(false),
        origin: Cell::new(Point::ZERO),
        display_point: Cell::new(Point::ZERO),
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
fn high_refresh_frames_preserve_elapsed_model_time() {
    let (controller, platform, _, _) = rig();
    let mut tick = platform.tick.borrow_mut();
    let frame = tick.as_mut().unwrap();
    frame(1.0);
    let start = controller.borrow().model.t;
    for i in 1..=359 {
        frame(1.0 + f64::from(i) / 359.0);
    }
    assert!((controller.borrow().model.t - start - 1.0).abs() < 1e-9);
}

#[test]
fn controller_starts_visible_near_the_right_edge() {
    let (c, p, s, _) = rig();
    assert!(s.visible.get());
    run_frames(&p, 0.0, 5);
    let center = c.borrow().center();
    assert!(center.x > 1200.0 && center.x < 1440.0);
    assert!(s.through.get());
}

#[test]
fn hidden_surface_keeps_time_and_resumes_hit_testing_on_show() {
    let (controller, platform, surface, _) = rig();
    surface.hide();
    let time = run_frames(&platform, 0.0, 10);
    assert!(controller.borrow().model.t > 0.15);
    assert!(!surface.through.get());
    surface.show();
    run_frames(&platform, time, 1);
    assert!(surface.through.get());
}

#[test]
fn clicking_the_label_toggles_play_and_a_deep_drag_compacts_it() {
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

    {
        let mut c = c.borrow_mut();
        c.pointer_down(PointerEvent { location: center, timestamp: 2.0, alt_held: false });
        for i in 1..=5 {
            let q = pt(center.x + (1439. - center.x) * i as f64 / 5., center.y);
            c.pointer_dragged(PointerEvent { location: q, timestamp: 2.0 + 0.01 * i as f64, alt_held: false });
        }
        c.pointer_up(PointerEvent { location: pt(1439., center.y), timestamp: 2.06, alt_held: false });
    }
    assert_eq!(c.borrow().model.dock, Dock::Compact);
    run_frames(&p, 2.06, 20);
    assert!(c.borrow().model.dock_opacities().1 > 0.99);
}

#[test]
fn context_menu_keeps_track_metadata_and_settings_out_of_the_action_list() {
    let (c, p, _, media) = rig();
    *media.info.borrow_mut() = TrackInfo::new("A very long title ".repeat(60), "Artist", None);
    run_frames(&p, 0.0, 1);
    let menu = c.borrow_mut().context_menu();
    let titles: Vec<_> = menu.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["Pause", "Previous track", "Next track", "Switch to Fake", "", "Compact player", "",
        "Settings…", "Quit"]);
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
    assert_eq!(menu[0].title, "Compact player");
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
            let mut c = controller.borrow_mut();
            assert_eq!(c.model.dock, if mounted { Dock::Mounted } else { Dock::Free });
            assert_eq!(media.toggles.get(), 0);
            if mounted {
                assert!((c.model.arm_travel.x - turntable::REST).abs() < 0.1);
                let angle = c.model.deck_angle.x;
                let key = c.center() + turntable::screen(turntable::slot_along(1), turntable::DIAL_OUT, angle);
                assert!(c.hit(key));
                let press = PointerEvent { location: key, timestamp: time, alt_held: false };
                c.pointer_down(press);
                assert_eq!(c.model.pressed_deck_button, Some(1));
                c.pointer_up(press);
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
fn spotify_heart_requests_access_only_when_enabled() {
    let (controller, platform, _, media) = rig();
    let flags = controller.borrow().model.flags.clone();
    let shown = || controller.borrow().model.show_spotify_heart();
    media.likes_enabled.set(true);
    let mut time = run_frames(&platform, 0., 2);
    assert!(!shown());
    assert_eq!(media.access_requests.get(), 0);
    media.likes_enabled.set(false);
    flags.set(FeatureFlag::SPOTIFY_HEART, true);
    time = run_frames(&platform, time, 2);
    assert_eq!(media.access_requests.get(), 1);
    assert!(!shown());
    media.likes_enabled.set(true);
    assert!(shown());
    flags.set(FeatureFlag::VINYL, false);
    time = run_frames(&platform, time, 2);
    assert!(!shown());
    flags.set(FeatureFlag::VINYL, true);
    time = run_frames(&platform, time, 2);
    assert!(shown());
    flags.reset_all();
    time = run_frames(&platform, time, 2);
    assert!(!shown());
    assert_eq!(media.access_requests.get(), 1);
    flags.toggle(FeatureFlag::SPOTIFY_HEART);
    run_frames(&platform, time, 2);
    assert_eq!(media.access_requests.get(), 2);
}

#[test]
fn vinyl_keys_follow_reading_order_and_only_act_on_a_matching_release() {
    use turntable::DeckKey;
    let (controller, platform, _, media) = rig();
    controller.borrow().model.flags.set(FeatureFlag::SPOTIFY_HEART, true);
    media.spotify.set(true);
    media.likes_enabled.set(true);
    let time = run_frames(&platform, 0., 90);
    let mut c = controller.borrow_mut();
    let center = c.center();
    for quarter in 0..4 {
        let angle = quarter as f64 * PI / 2.;
        c.model.deck_angle.x = angle;
        let row = c.model.deck_keys();
        assert_eq!(row.keys(), [DeckKey::Spotify, DeckKey::Heart, DeckKey::Previous, DeckKey::Next]);
        let key = |k| PointerEvent {
            location: center + turntable::screen(turntable::slot_along(row.slot_of(k, angle).unwrap()), turntable::DIAL_OUT, angle),
            timestamp: time,
            alt_held: false,
        };
        // Press in screen reading order (y up): left to right, or top to bottom.
        let mut presses: Vec<_> = row.keys().iter().map(|&k| key(k)).collect();
        presses.sort_by(|a, b| {
            if quarter % 2 == 1 { a.location.x.total_cmp(&b.location.x) } else { b.location.y.total_cmp(&a.location.y) }
        });
        for press in presses {
            c.pointer_down(press);
            assert!(c.model.pressed_deck_button.is_some());
            c.pointer_up(press);
        }
        assert_eq!(media.actions.take(), ["open", "like", "previous", "next"], "quarter {quarter}");
        let heart = key(DeckKey::Heart);
        c.pointer_down(heart);
        c.pointer_dragged(key(DeckKey::Previous));
        assert_eq!(c.model.pressed_deck_button, None);
        c.pointer_up(key(DeckKey::Previous));
        // The heart goes away mid-press: whatever key now sits there must not fire either.
        c.pointer_down(heart);
        media.likes_enabled.set(false);
        c.pointer_up(heart);
        media.likes_enabled.set(true);
        assert!(media.actions.take().is_empty(), "quarter {quarter}");
    }
}

#[test]
fn spotify_drops_follow_the_live_setting_independently_of_vinyl_and_current_player() {
    let (controller, _platform, _, media) = rig();
    let flags = controller.borrow().model.flags.clone();
    let item = || spotify::SpotifyDrop::parse("https://open.spotify.com/artist/1VfZ7ea6UA8spw6YSbNGYM").unwrap();
    flags.set(FeatureFlag::VINYL, false);
    assert!(controller.borrow().accepts_spotify_drops());
    assert!(controller.borrow_mut().drop_spotify(item()));
    assert_eq!(media.actions.take(), ["play Spotify"]);
    flags.set(FeatureFlag::SPOTIFY_DROPS, false);
    assert!(!controller.borrow().accepts_spotify_drops());
    assert!(!controller.borrow_mut().drop_spotify(item()));
    assert!(media.actions.take().is_empty());
    flags.reset(FeatureFlag::SPOTIFY_DROPS);
    assert!(controller.borrow().accepts_spotify_drops());
}

#[test]
fn spotify_key_does_nothing_if_the_player_changed_before_release() {
    let (controller, platform, _, media) = rig();
    media.spotify.set(true);
    let time = run_frames(&platform, 0., 90);
    let mut c = controller.borrow_mut();
    let angle = c.model.deck_angle.x;
    let slot = c.model.deck_keys().slot_of(turntable::DeckKey::Spotify, angle).unwrap();
    let location = c.center() + turntable::screen(turntable::slot_along(slot), turntable::DIAL_OUT, angle);
    let press = PointerEvent { location, timestamp: time, alt_held: false };
    c.pointer_down(press);
    media.spotify.set(false);
    c.pointer_up(press);
    assert!(media.actions.take().is_empty());
}

#[test]
fn spotify_key_shows_only_for_spotify_with_its_setting_on() {
    let (controller, platform, _, media) = rig();
    let flags = controller.borrow().model.flags.clone();
    let keys = || controller.borrow().model.deck_keys().len();
    let mut time = run_frames(&platform, 0., 2);
    assert_eq!(keys(), 2);
    media.spotify.set(true);
    time = run_frames(&platform, time, 1);
    assert_eq!(keys(), 3);
    flags.set(FeatureFlag::SPOTIFY_BUTTON, false);
    time = run_frames(&platform, time, 1);
    assert_eq!(keys(), 2);
    flags.set(FeatureFlag::SPOTIFY_BUTTON, true);
    flags.set(FeatureFlag::VINYL, false);
    time = run_frames(&platform, time, 1);
    assert!(!controller.borrow().model.show_spotify_button());
    flags.set(FeatureFlag::VINYL, true);
    run_frames(&platform, time, 1);
    assert_eq!(keys(), 3);
}

#[test]
fn input_grid_matches_pointer_hits() {
    let (controller, platform, _, media) = rig();
    let flags = controller.borrow().model.flags.clone();
    media.spotify.set(true);
    media.likes_enabled.set(true);
    flags.set(FeatureFlag::SPOTIFY_HEART, true);
    let mut time = 0.;
    for percent in [50, 125, 200] {
        flags.set_scale_percent(percent);
        time = run_frames(&platform, time, 2);
        let mut c = controller.borrow_mut();
        for (dock, vinyl, presence) in [
            (Dock::Mounted, true, 1.),
            (Dock::Free, true, 1.),
            (Dock::Free, true, 0.),
            (Dock::Hidden, true, 0.),
            (Dock::Compact, true, 0.),
            (Dock::Free, false, 1.),
            (Dock::Hidden, false, 0.),
        ] {
            c.model.dock = dock;
            c.model.vinyl = vinyl;
            c.model.deck_presence.x = presence;
            let disc_radius = if dock == Dock::Hidden { turntable::PLATTER_RADIUS } else { metrics::DISC_RADIUS * 1.18 };
            let scale = percent as f64 / 100.;
            let center = c.center();
            for i in 0..16 {
                c.model.deck_angle.x = i as f64 * PI / 8.;
                c.model.arm_travel.x = [turntable::REST, turntable::stylus(0.), turntable::stylus(0.5), turntable::stylus(1.)][i % 4];
                let hit = c.region_hit_test();
                let radius = (135. * scale).ceil() as i32;
                for x in (-radius..radius).step_by(5) {
                    for y in (-radius..radius).step_by(5) {
                        let p = center + vec2(x as f64 + 2.5, y as f64 + 2.5);
                        assert_eq!(hit(p), c.hit(p), "{dock:?}, vinyl {vinyl}, scale {scale}, rotation {i}, point {p:?}");
                    }
                }
                let edge = center + vec2(disc_radius * scale, 0.);
                assert_eq!(hit(edge), c.hit(edge));
            }
        }
    }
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
    let key = center + turntable::screen(turntable::slot_along(1), turntable::DIAL_OUT, angle) * 2.0;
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
fn extending_the_desktop_downward_preserves_the_players_output() {
    let (c, _, surface, _) = rig();
    let original = c.borrow().center();
    let shift = vec2(0., 900.);
    c.borrow_mut().displays_changed(Some((Rect::new(0., 900., 1440., 875.), shift)));
    assert_eq!(surface.display_point.get(), original + shift);
}

#[test]
fn cancelling_a_platter_press_releases_it_without_a_seek_or_click() {
    let (c, _, _, media) = rig();
    let center = c.borrow().center();
    c.borrow_mut().pointer_down(hub_event(center.x - 58., center.y, 0.1));
    assert!(c.borrow().model.hand_on);
    c.borrow_mut().cancel_pointer();
    assert!(!c.borrow().model.hand_on);
    media.elapsed.set(65.);
    assert_eq!(c.borrow().model.deck.position(), 65.);
    assert_eq!(media.toggles.get(), 0);
    assert!(media.seeks.borrow().is_empty());
}

#[test]
fn removing_an_output_keeps_the_player_and_its_hit_test_together() {
    let (c, p, surface, _) = rig();
    p.second_display.set(Some(Rect::new(1440., 0., 1440., 900.)));
    drag_hub(&c, 2050., 420., 0.);
    run_frames(&p, 0.01, 90);
    assert!(surface.display_point.get().x > 1440.);
    p.second_display.set(None);
    c.borrow_mut().displays_changed(None);
    let center = surface.display_point.get();
    assert!(p.displays()[0].visible_frame.contains(center));
    assert!(c.borrow().hit(center));
}

#[test]
fn crossing_a_shared_edge_moves_the_cabinet_and_tab_to_the_new_display() {
    let (c, p, surface, _) = rig();
    let right = Rect::new(1440., 0., 1440., 900.);
    p.second_display.set(Some(right));
    drag_hub(&c, 1440. - turntable::BODY_OUTER, 420., 0.);
    let t = run_frames(&p, 0.01, 60);
    assert_eq!(c.borrow().model.dock, Dock::Mounted);

    // Release just across the seam. The new tab is less than 160 px into the display.
    drag_hub(&c, 1450., 420., t);
    let t = run_frames(&p, t + 0.01, 60);
    assert_eq!(c.borrow().model.dock, Dock::Compact);
    assert!(right.contains(surface.display_point.get()));
    assert!(c.borrow().hit(pt(1450., 420.)));

    c.borrow_mut().pointer_down(hub_event(1450., 420., t));
    c.borrow_mut().pointer_up(hub_event(900., 420., t + 0.1));
    run_frames(&p, t + 0.1, 60);
    assert_eq!(c.borrow().model.dock, Dock::Free);
    assert!(surface.display_point.get().x < 1440.);
}

#[test]
fn tucked_cd_uses_the_visible_tab_even_when_its_center_crosses_displays() {
    let (c, p, surface, _) = rig();
    p.second_display.set(Some(Rect::new(1440., 0., 1440., 900.)));
    c.borrow_mut().toggle_vinyl();
    c.borrow_mut().toggle_stash();
    let mut t = run_frames(&p, 0., 90);
    assert!(c.borrow().center().x > 1440.);
    assert_eq!(surface.display_point.get().x, 1439.);

    let y = c.borrow().center().y;
    c.borrow_mut().pointer_down(hub_event(1430., y, t));
    c.borrow_mut().pointer_up(hub_event(1370., y, t + 0.1));
    assert_eq!(c.borrow().model.dock, Dock::Free);
    for _ in 0..60 {
        t = run_frames(&p, t, 1);
        assert!(surface.display_point.get().x < 1440.);
    }
}

#[test]
fn mounted_display_follows_the_cabinet_regardless_of_grab_offset() {
    for offset in [0., 60.] {
        let (c, p, surface, _) = rig();
        p.second_display.set(Some(Rect::new(1440., 0., 1440., 900.)));
        let wall = 1440. - turntable::BODY_OUTER;
        drag_hub(&c, wall, 420., 0.);
        let t = run_frames(&p, 0.01, 60);
        let press = PointerEvent { alt_held: true, ..hub_event(wall + offset, 420., t) };
        c.borrow_mut().pointer_down(press);
        c.borrow_mut().pointer_up(hub_event(wall + offset + 65., 420., t + 0.1));
        run_frames(&p, t + 0.1, 60);
        assert_eq!(c.borrow().model.dock, Dock::Compact);
        assert!(surface.display_point.get().x < 1440., "offset {offset}");
    }
}

#[test]
fn off_center_tab_drop_uses_the_display_under_the_pointer() {
    let (c, p, surface, _) = rig();
    p.second_display.set(Some(Rect::new(0., 900., 1440., 900.)));
    c.borrow_mut().toggle_stash();
    let t = run_frames(&p, 0., 90);
    let grab = hub_event(1430., c.borrow().center().y + 70., t);
    assert!(c.borrow().hit(grab.location));
    c.borrow_mut().pointer_down(grab);
    c.borrow_mut().pointer_up(hub_event(1430., 910., t + 0.1));
    run_frames(&p, t + 0.1, 60);
    assert!(surface.display_point.get().y >= 900.);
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
    // Resize just after release. Vinyl compacts in place,
    // so the window never crosses onto the neighbouring display.
    let t = run_frames(&p, 0., 5);
    let x = c.borrow().center().x;
    assert!(x < 1440.0 - turntable::PLATTER_RADIUS + 1.0, "x = {x}");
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
fn wall_scaling_keeps_the_visible_hardware_flush() {
    for (location, normal) in [
        (pt(1350., 400.), vec2(1., 0.)),
        (pt(90., 400.), vec2(-1., 0.)),
        (pt(60., 400.), vec2(-1., 0.)),
        (pt(1380., 400.), vec2(1., 0.)),
        (pt(720., 90.), vec2(0., -1.)),
        (pt(720., 785.), vec2(0., 1.)),
    ] {
        let (c, p, surface, _) = rig();
        let start = c.borrow().center();
        c.borrow_mut().pointer_down(PointerEvent { location: start, timestamp: 1., alt_held: false });
        c.borrow_mut().pointer_dragged(PointerEvent { location, timestamp: 3., alt_held: false });
        c.borrow_mut().pointer_up(PointerEvent { location, timestamp: 3.1, alt_held: false });
        let mut t = run_frames(&p, 3.1, 180);
        assert!(c.borrow().model.dock.is_mounted());
        let reach = if c.borrow().model.dock == Dock::Hidden { turntable::PLATTER_RADIUS } else { turntable::BODY_OUTER };
        let pivot = c.borrow().center() + normal * reach;
        // A press can arrive between Shift-scroll and the frame that applies the new scale.
        c.borrow_mut().scrolled(ScrollEvent { dx: 0., dy: 1., precise: false, shift_held: true });
        let press = PointerEvent { location: c.borrow().center(), timestamp: t, alt_held: false };
        c.borrow_mut().pointer_down(press);
        t = run_frames(&p, t, 1);
        c.borrow_mut().pointer_dragged(PointerEvent { timestamp: t, ..press });
        c.borrow_mut().pointer_up(PointerEvent { timestamp: t, ..press });
        assert!((c.borrow().center() + normal * (reach * 1.05)).distance(pivot) < 0.001);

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
            let rim = c.borrow().center() + normal * (reach * surface.scale.get());
            assert!(rim.distance(pivot) < 0.001, "{percent}%: {rim:?} moved from {pivot:?}");
        }
    }
}

fn hub_event(x: f64, y: f64, timestamp: f64) -> PointerEvent {
    PointerEvent { location: pt(x, y), timestamp, alt_held: false }
}

fn drag_hub(c: &ControllerRef, x: f64, y: f64, t: f64) {
    let mut c = c.borrow_mut();
    let start = c.center();
    c.pointer_down(hub_event(start.x, start.y, t));
    c.pointer_up(hub_event(x, y, t + 0.01));
}

#[test]
fn one_drag_crosses_every_state_in_both_directions_at_any_speed() {
    for sign in [-1., 1.] {
        for dt in [0.01, 0.8] {
            for offset in [-20., 0., 20.] {
                let (controller, _, _, media) = rig();
                let mut c = controller.borrow_mut();
                let start = c.center();
                let wall = 720. + sign * (720. - turntable::BODY_OUTER);
                let at = |d, t| hub_event(wall + sign * d + offset, 400., t);
                c.pointer_down(hub_event(start.x + offset, start.y, 1.));
                let path = [(-80., Dock::Free), (0., Dock::Mounted), (40., Dock::Hidden), (72., Dock::Compact)];
                for (i, (depth, dock)) in path.into_iter().chain(path.into_iter().rev()).enumerate() {
                    c.pointer_dragged(at(depth, 1. + dt * (i + 1) as f64));
                    assert_eq!(c.model.dock, dock);
                }
                c.pointer_up(at(40., 10.));
                assert_eq!(c.model.dock, Dock::Hidden);
                assert_eq!(media.toggles.get(), 0);
            }
        }
    }
}

#[test]
fn explicit_restore_and_detach_still_work() {
    let (controller, _, _, _) = rig();
    for dock in [Dock::Compact, Dock::Mounted, Dock::Compact] {
        assert!(controller.borrow_mut().key(KeyPress::Character("h".into())));
        assert_eq!(controller.borrow().model.dock, dock);
    }
    for (title, dock) in [("Mount player", Dock::Mounted), ("Detach from edge", Dock::Free)] {
        let menu = controller.borrow_mut().context_menu();
        menu.iter().find(|e| e.title == title).unwrap().activate();
        assert_eq!(controller.borrow().model.dock, dock);
    }
}

#[test]
fn hidden_survives_release_and_vertical_moves_without_invisible_controls() {
    let (controller, p, _, _) = rig();
    let wall = 1440. - turntable::BODY_OUTER;
    drag_hub(&controller, wall + 35., 350., 1.);
    let t = run_frames(&p, 1.01, 90);
    let mut c = controller.borrow_mut();
    assert_eq!(c.model.dock, Dock::Hidden);
    let hidden = c.center();
    assert!((hidden.x + turntable::PLATTER_RADIUS - 1440.).abs() < 0.01);
    let key = turntable::screen(turntable::slot_along(1), turntable::DIAL_OUT, 0.);
    assert!(!c.hit(hidden + key));
    c.pointer_down(hub_event(hidden.x, 350., t));
    c.pointer_dragged(hub_event(hidden.x - 40., 350., t + 0.01));
    drop(c);
    let t = run_frames(&p, t + 0.01, 3);
    let mut c = controller.borrow_mut();
    assert!(wall < c.center().x && c.center().x < hidden.x);
    assert!((0.01..0.99).contains(&c.model.deck_presence.x));
    c.pointer_dragged(hub_event(hidden.x, 520., t + 0.1));
    assert_eq!(c.model.dock, Dock::Hidden);
    c.pointer_dragged(hub_event(hidden.x + 30., 520., t + 0.2));
    assert_eq!(c.model.dock, Dock::Compact);
    c.pointer_up(hub_event(hidden.x - 40., 520., t + 0.3));
    assert_eq!(c.model.dock, Dock::Mounted);
    drop(c);
    run_frames(&p, t + 0.3, 60);
    assert!(controller.borrow().hit(pt(wall, 520.) + key));
}

#[test]
fn only_the_cd_keeps_throw_momentum() {
    for (vinyl, dock) in [(true, Dock::Free), (false, Dock::Compact)] {
        let (c, p, _, _) = rig();
        if !vinyl {
            c.borrow_mut().toggle_vinyl();
        }
        drag_hub(&c, 650., 450., 1.);
        run_frames(&p, 1.01, 120);
        assert_eq!(c.borrow().model.dock, dock);
        assert!(!vinyl || (c.borrow().center().x - 650.).abs() < 0.1);
    }
}

#[test]
fn a_single_tab_pull_can_restore_the_arm_then_cabinet_then_float() {
    let (controller, p, _, _) = rig();
    controller.borrow_mut().toggle_stash();
    let t = run_frames(&p, 0., 100);
    let mut c = controller.borrow_mut();
    let y = c.center().y;
    c.pointer_down(hub_event(1430., y, t));
    let path = [(1410., Dock::Hidden), (1420., Dock::Compact), (1400., Dock::Hidden), (1360., Dock::Mounted), (900., Dock::Free)];
    for (i, (x, dock)) in path.into_iter().enumerate() {
        c.pointer_dragged(hub_event(x, y, t + 0.05 * (i + 1) as f64));
        assert_eq!(c.model.dock, dock);
    }
    let free = c.center();
    c.pointer_up(hub_event(900., y, t + 0.31));
    assert_eq!(c.center(), free);
    assert_eq!(c.model.dock, Dock::Free);
    drop(c);
    run_frames(&p, t + 0.31, 30);
    assert_eq!(controller.borrow().model.dock_opacities().1, 0.);
}

#[test]
fn tab_stays_at_the_bezel_during_shortcut_transitions() {
    for scale in [0.5, 1., 1.25, 2.] {
        for sign in [-1., 1.] {
            let (controller, p, surface, _) = rig();
            controller.borrow().model.flags.set_scale_percent((scale * 100.) as i32);
            let mut t = run_frames(&p, 0., 100);
            let edge = 720. + sign * 720.;
            drag_hub(&controller, edge - sign * turntable::BODY_OUTER * scale, 400., t);
            for tucked in [true, false] {
                controller.borrow_mut().toggle_stash();
                for _ in 0..30 {
                    t = run_frames(&p, t, 1);
                    let c = controller.borrow();
                    let origin = surface.origin.get();
                    let (player, tab) = c.model.dock_opacities();
                    assert_ne!(tab > 0., player > 0.);
                    if tab > 0. {
                        let tab = origin.x + (metrics::WINDOW_WIDTH / 2. + c.model.tab_offset) * scale;
                        assert!((tab + sign * tab_layout::INSET * scale - edge).abs() < 0.001);
                    }
                }
                assert!((controller.borrow().model.dock_opacities().1 - f64::from(tucked)).abs() < 0.001);
            }
        }
    }
}

#[test]
fn mounted_slide_at_corner_keeps_the_wall_and_a_quick_pull_stays_free() {
    let (controller, p, _, _) = rig();
    let wall = 1440. - turntable::BODY_OUTER;
    drag_hub(&controller, wall, 420., 0.);
    let t = run_frames(&p, 0.01, 60);
    drag_hub(&controller, wall + 3., 870., t);
    let t = run_frames(&p, t + 0.01, 60);
    assert!((controller.borrow().center().x - wall).abs() < 0.1);
    assert!(controller.borrow().model.deck_angle_goal.cos() > 0.99);
    drag_hub(&controller, 910., 450., t);
    run_frames(&p, t + 0.01, 60);
    assert_eq!(controller.borrow().model.dock, Dock::Free);
    assert!(controller.borrow().center().distance(pt(910., 450.)) < 0.1);
}

#[test]
fn randomized_vinyl_presses_follow_screen_order() {
    use turntable::DeckKey;
    let mut rng = SplitMix::new(0x0cab_14e7);
    for percent in [50, 75, 100, 125, 150, 200] {
        let (controller, platform, _, media) = rig();
        let flags = controller.borrow().model.flags.clone();
        flags.set_scale_percent(percent);
        flags.set(FeatureFlag::SPOTIFY_HEART, true);
        let time = run_frames(&platform, 0., 90);
        let mut c = controller.borrow_mut();
        for _ in 0..2000 {
            let angle = (rng.next() - 0.5) * 8.0 * PI;
            c.model.deck_angle.x = angle;
            c.model.deck_angle_goal = angle;
            media.likes_enabled.set(rng.next() < 0.5);
            media.spotify.set(rng.next() < 0.5);
            c.model.tick(0.0, Vector::ZERO, None, None);
            let row = c.model.deck_keys();
            let slot = (rng.next() * row.len() as f64) as usize;
            let along = turntable::slot_along(slot) + (rng.next() - 0.5) * turntable::KEY_WIDTH;
            let out = turntable::DIAL_OUT + (rng.next() - 0.5) * turntable::KEY_HEIGHT;
            let location = c.center() + turntable::screen(along, out, angle) * (percent as f64 / 100.);
            let event = PointerEvent { location, timestamp: time, alt_held: false };
            // Count the keys before this one in screen reading order (y up): left to right when the
            // row is closer to level, top to bottom when it is closer to upright.
            let rank = (0..row.len())
                .filter(|&other| {
                    let d = turntable::screen(turntable::slot_along(other) - turntable::slot_along(slot), 0., angle);
                    if d.dx.abs() > d.dy.abs() { d.dx < 0. } else { d.dy > 0. }
                })
                .count();
            let want = match row.keys()[rank] {
                DeckKey::Spotify => "open",
                DeckKey::Heart => "like",
                DeckKey::Previous => "previous",
                DeckKey::Next => "next",
            };
            assert!(c.hit(location));
            c.pointer_down(event);
            c.pointer_up(event);
            assert_eq!(media.actions.take(), [want]);
        }
    }
}

#[test]
fn randomized_seek_targets_stay_inside_even_short_tracks() {
    let mut rng = SplitMix::new(0x5ee4);
    let mut clock = PlaybackClock::new();
    for _ in 0..10000 {
        clock.duration = 10_f64.powf(7. * rng.next() - 3.);
        let target = clock.clamp_seek((rng.next() * 3. - 1.) * clock.duration);
        assert!((0.0..=clock.duration).contains(&target), "duration {} target {target}", clock.duration);
    }
}

#[test]
fn a_rotating_skip_key_cannot_reverse_an_in_flight_click() {
    let (controller, platform, _, media) = rig();
    let time = run_frames(&platform, 0., 90);
    let mut c = controller.borrow_mut();
    let angle = 3. * PI / 4. - 0.01;
    c.model.deck_angle.x = angle;
    let location = c.center() + turntable::screen(turntable::slot_along(1), turntable::DIAL_OUT, angle);
    let press = PointerEvent { location, timestamp: time, alt_held: false };
    c.pointer_down(press);
    c.model.deck_angle.x += 0.02;
    c.pointer_up(press);
    assert_eq!(media.actions.take(), ["previous"]);
}

#[test]
fn volume_probe_is_lazy_and_caches_an_unavailable_device() {
    let (controller, platform, _, _) = rig();
    assert_eq!(platform.volume_requests.get(), 0);
    controller.borrow().model.flags.set(FeatureFlag::VINYL, false);
    run_frames(&platform, 1., 30);
    assert_eq!(platform.volume_requests.get(), 0);
    controller.borrow().model.flags.set(FeatureFlag::VINYL, true);
    run_frames(&platform, 2., 90);
    assert_eq!(platform.volume_requests.get(), 1);
    assert_eq!(controller.borrow().model.output_level, None);
}

#[test]
fn small_knob_turns_accumulate_until_an_external_volume_change() {
    let (controller, platform, _, _) = rig();
    let level = Rc::new(Cell::new(0.5));
    platform.volume.replace(Some(level.clone()));
    let time = run_frames(&platform, 1., 90);
    let scroll = ScrollEvent { dx: 0., dy: 5., precise: true, shift_held: false };
    let turn = || {
        let mut controller = controller.borrow_mut();
        let dial = turntable::screen(turntable::DIAL_ALONG, turntable::DIAL_OUT, controller.model.deck_angle.x);
        platform.mouse.set(controller.center() + dial);
        controller.scrolled(scroll);
        controller.model.output_level
    };
    assert_eq!(turn(), Some(0.5));
    assert_eq!(turn(), Some(0.6));
    level.set(0.2);
    run_frames(&platform, time, 30);
    assert_eq!(turn(), Some(0.2));
    assert_eq!(platform.volume_requests.get(), 1);
}

#[test]
fn menu_callbacks_ignore_reentry_and_release_the_monitor_on_close() {
    let (controller, platform, _, _) = rig();
    let click = || platform.status.click.borrow().as_ref().unwrap()();
    let monitoring = || platform.monitor.borrow().upgrade().is_some();
    {
        let mut controller = controller.borrow_mut();
        controller.policy.capabilities.status_area = true;
        controller.toggle_menubar();
        click();
        assert!(!monitoring());
    }
    click();
    assert!(monitoring());
    assert!(platform.status.highlighted.get());
    platform.click_away.borrow().as_ref().unwrap()();
    assert!(!monitoring());
    click();
    assert!(!monitoring());
    run_frames(&platform, 0., 24);
    click();
    assert!(monitoring());
    controller.borrow_mut().toggle_menubar();
    assert!(!monitoring());
    assert_eq!(controller.borrow().model.dock, Dock::Free);
    drop(controller);
    click();
    assert!(!monitoring());
}

#[test]
fn returning_to_the_hub_after_a_drag_does_not_count_as_a_click() {
    let (controller, _, _, media) = rig();
    let mut controller = controller.borrow_mut();
    let center = controller.center();
    controller.pointer_down(hub_event(center.x, center.y, 1.));
    controller.pointer_dragged(hub_event(center.x - 12., center.y, 1.1));
    controller.pointer_up(hub_event(center.x, center.y, 1.2));
    assert_eq!(media.toggles.get(), 0);
    assert_eq!(controller.center(), center);
    controller.pointer_down(hub_event(center.x, center.y, 1.3));
    controller.pointer_up(hub_event(center.x, center.y, 1.4));
    assert_eq!(media.toggles.get(), 1);
}

#[test]
fn closed_menu_only_tracks_playback_until_reopened() {
    let (controller, platform, surface, media) = rig();
    controller.borrow_mut().policy.capabilities.status_area = true;
    controller.borrow_mut().toggle_menubar();
    let time = run_frames(&platform, 0., 120);
    assert!(!surface.is_visible());
    let reads = || (platform.pointer_reads.get(), platform.display_reads.get());
    let before = reads();
    let angle = controller.borrow().model.disc_angle;
    let time = run_frames(&platform, time, 30);
    assert!(controller.borrow().model.disc_angle > angle);
    assert!(!controller.borrow().menu_idle());
    media.playing.set(false);
    let time = run_frames(&platform, time, 1);
    assert!(!controller.borrow().menu_idle(), "let the platter coast");
    let time = run_frames(&platform, time, 360);
    assert!(controller.borrow().menu_idle());
    media.info.borrow_mut().title = "New track".into();
    let time = run_frames(&platform, time, 1);
    assert_eq!(controller.borrow().model.info.title, "New track");
    assert_eq!(reads(), before);
    platform.status.click.borrow().as_ref().unwrap()();
    run_frames(&platform, time, 1);
    assert!(surface.is_visible());
    assert!(!controller.borrow().menu_idle());
    assert!(platform.pointer_reads.get() > before.0);
}

#[test]
fn cached_input_grid_tracks_arm_and_ignores_tilt() {
    let (controller, platform, _, _) = rig();
    run_frames(&platform, 0., 120);
    let mut c = controller.borrow_mut();
    let mut cache = controller::RegionCache::default();
    let mut previous = Vec::new();
    let center = c.center();
    let points: Vec<_> = (-150..150).step_by(5).flat_map(|x| {
        (-150..150).step_by(5).map(move |y| center + vec2(x as f64 + 2.5, y as f64 + 2.5))
    }).collect();
    let sample = |hit: &mut dyn FnMut(Point) -> bool| points.iter().copied().map(hit).collect::<Vec<_>>();
    c.model.vinyl = true;
    c.model.deck_presence.x = 1.;
    for dock in [Dock::Free, Dock::Mounted, Dock::Hidden] {
        c.model.dock = dock;
        for angle in [0., PI / 2., 2.7] {
            c.model.deck_angle.x = angle;
            for i in 0..=32 {
                c.model.arm_travel.x = if i == 0 { turntable::REST } else { turntable::stylus(i as f64 / 32.) };
                if let Some(grid) = cache.sample(&c, center, sample) {
                    previous = grid;
                }
                assert_eq!(previous, sample(&mut c.region_hit_test()));
                c.model.tilt_x.x += 0.2;
                c.model.tilt_y.x -= 0.1;
                assert!(cache.sample(&c, center, sample).is_none());
            }
        }
    }
    c.model.vinyl = false;
    assert!(cache.sample(&c, center, sample).is_some());
    assert!(cache.sample(&c, center + vec2(1., 0.), sample).is_some());
    c.model.dock = Dock::Compact;
    for _ in 0..2 {
        assert!(cache.sample(&c, center, sample).is_some());
    }
}
