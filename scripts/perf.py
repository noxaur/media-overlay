#!/usr/bin/env python3
"""Inspect saved renderer runs or benchmark the spinning and unchanged scenes."""

import argparse
import datetime
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def latest(path):
    # A writer may be appending the last line while we read it.
    row = None
    with path.open("rb") as stream:
        for line in stream:
            try:
                entry = json.loads(line)
            except (ValueError, UnicodeError):
                continue
            if isinstance(entry, dict) and entry.get("version") == 1:
                row = entry
    if row:
        row["path"] = str(path)
    return row


def benchmark(directory):
    env = dict(os.environ, MO_PERF_DIR=str(directory))
    if (ROOT / ".git").exists() and shutil.which("git"):
        revision = subprocess.check_output(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, text=True).strip()
        if subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT):
            revision += "-dirty"
        env["MO_PERF_REV"] = revision
    for mode in ("--bench", "--bench-idle"):
        subprocess.run(["cargo", "run", "--release", "-p", "overlay-gpu", "--example", "scene", "--", mode],
                       cwd=ROOT, env=env, check=True, stdout=sys.stderr)


def show(rows):
    if not rows:
        print("No saved runs. Run cargo run or scripts/perf.py bench.")
        return
    print("Started          Scene      Build    Batches   Done   Done/s    CPU%  RSS MiB   Vk MiB  Done ms  p50 ms  p95 ms  GPU")
    for row in rows:
        start = datetime.datetime.fromtimestamp(row["started_ms"] / 1000)
        frames = row.get("frame_ms", {})

        def number(value, divisor=1, digits=3):
            return "-" if value is None else f"{value / divisor:.{digits}f}"

        print(f"{start:%Y-%m-%d %H:%M} {row['run']:10} {row['profile']:7} {row['batches']:8} {row['completed']:6} "
              f"{number(row.get('completed_per_s'), 1, 1):>8} "
              f"{number(row['cpu_pct'], 1, 1):>7} {number(row['peak_rss_bytes'], 2**20, 1):>8} "
              f"{number(row['peak_vulkan_bytes'], 2**20, 1):>8} {number(row['completion_ms']):>8} "
              f"{number(frames.get('p50')):>7} {number(frames.get('p95')):>7}  {row['gpu']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", nargs="?", choices=["show", "bench"], default="show")
    parser.add_argument("--json", action="store_true", help="emit the latest snapshot per run as a JSON array")
    parser.add_argument("--limit", type=int, default=10, help="number of recent runs (default 10)")
    args = parser.parse_args()
    if args.limit < 1:
        parser.error("--limit must be positive")
    directory = Path(os.getenv("MO_PERF_DIR", "target/perf")).resolve()
    previous = set()
    if args.command == "bench":
        previous = set(directory.glob("*.jsonl"))
        benchmark(directory)
    rows = []
    for path in sorted(directory.glob("*.jsonl"), reverse=True):
        if path in previous:
            continue
        row = latest(path)
        if row:
            rows.append(row)
        if len(rows) == args.limit:
            break
    if args.json:
        print(json.dumps(rows, indent=2))
    else:
        show(rows)


if __name__ == "__main__":
    main()
