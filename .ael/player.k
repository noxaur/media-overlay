import ael
import ael.impl
import ael.ref

ael.Decision("shared_canvas") {
    title = "Shared scene drawing"
    statement = "Both platform adapters render the same scenes through a single Vulkan implementation of Canvas."
    rationale = "Keeping native surface management in the adapters lets each scene be written once."
    governs = [ref.component("draw"), ref.component("gpu"), ref.component("mac"), ref.component("linux")]
}
impl.Bind(ref.component("draw")) { code = [impl.symbol("Canvas", file="crates/overlay-draw/src/canvas.rs")] }

ael.Requirement("spotify_drops") {
    title = "Spotify drop playback"
    statement = "Users can drop Spotify track or artist links, URIs and bare IDs without forwarding sharing parameters."
}
ael.Operation(ref.component("core"), "parse_drop") {
    title = "Validate dropped text"
    statement = "The parser accepts supported Spotify references and strips query strings and fragments before validating the ID."
    effects = { forbids = ["blocking", "io"] }
    satisfies = [ref.requirement("spotify_drops")]
}
impl.Bind(ref.component("core").operation("parse_drop")) {
    code = [impl.symbol("SpotifyDrop::parse"), impl.symbol("SpotifyDrop::parse_line")]
    verified_by = [impl.symbol("rejects_unrelated_or_malformed_drops"), impl.symbol("links_play_without_lookup")]
}

ael.Operation(ref.component("core"), "resolve_drop") {
    title = "Resolve dropped IDs"
    statement = "The resolver queries metadata only for bare IDs and assumes a track when offline."
    pre = ["Run resolution off the UI thread."]
    effects = ["blocking", "io"]
    satisfies = [ref.requirement("spotify_drops")]
}
impl.Bind(ref.component("core").operation("resolve_drop")) {
    code = [impl.symbol("SpotifyDrop::resolve"), impl.symbol("SpotifyDrop::resolve_with")]
    verified_by = [impl.symbol("bare_ids_use_metadata_and_fall_back_to_track_offline")]
}

ael.Invariant("latest_drop") {
    title = "Latest drop wins"
    statement = "Starting a new drop invalidates the previous lookup token before playback can change."
    category = "safety"
    scope = [ref.component("core")]
}
ael.Operation(ref.component("core"), "begin_drop") {
    title = "Supersede pending lookups"
    statement = "The player issues a weak token that expires on replacement or teardown."
    preserves = [ref.invariant("latest_drop")]
}
impl.Bind(ref.component("core").operation("begin_drop")) {
    code = [impl.symbol("LatestDrop::begin")]
}
impl.Bind(ref.invariant("latest_drop")) {
    verified_by = [impl.symbol("newer_drop_supersedes_pending_lookup")]
}

ael.Operation(ref.component("core"), "landing") {
    title = "Choose docking position"
    preserves = [ref.invariant("docking")]
    statement = "The docking policy keeps the player accessible when the host cannot place windows offscreen."
    effects = { forbids = ["blocking", "io"] }
}
impl.Bind(ref.component("core").operation("landing")) {
    code = [impl.symbol("DockingPolicy::landing")]
    verified_by = [impl.symbol("plain_wayland_only_floats"), impl.symbol("deep_push_still_mounts_when_tabs_are_unavailable")]
}
