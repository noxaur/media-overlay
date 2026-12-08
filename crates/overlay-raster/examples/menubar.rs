//! Snapshots of the menu bar icon, the dropdown card and the settings page:
//! `cargo run -p overlay-raster --example menubar -- /tmp/mo-menubar`.
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use overlay_core::geom::{pt, Rect, Size};
use overlay_core::{FeatureFlag, FeatureFlags, MediaController, MemoryPreferences, Model, PlatformKind, SilentAudio, TrackInfo};
use overlay_draw::menubar::{draw_icon, MenubarPanel, ICON_SIZE};
use overlay_draw::settings::SettingsView;
use overlay_draw::*;

struct Song {
    title: &'static str,
    app: Option<&'static str>,
    elapsed: f64,
    duration: f64,
    playing: Cell<bool>,
}

impl MediaController for Song {
    fn info(&self) -> TrackInfo {
        if self.title.is_empty() {
            TrackInfo::nothing()
        } else {
            TrackInfo::new(self.title, "Khruangbin", None)
        }
    }
    fn app_name(&self) -> Option<String> {
        self.app.map(str::to_string)
    }
    fn is_playing(&self) -> bool {
        self.playing.get()
    }
    fn duration(&self) -> f64 {
        self.duration
    }
    fn elapsed(&self) -> f64 {
        self.elapsed
    }
    fn toggle(&self) {}
    fn next(&self) {}
    fn previous(&self) {}
    fn seek(&self, _: f64) {}
    fn show_app(&self) {}
}

fn model(title: &'static str, app: Option<&'static str>) -> Model {
    let song = Song { title, app, elapsed: 83.0, duration: 247.0, playing: Cell::new(!title.is_empty()) };
    let mut m = Model::new(Rc::new(song), Rc::new(SilentAudio));
    m.menubar_icon_opacity = 1.0;
    m
}

fn backdrop(c: &mut dyn Canvas, r: Rect, dark: bool) {
    let col = if dark { Color::hex(0x2B2B2E) } else { Color::hex(0xEEEEF0) };
    c.fill(&Path::rect(r), FillRule::NonZero, &Paint::Solid(col));
}

fn settings(flags: FeatureFlags, dark: bool, path: &str) {
    let mut v = SettingsView::new(Rc::new(flags));
    let size = v.size();
    overlay_raster::render_png(path, size.width, size.height, 2.0, |c| v.draw(c, dark)).unwrap();
}

fn flags(env: &[(&str, &str)]) -> FeatureFlags {
    let env: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    FeatureFlags::with(Rc::new(MemoryPreferences::new()), PlatformKind::MacOS, FeatureFlag::ALL.to_vec(), &env)
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or("/tmp/mo-menubar".into());
    std::fs::create_dir_all(&dir).unwrap();
    let out = |name: &str| format!("{dir}/{name}.png");

    // The icon, silent and with music, light and dark side by side, at 1x, 2x and 8x.
    for (name, level) in [("silent", 0.0f32), ("playing", 0.7)] {
        let mut m = model("Pitch Black", Some("Spotify"));
        m.analyzer.level = level;
        m.analyzer.bass = level * 0.8;
        m.t = 3.0;
        m.disc_angle = 0.9;
        for scale in [1.0, 2.0, 8.0] {
            overlay_raster::render_png(out(&format!("icon_{name}_{scale}x")), ICON_SIZE.width * 2.0, ICON_SIZE.height, scale, |c| {
                for (i, dark) in [false, true].into_iter().enumerate() {
                    c.save();
                    c.translate(ICON_SIZE.width * i as f64, 0.0);
                    backdrop(c, Rect::new(0.0, 0.0, ICON_SIZE.width, ICON_SIZE.height), dark);
                    draw_icon(c, &m, ICON_SIZE, dark);
                    c.restore();
                }
            })
            .unwrap();
        }
    }

    // The dropdown card.
    let panel = |name: &str, m: &mut Model, dark: bool, prep: &dyn Fn(&mut MenubarPanel, &mut Model)| {
        let mut p = MenubarPanel::new();
        prep(&mut p, m);
        let Size { width, height } = p.size();
        overlay_raster::render_png(out(name), width, height, 2.0, |c| {
            backdrop(c, Rect::new(0.0, 0.0, width, height), dark);
            p.draw(c, m, dark);
        })
        .unwrap();
    };
    let nothing = |_: &mut MenubarPanel, _: &mut Model| {};
    panel("panel_nothing", &mut model("", None), false, &nothing);
    panel("panel_playing", &mut model("Pitch Black Pitch Black Pitch Black Pitch Black", Some("Spotify")), false, &nothing);
    panel("panel_playing_short", &mut model("Maria También", Some("Spotify")), false, &nothing);
    // Scrubbing at 60%, with the next button held down.
    panel("panel_scrubbing", &mut model("Maria También", Some("Spotify")), false, &|p, m| {
        p.event(ViewEvent::Down(pt(16.0 + 256.0 * 0.6, 255.0)), m);
        p.step(0.2);
    });
    panel("panel_pressed", &mut model("Maria También", Some("Spotify")), false, &|p, m| {
        p.event(ViewEvent::Down(pt(192.0, 304.0)), m);
        p.step(0.12);
    });
    panel("panel_dark", &mut model("Maria También", Some("Spotify")), true, &nothing);

    // Settings.
    settings(flags(&[]), false, &out("settings_light"));
    settings(flags(&[]), true, &out("settings_dark"));
    let changed = flags(&[]);
    changed.set(FeatureFlag::PICTURE_DISC, true);
    changed.set(FeatureFlag::SCRIBBLE, false);
    settings(changed, false, &out("settings_changed"));
    settings(flags(&[("MO_FLAG_vinyl", "0")]), false, &out("settings_locked"));

    // The marker half way across a toggle that was just turned on.
    let f = Rc::new(flags(&[]));
    let mut v = SettingsView::new(f.clone());
    let size = v.size();
    overlay_raster::render_png(out("settings_toggling"), size.width, size.height, 2.0, |c| {
        v.draw(c, false);
        f.toggle(FeatureFlag::PICTURE_DISC);
        v.event(ViewEvent::Hover(None));
        v.draw(c, false); // retargets the animations
        v.step(0.12);
        v.draw(c, false);
    })
    .unwrap();
    println!("wrote {dir}/*.png");
}
