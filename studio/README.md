# MIPSion Architecture Studio

The default desktop launch opens the six-page Workbench in an empty-session state. Its theme, reduced motion, page selection and panel dimensions are presentation state. The standalone Tauri workspace uses the root Core through a one-way path dependency. The root remains the entry point for the emulator and CLI.

- `src/workbench/` contains the persistent shell, six pages and their local view state.
- `src/design/` contains canonical tokens, generated CSS and TypeScript, Svelte components, local fonts and vector assets.
- `src/probe/` and `probe/index.html` contain the opt-in Batch 79 technical probe.
- `tests/` contains the native Windows WebView2 and Ubuntu WebKitGTK validation harnesses.

## Reproduce

Use Node 22.23.5 with its bundled npm 10.9.9, Rust 1.91.0, and the platform packages listed in the Studio workflow. Start from the repository root.

```console
cd studio
npm ci --engine-strict
npm run tokens:check
npm run check
cargo +1.91.0 test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri -- build --no-bundle -- --locked
```

Set `RUSTUP_TOOLCHAIN=1.91.0` for the Tauri build when your default toolchain differs. The Core workspace keeps its own manifest, lockfile, CLI, and validation workflow. Run its commands from the repository root.

Run `npm run tokens:generate` after changing `src/design/tokens.json`. The Workbench and optionally selected rendering adapters share these roles. Inter 4.1 and JetBrains Mono 2.304 are bundled under SIL OFL 1.1. Their upstream notices are in `src/design/assets/fonts/`. Activity icons and static circuit geometry originate from Figma nodes `11:135` and `11:264` respectively. The schematic labels denote architectural components. Its display provides no live observations.

### Isolated technical and design fixtures

The Batch 79 probe exercises native Tauri startup, Core linkage, commands and channels, local Monaco workers, WebGL2, native SVG, Canvas 2D, compositing and repeated cleanup. Select its separate native configuration and Rust feature in the same command. Use a separate `CARGO_TARGET_DIR` when keeping both local executables.

```console
npm run tauri -- build --no-bundle --config src-tauri/tauri.probe.conf.json --features batch79-probe -- --locked
npm run build -- --mode design-fixture
```

The second command is the optional Workbench visual comparison build with labeled fixture data. To use that build in a native QA window, run the locked Rust Release build with `--features custom-protocol` immediately afterward. A normal `tauri build` rebuilds the default frontend.

### Native QA

The Studio CI workflow launches both Release binaries with the Vite server stopped. Windows Server 2022 runs WebView2 with temporary per-executable outbound block rules and software rendering. Native Ubuntu CI uses `tauri-driver 2.1.0` and WebKitWebDriver under Xvfb in a loopback-only network namespace. Test screenshots, results and runtime versions are written in `workbench-artifacts/` and `probe-artifacts/` and uploaded as workflow evidence. For a physical GPU probe, set `MIPSION_REQUIRE_HARDWARE=1` and record the device and driver.

The app allows only bundled origins and Tauri IPC. The inline style permission is for Monaco's runtime-generated CSS. Pixi's CSP-compatible module supplies static replacements for its dynamic code generation. The forced fallback control is a labeled fixture and is recorded separately from actual context unavailability or context loss.

The Linux GTK 3 dependency graph includes the owner-accepted Medium `RUSTSEC-2024-0429` advisory for `glib 0.18.5`. Track reachability and reassess before a public release. See the verified Batch 79 evidence archive and Batch 80 implementation record in the project's Drive documentation.
# Rust simulation ownership (Batch 82)

The independent backend library provides a single Simulation Worker and Session
Controller without production IPC or UI integration. See
[the approved Rust contract](src-tauri/SIMULATION_CONTRACT.md) for precedence,
generation, backpressure, shutdown and memory-accounting rules.

```sh
cargo +1.91.0 test --locked --manifest-path src-tauri/Cargo.toml
cargo +1.91.0 build --release --locked --manifest-path src-tauri/Cargo.toml --example worker_benchmark
python ../tools/measure_worker.py --exe src-tauri/target/release/examples/worker_benchmark worker-artifacts
```

The benchmark is labeled technical test content. CSV/JSON includes actual
100,000-cycle workloads, control latency and OS memory observations; none is a
total-process memory ceiling or a full application benchmark.

## Bounded History (Batch 83)

The Rust library provides observation-only historical inspection with bounded
retention, ordered generation markers, recoverable ingestion and non-Clone query
leases. See [History contract](src-tauri/HISTORY_CONTRACT.md) for lifecycle,
availability, allocated-capacity accounting and reproduction. The Workbench
remains an empty session; backend tests add no production IPC or Timeline.

## Typed IPC and Store (Batch 84)

Batch 84 connects the real empty Rust session, bounded production IPC and a
framework-independent Store to the existing toolbar/status bar. See
[IPC contract](src-tauri/IPC_CONTRACT.md) for credit, artifact, cutover, native
recovery and memory accounting. The earlier Batch82/83 descriptions above are
their original scope; production IPC is now introduced only by Batch84.
Editor, full Machine panels and Timeline functionality remain outside this batch.

```sh
npm run test:ipc
cargo +1.91.0 test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri -- build --no-bundle -- --locked
# Native CI additionally blocks outbound networking and stops Vite.
npm run test:typed-ipc
npm run test:ipc-performance
```

## Batch 85 — Assembly editor

The production Workspace now opens an editable, local Monaco 0.58.0 document.
The initial source is never assembled, loaded or executed automatically. Use
Open (bounded UTF-8 `.s`/`.asm`/`.txt`), Assemble, then Load. Load currently uses
the Functional engine, base/entry 0 and at least 1 MiB memory; Cycle Step remains
capability gated. Run, Instruction Step, Pause and Reset use the existing SDK.

Source, last successful assembly and loaded source revisions are separate.
Editing and failed assembly preserve the loaded machine. An unconfirmed Load
delivery is never replayed; assemble again before a new Load. Recover connection
uses ordinary resync for a stream gap and native recovery only for fatal transport.
Recovered native documents explicitly lack source provenance until a new Load.

Workspace stays mounted while hidden so Monaco text, cursor, selection and undo
survive navigation. Unmount releases its model, editor, owned local workers,
providers, listeners and Store/document subscriptions. Theme colors derive from
the accepted canonical tokens. No runtime dependency, remote asset, CSP or
filesystem permission is added.

The loaded image owns Source Map metadata. A read-only single-instruction query
matches generation, loaded revision, address and actual instruction word. The
editor additionally requires its own exact source and artifact provenance before
decorating source. Edited, foreign or recovered source shows an explicit unavailable
state. Pseudo expansions retain their shared source span and individual indices.
Monaco columns convert BOM-stripped UTF-8 positions to UTF-16; imported EOLs are
represented by the model and any normalization becomes an explicit source edit.

```sh
npm run test:editor
npm run test:native-editor # requires packaged binary and native harness env
```

The Studio CI keeps correctness/build/native Workbench/IPC/probe gates on each
candidate. Accepted Batch79–84 long performance measurements and unchanged
dependency audits are reused. Their exact commands remain reproducible through
manual `workflow_dispatch` with `extended=true`. Batch86 panels are excluded.
