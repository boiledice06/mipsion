"""Batch84 technical component measurements; standard library, actual raw CSV.

Rust conversion/JSON and equivalent paced B2 are separate from the real native
B3 harness. RSS is an OS sample, not an inferred collection/process ceiling.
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
    parser.add_argument('--exe', required=True)
    parser.add_argument('output')
    args = parser.parse_args()
    exe = pathlib.Path(args.exe).resolve()
    if os.name == 'nt' and exe.suffix != '.exe':
        exe = exe.with_suffix('.exe')
    out = pathlib.Path(args.output).resolve()
    out.mkdir(parents=True, exist_ok=True)
    samples = []
    with (out / 'stdout.log').open('w') as stdout, (out / 'stderr.log').open('w') as stderr:
        process = subprocess.Popen([str(exe), str(out)], stdout=stdout, stderr=stderr)
        read, close = memory_reader(process.pid)
        start = time.monotonic()
        try:
            while True:
                memory = read()
                if memory is not None:
                    samples.append((time.monotonic() - start, *memory))
                try:
                    code = process.wait(timeout=.05)
                    break
                except subprocess.TimeoutExpired:
                    pass
        finally:
            close()
    with (out / 'memory-samples.csv').open('w', newline='') as file:
        writer = csv.writer(file)
        writer.writerow(['elapsed_seconds', 'rust_host_rss_bytes', 'os_peak_rss_bytes'])
        writer.writerows(samples)
    if code:
        raise RuntimeError(f'IPC serialization benchmark exit {code}; see stderr.log')
    throughput = collections.defaultdict(list)
    warmups = collections.Counter()
    for row in csv.DictReader((out / 'b2-paced.csv').open()):
        assert int(row['boundaries']) == 100000 and int(row['chunk']) == 4096
        if row['warmup'] == 'true':
            warmups[row['engine']] += 1
        else:
            throughput[row['engine']].append(int(row['elapsed_ns']) / 1e6)
    assert set(throughput) == {'functional', 'pipeline'}
    assert all(len(v) == 20 for v in throughput.values())
    assert all(warmups[k] == 3 for k in throughput)
    components = collections.defaultdict(list)
    capacities = collections.defaultdict(list)
    for row in csv.DictReader((out / 'conversion.csv').open()):
        engine = row['engine']
        assert 1 <= int(row['records']) <= 64
        assert int(row['wire_bytes']) <= 256 * 1024
        assert int(row['json_capacity_bytes']) <= 256 * 1024
        assert int(row['dto_allocated_capacity_bytes']) <= 512 * 1024
        for field in ('conversion_ns', 'serialization_ns'):
            components[(engine, field)].append(int(row[field]) / 1e6)
        capacities[engine].append({k: int(v) for k, v in row.items() if k != 'engine'})
    assert len(components) == 4 and all(len(v) == 1000 for v in components.values())
    summary = {
        'technicalTestContent': True,
        'sourceRevision': subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip(),
        'sourceWorktreeStatus': subprocess.check_output(['git', 'status', '--porcelain=v1'], text=True).splitlines(),
        'environment': {'platform': platform.platform(), 'machine': platform.machine(), 'python': platform.python_version()},
        'percentiles': 'nearest rank; milliseconds',
        'b2PacedMs': {k: distribution(v) for k, v in throughput.items()},
        'componentMs': {'/'.join(k): distribution(v) for k, v in components.items()},
        'actualCapacities': {k: {'samples': len(v), 'last': v[-1], 'maximumWireBytes': max(r['wire_bytes'] for r in v)} for k, v in capacities.items()},
        'memory': {'samples': len(samples), 'intervalSeconds': .05, 'maxSampledRustHostRss': max((v[1] for v in samples), default=None), 'maxOsPeakRss': max((v[2] for v in samples), default=None), 'limitation': 'Separate OS process samples. Allocator bookkeeping, parser/symbol phase attribution and WebView/JSC/V8 heaps are not inferred from these values.'},
        'workload': json.loads((out / 'workload.json').read_text()),
    }
    (out / 'summary.json').write_text(json.dumps(summary, indent=2), encoding='utf-8')
    print(json.dumps(summary, indent=2))


if __name__ == '__main__':
    main()
