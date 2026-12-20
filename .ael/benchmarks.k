import ael
import ael.impl
import ael.ref

ael.Requirement("comparable_runs") {
    title = "Comparable performance runs"
    statement = "Automatic comparisons exclude unstable playback and distinguish missing measurements from measured zeroes."
}
ael.Operation(ref.component("tools"), "summarize") {
    title = "Aggregate live measurements"
    statement = "The benchmark weights CPU usage by elapsed time and reports missing samples separately."
    satisfies = [ref.requirement("comparable_runs")]
}
impl.Bind(ref.component("tools").operation("summarize")) {
    code = [impl.symbol("summarize", file="scripts/live_perf.py")]
    verified_by = [impl.symbol("Aggregation::test_weighted_cpu_and_partial_data")]
}
ael.Operation(ref.component("tools"), "compare") {
    title = "Compare benchmark runs"
    statement = "Automatic selection skips unstable playback while explicit comparisons warn about differing playback states."
    description = "Report absolute deltas where possible and omit relative changes against a zero baseline."
    satisfies = [ref.requirement("comparable_runs")]
}
impl.Bind(ref.component("tools").operation("compare")) {
    code = [impl.symbol("compare", file="scripts/live_perf.py"), impl.symbol("previous_run"), impl.symbol("report", file="scripts/live_perf.py")]
    verified_by = [impl.symbol("Aggregation::test_comparison"), impl.symbol("CommandLine::test_unstable_playback_is_excluded")]
}
