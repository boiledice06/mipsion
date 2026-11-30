"""Observe only the task-owned native Rust host. Not a memory ceiling."""
import argparse
import csv
import json
import pathlib
import threading
import sys
import time
from measure_worker import memory_reader

parser = argparse.ArgumentParser()
parser.add_argument('--pid', type=int, required=True)
parser.add_argument('--output', required=True)
args = parser.parse_args()
output = pathlib.Path(args.output)
output.mkdir(parents=True, exist_ok=True)
stopped = threading.Event()


def control():
    sys.stdin.readline()
    stopped.set()


threading.Thread(target=control, daemon=True).start()
read, close = memory_reader(args.pid)
count = 0
maximum = peak = 0
start = time.monotonic()
try:
    with (output / 'native-rust-rss.csv').open('w', newline='', buffering=1) as file:
        writer = csv.writer(file)
        writer.writerow(['elapsed_seconds', 'rust_host_rss_bytes', 'os_peak_rss_bytes'])
        while not stopped.is_set() and time.monotonic() - start < 2400:
            value = read()
            if value is None:
                break
            count += 1
            maximum = max(maximum, value[0])
            peak = max(peak, value[1])
            writer.writerow([time.monotonic() - start, *value])
            stopped.wait(.05)
finally:
    close()
(output / 'native-rust-rss.json').write_text(json.dumps({
    'technicalTestContent': True, 'pid': args.pid, 'samples': count,
    'intervalSeconds': .05, 'maximumSampledRustHostRss': maximum,
    'osPeakRustHostRss': peak,
    'scope': 'Actual native Rust host process. WebView child processes, JS heap, allocator phase attribution and total-process ceilings are separate.',
}, indent=2), encoding='utf-8')
if count == 0:
    raise RuntimeError('No native Rust RSS samples were available')
