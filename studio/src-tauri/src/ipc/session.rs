use super::{
    dto::*,
    protocol::*,
    resources::{Kind, Ledger},
    *,
};
use crate::{
    history::{self, HistoryHandle, HistorySessionOwner},
    simulation::{self as sim, Command, Controller, ProgramImage, Ticket},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tauri::ipc::{Channel, InvokeResponseBody};

pub(super) struct Artifact {
    pub id: u64,
    pub revision: u64,
    pub program: ProgramImage,
}
pub(super) struct Job {
    pub request: Request,
    pub token: u64,
    pub invalidated: Option<u64>,
}
// At most 16 reply slots: account for this inline size in the contract.
#[allow(clippy::large_enum_variant)]
pub(super) enum ResultBody {
    Output(Output),
    Worker {
        ticket: u64,
        outcome: sim::Outcome,
        consumed: bool,
        artifact: Option<u64>,
    },
    Error(Error),
}
pub(super) struct Finished {
    pub document: u64,
    pub request: u64,
    pub token: u64,
    pub body: ResultBody,
}
pub(super) struct Pending {
    pub document: u64,
    pub request: u64,
    pub token: u64,
    pub ticket: Ticket,
    pub consumed: bool,
    pub artifact: Option<u64>,
}
pub(super) struct Stream {
    pub epoch: u64,
    pub generation: u64,
    pub next: u64,
    pub sequence: u64,
    pub sent_generation: u64,
    pub last_status: Option<sim::Status>,
}
pub(super) enum Lifecycle {
    Shutdown,
    Recover,
    RecoverHistory,
}
pub(super) struct ControlJob {
    pub document: u64,
    pub token: u64,
    pub request: u64,
    pub operation: Lifecycle,
    pub reply: Option<tauri::async_runtime::Sender<Result<ControlReply, Error>>>,
}
pub(super) struct PauseJob {
    pub document: u64,
    pub token: u64,
    pub request: u64,
    pub reply: tauri::async_runtime::Sender<Result<ControlReply, Error>>,
}
pub(super) struct State {
    pub pending_loads: usize,
    pub renew_requested: bool,
    pub request_bits: u64,
    pub session_stopping: bool,
    pub loads: [Option<LoadDisposition>; 16],
    pub load_count: u64,
    pub document: u64,
    pub label: String,
    pub connected: bool,
    pub channel: Option<Channel<InvokeResponseBody>>,
    pub ledger: Ledger,
    pub high_request: u64,
    pub fence: u64,
    pub artifact: Option<Artifact>,
    pub artifact_counter: u64,
    pub assembly_busy: bool,
    pub assembly_cancel: bool,
    pub ordinary: VecDeque<Job>,
    pub assembly: VecDeque<Job>,
    pub egress: VecDeque<Job>,
    pub finished: VecDeque<Finished>,
    pub pause: Option<PauseJob>,
    pub lifecycle: Option<ControlJob>,
    pub pending_workers: usize,
    pub stream: Option<Stream>,
    pub epoch: u64,
    pub native_messages: u64,
    pub publishing: usize,
    pub retiring: bool,
    pub recovery_failed: bool,
    pub close_requested: bool,
    pub exiting: bool,
    pub failed: bool,
    pub destruction: Option<DestructionProof>,
    pub app: Option<tauri::AppHandle>,
    pub pause_done: bool,
}
pub struct Backend {
    pub(super) state: Mutex<State>,
    pub(super) changed: Condvar,
    pub(super) controller: Controller,
    pub(super) history: HistoryHandle,
    pub(super) owner: Mutex<HistorySessionOwner>,
    sequence: Mutex<u64>,
    pause_gate: Mutex<()>,
    pub(super) stop: AtomicBool,
    threads: Mutex<Vec<JoinHandle<()>>>,
}
impl Backend {
    pub fn start() -> Result<Arc<Self>, Error> {
        let (owner, controller, history) = HistorySessionOwner::spawn(history::Config::default())
            .map_err(|_| Error::BackendFailure)?;
        fn queue<T>() -> Result<VecDeque<T>, Error> {
            let mut q = VecDeque::new();
            q.try_reserve_exact(16).map_err(|_| Error::Allocation)?;
            Ok(q)
        }
        let backend = Arc::new(Self {
            state: Mutex::new(State {
                session_stopping: false,
                pending_loads: 0,
                request_bits: 0,
                renew_requested: false,
                loads: [None; 16],
                load_count: 0,
                document: 1,
                label: "workbench".into(),
                connected: false,
                channel: None,
                ledger: Ledger::default(),
                high_request: 0,
                fence: 0,
                artifact: None,
                artifact_counter: 0,
                assembly_busy: false,
                assembly_cancel: false,
                ordinary: queue()?,
                assembly: queue()?,
                egress: queue()?,
                finished: queue()?,
                pause: None,
                lifecycle: None,
                pending_workers: 0,
                stream: None,
                epoch: 0,
                native_messages: 0,
                publishing: 0,
                retiring: false,
                recovery_failed: false,
                close_requested: false,
                exiting: false,
                failed: false,
                destruction: None,
                app: None,
                pause_done: false,
            }),
            changed: Condvar::new(),
            controller,
            history,
            owner: Mutex::new(owner),
            sequence: Mutex::new(0),
            pause_gate: Mutex::new(()),
            stop: AtomicBool::new(false),
            threads: Mutex::new(Vec::new()),
        });
        lock(&backend.threads)
            .try_reserve_exact(5)
            .map_err(|_| Error::Allocation)?;
        for (name, run) in [
            ("studio-dispatch", Self::dispatch as fn(Arc<Self>)),
            ("studio-assembly", Self::assemble),
            ("studio-egress", Self::egress),
            ("studio-pause", Self::pause_loop),
            ("studio-lifecycle", Self::lifecycle_loop),
        ] {
            let b = backend.clone();
            let handle = thread::Builder::new()
                .name(name.into())
                .stack_size(2 * 1024 * 1024)
                .spawn(move || {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(b.clone())))
                        .is_err()
                    {
                        let mut s = lock(&b.state);
                        s.failed = true;
                        s.retiring = true;
                        let doc = s.document;
                        s.ledger.quarantine_document(doc);
                        b.changed.notify_all();
                        drop(s);
                        let stopped = b.pause_worker().is_ok();
                        lock(&b.state).pause_done = stopped;
                    }
                });
            match handle {
                Ok(handle) => lock(&backend.threads).push(handle),
                Err(_) => {
                    backend.join();
                    let _ = lock(&backend.owner).shutdown();
                    return Err(Error::Allocation);
                }
            }
        }
        Ok(backend)
    }
    pub(super) fn check(
        s: &State,
        label: &str,
        session: u64,
        document: u64,
        actual: u64,
    ) -> Result<(), Error> {
        if s.failed {
            return Err(Error::BackendFailure);
        }
        if label != s.label || document != s.document {
            return Err(Error::StaleDocument);
        }
        if session != actual {
            return Err(Error::StaleSession);
        }
        if s.retiring || s.recovery_failed {
            return Err(Error::RecoveryRequired);
        }
        Ok(())
    }
    pub(super) fn raw_snapshot(&self) -> Result<(u64, history::TransportSnapshot), Error> {
        let mut sequence = lock(&self.sequence);
        let raw = self
            .history
            .transport_snapshot()
            .map_err(|_| Error::BackendFailure)?;
        *sequence = sequence.checked_add(1).ok_or(Error::CounterExhausted)?;
        Ok((*sequence, raw))
    }
    pub(super) fn snapshot(&self, compact: bool) -> Result<Snapshot, Error> {
        let (revision, raw) = self.raw_snapshot()?;
        let mut generations = vector(if compact { 1 } else { 128 })?;
        for g in raw
            .generations
            .into_iter()
            .flatten()
            .filter(|g| !compact || g.generation == raw.status.generation)
        {
            generations.push(g.wire()?);
        }
        Ok(Snapshot {
            capabilities: raw
                .status
                .engine
                .map(sim::Capabilities::for_engine)
                .wire()?,
            status_revision: Decimal(revision),
            status: raw.status.wire()?,
            history_revision: Decimal(raw.revision),
            committed_order: Decimal(raw.committed_order),
            producer_order: Decimal(raw.producer_order),
            expired_through: Decimal(raw.expired_through),
            bounds: raw.bounds.wire()?,
            generations,
            history_fault: raw.fault.map(|e| format!("{e:?}")),
        })
    }
    pub(super) fn stamped_status(&self) -> Result<(u64, StatusDto), Error> {
        let mut seq = lock(&self.sequence);
        let status = self.controller.status();
        *seq = seq.checked_add(1).ok_or(Error::CounterExhausted)?;
        Ok((*seq, status.wire()?))
    }
    pub fn connect(
        &self,
        label: &str,
        channel: Channel<InvokeResponseBody>,
    ) -> Result<Hello, Error> {
        let mut s = lock(&self.state);
        if label != s.label || s.retiring || s.recovery_failed {
            return Err(Error::RecoveryRequired);
        }
        if s.connected {
            return Err(Error::Busy);
        }
        let doc = s.document;
        let token = s.ledger.reserve(Kind::Resync, doc, 0, 0)?;
        let artifact = s.artifact.as_ref().map(|a| ArtifactIdentity {
            artifact: Decimal(a.id),
            source_revision: Decimal(a.revision),
        });
        let mut loads = vector(16)?;
        let start = s.load_count.saturating_sub(16);
        for index in start..s.load_count {
            if let Some(entry) = s.loads[(index % 16) as usize] {
                loads.push(entry);
            }
        }
        let load_journal_expired = s.load_count > 16;
        s.connected = true;
        s.channel = Some(channel);
        drop(s);
        let result = (|| {
            let snapshot = self.snapshot(true)?;
            let mut hello = Hello {
                schema_version: SCHEMA,
                document: Decimal(doc),
                snapshot,
                limits: Limits::default(),
                receipt: Receipt {
                    token: Decimal(token),
                    document: Decimal(doc),
                    epoch: Decimal(0),
                    sequence: Decimal(0),
                    bytes: 0,
                },
                artifact,
                load_dispositions: loads,
                load_journal_expired,
            };
            for _ in 0..4 {
                let n = json(&hello, CONTROL_BYTES)?.len() as u32;
                if hello.receipt.bytes == n {
                    lock(&self.state).ledger.publish(token, n as usize)?;
                    return Ok(hello);
                }
                hello.receipt.bytes = n;
            }
            Err(Error::ResourceLimit)
        })();
        if result.is_err() {
            let mut s = lock(&self.state);
            let _ = s.ledger.rollback(token);
            s.connected = false;
            s.channel = None;
        }
        result
    }
    pub fn admit(&self, label: &str, r: Request) -> Result<Option<Decimal>, Error> {
        if r.schema_version != SCHEMA || r.request_id.0 == 0 {
            return Err(Error::InvalidSchema);
        }
        let mut s = lock(&self.state);
        if s.session_stopping {
            return Err(Error::Closed);
        }
        Self::check(
            &s,
            label,
            r.session.0,
            r.document.0,
            self.controller.status().session,
        )?;
        if !s.connected {
            return Err(Error::Closed);
        }
        if self.controller.status().state == sim::State::Closed
            && !matches!(
                r.action,
                Action::Snapshot
                    | Action::Capabilities
                    | Action::History { .. }
                    | Action::Bounds
                    | Action::Generation { .. }
                    | Action::Metrics
            )
        {
            return Err(Error::Closed);
        }
        if matches!(r.action, Action::Assemble { .. })
            && r.expected_generation.0 != self.controller.status().generation
        {
            return Err(Error::StaleGeneration);
        }
        fresh_request(s.high_request, s.request_bits, r.request_id.0)?;
        if matches!(r.action, Action::Assemble { .. }) && (s.assembly_busy || s.pending_loads != 0)
        {
            return Err(Error::Busy);
        }
        if let Action::Assemble { source, .. } = &r.action
            && source.len() > SOURCE_BYTES
        {
            return Err(Error::ResourceLimit);
        }
        if let Action::SetBreakpoints { addresses } = &r.action
            && addresses.len() > 256
        {
            return Err(Error::ResourceLimit);
        }
        let token = s.ledger.reserve(
            if matches!(r.action, Action::History { .. }) {
                Kind::Query
            } else {
                Kind::Reply
            },
            r.document.0,
            0,
            r.request_id.0,
        )?;
        accept_request(&mut s, r.request_id.0);
        let mut invalidated = None;
        if matches!(r.action, Action::Assemble { .. }) {
            s.assembly_busy = true;
            s.assembly_cancel = false;
            invalidated = s.artifact.take().map(|a| a.id);
        }
        s.ordinary.push_back(Job {
            request: r,
            token,
            invalidated,
        });
        self.changed.notify_all();
        Ok(invalidated.map(Decimal))
    }
    pub(super) fn finish(&self, document: u64, request: u64, token: u64, body: ResultBody) {
        let mut s = lock(&self.state);
        if s.retiring || document != s.document {
            let _ = s.ledger.rollback(token);
        } else {
            s.finished.push_back(Finished {
                document,
                request,
                token,
                body,
            });
        }
        self.changed.notify_all();
    }
    pub fn join(&self) {
        self.stop.store(true, Ordering::Release);
        self.changed.notify_all();
        let threads = std::mem::take(&mut *lock(&self.threads));
        let count = threads.len();
        let mut failed = 0;
        for t in threads {
            failed += usize::from(t.join().is_err());
        }
        eprintln!(
            "MIPSION_JOIN {}",
            serde_json::json!({"adapterThreadsJoined":count,"joinFailures":failed,"workerState":format!("{:?}",self.controller.status().state)})
        );
    }
    pub(super) fn pause_worker(&self) -> Result<sim::Status, sim::Error> {
        let _gate = lock(&self.pause_gate);
        self.controller.pause()
    }
}
pub(super) fn fresh_request(high: u64, bits: u64, id: u64) -> Result<(), Error> {
    if id == 0 {
        return Err(Error::InvalidValue);
    }
    if id > high {
        return Ok(());
    }
    let distance = high - id;
    if distance >= 64 {
        return Err(Error::RequestExpired);
    }
    if bits & (1u64 << distance) != 0 {
        return Err(Error::DuplicateRequest);
    }
    Ok(())
}
fn accept_request(s: &mut State, id: u64) {
    let (high, bits) = accept_request_bits(s.high_request, s.request_bits, id);
    s.high_request = high;
    s.request_bits = bits;
}
pub(super) fn accept_request_bits(high: u64, bits: u64, id: u64) -> (u64, u64) {
    if id > high {
        let shift = id - high;
        (id, if shift >= 64 { 1 } else { (bits << shift) | 1 })
    } else {
        (high, bits | (1u64 << (high - id)))
    }
}
fn record_load(s: &mut State, document: u64, request: u64, artifact: u64, consumed: bool) {
    // No allocation and no unbounded per-request history. Expiry is explicit
    // at the next native handshake; caller-owned receipts remain external.
    let Some(next) = s.load_count.checked_add(1) else {
        s.failed = true;
        return;
    };
    s.loads[(s.load_count % 16) as usize] = Some(LoadDisposition {
        document: Decimal(document),
        request_id: Decimal(request),
        artifact: Decimal(artifact),
        consumed,
    });
    s.load_count = next;
}

impl Backend {
    fn dispatch(self: Arc<Self>) {
        let mut pending: Vec<Pending> = Vec::new();
        pending
            .try_reserve_exact(16)
            .expect("bounded ticket storage");
        loop {
            for i in (0..pending.len()).rev() {
                if pending[i].ticket.is_complete() {
                    let p = pending.remove(i);
                    let id = p.ticket.id();
                    let result = p.ticket.wait();
                    {
                        let mut s = lock(&self.state);
                        s.pending_workers -= 1;
                        if p.consumed {
                            s.pending_loads -= 1;
                        }
                        self.changed.notify_all();
                    }
                    self.finish(
                        p.document,
                        p.request,
                        p.token,
                        ResultBody::Worker {
                            ticket: id,
                            outcome: result,
                            consumed: p.consumed,
                            artifact: p.artifact,
                        },
                    );
                }
            }
            let mut s = lock(&self.state);
            if self.stop.load(Ordering::Acquire) && pending.is_empty() {
                break;
            }
            let Some(job) = s.ordinary.pop_front() else {
                drop(
                    self.changed
                        .wait_timeout(s, Duration::from_millis(2))
                        .unwrap_or_else(|e| e.into_inner()),
                );
                continue;
            };
            let Job {
                request: r,
                token,
                invalidated,
            } = job;
            let doc = r.document.0;
            let id = r.request_id.0;
            let mutating = !matches!(
                r.action,
                Action::Snapshot
                    | Action::Capabilities
                    | Action::History { .. }
                    | Action::Bounds
                    | Action::Generation { .. }
                    | Action::SourceMapping { .. }
                    | Action::Inspect { .. }
                    | Action::Metrics
            );
            if s.retiring || doc != s.document || (mutating && id <= s.fence) {
                if matches!(r.action, Action::Assemble { .. }) {
                    s.assembly_busy = false;
                }
                let body = if let Action::Load { artifact, .. } = r.action {
                    record_load(&mut s, doc, id, artifact.0, false);
                    ResultBody::Output(Output::Worker {
                        command_id: Decimal(0),
                        status: None,
                        error: Some("Cancelled".into()),
                        artifact_consumed: false,
                        artifact: Some(artifact),
                        inspection: None,
                    })
                } else {
                    ResultBody::Error(Error::Cancelled)
                };
                drop(s);
                self.finish(doc, id, token, body);
                continue;
            }
            if matches!(r.action, Action::Assemble { .. }) {
                s.assembly.push_back(Job {
                    request: r,
                    token,
                    invalidated,
                });
                self.changed.notify_all();
                continue;
            }
            if matches!(
                r.action,
                Action::Snapshot
                    | Action::Capabilities
                    | Action::History { .. }
                    | Action::Bounds
                    | Action::Generation { .. }
                    | Action::Metrics
            ) {
                s.egress.push_back(Job {
                    request: r,
                    token,
                    invalidated,
                });
                self.changed.notify_all();
                continue;
            }
            if matches!(r.action, Action::CancelAssembly) {
                s.assembly_cancel = true;
                drop(s);
                self.finish(doc, id, token, ResultBody::Output(Output::Cancelled));
                continue;
            }
            let generation = r.expected_generation.0;
            let mut artifact = None;
            let mut consumed = false;
            let requested_artifact = if let Action::Load { artifact, .. } = &r.action {
                Some(artifact.0)
            } else {
                None
            };
            let command = match r.action {
                Action::Run { boundaries } => Ok(Command::Run {
                    expected_generation: generation,
                    max_boundaries: boundaries.0,
                }),
                Action::InstructionStep { budget } => Ok(Command::InstructionStep {
                    expected_generation: generation,
                    cycle_budget: budget.0,
                }),
                Action::CycleStep => Ok(Command::CycleStep {
                    expected_generation: generation,
                }),
                Action::Reset => Ok(Command::Reset {
                    expected_generation: generation,
                }),
                Action::SetBreakpoints { addresses } => Ok(Command::SetBreakpoints {
                    expected_generation: generation,
                    addresses,
                }),
                Action::SourceMapping {
                    loaded_revision,
                    address,
                    word,
                } => Ok(Command::SourceMapping {
                    expected_generation: generation,
                    loaded_revision: loaded_revision.0,
                    address,
                    word,
                }),
                Action::Inspect { address, length } => Ok(Command::Inspect {
                    expected_generation: generation,
                    address,
                    length: length as usize,
                }),
                Action::Load {
                    artifact: handle,
                    source_revision,
                    memory_size,
                    entry,
                    engine,
                } => {
                    let config = engine.config();
                    if generation != self.controller.status().generation {
                        Err(Error::StaleGeneration)
                    } else if !s
                        .artifact
                        .as_ref()
                        .is_some_and(|a| a.id == handle.0 && a.revision == source_revision.0)
                    {
                        Err(Error::StaleArtifact)
                    } else if entry.checked_add(4).is_none()
                        || !(4..=64 * 1024 * 1024).contains(&memory_size)
                        || memory_size & 3 != 0
                    {
                        Err(Error::InvalidValue)
                    } else if let Ok(config) = config {
                        let a = s.artifact.take().unwrap();
                        let mut cpu = mipsion::cpu::Cpu::new();
                        cpu.write_pc(entry);
                        cpu.write_next_pc(entry + 4);
                        artifact = Some((a.id, a.revision));
                        Ok(Command::Load {
                            expected_generation: generation,
                            spec: sim::LoadSpec {
                                program: a.program,
                                initial_cpu: cpu,
                                memory_size: memory_size as usize,
                                engine: config,
                            },
                        })
                    } else {
                        Err(Error::InvalidValue)
                    }
                }
                _ => Err(Error::InvalidValue),
            };
            match command {
                Err(error) => {
                    if let Some(artifact) = requested_artifact {
                        record_load(&mut s, doc, id, artifact, false);
                    }
                    drop(s);
                    self.finish(
                        doc,
                        id,
                        token,
                        if let Some(artifact) = requested_artifact {
                            ResultBody::Output(Output::Worker {
                                command_id: Decimal(0),
                                status: None,
                                error: Some(format!("{error:?}")),
                                artifact_consumed: false,
                                artifact: Some(Decimal(artifact)),
                                inspection: None,
                            })
                        } else {
                            ResultBody::Error(error)
                        },
                    );
                }
                Ok(command) => match self.controller.submit_owned(command) {
                    Ok(ticket) => {
                        consumed = artifact.is_some();
                        if consumed {
                            s.pending_loads += 1;
                        }
                        if let Some((artifact, _)) = artifact {
                            record_load(&mut s, doc, id, artifact, true);
                        }
                        s.pending_workers += 1;
                        pending.push(Pending {
                            document: doc,
                            request: id,
                            token,
                            ticket,
                            consumed,
                            artifact: artifact.map(|a| a.0),
                        });
                    }
                    Err((error, command)) => {
                        if let Some(artifact) = requested_artifact {
                            record_load(&mut s, doc, id, artifact, false);
                        }
                        if let (Some((id, revision)), Command::Load { spec, .. }) =
                            (artifact, command)
                        {
                            s.artifact = Some(Artifact {
                                id,
                                revision,
                                program: spec.program,
                            });
                        }
                        drop(s);
                        self.finish(
                            doc,
                            id,
                            token,
                            ResultBody::Output(Output::Worker {
                                command_id: Decimal(0),
                                status: None,
                                error: Some(format!("{error:?}")),
                                artifact_consumed: consumed,
                                artifact: artifact.map(|a| Decimal(a.0)),
                                inspection: None,
                            }),
                        );
                    }
                },
            }
        }
    }
    pub(super) fn assemble(self: Arc<Self>) {
        loop {
            let job = {
                let mut s = lock(&self.state);
                while s.assembly.is_empty() && !self.stop.load(Ordering::Acquire) {
                    s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
                }
                if self.stop.load(Ordering::Acquire) {
                    return;
                }
                s.assembly.pop_front().unwrap()
            };
            let Job {
                request: r,
                token,
                invalidated,
            } = job;
            let Action::Assemble {
                source,
                base,
                source_revision,
            } = r.action
            else {
                unreachable!()
            };
            let result = mipsion::assembler::assemble_with_metadata(&source, base);
            drop(source);
            let mut s = lock(&self.state);
            let cancelled = s.assembly_cancel
                || s.retiring
                || r.document.0 != s.document
                || r.request_id.0 <= s.fence
                || r.expected_generation.0 != self.controller.status().generation;
            let body = if cancelled {
                drop(result);
                ResultBody::Error(Error::Cancelled)
            } else {
                match result {
                    Err(d) => {
                        let mut message = d.message;
                        let truncated = message.len() > 4096;
                        if truncated {
                            let mut end = 4096;
                            while !message.is_char_boundary(end) {
                                end -= 1;
                            }
                            message.truncate(end);
                        }
                        ResultBody::Output(Output::Diagnostic {
                            line: d.location.line as u32,
                            column: d.location.column as u32,
                            category: format!("{:?}", d.kind),
                            message,
                            message_truncated: truncated,
                        })
                    }
                    Ok(assembly) => {
                        if assembly.assembly.bytes.capacity() > 16 * 1024 * 1024 {
                            drop(assembly);
                            ResultBody::Error(Error::ResourceLimit)
                        } else if let Some(id) = s.artifact_counter.checked_add(1) {
                            match ProgramImage::assembled(
                                assembly,
                                sim::RevisionTags {
                                    source: Some(source_revision.0),
                                    assembled: Some(id),
                                },
                            ) {
                                Ok(program) => {
                                    let size = program.image_capacity() as u32;
                                    s.artifact_counter = id;
                                    s.artifact = Some(Artifact {
                                        id,
                                        revision: source_revision.0,
                                        program,
                                    });
                                    ResultBody::Output(Output::Assembled {
                                        artifact: Decimal(id),
                                        source_revision,
                                        image_bytes: size,
                                        invalidated_artifact: invalidated.map(Decimal),
                                    })
                                }
                                Err(_) => ResultBody::Error(Error::InvalidValue),
                            }
                        } else {
                            drop(assembly);
                            ResultBody::Error(Error::CounterExhausted)
                        }
                    }
                }
            };
            s.assembly_busy = false;
            self.changed.notify_all();
            drop(s);
            self.finish(r.document.0, r.request_id.0, token, body);
        }
    }
}
