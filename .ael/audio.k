import ael
import ael.impl
import ael.ref

ael.State(ref.component("core"), "samples") {
    title = "Latest mono samples"
    statement = "One audio writer publishes blocks to a bounded ring for one frame reader."
    form = "stream"
    concurrency = "atomic"
    consistency = "A reader overtaken by the writer can see a mixed window."
}
ael.Decision("audio_handoff") {
    title = "Keep audio callbacks independent"
    statement = "The frame loop accepts occasional visual inaccuracies so audio callbacks never wait for a reader."
    rationale = "A torn window affects a frame of the visualization. Blocking the audio producer would delay subsequent callbacks."
    governs = [ref.component("core").state("samples"), ref.component("core").operation("publish_samples")]
    rejected_alternatives = { reader_lock = "A frame reader holding a mutex could stall the audio thread." }
}
ael.Operation(ref.component("core"), "publish_samples") {
    title = "Publish a callback block"
    statement = "The writer stores mono samples in ring order and publishes the cursor after the block."
    pre = ["Only the audio producer appends samples."]
    writes = [ref.component("core").state("samples")]
    effects = { forbids = ["blocking", "io", "allocates"] }
}
impl.Bind(ref.component("core").operation("publish_samples")) {
    code = [impl.symbol("SampleRing::append_block"), impl.symbol("SampleRing::latest")]
    verified_by = [impl.symbol("blocks_wrap_and_mix_with_single_samples"), impl.symbol("ring_returns_latest_in_order")]
    unverified = [impl.Gap { reason = "Sequential wrap tests cannot establish callback latency or concurrent memory ordering." }]
}
ael.Operation(ref.component("core"), "analyze") {
    title = "Update audio visualization"
    statement = "The analyzer updates the waveform independently of spectrum cadence and decays to silence when callbacks stop."
    reads = [ref.component("core").state("samples")]
    description = "With a live sample ring, a fresh waveform can lead the next transform. Reusing a spectrum must not repeat an onset."
}
impl.Bind(ref.component("core").operation("analyze")) {
    code = [impl.symbol("Analyzer::update")]
    verified_by = [impl.symbol("waveform_leads_pending_spectrum_and_flux_only_fires_once"), impl.symbol("stopped_callbacks_and_published_zeros_both_clear_and_rearm")]
}

ael.Operation(ref.component("mac"), "idle_gate") {
    title = "Coordinate sound and sleep"
    statement = "The display link arms before sleeping so sound between quiet frames can cancel sleep."
    description = "The first sound disarms the gate and queues a main-thread wake. Further sounds coalesce until the gate rearms."
}
impl.Bind(ref.component("mac").operation("idle_gate")) {
    code = [impl.symbol("WakeGate::confirm_idle"), impl.symbol("AudioWake::sound"), impl.symbol("set_idle")]
    verified_by = [impl.symbol("sound_between_quiet_frames_prevents_sleep_and_coalesces_wakes")]
    unverified = [impl.Gap { reason = "The gate test does not drive a real display link or dispatch queue." }]
}

ael.Operation(ref.component("linux"), "pace_frames") {
    title = "Pace display updates"
    statement = "Linux caps extra display callbacks and avoids replaying time spent asleep when the player wakes."
    effects = { forbids = ["blocking", "io"] }
}
impl.Bind(ref.component("linux").operation("pace_frames")) {
    code = [impl.symbol("Cadence::vsync"), impl.symbol("Cadence::steps"), impl.symbol("Cadence::wake")]
    verified_by = [
        impl.symbol("extra_callbacks_do_not_raise_playback_rate_or_break_the_cap")
        impl.symbol("slow_paints_preserve_model_time_without_replaying_sleep")
        impl.symbol("waking_does_not_simulate_time_before_the_event")
    ]
}
