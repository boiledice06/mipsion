#!/usr/bin/env bash
set -euo pipefail

export MIPSION_PROBE_NODE
MIPSION_PROBE_NODE=$(command -v node)
export MIPSION_PROBE_DRIVER
MIPSION_PROBE_DRIVER=$(command -v tauri-driver)
export MIPSION_PROBE_BINARY="$PWD/src-tauri/target/release/mipsion-studio-probe"
case "${1:-probe}" in
  probe) test_kind=probe ;;
  workbench) test_kind=workbench ;;
  typed-ipc) test_kind=typed-ipc ;;
  native-editor) test_kind=editor ;;
  ipc-performance) test_kind=ipc-performance ;;
  *) echo 'Expected probe, workbench or typed-ipc' >&2; exit 2 ;;
esac
export MIPSION_PROBE_ARTIFACTS="$PWD/$test_kind-artifacts"
export MIPSION_PROBE_NETWORK_MODE="Linux network namespace with loopback only, Xvfb"
mkdir -p "$MIPSION_PROBE_ARTIFACTS"

sudo --preserve-env=MIPSION_PROBE_NODE,MIPSION_PROBE_DRIVER,MIPSION_PROBE_BINARY,MIPSION_PROBE_ARTIFACTS,MIPSION_PROBE_NETWORK_MODE \
  unshare --net bash -c '
    set -euo pipefail
    ip link set lo up
    test "$(ip -o link show | wc -l)" -eq 1
    ip -o link show > "$MIPSION_PROBE_ARTIFACTS/network-namespace.txt"
    exec runuser -u "$SUDO_USER" -- \
      xvfb-run -a -s "-screen 0 1920x1200x24" dbus-run-session -- "$MIPSION_PROBE_NODE" --test "tests/native-$1.test.mjs"
  ' mipsion "$test_kind"
