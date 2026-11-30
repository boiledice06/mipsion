"""Install approved tauri-driver 2.1.0 source with its separate security lock.

The source checksum and tool-only Cargo.lock are fixed. No Studio/Core lock is
resolved or modified. Integration results belong to the native CI tests.
"""
import argparse
import hashlib
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request

VERSION = "2.1.0"
SOURCE_SHA256 = "2f2e29bd6900fb718dfdc06f2e7a371d6087c085daaf83709847ef3e6b0c1953"
LOCK_SHA256 = "d54eef9907f45fc4e283aaedcccecc1284a28e684e78d76c50ecf8c11b77e013"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--prepare-only", action="store_true")
    args = parser.parse_args()
    locked = pathlib.Path(__file__).with_name("tauri-driver-2.1.0.Cargo.lock").read_bytes()
    assert hashlib.sha256(locked).hexdigest() == LOCK_SHA256, "Unexpected tool lock"
    request = urllib.request.Request(
        f"https://crates.io/api/v1/crates/tauri-driver/{VERSION}/download",
        headers={"User-Agent": "MIPSion-Batch84-native-driver"},
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        source = response.read()
    assert hashlib.sha256(source).hexdigest() == SOURCE_SHA256, "Unexpected published source"
    staging = pathlib.Path(tempfile.mkdtemp(
        prefix="mipsion-driver-2.1.0-", dir=os.environ.get("RUNNER_TEMP")
    ))
    crate = staging / "source"
    crate.mkdir()
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:gz") as archive:
        for member in archive.getmembers():
            relative = pathlib.PurePosixPath(member.name).relative_to(f"tauri-driver-{VERSION}")
            assert not relative.is_absolute() and ".." not in relative.parts
            target = crate.joinpath(*relative.parts)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                assert member.isfile(), "Links and special source members are not accepted"
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(archive.extractfile(member).read())
    (crate / "Cargo.lock").write_bytes(locked)
    packages = sum(
        bool(re.search(r'^source = "registry\+', block, re.M))
        for block in locked.decode().split("[[package]]")[1:]
    )
    assert packages == 87
    result = {
        "tool": "tauri-driver", "version": VERSION,
        "sourceCrateSha256": SOURCE_SHA256, "toolLockSha256": LOCK_SHA256,
        "registryPackages": packages, "sourceChanges": ["Cargo.lock"],
        "rustToolchain": "1.91.0", "sourceAndLockVerified": True,
        "installStatus": "NOT TESTED" if args.prepare_only else "PENDING",
        "nativeIntegration": "NOT TESTED by installer; separate native CI steps provide evidence",
    }
    if not args.prepare_only:
        environment = dict(os.environ, CARGO_TARGET_DIR=str(staging / "target"),
                           CARGO_INCREMENTAL="0")
        install_root = pathlib.Path(os.environ.get("CARGO_HOME", pathlib.Path.home() / ".cargo")).resolve()
        subprocess.run(["cargo", "+1.91.0", "install", "--path", str(crate),
                        "--locked", "--force", "--root", str(install_root)], env=environment, check=True)
        binary = shutil.which("tauri-driver")
        assert binary, "Installed driver is not on PATH"
        expected = install_root / "bin" / ("tauri-driver.exe" if os.name == "nt" else "tauri-driver")
        assert pathlib.Path(binary).resolve() == expected.resolve(), "PATH selected a different driver"
        subprocess.run([binary, "--help"], check=True)
        result.update(
            installStatus="PASS", binarySha256=hashlib.sha256(pathlib.Path(binary).read_bytes()).hexdigest(),
            rustc=subprocess.check_output(["rustc", "+1.91.0", "--version"], text=True).strip(),
            cargo=subprocess.check_output(["cargo", "+1.91.0", "--version"], text=True).strip(),
        )
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "provenance.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
