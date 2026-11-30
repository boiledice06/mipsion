"""Batch83 technical tests: actual workloads, capacity stability, separate RSS.

Uses measure_worker's standard-library OS memory reader; no added dependency.
Percentiles describe these samples, not statistical or release-soak conclusions.
"""
import argparse
import collections
import csv
import json
import os
import pathlib
import platform
import subprocess
import time
from measure_worker import memory_reader, distribution


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", required=True)
    parser.add_argument("output")
    args = parser.parse_args()
    exe = pathlib.Path(args.exe).resolve()
    if os.name == "nt" and exe.suffix != ".exe":
        exe = exe.with_suffix(".exe")
    out = pathlib.Path(args.output).resolve()
    out.mkdir(parents=True, exist_ok=True)
    samples = []
    with (out / "benchmark.stdout.log").open("w") as stdout, (out / "benchmark.stderr.log").open("w") as stderr:
        process = subprocess.Popen([str(exe), str(out)], stdout=stdout, stderr=stderr)
        read, close = memory_reader(process.pid)
        start = time.monotonic()
        try:
            while True:
                result = read()
                if result is not None:
                    samples.append((time.monotonic() - start, *result))
                try:
                    code = process.wait(timeout=.05)
                    break
                except subprocess.TimeoutExpired:
                    pass
        finally:
            close()
    with (out / "memory-samples.csv").open("w", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["elapsed_seconds", "rss_bytes", "os_peak_rss_bytes"])
        writer.writerows(samples)
    if code:
        raise RuntimeError(f"history benchmark exit {code}; inspect benchmark.stderr.log")
    throughput = collections.defaultdict(list)
    for row in csv.DictReader((out / "throughput.csv").open()):
        assert int(row["boundaries"]) == 100_000
        throughput[(row["engine"], row["mode"])].append(int(row["elapsed_ns"]) / 1e6)
    assert len(throughput) == 8 and all(len(v) == 20 for v in throughput.values())
    latency = collections.defaultdict(list)
    for row in csv.DictReader((out / "latency.csv").open()):
        latency[row["operation"]].append(int(row["elapsed_ns"]) / 1e6)
    assert set(latency) == {"exact_query", "range_query", "pause_history_load", "shutdown_history_load"}
    assert all(len(v) == 1000 for v in latency.values())
    retention = collections.defaultdict(list)
    for row in csv.DictReader((out / "retention.csv").open()):
        retention[row["phase"]].append({k: int(v) for k, v in row.items() if k != "phase"})
    assert {k: len(v) for k, v in retention.items()} == {"million_actual_cycles": 100, "5000_actual_generations": 100, "small_budget_functional": 10}
    for rows in retention.values():
        for key in ("ring_capacity", "ring_bytes", "generation_capacity", "generation_bytes", "fixed_measured", "worst_case_bytes"):
            assert len({r[key] for r in rows}) == 1, (key, rows)
        assert all(r["accepted"] == r["evicted"] + r["retained"] for r in rows)
    million = retention["million_actual_cycles"][-1]
    assert million["actual_pipeline_cycles"] == million["accepted"] == 1_000_000
    assert retention["5000_actual_generations"][-1]["generation"] == 5000
    assert len({r["retained_bytes"] for r in retention["million_actual_cycles"][10:]}) == 1
    summary = {
        "content": "Batch83 technical test content; empirical samples only",
        "source_revision": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
        "source_worktree_status": subprocess.check_output(["git", "status", "--porcelain=v1"], text=True).splitlines(),
        "environment": {"platform": platform.platform(), "machine": platform.machine(), "processor": platform.processor(), "logical_cpus": os.cpu_count(), "python": platform.python_version()},
        "percentiles": "nearest rank; milliseconds",
        "throughput_elapsed_ms": {"/".join(k): distribution(v) for k, v in throughput.items()},
        "latency_ms": {k: distribution(v) for k, v in latency.items()},
        "capacity_stability": {k: {"rows": len(v), "last": v[-1]} for k, v in retention.items()},
        "eviction_inclusive_10k_cycle_ms": distribution([r["operation_elapsed_ns"] / 1e6 for r in retention["million_actual_cycles"][5:]]),
        "eviction_timing_limit": "Steady-state end-to-end 10k-cycle segments include Core, Worker, handoff, History and FIFO eviction; not an isolated causal eviction cost",
        "memory": {"samples": len(samples), "interval_seconds": .05, "max_sampled_rss_bytes": max((r[1] for r in samples), default=None), "max_os_peak_rss_bytes": max((r[2] for r in samples), default=None), "limitations": "Separate process RSS, includes sequential warmups and all workloads; allocator/OS behavior is not a total-process ceiling or long-term leak proof"},
        "workload": json.loads((out / "workload.json").read_text()),
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
