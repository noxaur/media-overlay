import ael
import ael.impl
import ael.ref

ael.Interface("drawing") {
    title = "Portable drawing surface"
    statement = "Scene authors express text, images and layered geometry through Canvas and Compositor."
    mechanism = "api"
    compatibility = "Keep scene callers and the Vulkan implementation in sync when trait methods change."
}
impl.Bind(ref.interface("drawing")) {
    code = [impl.symbol("Canvas::draw_text"), impl.symbol("Canvas::measure_text"), impl.symbol("Compositor", file="crates/overlay-draw/src/compose.rs"), impl.symbol("Compositor::layer")]
}

ael.Requirement("panel_seek") {
    title = "Cancelable position scrubbing"
    statement = "Users can preview a position while dragging and cancel without seeking the player."
}
ael.Operation(ref.component("draw"), "panel_input") {
    title = "Handle panel gestures"
    statement = "The panel clamps scrub previews, sends a seek on release and clears the gesture on cancellation."
    satisfies = [ref.requirement("panel_seek")]
}
impl.Bind(ref.component("draw").operation("panel_input")) {
    code = [impl.symbol("MenubarPanel::event")]
    verified_by = [impl.symbol("scrubbing_seeks_on_release"), impl.symbol("cancelled_scrub_does_not_seek_on_drag_end"), impl.symbol("release_off_the_button_does_nothing")]
}

ael.State(ref.component("text"), "shapes") {
    title = "Shaped text cache"
    statement = "The layout cache checks both text and style before returning a matching shaped run."
    form = "cache"
    invalidation = "Evict least recently used entries and clear the cache when setting the UI family."
}
ael.Operation(ref.component("text"), "layout") {
    title = "Measure and shape text"
    statement = "Repeated text and style requests reuse shaped glyphs while empty text measures zero."
    reads = [ref.component("text").state("shapes")]
    writes = [ref.component("text").state("shapes")]
}
impl.Bind(ref.component("text").operation("layout")) {
    code = [impl.symbol("shape", file="crates/overlay-text/src/lib.rs"), impl.symbol("measure", file="crates/overlay-text/src/lib.rs"), impl.symbol("set_ui_family", file="crates/overlay-text/src/lib.rs")]
    verified_by = [impl.symbol("shape_is_cached"), impl.symbol("empty_text_measures_zero"), impl.symbol("concurrent_shaping")]
    unverified = [impl.Gap { reason = "Cache reuse tests do not switch desktop font families or force hash collisions." }]
}

ael.State(ref.component("gpu"), "pending_scene") {
    title = "Undelivered scene"
    statement = "The renderer retains the newest completed scene until collection, replacement or explicit release."
    form = "model"
    concurrency = "single_owner"
}
impl.Bind(ref.component("gpu").state("pending_scene")) {
    code = [impl.symbol("Renderer", file="crates/overlay-gpu/src/renderer.rs")]
}
ael.Invariant("retain_scene") {
    title = "Preserve pending scene delivery"
    statement = "Submitting only view updates must preserve an undelivered scene for the next collection."
    scope = [ref.component("gpu")]
}
impl.Bind(ref.invariant("retain_scene")) {
    verified_by = [impl.symbol("a_view_only_batch_keeps_an_undelivered_scene")]
}
ael.Operation(ref.component("gpu"), "submit") {
    title = "Submit GPU work"
    statement = "The renderer submits scenes and independent views without waiting for the submitted work to finish."
    description = "A false submit_frame result can indicate unchanged content, a busy GPU or no free output. Retry on the next frame."
    writes = [ref.component("gpu").state("pending_scene")]
    preserves = [ref.invariant("retain_scene")]
}
impl.Bind(ref.component("gpu").operation("submit")) {
    code = [impl.symbol("Renderer::submit_frame"), impl.symbol("Batch::submit")]
    verified_by = [impl.symbol("frames_sent_without_waiting_match_and_lose_nothing"), impl.symbol("batches_run_without_waiting_and_lose_nothing")]
}
ael.Operation(ref.component("gpu"), "collect") {
    title = "Collect completed images"
    effects = ["blocking"]
    statement = "The renderer drains finished views and the newest ready scene together without delivering them twice."
    reads = [ref.component("gpu").state("pending_scene")]
    writes = [ref.component("gpu").state("pending_scene")]
    preserves = [ref.invariant("retain_scene")]
    description = "Polling callers pass wait=false. Blocking collection is available for synchronous consumers."
}
impl.Bind(ref.component("gpu").operation("collect")) {
    code = [impl.symbol("Renderer::collect_batch"), impl.symbol("Renderer::collect"), impl.symbol("Renderer::complete")]
    verified_by = [impl.symbol("a_batch_carries_a_frame_and_views_together"), impl.symbol("layers_are_handed_over_once_and_match")]
}
ael.Operation(ref.component("gpu"), "hide_scene") {
    title = "Release a hidden scene"
    statement = "On macOS the renderer discards hidden scene output and redraws when the window reopens."
    writes = [ref.component("gpu").state("pending_scene")]
    description = "Keep textures alive until their in-flight commands finish. Independent views can remain active."
}
impl.Bind(ref.component("gpu").operation("hide_scene")) {
    code = [impl.symbol("Renderer::release_scene")]
    verified_by = [impl.symbol("hiding_discards_an_in_flight_scene_and_reopening_redraws_it")]
}

ael.Config(ref.component("linux"), "dmabuf") {
    title = "Linux presentation mode"
    statement = "MO_DMABUF=0 forces pixel output while automatic selection requires a modifier shared with the compositor."
    values = ["auto", "pixels"]
    default = "auto"
    description = "These are effective modes. Any environment value other than the literal 0 selects automatic negotiation."
}
ael.Operation(ref.component("linux"), "select_output") {
    title = "Negotiate direct presentation"
    when = [ael.ConfigGate { config = ref.component("linux").config("dmabuf"), any_of = ["auto"] }]
    statement = "Automatic selection falls back to pixels when the compositor and GPU share no modifier."
    description = "If importing a buffer fails later, discard the cached overlay and switch to pixels."
}
impl.Bind(ref.component("linux").operation("select_output")) {
    code = [impl.symbol("choose_output")]
    unverified = [impl.Gap { reason = "Renderer tests do not exercise compositor negotiation or the environment override." }]
}
ael.Operation(ref.component("linux"), "deliver_views") {
    title = "Match views before delivery"
    effects = { forbids = ["blocking"] }
    reads = [ref.component("linux").state("views")]
    writes = [ref.component("linux").state("views")]
    statement = "Linux removes hidden or dropped views from pending work and rejects pictures for obsolete sizes."
}
impl.Bind(ref.component("linux").operation("deliver_views")) {
    code = [impl.symbol("Views::waiting"), impl.symbol("Views::shown"), impl.symbol("deliver", file="crates/overlay-linux/src/gpu.rs")]
    verified_by = [impl.symbol("hidden_and_dropped_views_stop_waiting"), impl.symbol("only_views_on_screen_are_handed_pictures")]
}
ael.Flow("linux_frame") {
    title = "Linux frame delivery"
    statement = "Linux paces scene updates and delivers completed pictures only to views that still match."
    mode = "pipeline"
    trigger = "The display requests an overlay frame."
    steps = [
        ref.component("linux").operation("pace_frames")
        ref.component("gpu").operation("submit")
        "Poll for completion while work remains in flight."
        ref.component("gpu").operation("collect")
        ref.component("linux").operation("deliver_views")
    ]
}
