# MIPSion Batch 79 technical probe

This temporary desktop surface uses fixed technical test data. It exercises Tauri startup, Core linkage through a NOP assembly, Tauri commands and channels, local Monaco workers, WebGL2, native SVG, Canvas 2D, CSS compositing, and repeated resource cleanup.

## Reproduce

Use Node 22.23.5 with its bundled npm 10.9.9, Rust 1.91.0, and the platform packages listed in the Studio workflow. Start from the repository root.

```console
cd studio
npm ci --engine-strict
npm run check
cargo +1.91.0 test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri -- build --no-bundle -- --locked
```

Set `RUSTUP_TOOLCHAIN=1.91.0` for the Tauri build when your default toolchain differs. The Core workspace keeps its own manifest, lockfile, CLI, and validation workflow. Run its commands from the repository root.

The Studio CI workflow launches the Release binary with no Vite server. Windows CI uses the Windows Server 2022 runner, applies temporary outbound block rules, and drives WebView2 with its loopback DevTools endpoint and a software renderer. Native Linux CI uses `tauri-driver 2.1.0` and WebKitWebDriver under Xvfb in a network namespace with loopback only. The native test records the WebView version, JavaScript-reported renderer, probe results, cleanup results, and screenshots in `probe-artifacts/`. Treat hosted CI and software renderer results separately from physical GPU results. For a physical GPU check, set `MIPSION_REQUIRE_HARDWARE=1` and record the device and driver.

The app allows only bundled origins and Tauri IPC. The inline style permission is for Monaco's runtime-generated CSS. Pixi's CSP-compatible module supplies static replacements for its dynamic code generation. The forced fallback control is a labeled fixture and is recorded separately from actual context unavailability or context loss.

The lockfile contains Linux GTK 3 bindings with the open RustSec `RUSTSEC-2024-0429` advisory. A native Linux smoke result does not clear that advisory. Studio distribution and the support decision are outside this probe's scope.
