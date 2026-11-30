# Batch 82 Simulation Worker contract

Batch83 extends this standalone contract with an optional ordered History source
bridge. See [History contract](HISTORY_CONTRACT.md): journal128/48-byte markers,
private observation order tags, atomic handoff and lifecycle backpressure. The
standalone Worker semantics and existing31 regression tests remain unchanged.

Owner approved the preflight contracts and initial limits on 2026-11-30 KST, including Core allocation/OOM limitations. This is a Rust backend contract. History (83), production IPC/DTO/credit/ACK/resync (84), editor revision management (85), UI and reverse execution are excluded.

## Ownership and requests

`WorkerOwner::spawn` returns one join owner, a cloneable Controller and one observation reader. Only the named worker thread mutates the active machine. Functional owns Cpu+Memory; Pipeline owns its existing Pipeline instance. Candidates never execute. No shared mutex is held while constructing a machine or executing a Core boundary. No new dependency is needed.

Ordinary `submit(Command)` returns a Ticket only after bounded admission. Command IDs are assigned under ingress locking and are FIFO. Validation/Busy/Closed before admission creates no accepted request. Every accepted request has exactly one terminal outcome. Ticket wait consumes it; there is no retry, replay or dedup history. Dropping a pending Ticket does not release its permit while the queued/active envelope still exists. Completed unconsumed replies retain permits. Caller-owned consumed results are outside worker retention.

Terminal publication is a cleanup barrier: the envelope first drops any remaining nested command payload, releases replacement admission, and then publishes the outcome. Therefore a received Load result permits an immediate next Load without waiting for the publisher's stack frame or retrying Busy. Reply consumption (or dropping a completed Ticket) releases its permit exactly once independently of the publisher's Arc lifetime; dropping a pending Ticket retains admission until its envelope finishes. An emptied publisher frame may temporarily retain one additional fixed ReplySlot, included in the memory model; it holds no nested reply payload. Test-only post-publication gates verify this ordering deterministically for successful/stale/failed Load and a saturated reply pool.

Commands: Load, Run, InstructionStep, CycleStep, Reset, SetBreakpoints, Inspect, Capabilities. All machine commands carry expected generation. Every worker lifetime has a checked SessionId; each successful Load/Reset increments generation and loaded revision. Generation is checked at dispatch and before commit. Rejected/failed transactions do not increment it. Source and assembled revision tags remain distinct from loaded revision. Static SourceMap equality is not runtime provenance.

Run's terminal reply is Started. Later stops are reflected in current Status, which explicitly coalesces status and is not an execution-event history. Steps finish at their real stop boundary or cancellation. Errors are fixed enum values, not unbounded strings.

## State and capabilities

| State | Allowed transitions and errors |
|---|---|
| Empty | Load→Ready; Inspect/Run/Step/Reset/SetBreakpoints→NoProgram; Pause already stopped |
| Ready | Run→Running; Step→actual stop; Load/Reset→Ready |
| Running | Pause→Paused; Load/Reset→Ready; Inspect/SetBreakpoints; duplicate Run/Step→AlreadyRunning |
| Paused | Run/Step resume; Load/Reset→Ready; idempotent Pause preserves existing reason |
| Halted / Unsupported | Inspect, breakpoints, Load/Reset; Run/Step→RequiresReset |
| Faulted | Status/retained observations; execution rejected; Shutdown then create a fresh owner/session |
| ShuttingDown | Admission closed; queued/active requests settled; no further execution |
| Closed | Final status and retained observation drain; repeated Shutdown idempotent |

Capabilities are explicit. Functional has InstructionStep/address breakpoints/architectural TraceEvent, but no modeled cycles, retired count, cache or pipeline observations. Pipeline has CycleStep, retirement, exact owned CycleObservation and existing narrower ISA profile. No engine fallback occurs.

Functional InstructionStep is one `Cpu::step` attempt, including an interrupt/fetch fault that fetches no word. `last_instruction` is fetched-word evidence, not proof of retirement. Pipeline CycleStep is one returned modeled cycle. Pipeline InstructionStep stops at a real retired-count increase or earlier stop/budget/cancellation. PC changes and WB presence are not retirement.

## Exact stop precedence and breakpoint bypass

At each boundary: service Shutdown, then Pause, then pending consumer detach; process ordinary commands; obtain observation credit; check generation lifetime limit and address breakpoint; call the original Core; deliver its owned observation; apply Core exception/unsupported/halt; then successful Step completion; then requested budget exhaustion. A priority request arriving during one Core operation waits for that operation's valid boundary. There is no instruction-internal preemption or absolute wall-clock latency guarantee.

Functional address breakpoints stop before `Cpu::step` at architectural PC. Pipeline breakpoints stop before the next cycle's **first commit** of `snapshot.mem_wb.instruction`. Core takes this same oldest entry first and asserts architectural PC equality. This preserves target register/store state before commit; it does not roll back already completed speculative cache/fetch activity. Younger latches and pending requests remain frozen. Wrong-path/annulled entries flushed before the commit head do not hit.

A hit records generation+PC+dynamic identity. Functional identity is the attempted-boundary ordinal; Pipeline identity is Core's dynamic fetch sequence. Resume/Step may bypass exactly that current identity once. One real Core boundary consumes bypass even if an exception/interrupt/unsupported outcome prevents retirement. Cancellation, reset, replacement and breakpoint changes clear bypass. An idempotent Pause on an already hit machine preserves the hit token. Repeated execution of the same PC with a different dynamic sequence hits again.

Breakpoint can therefore stop before a pending guest fault/interrupt/unsupported instruction. After bypass, Core decides precedence unchanged: interrupt at the architectural boundary precedes instruction effects, including Pipeline unsupported diagnostics; guest faults and unsupported WB outcomes do not retire. Syscall/Break are Core guest faults in Pipeline. No exception is predicted from a snapshot or independently decoded. GuestException stops in recoverable Paused state and can resume at Core's exception vector. Unsupported requires Load/Reset. GuestHalt is emitted only for actual `is_halted()`. Successful retirement/StepComplete wins over the same boundary's requested-budget exhaustion; guest exception/unsupported wins over StepComplete.

## Pause, backpressure and shutdown

Pause and Shutdown each have a separate single-slot synchronous Rust control path. Concurrent calls on an occupied same control slot get Busy; Shutdown is independent of Pause. They do not allocate ordinary reply permits or enqueue observations. They remain serviceable when ordinary command/reply/observation queues are full. UI integration must use the future IPC adapter rather than block a UI thread.

Pause's ID is a fence. All older queued mutating commands are Cancelled; read-only requests remain ordered. Active Step is Cancelled, existing Run intent cleared. Outcomes are posted before Pause receipt. Only a new valid execution intent admitted after the fence can execute again; completion ordering across independent requests need not be ascending ID. The receipt certifies stopped state at its linearization point, even if a separately authorized newer Run has also been queued.

Running+WaitingForObservation is flow suspension, distinct from Paused+UserPause. The fixed queue reserves space before advancing Core. On saturation no new boundary executes. Draining wakes an existing Run/Step intent, but never creates one and never resumes a user-paused machine. Reader drop preserves every queued record and latches a detach event, including immediate reattachment before worker service. Active execution stops as ObservationConsumerDisconnected. Reattach gives one consumer access to old records; new execution requires an explicit Run/Step.

Shutdown closes admission, cancels active Step and all pending ordinary commands, cancels a superseded Pause, publishes Closed, then exits. Already completed replies remain unchanged and consumable. Observations remain drainable after acknowledgment and join. WorkerOwner joins on explicit shutdown and Drop. Retained records disappear only when the entire session/reader ownership is explicitly destroyed. Worker unwind resolves active/queued requests as BackendFailure, closes ingress and exposes Faulted; create a new SessionId to recover. Allocator abort/process kill is not graceful cleanup.

## Load/reset and generations

Before constructing any candidate, validate image allocated capacity and padded range, base alignment, memory size/range, actual MMU entry translation, initial exception-count headroom, cache geometry and latency. ProgramImage consumes bytes/metadata and drops assembly symbols; bytes are padded with explicit zeros to a word boundary. Mapping offsets/words/addresses are validated against the image. No source text or unbounded symbol/revision strings are retained.

Load/Reset construct while the old machine and its execution intent are frozen. A normal validation/recoverable candidate failure preserves the old machine, status, identity and generation; the old Run intent may continue unless a priority fence intervened. Candidate commit is linearized against priority admission under ingress lock. Priority before commit discards the candidate. No Core operation occurs under that lock; old machine destruction follows unlock.

Successful Load/Reset cancels active Step/old Run intent, increments generation+loaded revision and enters Ready. Old queued generation-bound requests receive StaleGeneration when dispatched, not observation-loss errors. Already completed old replies retain their original status/generation. Old observations are never cleared or relabeled; drain remains ordered and each record carries session+generation+sequence. New-generation execution waits for the same queue credit. Consumer must explicitly distinguish generations; invalidation is not loss. Reset reuses immutable image/metadata and reconstructs original Cpu seed, zeroed memory+image, cache/latches/counters. Reset retains breakpoints; Load clears them. Empty Reset is NoProgram.

## Approved initial limits and memory accounting

| Resource | Limit |
|---|---|
| Ordinary pending / active | 32 / 1 |
| Outstanding ordinary replies | 64, including unconsumed completed replies |
| Priority | 1 Pause + 1 Shutdown, independent of ordinary reply capacity |
| Variable ordinary payload | 4 KiB capacity each; bounded breakpoint list max 256 addresses |
| Inspect memory reply | 4 KiB capacity, plus fixed architecture/pipeline snapshot |
| Observations | 64 records; slot capacity plus nested TraceEvent register-change buffers <=1 MiB checked at startup |
| Image / Memory | 16 MiB allocated image capacity / 64 MiB modeled Memory |
| Metadata | Core's independent 64 MiB SourceMap allocated-capacity contract |
| Replacement admission | One pending/active replacement image; competing Load→Busy |
| I/D cache | Each <=64 KiB logical data, line>=16 bytes, ways<=16; actual Core geometry validation; miss latency 1..1,000,000 |
| Execution | Quantum<=64 boundaries; priority checked each boundary |
| Pipeline instruction budget | Default100,000, maximum1,000,000 cycles |
| Run budget | 1..100,000,000 actual cycles/Functional attempts per request |
| Generation lifetime | 1,000,000,000,000 boundaries, leaving private Core counters ample headroom |

All worker arithmetic controlling admission/counters is checked or constrained by these bounds. Final command ID is reserved for Shutdown so counter exhaustion cannot prevent joining. Session IDs never wrap. Core architectural wrapping counters keep their model semantics. New variable collections use fallible reservation; fixed-size Arc/Mutex/thread bookkeeping and existing Core Memory/Trace/cache allocation can still abort on process OOM. No process-level OOM recovery is promised.

Retained model: M+I+S+C+Q+R+O+fixed. Q includes actual pre-reserved slot bytes and nested breakpoint payload capacities. R includes 64 outstanding ReplySlot/Arc values plus one emptied publisher frame, and up to 4KiB nested Inspection bytes per 64 slots. O includes actual slots and TraceEvent capacity. Initial Cpu seed is fixed size; no full reset-memory copy or revision history is retained. SourceMap private capacities are not exposed by Core; worker reports a conservative 64MiB allowance when present, not a fabricated measured capacity.

Each cache has at most `capacity/line_size` resident Line values and `sets` set keys. For both ports at approved maxima there are <=8192 lines and <=8192 set keys, <=128KiB logical data. Account separately for lazy way Vec storage, each Line's Vec and bytes, BTreeMap nodes and allocator overhead. The x64/Rust1.91 structural cache allowance is `(sets+64)*1024 + lines*64 + logical_bytes` per port: conservatively 1KiB per possible BTree node with 64 transient nodes, 64 bytes per Line header, and its fixed power-of-two byte capacity. This follows [Rust1.91 node representation](https://github.com/rust-lang/rust/blob/1.91.0/library/alloc/src/collections/btree/node.rs) (11 K/V slots, 12 pointers) and the unchanged Core cache source. It is an accounting allowance inferred from source, not a measured allocator capacity or an additional configuration pin. At maximum geometry the two-port allowance is 9,175,040 bytes per machine. Private capacities/allocator bookkeeping are not measured by this formula. An explicit 2MiB worker stack is requested; OS guard/rounding and full process RSS remain separate.

Transactional peak: M_old+M_candidate+I_old+I_new+S_old+S_new+C_old+C_candidate+bounded Q/R/O+fixed/temporary. The M/I/S subtotal can reach **288MiB**, not a total-process ceiling. Reset shares immutable I/S, adding only candidate modeled memory and cache state. Measurements expose actual image capacity, modeled memory, conservative metadata/cache allowances, slot bytes, queue high-water, nested observation capacity, a **partial M/I/S transaction buffer peak**, and a separate **full structural allowance model** including cache, queued/active/retained breakpoint payloads, reply/priority slots, observation budget, fixed structures and requested stack. Allocator/process overhead remains excluded. Caller inputs before admission and consumed results retained externally are outside worker retention. Replacement admission is released only after the discarded command's nested image has dropped.

## Verification

Tests independently execute Core with identical seeds/images/options/boundaries and compare public GPR/PC/nextPC/HI/LO, CP0 register grid+TLB, CP1 raw/control state, memory, pipeline snapshots/statistics and exact owned observations. Private Core CPU flags are not exposed or fabricated. Fixtures include arithmetic, delay slots/annul, hazards, cache stalls, exceptions, interrupts, unsupported instructions, stores, repeated PC and bypass cancellation.

Deterministic test-only gates, bounded channels and barriers cover queue/reply/observation saturation, four producers, candidate failure/cancellation, immediate consumer reattach, stale generations, shutdown priority, unwind and counter boundaries. Test gates are cfg(test) only; no production IPC is added. Release benchmark is explicitly technical test content: 100,000 actual modeled cycles/Functional attempts, direct/observed/worker modes, warmup3+20 samples, 1000 Pause samples, 100 Load/Reset and 100 shutdown/join samples. Report raw CSV and latency distributions without unapproved performance PASS thresholds. Existing Workbench/native probe and all 719 Core regressions remain mandatory.
