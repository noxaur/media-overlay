# Linux live resource benchmark

Use [live_perf.py](../scripts/live_perf.py) to sample the single running
MediaOverlay from the same desktop session. It reads procfs, MPRIS and NVIDIA
telemetry. It never launches the overlay or changes playback. Python 3.9+
needs no third-party packages.

## Quick start

```sh
scripts/live_perf.py
```

Run it again to compare. Each invocation samples for 60 seconds, prints a
summary and saves timestamped JSON in `target/live-perf/` in this checkout.
The Change column shows the relative change in each mean since the most recent
matching run. Negative means lower resource use. A dash means no reading or
no defined percentage change.

The defaults are Spotify, GPU 0 and the label `default`. Automatic comparisons
match the label, requested duration, player, playback state and GPU information.
Runs with mixed or unknown playback are saved and excluded from automatic
comparisons. The tool cannot detect changes in window layout or activity.
Use `scripts/live_perf.py --scenario expanded` to keep a separate history,
or `scripts/live_perf.py --duration 10` for a short check.

## Compare specific files or automate captures

Choose a stable workload, let the overlay settle, then capture it. Run the
second capture when the other build is already running under the same conditions.
Use the same scenario label for both. Keep display refresh, scale, window size,
visibility, effects, power profile, player and interaction pattern fixed.

```sh
scripts/live_perf.py capture --scenario compact-playing > before.json
scripts/live_perf.py capture --scenario compact-playing > after.json
scripts/live_perf.py compare before.json after.json > comparison.json
```

Use separate pairs for paused, expanded, dragging or other workloads. Repeat
each pair several times, alternating build order, and compare the median run
means. Check warnings and coverage first. Discard mixed playback runs and
repeat any run with ambiguous state or substantial gaps. A scenario is a label,
not an instruction to the player. A missing or additional MediaOverlay at a
sample boundary aborts capture. Short transitions between polls can be missed.

- Supply `--revision 074c1ed` only if independently confirmed for that binary.
  The executable path and SHA-256 come from the running PID when readable.
  The checkout's HEAD says nothing about an installed executable.
- The default `--player spotify` reads the MPRIS PlaybackStatus property with
  `busctl` and service activation disabled. Specify another bus name suffix if
  needed. This observes one player, which may differ from the overlay's selected
  source. State counts include the initial observation and each sample.
- Select the rendering NVIDIA device with `--gpu 0` (default index 0).
  The report includes device name, UUID and driver when available.

## Read the JSON

The live format records UTC start, requested and elapsed seconds, raw samples
at roughly one-second intervals, and per-metric mean, peak and coverage.
Slow probes can stretch intervals. CPU uses the change in process user and
system ticks divided by clock ticks per second and actual monotonic elapsed
time. Its mean is time weighted. 100% means one fully busy logical core.
Other means use available point readings.

RSS and proportional set size (PSS) come from smaps_rollup. Private memory
is Private_Clean plus Private_Dirty. All are in MiB. If rollup is inaccessible,
RSS falls back to the less precise VmRSS. GPU utilization is the matching
PID's SM activity percentage from `nvidia-smi pmon -s um`. VRAM is its
framebuffer allocation (fb), distinct from memory activity (mem). These
are driver samples with their own averaging window.

An unavailable tool, unsupported counter, absent PID row or driver dash yields
`null` for the affected reading. Numeric zero counts. Sparse GPU coverage can
bias the mean toward busy periods. Comparisons include both summaries and
after-minus-before mean changes in native units (percentage points for CPU
and GPU). Relative change is a percentage of the baseline and is null for a
zero baseline. Missing means yield null changes.

The historical RTX 5060 reference for Spotify playback on 074c1ed was 18.9%
of one CPU core, 8.4% GPU, 226 MiB RSS and 56 MiB VRAM. Its sample coverage
and PSS are unknown. Capture a fresh matched baseline before claiming savings.

Resource measurements cannot establish smoothness. Check visible motion and
interaction responsiveness under the same workload. Separately run
[perf.py](../scripts/perf.py) with `bench` for synthetic spinning and unchanged
scenes and review frame completion times, especially p95. Keep those runs
outside live captures. The live comparator rejects synthetic renderer data.

Run fixture tests with `python3 -B -m unittest discover -s scripts -p 'test_live_perf.py'`.
