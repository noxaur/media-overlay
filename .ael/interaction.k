import ael
import ael.impl
import ael.ref

# Player placement
ael.Invariant("resize") {
    title = "Resize without seeking"
    statement = "Shift-scroll resizes without seeking. A compact tab stays on its monitor and mounted or hidden hardware stays flush with the bezel."
    scope = [ref.component("core")]
}

impl.Bind(ref.invariant("resize")) {
    verified_by = [
        impl.symbol("wall_scaling_keeps_the_visible_hardware_flush")
        impl.symbol("scaled_deck_buttons_disc_and_tab_follow_their_drawn_positions")
        impl.symbol("shift_scroll_resizes_without_seeking_and_remembers_the_scale")
        impl.symbol("resizing_during_a_tuck_keeps_the_tab_on_its_original_monitor")
    ]
}

ael.Invariant("docking") {
    title = "Vinyl landing by depth"
    statement = "At a side edge, scaled drag depth selects Free, Mounted, Hidden or Compact in either direction. Free placement is required to dock and offscreen placement to tuck. Only CDs carry throw momentum."
    scope = [ref.component("core")]
}

impl.Bind(ref.invariant("docking")) {
    verified_by = [
        impl.symbol("side_depth_scales_with_the_cabinet_in_both_directions")
        impl.symbol("one_drag_crosses_every_state_in_both_directions_at_any_speed")
        impl.symbol("only_the_cd_keeps_throw_momentum")
        impl.symbol("hidden_survives_release_and_vertical_moves_without_invisible_controls")
    ]
}
ael.State(ref.component("core"), "placement") {
    title = "Player placement"
    statement = "The controller tracks target position and dock side so animated overshoot cannot select the wrong monitor during resizing."
    form = "model"
    concurrency = "single_owner"
    preserves = [ref.invariant("resize"), ref.invariant("docking")]
}

impl.Bind(ref.component("core").state("placement")) {
    code = [impl.symbol("OverlayController", file="crates/overlay-core/src/controller.rs")]
}

ael.Operation(ref.component("core"), "scroll") {
    title = "Interpret scroll gestures"
    statement = "The controller consumes Shift gestures before winding and accumulates fine movement into discrete scale changes."
    reads = [ref.component("core").state("placement")]
    writes = [ref.component("core").state("placement")]
    preserves = [ref.invariant("resize")]
    post = ["Shift scrolling during a drag or in the menu bar leaves scale unchanged."]
}

impl.Bind(ref.component("core").operation("scroll")) {
    code = [impl.symbol("OverlayController::scrolled", file="crates/overlay-core/src/controller/input.rs")]
}

ael.Operation(ref.component("core"), "scale") {
    title = "Apply player scale"
    statement = "Scale changes update the surface and docking radius together using the target display for a tucked player."
    reads = [ref.component("core").state("placement")]
    writes = [ref.component("core").state("placement")]
    preserves = [ref.invariant("resize")]
    post = ["The menu bar card stays at 1.0. Shift both spring endpoints and rebase active grabs around the cabinet edge or hidden platter rim."]
}

impl.Bind(ref.component("core").operation("scale")) {
    code = [impl.symbol("OverlayController::sync_scale", file="crates/overlay-core/src/controller.rs")]
}

ael.Operation(ref.component("core"), "land") {
    title = "Resolve a drag"
    calls = [ref.component("core").operation("landing")]
    statement = "Use platform capabilities and the drop display to place the player. Hidden exposes the platter and arm, while Compact exposes only a tab."
    preserves = [ref.invariant("docking")]
    writes = [ref.component("core").state("placement")]
}

impl.Bind(ref.component("core").operation("land")) {
    code = [
        impl.symbol("OverlayController::settle", file="crates/overlay-core/src/controller.rs")
        impl.symbol("OverlayController::drag_edge", file="crates/overlay-core/src/controller.rs")
    ]
}

ael.Invariant("gestures") {
    title = "Playback intent"
    statement = "Docking drags and hardware clicks leave playback alone. Cueing an unparked paused record preserves pause, and dropping the arm in empty space cancels the cue."
    scope = [ref.component("core")]
}

impl.Bind(ref.invariant("gestures")) {
    verified_by = [
        impl.symbol("hardware_clicks_leave_playback_alone")
        impl.symbol("wall_mounts_on_all_sides_and_releases_without_starting_music")
        impl.symbol("cueing_a_paused_record_preserves_pause_and_empty_space_cancels")
    ]
}

ael.Operation(ref.component("core"), "release") {
    title = "Finish a pointer gesture"
    statement = "Match a release to the captured control. A tab click must stay on its item without dragging. Dropping a parked arm onto the grooves can start playback."
    preserves = [ref.invariant("gestures")]
}

impl.Bind(ref.component("core").operation("release")) {
    code = [
        impl.symbol("OverlayController::pointer_up", file="crates/overlay-core/src/controller/input.rs")
    ]
}
ael.Invariant("trouble") {
    title = "Stable status artwork"
    statement = "Media trouble takes priority over audio trouble, which applies during playback. A quiet player differs from a departed one. Ordinary changes must settle and wait for an active fade to finish."
    scope = [ref.component("core")]
}

impl.Bind(ref.invariant("trouble")) {
    verified_by = [
        impl.symbol("the_record_follows_what_is_wrong")
        impl.symbol("a_blip_between_tracks_changes_nothing")
        impl.symbol("a_change_waits_for_the_one_under_way")
        impl.symbol("a_player_that_stays_is_quiet_not_gone")
    ]
}

ael.Operation(ref.component("core"), "status") {
    title = "Select status artwork"
    statement = "Outside demo mode a forced record appears immediately. Otherwise evaluate media, audio, sustained silence on eligible sources, then track availability."
    preserves = [ref.invariant("trouble")]
}

impl.Bind(ref.component("core").operation("status")) {
    code = [
        impl.symbol("Model::wanted_record", file="crates/overlay-core/src/model.rs")
        impl.symbol("Model::step_record", file="crates/overlay-core/src/model.rs")
    ]
}
# Settings pointer capture
ael.Invariant("cancel") {
    title = "Settings button cancellation"
    statement = "Releasing a toggle outside the pressed control leaves its feature flag unchanged."
    scope = [ref.component("draw")]
}

impl.Bind(ref.invariant("cancel")) {
    verified_by = [
        impl.symbol("release_elsewhere_cancels")
        impl.symbol("toggle_flips_the_flag")
    ]
}

ael.State(ref.component("draw"), "press") {
    title = "Settings pointer capture"
    statement = "The settings view remembers the pressed control across drag events so the release can cancel a button action."
    form = "model"
    concurrency = "single_owner"
    preserves = [ref.invariant("cancel")]
}

impl.Bind(ref.component("draw").state("press")) {
    code = [impl.symbol("SettingsView", file="crates/overlay-draw/src/settings.rs")]
}

ael.Operation(ref.component("draw"), "event") {
    title = "Handle settings input"
    statement = "Button releases compare the current hit with the original press while sliders update continuously during dragging."
    reads = [ref.component("draw").state("press")]
    writes = [ref.component("draw").state("press")]
    preserves = [ref.invariant("cancel")]
    post = ["Pointer release clears the pressed target."]
}

impl.Bind(ref.component("draw").operation("event")) {
    code = [impl.symbol("SettingsView::event", file="crates/overlay-draw/src/settings.rs")]
}
