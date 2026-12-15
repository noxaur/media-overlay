#!/usr/bin/env python3
"""Sample an existing macOS overlay and its descendants, including the Now Playing bridge."""
import argparse
import ctypes as ct
import json
import math
import functools
import subprocess
import time


@functools.cache
def registry():
    # Read only the AGX properties we need, without spawning ioreg for every window.
    io = ct.CDLL("/System/Library/Frameworks/IOKit.framework/IOKit")
    cf = ct.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
    ptr, port, index = ct.c_void_p, ct.c_uint32, ct.c_long

    def bind(lib, name, result, *args):
        fn = getattr(lib, name)
        fn.argtypes, fn.restype = args, result
        return fn

    match = bind(io, "IOServiceMatching", ptr, ct.c_char_p)
    services = bind(io, "IOServiceGetMatchingServices", ct.c_int, port, ptr, ct.POINTER(port))
    advance = bind(io, "IOIteratorNext", port, port)
    children = bind(io, "IORegistryEntryGetChildIterator", ct.c_int, port, ct.c_char_p, ct.POINTER(port))
    conforms = bind(io, "IOObjectConformsTo", ct.c_bool, port, ct.c_char_p)
    release = bind(io, "IOObjectRelease", ct.c_int, port)
    entry_id = bind(io, "IORegistryEntryGetRegistryEntryID", ct.c_int, port, ct.POINTER(ct.c_uint64))
    prop = bind(io, "IORegistryEntryCreateCFProperty", ptr, port, ptr, ptr, ct.c_uint32)
    drop = bind(cf, "CFRelease", None, ptr)
    string = bind(cf, "CFStringCreateWithCString", ptr, ptr, ct.c_char_p, ct.c_uint32)
    read = bind(cf, "CFStringGetCString", ct.c_bool, ptr, ct.c_char_p, index, ct.c_uint32)
    count = bind(cf, "CFArrayGetCount", index, ptr)
    item = bind(cf, "CFArrayGetValueAtIndex", ptr, ptr, index)
    get = bind(cf, "CFDictionaryGetValue", ptr, ptr, ptr)
    number = bind(cf, "CFNumberGetValue", ct.c_bool, ptr, ct.c_int, ptr)
    utf8 = 0x08000100
    creator, usage, elapsed = [string(None, key, utf8) for key in
                               (b"IOUserClientCreator", b"AppUsage", b"accumulatedGPUTime")]

    def snapshot():
        devices = port()
        if services(0, match(b"AGXAccelerator"), ct.byref(devices)):
            return {}
        clients = {}
        try:
            while device := advance(devices):
                try:
                    collect(device, clients)
                finally:
                    release(device)
        finally:
            release(devices)
        return clients

    def collect(device, clients):
        iterator = port()
        if children(device, b"IOService", ct.byref(iterator)):
            return
        try:
            while client := advance(iterator):
                if not conforms(client, b"AGXDeviceUserClient"):
                    release(client)
                    continue
                name = prop(client, creator, None, 0)
                data = prop(client, usage, None, 0)
                try:
                    buf = ct.create_string_buffer(1024)
                    ident = ct.c_uint64()
                    if not (name and data and read(name, buf, len(buf), utf8)
                            and buf.value.startswith(b"pid ") and not entry_id(client, ct.byref(ident))):
                        continue
                    pid = int(buf.value[4:].split(b",")[0])
                    times = []
                    for i in range(count(data)):
                        value = get(item(data, i), elapsed)
                        ns = ct.c_int64()
                        if value and number(value, 4, ct.byref(ns)):  # kCFNumberSInt64Type
                            times.append(ns.value)
                    if times:
                        clients[pid, ident.value] = sum(times)
                finally:
                    if data:
                        drop(data)
                    if name:
                        drop(name)
                    release(client)
        finally:
            release(iterator)

    return snapshot


def gpu_times():
    read = registry()
    before = time.monotonic_ns()
    clients = read()
    return (before + time.monotonic_ns()) // 2, clients


def gpu_delta(before, after, pids):
    clients = {key for key in before.keys() | after.keys() if key[0] in pids}
    if not clients or any(key not in before or key not in after or after[key] < before[key] for key in clients):
        return None
    return sum(after[key] - before[key] for key in clients)


def summary(rows):
    def percentile(key, p):
        values = sorted(row[key] for row in rows if row[key] is not None)
        return values[math.ceil(len(values) * p / 100) - 1] if len(values) == len(rows) else None

    return dict(
        samples=len(rows),
        cpu_p50=percentile("cpu", 50),
        cpu_p95=percentile("cpu", 95),
        cpu_p99=percentile("cpu", 99),
        cpu_max=percentile("cpu", 100),
        tree_mb_max=percentile("tree_mb", 100),
        app_lifetime_peak_mb=percentile("peak_mb", 100),
        gpu_samples=sum(row["gpu"] is not None for row in rows),
        gpu_observed_max=max((row["gpu"] for row in rows if row["gpu"] is not None), default=None),
        gpu_max=percentile("gpu", 100),
        windowserver_gpu_max=percentile("windowserver_gpu", 100),
    )


def sample(pid, count, interval):
    proc = ct.CDLL("/usr/lib/libproc.dylib")
    timebase = (ct.c_uint32 * 2)()
    ct.CDLL(None).mach_timebase_info(ct.byref(timebase))
    tick_ns = timebase[0] / timebase[1]
    server = int(subprocess.check_output(["pgrep", "-x", "WindowServer"]).splitlines()[0])

    def snapshot():
        tree = {}
        pending = [pid]
        while pending:
            p = pending.pop()
            if p in tree:
                continue
            buf = (ct.c_uint64 * 64)()
            if proc.proc_pid_rusage(p, 4, ct.byref(buf)):
                raise SystemExit(f"Cannot sample process {p}")
            # rusage_info_v4, following the 16-byte UUID, from sys/resource.h
            fields = buf[2:]
            tree[p] = (fields[0] + fields[1], fields[7], fields[28])
            children = (ct.c_int * 128)()
            n = proc.proc_listchildpids(p, children, ct.sizeof(children))
            if n < 0 or n >= len(children):
                raise SystemExit("Incomplete child process list")
            pending.extend(children[:n])
        return time.monotonic_ns(), tree, gpu_times()

    start, previous, (gpu_start, gpu) = snapshot()
    for _ in range(count):
        time.sleep(max(0, interval - (time.monotonic_ns() - start) / 1e9))
        end, current, (gpu_end, next_gpu) = snapshot()
        if previous.keys() != current.keys():
            raise SystemExit("Process tree changed during measurement. Repeat with a stable bridge.")
        factor = 100 / (end - start)

        def gpu_percent(pids):
            delta = gpu_delta(gpu, next_gpu, pids)
            return None if delta is None else delta * 100 / (gpu_end - gpu_start)

        yield dict(cpu=sum(v[0] - previous[p][0] for p, v in current.items()) * tick_ns * factor,
                   tree_mb=sum(v[1] for v in current.values()) / 1e6, peak_mb=current[pid][2] / 1e6,
                   gpu=gpu_percent(current), windowserver_gpu=gpu_percent({server}), processes=len(current))
        start, previous, gpu_start, gpu = end, current, gpu_end, next_gpu


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int)
    parser.add_argument("--samples", type=int, default=120)
    parser.add_argument("--interval", type=float, default=1.0)
    args = parser.parse_args()
    if args.samples < 1 or not 0 < args.interval < math.inf:
        parser.error("samples and interval must be positive")
    rows = list(sample(args.pid, args.samples, args.interval))
    print(json.dumps(dict(interval=args.interval, summary=summary(rows), rows=rows)))
