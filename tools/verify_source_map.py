"""Build the pinned independent baseline and run the Source Map audit."""
import io
import os
from pathlib import Path
import subprocess
import sys
import zipfile

BASELINE = "16059d973ad069794e971938edf4785b59c42981"
ROOT = Path(__file__).resolve().parents[1]
OUTPUT = Path(sys.argv[1]).resolve()
WORK = OUTPUT / "build"
WORK.mkdir(parents=True, exist_ok=True)
baseline = WORK / "baseline"
baseline.mkdir(exist_ok=True)
archive = subprocess.check_output(["git", "archive", "--format=zip", BASELINE], cwd=ROOT)
with zipfile.ZipFile(io.BytesIO(archive)) as original:
    for entry in original.infolist():
        if not (baseline / entry.filename).resolve().is_relative_to(baseline):
            raise RuntimeError("Unsafe baseline archive path")
    original.extractall(baseline)
environment = dict(os.environ)
environment["CARGO_TARGET_DIR"] = str(WORK / "baseline-target")
subprocess.run(["cargo", "+1.91.0", "build", "--locked", "--release", "--lib",
                "--manifest-path", str(baseline / "Cargo.toml")], env=environment, check=True)
current_target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
suffix = ".exe" if os.name == "nt" else ""
drivers = []
for name, target in [("baseline", WORK / "baseline-target"), ("current", current_target)]:
    driver = WORK / (name + "-driver" + suffix)
    command = ["rustup", "run", "1.91.0", "rustc", "--edition=2024", "-O",
               str(ROOT / "tools/source_map_benchmark.rs"),
               "--extern", "mipsion=" + str(target / "release/libmipsion.rlib"),
               "-L", "dependency=" + str(target / "release/deps"), "-o", str(driver)]
    if name == "current":
        command += ["--cfg", "metadata"]
    subprocess.run(command, check=True)
    drivers.append(driver)
subprocess.run([sys.executable, str(ROOT / "tools/source_map_audit.py"),
                *map(str, drivers), str(OUTPUT)], check=True)
