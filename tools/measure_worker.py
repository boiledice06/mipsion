"""Batch 82 technical verification: run the built binary, sample its RSS, summarize CSV.

Uses only the Python standard library. Sampling is observational and is not an
allocator peak proof or a total-process memory guarantee.
"""
import argparse
import collections
import csv
import ctypes
import json
import math
import os
import pathlib
import platform
import subprocess
import time


def memory_reader(pid):
    if os.name != "nt":
        def read():
            try:
                values = {}
                for line in pathlib.Path(f"/proc/{pid}/status").read_text().splitlines():
                    if line.startswith(("VmRSS:", "VmHWM:")):
                        key, value, _ = line.split()
                        values[key[:-1]] = int(value) * 1024
                return values.get("VmRSS", 0), values.get("VmHWM", 0)
            except (FileNotFoundError, ProcessLookupError):
                return None
        return read, lambda: None

    from ctypes import wintypes

    class Counters(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
            (name, ctypes.c_size_t) for name in (
                "peak_working_set", "working_set", "peak_paged", "paged",
                "peak_nonpaged", "nonpaged", "pagefile", "peak_pagefile")]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
    handle = kernel.OpenProcess(0x0400 | 0x0010, False, pid)
    if not handle:
        raise ctypes.WinError(ctypes.get_last_error())

    def read():
        counters = Counters()
        counters.cb = ctypes.sizeof(counters)
        if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            return None
        return counters.working_set, counters.peak_working_set

    return read, lambda: kernel.CloseHandle(handle)


def distribution(values):
    values = sorted(values)
    def percentile(p):
        return values[max(0, math.ceil(len(values) * p) - 1)]
    return {"n": len(values), "min": values[0], "p50": percentile(.5),
            "p95": percentile(.95), "p99": percentile(.99), "max": values[-1]}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", required=True)
    parser.add_argument("output")
    args = parser.parse_args()
    executable = pathlib.Path(args.exe).resolve()
    if os.name == "nt" and executable.suffix != ".exe":
        executable = executable.with_suffix(".exe")
    out = pathlib.Path(args.output).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with (out / "benchmark.stdout.log").open("w") as stdout, (out / "benchmark.stderr.log").open("w") as stderr:
        process = subprocess.Popen([str(executable), str(out)], stdout=stdout, stderr=stderr)
        read, close = memory_reader(process.pid)
        started = time.monotonic()
        samples = []
        try:
            while True:
                result = read()
                if result is not None:
                    samples.append((time.monotonic() - started, *result))
                try:
                    code = process.wait(timeout=.05)
                    break
                except subprocess.TimeoutExpired:
                    pass
        finally:
            close()
        if code:
            raise RuntimeError(f"worker benchmark exit {code}; see {out / 'benchmark.stderr.log'}")
    with (out / "memory-samples.csv").open("w", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["elapsed_seconds", "rss_bytes", "os_peak_rss_bytes"])
        writer.writerows(samples)

    throughput = collections.defaultdict(list)
    with (out / "throughput.csv").open() as file:
        for row in csv.DictReader(file):
            assert int(row["boundaries"]) == 100_000
            throughput[(row["engine"], row["mode"])].append(int(row["elapsed_ns"]) / 1e6)
    assert len(throughput) == 6 and all(len(v) == 20 for v in throughput.values())
    latency = collections.defaultdict(list)
    flow = collections.Counter()
    with (out / "latency.csv").open() as file:
        for row in csv.DictReader(file):
            latency[row["operation"]].append(int(row["elapsed_ns"]) / 1e6)
            if row["operation"] == "pause":
                flow[row["flow_at_request"]] += 1
    assert {k: len(v) for k, v in latency.items()} == {"pause": 1000, "reset": 100, "load": 100, "shutdown_join": 100}
    summary = {"content": "Batch82 technical test measurements; no application benchmark claims",
               "source_revision": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
               "source_worktree_status": subprocess.check_output(["git", "status", "--porcelain=v1"], text=True).splitlines(),
               "environment": {"platform": platform.platform(), "machine": platform.machine(),
                               "processor": platform.processor(), "python": platform.python_version(),
                               "logical_cpus": os.cpu_count()},
               "percentiles": "nearest-rank; milliseconds; no statistical inference",
               "throughput_elapsed_ms": {"/".join(k): distribution(v) for k, v in throughput.items()},
               "latency_ms": {k: distribution(v) for k, v in latency.items()},
               "pause_request_flow_counts": dict(flow),
               "memory": {"samples": len(samples), "sample_interval_seconds": .05,
                          "max_sampled_rss_bytes": max((s[1] for s in samples), default=None),
                          "max_os_peak_rss_bytes": max((s[2] for s in samples), default=None),
                          "limitations": "one sequential benchmark process, warmup included; RSS/OS peak differs from retained buffers and allocator capacity; no total-process ceiling or leak proof"}}
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
