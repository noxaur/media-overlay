import ael
import ael.impl
import ael.ref

ael.Interface("platform") {
    title = "Desktop services"
    statement = "The host supplies media control, audio and preferences to the portable player."
    mechanism = "api"
    compatibility = "Update both host implementations when changing required Rust trait methods."
}
impl.Bind(ref.interface("platform")) {
    code = [impl.symbol("Platform", file="crates/overlay-core/src/platform.rs"), impl.symbol("MediaController::play_spotify"), impl.symbol("AudioSource::latest_samples")]
}

ael.Operation(ref.component("app"), "start_player") {
    title = "Connect player and views"
    statement = "The executable builds the model from host services and publishes a weak controller reference to views."
    interface = ref.interface("platform")
}
impl.Bind(ref.component("app").operation("start_player")) {
    code = [impl.symbol("new_model"), impl.symbol("start_controller")]
    unverified = [impl.Gap { reason = "No integration test exercises view callbacks during controller startup and teardown." }]
}

ael.Config(ref.component("core"), "spotify_drops") {
    title = "Spotify drop setting"
    statement = "The live Spotify drops preference controls playback requests independently of the selected player and vinyl mode."
    description = "MO_FLAG_spotifyDrops=0 locks the setting off at launch."
    set_at = "dynamic"
    values = ["on", "off"]
    default = "on"
}
impl.Bind(ref.component("core").config("spotify_drops")) {
    code = [impl.symbol("FeatureFlag::SPOTIFY_DROPS")]
}

ael.Invariant("preferences") {
    title = "Feature override precedence"
    statement = "Environment overrides lock supported flags for the session and unsupported flags remain off."
    scope = [ref.component("core")]
}
impl.Bind(ref.invariant("preferences")) {
    verified_by = [impl.symbol("defaults_and_platforms"), impl.symbol("environment_locks_a_flag")]
}

ael.Operation(ref.component("core"), "set_flag") {
    title = "Apply feature preferences"
    statement = "Restoring an editable flag to its default removes the saved override."
    preserves = [ref.invariant("preferences")]
    description = "Scale is clamped to 50–200 percent. Reset clears scale and editable overrides, preserving environment locks. Observers receive changes."
}
impl.Bind(ref.component("core").operation("set_flag")) {
    code = [impl.symbol("FeatureFlags::is_on"), impl.symbol("FeatureFlags::set"), impl.symbol("FeatureFlags::reset_all"), impl.symbol("FeatureFlags::set_scale_percent")]
    verified_by = [impl.symbol("setting_to_default_forgets_and_notifies")]
}

ael.Operation(ref.component("core"), "dispatch_drop") {
    title = "Gate Spotify playback"
    statement = "The controller checks the current setting again before handing a parsed drop to the media service."
    when = [ael.ConfigGate { config = ref.component("core").config("spotify_drops"), any_of = ["on"] }]
    errors = { disabled = "Return false without issuing a playback request." }
}
impl.Bind(ref.component("core").operation("dispatch_drop")) {
    code = [impl.symbol("OverlayController::accepts_spotify_drops"), impl.symbol("OverlayController::drop_spotify")]
    verified_by = [impl.symbol("spotify_drops_follow_the_live_setting_independently_of_vinyl_and_current_player")]
}

ael.Operation(ref.component("linux"), "play_drop") {
    title = "Open Spotify through MPRIS"
    statement = "Linux resolves the item on a worker and tries MPRIS OpenUri before the desktop URI handler."
    interface = ref.interface("platform")
    calls = [ref.component("core").operation("begin_drop"), ref.component("core").operation("resolve_drop")]
    description = "Recheck the pending token after resolution and each activation delay."
}
impl.Bind(ref.component("linux").operation("play_drop")) {
    code = [impl.symbol("MprisMedia::play_spotify")]
    verified_by = [impl.symbol("drops_target_spotify_even_when_another_player_is_active")]
    unverified = [impl.Gap { reason = "The private bus test does not exercise D-Bus failure or cancellation during desktop activation." }]
}
ael.Operation(ref.component("mac"), "play_drop") {
    title = "Open Spotify on macOS"
    statement = "A worker resolves the item and falls back to opening the URI if AppleScript fails."
    interface = ref.interface("platform")
    calls = [ref.component("core").operation("begin_drop"), ref.component("core").operation("resolve_drop")]
    description = "Check the token before invoking AppleScript and again before fallback."
}
impl.Bind(ref.component("mac").operation("play_drop")) {
    code = [impl.symbol("MediaRemoteMedia::play_spotify")]
    unverified = [impl.Gap { reason = "The token test does not exercise a denied Automation request or the fallback launch." }]
}

ael.Flow("spotify_playback") {
    title = "Drop to playback"
    statement = "The selected adapter resolves an enabled drop off the UI thread and checks freshness before launching playback."
    mode = "pipeline"
    trigger = "A host receives a text drop."
    steps = [
        ref.component("core").operation("parse_drop")
        ref.component("core").operation("dispatch_drop")
        "The active host invokes linux::play_drop or mac::play_drop."
        ref.component("core").operation("begin_drop")
        ref.component("core").operation("resolve_drop")
        "Abort on failed resolution or an expired token. Recheck before trying the host fallback."
    ]
    satisfies = [ref.requirement("spotify_drops")]
}

ael.State(ref.component("linux"), "preferences") {
    title = "Linux preferences file"
    statement = "The host stores boolean and integer preferences in media-overlay/preferences.json under XDG_CONFIG_HOME or the home configuration directory."
    form = "store"
    persistence = "disk"
}
ael.Operation(ref.component("linux"), "persist_settings") {
    title = "Load and save settings"
    statement = "Linux treats unreadable JSON as empty and saves changes by renaming a sibling temporary file."
    reads = [ref.component("linux").state("preferences")]
    writes = [ref.component("linux").state("preferences")]
    effects = ["io", "blocking"]
    errors = { write_failure = "The in-memory change survives for this session. A restart may restore the old value." }
}
impl.Bind(ref.component("linux").operation("persist_settings")) {
    code = [impl.symbol("FilePreferences::at"), impl.symbol("FilePreferences::save"), impl.symbol("FilePreferences::path_in")]
    verified_by = [impl.symbol("path_follows_xdg_then_home"), impl.symbol("values_survive_a_restart"), impl.symbol("a_broken_file_reads_as_empty")]
    unverified = [impl.Gap { reason = "Restart tests do not inject write or rename failures." }]
}
