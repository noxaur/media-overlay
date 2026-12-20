import ael
import ael.impl
import ael.ref

ael.Invariant("following") {
    title = "Player and cover identity"
    statement = "Keep the current player while it plays. Otherwise prefer the most recent starter, retaining a paused track when none play. Clear the clock when the track disappears and reject late covers for a different URL."
    scope = [ref.component("linux")]
}

impl.Bind(ref.invariant("following")) {
    verified_by = [
        impl.symbol("follows_the_player_you_hear")
        impl.symbol("a_player_going_quiet_then_away_clears_the_track_and_the_clock")
        impl.symbol("a_slow_cover_for_the_previous_track_is_dropped")
    ]
}

ael.Operation(ref.component("linux"), "follow") {
    title = "Follow MPRIS changes"
    statement = "Choose a player after updates and accept nonempty artwork only for the current art URL."
    preserves = [ref.invariant("following")]
}

impl.Bind(ref.component("linux").operation("follow")) {
    code = [
        impl.symbol("State::choose", file="crates/overlay-linux/src/mpris.rs")
        impl.symbol("MprisMedia::update", file="crates/overlay-linux/src/mpris.rs")
        impl.symbol("MprisMedia::set_artwork", file="crates/overlay-linux/src/mpris.rs")
    ]
}

ael.State(ref.component("linux"), "views") {
    title = "Wayland view registry"
    statement = "The Linux event loop keeps weak references and dirty identifiers so queued redraws cannot keep closed panels alive."
    form = "model"
    concurrency = "single_owner"
}

impl.Bind(ref.component("linux").state("views")) {
    code = [impl.symbol("Views", file="crates/overlay-linux/src/gpu.rs")]
}

ael.Operation(ref.component("linux"), "pump") {
    title = "Schedule panel redraws"
    statement = "Keep drawable requests dirty while the GPU is busy. Clear drawn IDs at submission. A later request must survive delivery of the previous picture."
    reads = [ref.component("linux").state("views")]
    writes = [ref.component("linux").state("views")]
    errors = {"restart" = "After renderer replacement, request all registered views again."}
}

impl.Bind(ref.component("linux").operation("pump")) {
    code = [
        impl.symbol("request", file="crates/overlay-linux/src/gpu.rs")
        impl.symbol("pump", file="crates/overlay-linux/src/gpu.rs")
    ]
}

ael.Operation(ref.component("linux"), "present") {
    title = "Present the overlay"
    statement = "Hiding the overlay invalidates its generation. Discard older frames and force the next frame even if content is unchanged."
    errors = {"export" = "Fall back to pixel readback on DMA-BUF export failure."}
}

impl.Bind(ref.component("linux").operation("present")) {
    code = [
        impl.symbol("forget_overlay", file="crates/overlay-linux/src/gpu.rs")
        impl.symbol("Gpu::picture", file="crates/overlay-linux/src/gpu.rs")
        impl.symbol("Gpu::pump", file="crates/overlay-linux/src/gpu.rs")
    ]
}

# MediaRemote process lifetime
ael.State(ref.component("mac"), "child") {
    title = "MediaRemote process lifetime"
    statement = "The main queue owns the child and command pipe and tracks launch generations to reject obsolete exit callbacks."
    form = "model"
    concurrency = "single_owner"
    phases = ["offline", "running"]
    transitions = [
        ael.Transition { from = "offline", to = "running", via = [ref.component("mac").operation("launch")], condition = "The subprocess starts successfully." }
        ael.Transition { from = "running", to = "offline", via = [ref.component("mac").operation("exit")], condition = "The active generation exits." }
    ]
}

impl.Bind(ref.component("mac").state("child")) {
    code = [impl.symbol("Inner", file="crates/overlay-mac/src/media.rs")]
}

ael.Operation(ref.component("mac"), "launch") {
    title = "Start the bridge"
    statement = "The adapter starts the bundled bridge and dispatches output lines from the reader thread to the main queue."
    reads = [ref.component("mac").state("child")]
    writes = [ref.component("mac").state("child")]
    effects = ["io"]
    errors = {"unavailable" = "Report NoBridge if the library is missing or spawning fails."}
}

impl.Bind(ref.component("mac").operation("launch")) {
    unverified = [impl.Gap { reason = "Bridge startup and recovery require a macOS host with the bundled helper." }]
    code = [impl.symbol("Inner::launch", file="crates/overlay-mac/src/media.rs")]
}

ael.Operation(ref.component("mac"), "exit") {
    title = "Handle bridge termination"
    statement = "A matching exit clears the pipe and schedules another launch after two seconds if the owner survives."
    reads = [ref.component("mac").state("child")]
    writes = [ref.component("mac").state("child")]
    effects = ["blocking", "io"]
    errors = {"obsolete" = "Ignore an exit for a dropped owner or an older generation."}
}

impl.Bind(ref.component("mac").operation("exit")) {
    code = [impl.symbol("exited", file="crates/overlay-mac/src/media.rs")]
}

ael.Operation(ref.component("mac"), "receive") {
    title = "Receive player snapshots"
    statement = "The main queue clears trouble on ready or info and applies track updates only for info messages."
    reads = [ref.component("mac").state("child")]
    writes = [ref.component("mac").state("child")]
    interface = ref.interface("media_remote")
    errors = {"invalid_json" = "Skip malformed lines without updating the track."}
}

impl.Bind(ref.component("mac").operation("receive")) {
    code = [impl.symbol("deliver", file="crates/overlay-mac/src/media.rs")]
}

ael.Interface("media_remote") {
    title = "MediaRemote pipe protocol"
    statement = "The bundled helper emits newline-delimited JSON snapshots on stdout and accepts one playback command per stdin line."
    mechanism = "stream"
    compatibility = "Update both bundled endpoints together. Preserve ready and info message types and seek distances in seconds."
    delivery = "Ordered lines within a child lifetime. Commands have no acknowledgement."
}

impl.Bind(ref.interface("media_remote")) {
    code = [impl.symbol("mediaremote_bridge_run", file="crates/mediaremote-bridge/src/lib.rs"), impl.symbol("handle", file="crates/mediaremote-bridge/src/lib.rs")]
}

ael.Decision("signed_host") {
    title = "Apple-signed bridge host"
    statement = "The macOS adapter loads the helper through the system Perl executable to obtain Now Playing data."
    rationale = "MediaRemote restricts replies to Apple-signed processes on macOS 15.4 and later."
    rejected_alternatives = {"in_process" = "Loading directly in the app loses replies on affected systems."}
    governs = [ref.interface("media_remote"), ref.component("mac").operation("launch")]
}

ael.Flow("restore_media") {
    title = "Restore media updates"
    statement = "The adapter reconnects after a current child exits and waits for a valid status message before clearing trouble."
    mode = "recovery"
    recovers = [ref.component("mac").state("child")]
    trigger = "The active bridge closes its output pipe."
    steps = [
        ref.component("mac").operation("exit")
        "After two seconds, stop if the controller has been dropped."
        ref.component("mac").operation("launch")
        ref.component("mac").operation("receive")
    ]
}
