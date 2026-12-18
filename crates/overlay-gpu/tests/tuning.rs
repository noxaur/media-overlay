//! A tuning change must reach already-mounted views, even when the editor is closed.
mod common;

use std::rc::Rc;

use overlay_core::tuning::{BOUNCE, ENERGY, SPACING, WEIGHT, WOBBLE};
use overlay_core::{pt, FeatureFlag, FeatureFlags, MemoryPreferences, Model, PlatformKind};
use overlay_draw::menubar::{draw_icon, MenubarPanel, ICON_SIZE};
use overlay_draw::scene::{halo, tab};
use overlay_draw::settings::{SettingsView, WIDTH};
use overlay_draw::View;

#[test]
fn live_values_reach_settings_playback_and_record() {
    let flags = FeatureFlags::with(
        Rc::new(MemoryPreferences::new()),
        PlatformKind::Linux,
        FeatureFlag::ALL.to_vec(),
        &Default::default(),
    );
    let mut settings = SettingsView::new(Rc::new(flags));
    let mut card = MenubarPanel::new();
    let mut model = Model::default();
    model.menubar_icon_opacity = 1.0;
    model.analyzer.level = 0.65;
    model.analyzer.bass = 0.8;
    let mut gpu = common::renderer();
    let mut render = || {
        let page = gpu.render_image(WIDTH, settings.size().height, 1.0, |c| settings.draw(c, true)).unwrap();
        let size = card.size();
        let player = gpu.render_image(size.width, size.height, 1.0, |c| card.draw(c, &model, true)).unwrap();
        let icon =
            gpu.render_image(ICON_SIZE.width, ICON_SIZE.height, 2.0, |c| draw_icon(c, &model, ICON_SIZE, true)).unwrap();
        (page, player, icon)
    };
    let (page, player, icon) = render();
    let key = tab::content_key(&model);
    let loops = || halo::halo_shapes(&model, pt(0.0, 0.0), 100.0);
    let original = loops();
    for (parameter, affects_record) in [(&WEIGHT, true), (&WOBBLE, true), (&SPACING, false)] {
        parameter.set_fraction(0.0);
        let (thin, small, _) = render();
        parameter.set_fraction(1.0);
        let (thick, large, _) = render();
        assert!(common::compare(&thin, &thick, 5).2 > 100);
        assert!(common::compare(&small, &large, 5).2 > 10);
        if affects_record {
            assert_ne!(key, tab::content_key(&model));
            assert_ne!(original[0].0, loops()[0].0);
        }
        parameter.reset();
    }
    ENERGY.set_fraction(0.0);
    assert_ne!(original[0].0, loops()[0].0);
    assert!(common::compare(&icon, &render().2, 5).2 > 10);
    ENERGY.reset();
    let (restored, playback, _) = render();
    assert_eq!(common::compare(&page, &restored, 1).2, 0);
    assert_eq!(common::compare(&player, &playback, 1).2, 0);
    let tilt = |fraction| {
        BOUNCE.set_fraction(fraction);
        let mut m = Model::default();
        m.tick(0.05, overlay_core::vec2(1.0, 0.0), None, None);
        m.tilt_y.x
    };
    assert_ne!(tilt(0.0), tilt(1.0));
    BOUNCE.reset();

    // Draw on a padded canvas so an oversized loop is observable instead of clipped.
    WEIGHT.set_fraction(1.0);
    WOBBLE.set_fraction(1.0);
    ENERGY.set_fraction(1.0);
    model.analyzer.level = 1.0;
    model.analyzer.bass = 1.0;
    for angle in [0.0, 1.7, 3.4] {
        model.t = angle;
        let padded = gpu.render_image(ICON_SIZE.width + 8.0, ICON_SIZE.height + 8.0, 2.0, |c| {
            c.translate(4.0, 4.0);
            draw_icon(c, &model, ICON_SIZE, true);
        }).unwrap();
        for (i, pixel) in padded.pixels.as_chunks::<4>().0.iter().enumerate() {
            let x = i as u32 % padded.width;
            let y = i as u32 / padded.width;
            if x < 8 || x >= padded.width - 8 || y < 8 || y >= padded.height - 8 {
                assert_eq!(pixel[3], 0, "tray ink outside icon at ({x}, {y})");
            }
        }
    }
    WEIGHT.reset();
    WOBBLE.reset();
    ENERGY.reset();
}
