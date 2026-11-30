# Bounded History — Batch 83

Owner-approved A/B/C and eight additional conditions, 2026-11-30 KST.
Rust backend and technical tests only. Core APIs/CLI/dependencies, 719 Core and
31 unchanged Worker regressions (including both completion-order tests) remain.
No production IPC, frontend store, Timeline, reverse execution or restoration.

## Ownership and lifecycle

HistorySessionOwner enables one source in Empty/gen0 before first Load.
Standalone Worker/Reader remains supported. History-mode controllers reject
raw attachment; only owner recovery can reattach. Private source order merges
observations and generation markers, distinct from cycle/fetch/retirement IDs.

Worker handoff64 -> shared TransferSlot1 -> preallocated owned Observation ring.
Source pop and pending publication share a pending/ingress critical section.
All validation and eviction precede pending.take; the destination move has no
allocation, callback or fallible work. No record is cloned or compressed on ingest.
Coherent metrics verify produced=accepted+pending_observations+queued and
accepted=retained+evicted. Original nested Vec capacities remain accounted.

Recoverable admission/allocation faults stop ingestion and keep source+pending.
Unwind preserves shared pending and drops the unique Reader; Worker applies its
existing disconnect stop. Recovery joins the old thread, validates invariants,
and reuses/reattaches one source, without Run. User Pause never auto-resumes.
Poisoned ownership locks are explicit errors, never blindly cleared. Oversized
synthetic records are rejected before pop and remain upstream.

Markers are repr(C), size48: five u64 fields plus engine/padding. Journal128
preserves even zero-observation generations. Room/counter headroom is checked
before candidate construction. Marker and new generation commit under ingress.
Full journal returns LifecycleBackpressure, preserving machine/generation/intent.
Failed/cancelled replacements publish no marker; old queued records precede
the new marker. Summary128 limit expires oldest generation records+summary
together; eviction holds the store lock for at most64 victims per quantum.

Lock order: store -> pending -> worker ingress. Worker never locks History.
Query copies a fixed producer watermark, releases pending/ingress, then copies
at most64 records under store. External leases never hold that lock. Existing
independent Pause/Shutdown priority paths do not wait for History admission.

Normal shutdown: Worker ack/join -> final drain -> ingestor join. History remains
queryable while owner lives. Failed drain returns drained:false, error and
pending/queued counts; owner keeps recovery source, marker and record queues.
Owner destruction is explicit SessionEnded invalidation. Weak handles cannot
retain old rings. One session token stays held by owner and query leases until
their controlled buffers are gone; no simultaneous old/new 64MiB stores.

## Identity, queries and availability

Identity=(session,generation,sequence), sequence>=1. Validate strict source
order, generation progression, sequence continuity, engine and nested size.
Malformed/gap/duplicate input stops with a fixed fault context and owned pending.
exact, range/forward, bounds, generation, fault_context and metrics are read-only.
Range is one generation, inclusive endpoints, limit1..64. Omitted last uses
producer/closed-generation watermark. Binary search+VecDeque range is
O(logN+limit). Checked u64/u128 endpoints never wrap at MAX. Eight fixed gaps
summarize unavailable spans. History revision and producer-as-of are separate.

| Availability | Evidence |
|---|---|
| Available | Exact record, including an observed optional None |
| Evicted | Retained summary confirms a recorded prefix was evicted |
| NotRecorded | Known closed generation beyond its produced count, or fixed proven sequence-gap evidence |
| NotYetProduced | Current producer watermark has not reached it |
| PendingIngestion | Produced record or lifecycle metadata not committed |
| GenerationExpired | Summary expired; recording cannot be inferred |
| WrongSession/WrongGeneration | Identity outside known source |
| UnsupportedByEngine | Functional pipeline/statistics/cache facilities |
| HistoricalFieldUnavailable | Field was not recorded, or outside evaluated query interval |

Functional TraceEvent is exact: deltas/HI/LO, optional word, exception, PC before,
next_pc=post-boundary architectural PC, not Cpu.read_next_pc. Pipeline preserves
CycleObservation intact: dynamic IDs, post-cycle latches versus real EX/WB,
requests versus committed writes, cache events/line locations, statistics and
CP0 subset. Full GPR/Memory/CP0/CP1 and source association are unavailable.
No live Inspect substitution, delta reconstruction or checkpoint is provided.
Address/word equality does not replace loaded revision provenance.

## Resources and allocations

| Resource | Contract |
|---|---|
| History | <=64MiB; configurable down to fixed reserve+one slot |
| Fixed reserve |32KiB; actual structures/catalog plus headers/pending headroom must fit |
| Functional nested | <=512 allocated bytes = Vec.capacity × sizeof(RegisterChange) |
| Ring |floor((budget-32768)/(sizeof(Observation)+512)); actual capacity rechecked |
| Summaries/journal |128 each; actual allocated capacities accounted |
| Pending |one inline SourceEvent + <=512 nested bytes, within fixed reserve |
| Query | <=64 records/128KiB response; four leases, separate512KiB pool |
| Ingestor |one thread, requested stack2MiB, separate working set |

All new variable collections use fallible reservation and checked sizes.
fixed_measured sums Rust structure sizes, actual catalog/marker allocation,
worker order tags and conservative128-byte std/Arc header allowance. It is
structural accounting, not allocator instrumentation. Unused reserve is not
reported as allocated retention. retained_bytes adds actual ring/live nested
capacity, including pending. worst_case_bytes reserves full fixed32KiB and
512 bytes per slot. Allocator bookkeeping and OS rounding are separate.

QueryLease has private buffers/permit, no Clone or into_inner. Partial-copy
errors destroy partial payloads before credit release. Drop destroys nested and
outer buffers before permit release. Response construction fits the same lease;
there is no detached publishing buffer. Manual Rust caller clones are external
caller allocations. Leaking a lease does not release credit/session guard.

Worker/machine/cache/image/SourceMap, query pool, stack and OS RSS are separate.
Existing Core Memory/trace/cache and fixed std Arc/thread allocation can abort
on OOM. No process OOM recovery or total-process memory ceiling is promised.

## Reproduce and limits of evidence

```sh
cargo +1.91.0 test --locked --manifest-path studio/src-tauri/Cargo.toml
cargo +1.91.0 test --release --locked --manifest-path studio/src-tauri/Cargo.toml
cargo +1.91.0 clippy --locked --all-targets --manifest-path studio/src-tauri/Cargo.toml -- -D warnings
cargo +1.91.0 build --release --locked --manifest-path studio/src-tauri/Cargo.toml --example history_benchmark
python tools/measure_history.py --exe studio/src-tauri/target/release/examples/history_benchmark studio/history-artifacts
```

23 History tests complement31 unchanged Worker tests: independent Core matrix,
cache/hazard/forward/flush/fault/unsupported, interrupt absence, four ownership
phases × panic/allocation × marker/observation, malformed/oversized fixtures,
capacity/wrap/u64, zero generations/128-limit, replacement failure/cancellation,
lease partial failure/ownership, concurrent query/eviction, paused-state equality,
incomplete drain and recovery. Injection is technical test content, not actual
process OOM recovery. Windows/native Ubuntu retain Core/Workbench/probe gates.

Release harness uses same-fixture B0/direct, B1/owned, Worker and B2/History;
100,000 actual cycles/attempts, warmup3+20; query/Pause/Shutdown each1000.
Sustained workloads:1,000,000 actual Pipeline cycles,5,000 actual generations,
100,000 small-budget Functional attempts. Raw CSV measures capacity plateaus;
Python samples OS RSS separately. Percentiles describe samples without invented
thresholds or claims of full B0-B4, release soak or long-term leak proof.
