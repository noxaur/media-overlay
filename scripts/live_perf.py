#!/usr/bin/env python3
"""Measure an already running Linux MediaOverlay or compare two live JSON runs."""

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time

FORMAT = "media-overlay-live-v1"
METRICS = ("cpu_pct", "rss_mib", "pss_mib", "private_mib", "gpu_sm_pct", "vram_mib")


def query(*args):
    try:
        return subprocess.check_output(args, stderr=subprocess.DEVNULL, timeout=2,
                                       text=True, errors="replace").strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def playback(player):
    result = query("busctl", "--user", "--auto-start=no", "get-property",
                   "org.mpris.MediaPlayer2." + player, "/org/mpris/MediaPlayer2",
                   "org.mpris.MediaPlayer2.Player", "PlaybackStatus")
    for state in ("Playing", "Paused", "Stopped"):
        if result == f's "{state}"':
            return state
    return None


def pmon(output, pid, gpu):
    # Driver versions add columns. The second comment contains units, not names.
    columns = []
    for line in output.splitlines():
        fields = line.split()
        if fields[:3] == ["#", "gpu", "pid"]:
            columns = fields[1:]
        if fields[:2] == [str(gpu), str(pid)]:
            row = dict(zip(columns, fields))

            def number(key):
                value = row.get(key, "")
                return int(value) if value.isdecimal() else None

            return {"gpu_sm_pct": number("sm"), "vram_mib": number("fb")}
    return {"gpu_sm_pct": None, "vram_mib": None}


def memory(output):
    kb = {}
    for line in output.splitlines():
        fields = line.split()
        if len(fields) == 3 and fields[2] == "kB" and fields[1].isdecimal():
            kb[fields[0].rstrip(":")] = int(fields[1])

    def mib(*keys):
        if all(key in kb for key in keys):
            return sum(kb[key] for key in keys) / 1024
        return None

    return {"rss_mib": mib("Rss") if "Rss" in kb else mib("VmRSS"),
            "pss_mib": mib("Pss"), "private_mib": mib("Private_Clean", "Private_Dirty")}


def read_memory(proc):
    for name in ("smaps_rollup", "status"):
        try:
            return memory((proc / name).read_text(errors="replace"))
        except OSError:
            continue
    return memory("")


def instance(root=Path("/proc")):
    matches = []
    for proc in root.glob("[0-9]*"):
        try:
            if (proc / "comm").read_bytes() == b"MediaOverlay\n":
                state = (proc / "stat").read_bytes().rsplit(b") ", 1)[-1][:1]
                if state not in (b"Z", b"X", b"x"):
                    matches.append(proc)
        except OSError:
            continue
    if len(matches) != 1:
        raise ValueError(f"expected one MediaOverlay, found {len(matches)} "
                         f"(PIDs {', '.join(p.name for p in matches) or 'none'})")
    return matches[0]


def parse_stat(line):
    # The parenthesized comm can itself contain spaces and closing parentheses.
    fields = line.rsplit(")", 1)[1].split()
    return int(fields[19]), int(fields[11]) + int(fields[12])


def snapshot(proc):
    start, ticks = parse_stat((proc / "stat").read_text())
    return start, ticks, time.monotonic()


def build_identity(proc, revision):
    exe = proc / "exe"
    try:
        path = os.readlink(exe)
        digest = hashlib.sha256(exe.read_bytes()).hexdigest()
    except OSError:
        path = digest = None
    return {"executable": path, "sha256": digest, "reported_revision": revision}


def summarize(samples, initial_state):
    states = Counter([initial_state] + [s["playback"] for s in samples])
    missing = states.pop(None, 0)
    state = "mixed" if len(states) > 1 else next(iter(states), None)
    metrics = {}
    for key in METRICS:
        valid = [s for s in samples if s[key] is not None]
        if key == "cpu_pct":
            mean = sum(s[key] * s["interval_s"] for s in valid) / sum(s["interval_s"] for s in valid)
        else:
            mean = statistics.mean(s[key] for s in valid) if valid else None
        metrics[key] = {"mean": mean, "peak": max((s[key] for s in valid), default=None),
                        "available": len(valid), "missing": len(samples) - len(valid)}
    return {"playback": state, "state_counts": dict(states), "unknown_states": missing,
            "metrics": metrics}


def capture(args):
    if sys.platform != "linux":
        raise ValueError("capture requires Linux")
    proc = instance()
    pid = int(proc.name)
    identity = snapshot(proc)[0]
    build = build_identity(proc, args.revision)
    gpu_info = query("nvidia-smi", "-i", str(args.gpu),
                     "--query-gpu=name,uuid,driver_version", "--format=csv,noheader")
    hz = os.sysconf("SC_CLK_TCK")
    initial = playback(args.player)
    started = datetime.now(timezone.utc).isoformat()
    start, ticks, begin = snapshot(proc)
    if start != identity:
        raise ValueError("MediaOverlay PID was reused")
    previous = begin
    samples = []
    deadline = begin + 1
    while previous - begin < args.duration:
        time.sleep(max(0, deadline - time.monotonic()))
        if instance() != proc:
            raise ValueError("MediaOverlay changed during capture")
        start, current, now = snapshot(proc)
        if start != identity:
            raise ValueError("MediaOverlay PID was reused")
        interval = now - previous
        row = {"elapsed_s": now - begin, "interval_s": interval,
               "cpu_pct": 100 * (current - ticks) / hz / interval,
               **read_memory(proc), "playback": playback(args.player),
               **pmon(query("nvidia-smi", "pmon", "-s", "um", "-c", "1", "-i", str(args.gpu)),
                      pid, args.gpu)}
        samples.append(row)
        previous, ticks = now, current
        deadline = begin + min(args.duration, int(now - begin) + 1)
    if instance() != proc or snapshot(proc)[0] != identity:
        raise ValueError("MediaOverlay changed during capture")
    return {"format": FORMAT, "scenario": args.scenario, "pid": pid, "build": build,
            "gpu_index": args.gpu, "gpu_info": gpu_info or None, "player": args.player,
            "started_utc": started, "requested_s": args.duration, "duration_s": previous - begin,
            "initial_playback": initial, "samples": samples, **summarize(samples, initial)}


def compare(before, after):
    if any(run.get("format") != FORMAT for run in (before, after)):
        raise ValueError("compare requires two live benchmark JSON files")
    warnings = [f"{key} differs" for key in ("scenario", "requested_s", "player", "playback",
                                            "gpu_index", "gpu_info") if before[key] != after[key]]
    for label, run in (("before", before), ("after", after)):
        if run["playback"] == "mixed" or run["unknown_states"]:
            warnings.append(f"{label} playback was mixed or incompletely observed")
        gaps = [k for k in METRICS if run["metrics"][k]["missing"]]
        if gaps:
            warnings.append(f"{label} missing samples for " + ", ".join(gaps))
    changes = {}
    for key in METRICS:
        a, b = (run["metrics"][key]["mean"] for run in (before, after))
        delta = b - a if a is not None and b is not None else None
        changes[key] = {"delta": delta, "relative_pct": 100 * delta / a if a and delta is not None else None}

    def summary(run):
        return {k: v for k, v in run.items() if k != "samples"}

    return {"format": "media-overlay-live-comparison-v1", "before": summary(before),
            "after": summary(after), "mean_changes": changes, "warnings": warnings}


HISTORY = Path(__file__).resolve().parents[1] / "target" / "live-perf"


def previous_run(run):
    if run["unknown_states"] or run["playback"] == "mixed":
        return None
    keys = ("format", "scenario", "requested_s", "player", "playback", "gpu_index", "gpu_info")
    for path in sorted(HISTORY.glob("run-*.json"), reverse=True):
        try:
            old = json.loads(path.read_text())
            if (all(old[k] == run[k] for k in keys) and not old["unknown_states"]
                    and old["started_utc"] < run["started_utc"]):
                return path, compare(old, run)
        except (ValueError, KeyError, TypeError, AttributeError, OSError):
            continue
    return None


def report(run):
    HISTORY.mkdir(parents=True, exist_ok=True)
    path = HISTORY / f"run-{run['started_utc']}.json"
    with path.open("x") as stream:
        json.dump(run, stream, indent=2, allow_nan=False)
    previous = previous_run(run)
    print(f"{run['scenario']} · {run['player']} {run['playback'] or 'unknown'} · {run['duration_s']:.1f}s")
    if previous:
        print(f"Compared with {previous[0].name}")
    elif run["unknown_states"] or run["playback"] == "mixed":
        print("Playback changed or was unavailable. Skipping automatic comparison.")
    else:
        print("First matching run. Repeat the command to compare.")
    print(f"{'Metric':<16} {'Mean':>9} {'Peak':>9} {'Samples':>9}" + ("    Change" if previous else ""))
    labels = ("CPU %", "RSS MiB", "PSS MiB", "Private MiB", "GPU SM %", "VRAM MiB")
    for key, label in zip(METRICS, labels):
        metric = run["metrics"][key]
        mean, peak = ("—" if metric[k] is None else f"{metric[k]:.1f}" for k in ("mean", "peak"))
        count = f"{metric['available']}/{len(run['samples'])}"
        line = f"{label:<16} {mean:>9} {peak:>9} {count:>9}"
        if previous:
            change = previous[1]["mean_changes"][key]["relative_pct"]
            line += f"{change:+9.1f}%" if change is not None else "         —"
        print(line)
    if previous:
        for warning in previous[1]["warnings"]:
            print(f"Warning: {warning}")
    print(f"Saved {path}")


def main(argv=None):
    # Defaults on the capture subparser would overwrite options before the command.
    defaults = argparse.Namespace(scenario="default", duration=60, player="spotify", gpu=0, revision=None)
    live = argparse.ArgumentParser(add_help=False, argument_default=argparse.SUPPRESS)
    live.add_argument("--scenario", help="workload label (default: default)")
    live.add_argument("--duration", type=int, help="seconds (default 60)")
    live.add_argument("--player", help="MPRIS bus name suffix")
    live.add_argument("--gpu", type=int, help="NVIDIA GPU index")
    live.add_argument("--revision", help="known revision of the running binary, supplied by operator")
    parser = argparse.ArgumentParser(description=__doc__ + " With no command, save a run and compare "
                                     "with the last matching capture.", parents=[live])
    commands = parser.add_subparsers(dest="command", metavar="[{capture,compare}]")
    commands.add_parser("capture", parents=[live], help="write raw JSON to stdout instead")
    diff = commands.add_parser("compare", help="compare means, after minus before")
    diff.add_argument("before", type=Path)
    diff.add_argument("after", type=Path)
    args = parser.parse_args(argv, namespace=defaults)
    try:
        if args.command != "compare":
            if args.duration < 1 or args.gpu < 0 or not args.scenario.strip():
                parser.error("use positive duration, nonnegative GPU index and nonempty scenario")
            if args.command is None:
                print(f"Sampling MediaOverlay for {args.duration}s…", file=sys.stderr)
                report(capture(args))
                return
            result = capture(args)
        else:
            result = compare(json.loads(args.before.read_text()), json.loads(args.after.read_text()))
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
