use super::{
    Error, Flow, Limits, Metrics, Observation, State, Status, StopReason,
    command::{Command, Outcome, Reply, ReplyKind},
    engine::{Engine, Initial},
};
use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
#[path = "source.rs"]
mod source;
pub(crate) use source::{
    Claim, GenerationMarker, HistorySource, SourceError, SourceEvent, SourceSnapshot,
};
use source::{OrderedObservation, SourceJournal};
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
struct Completion<T> {
    value: Mutex<(bool, Option<T>)>,
    changed: Condvar,
}
impl<T> Completion<T> {
    fn new() -> Self {
        Self {
            value: Mutex::new((false, None)),
            changed: Condvar::new(),
        }
    }
    fn set(&self, value: T) {
        let mut slot = lock(&self.value);
        if !slot.0 {
            *slot = (true, Some(value));
            self.changed.notify_all();
        }
    }
    fn take(&self) -> T {
        let mut slot = lock(&self.value);
        while !slot.0 {
            slot = self.changed.wait(slot).unwrap_or_else(|e| e.into_inner());
        }
        slot.1
            .take()
            .expect("one consuming recipient per completion")
    }
}
struct Permit {
    used: Arc<AtomicUsize>,
    released: AtomicBool,
}
impl Permit {
    fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            self.used.fetch_sub(1, Ordering::AcqRel);
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.release();
    }
}
struct ReplacementPermit(Arc<AtomicBool>);
impl Drop for ReplacementPermit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
struct ReplySlot {
    result: Completion<Outcome>,
    _permit: Permit,
}
pub struct Ticket {
    id: u64,
    session: u64,
    generation: Option<u64>,
    slot: Arc<ReplySlot>,
}
impl Ticket {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn session(&self) -> u64 {
        self.session
    }
    pub fn generation(&self) -> Option<u64> {
        self.generation
    }
    /// Consumes this request's sole result; no retry/replay is performed.
    pub fn wait(self) -> Outcome {
        let outcome = self.slot.result.take();
        // Consumption ends reply retention even if the publisher's stack frame
        // still owns an Arc. Do not make admission depend on its scheduling.
        self.slot._permit.release();
        outcome
    }
    pub fn is_complete(&self) -> bool {
        lock(&self.slot.result.value).0
    }
    #[cfg(test)]
    pub(super) fn wait_ready(&self) {
        let mut slot = lock(&self.slot.result.value);
        while !slot.0 {
            slot = self
                .slot
                .result
                .changed
                .wait(slot)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        let mut result = lock(&self.slot.result.value);
        if result.0 {
            // Discarded completed replies must also drop nested Inspection
            // buffers before their admission capacity can be reused.
            drop(result.1.take());
            self.slot._permit.release();
        }
        // An abandoned pending request keeps its permit through the envelope.
    }
}
#[cfg(test)]
struct CompletionGate {
    entered: std::sync::mpsc::SyncSender<()>,
    release: std::sync::mpsc::Receiver<()>,
}
struct Envelope {
    id: u64,
    command: Command,
    slot: Arc<ReplySlot>,
    #[cfg(test)]
    completion_gate: Option<CompletionGate>,
    // Last field: release admission only after the command's nested image drops.
    _replacement: Option<ReplacementPermit>,
}
impl Envelope {
    fn release_command(&mut self) {
        // A terminal result certifies cleanup, not just outcome calculation.
        // Drop nested payloads before releasing replacement admission.
        drop(std::mem::replace(&mut self.command, Command::Capabilities));
        drop(self._replacement.take());
    }
    fn publish(&mut self, outcome: Outcome) {
        self.release_command();
        self.slot.result.set(outcome);
        #[cfg(test)]
        if let Some(gate) = self.completion_gate.take() {
            let _ = gate.entered.send(());
            let _ = gate.release.recv();
        }
    }
    fn complete(mut self, outcome: Outcome) {
        self.publish(outcome);
    }
}
impl Drop for Envelope {
    fn drop(&mut self) {
        // Includes worker unwinding and caller-abandoned tickets.
        self.publish(Err(Error::BackendFailure));
    }
}
struct Control {
    id: u64,
    result: Arc<Completion<Result<Status, Error>>>,
}
impl Drop for Control {
    fn drop(&mut self) {
        self.result.set(Err(Error::BackendFailure));
    }
}
struct Ingress {
    queue: VecDeque<Envelope>,
    observations: VecDeque<OrderedObservation>,
    source: Option<SourceJournal>,
    observation_heap: usize,
    pause: Option<Control>,
    shutdown: Option<Control>,
    next_command: u64,
    consumer: bool,
    detach_pending: bool,
    closed: bool,
    failed: bool,
    exhausted: bool,
    status: Status,
    metrics: Metrics,
    #[cfg(test)]
    candidate_gate: Option<CandidateGate>,
    #[cfg(test)]
    completion_gate: Option<CompletionGate>,
}
#[cfg(test)]
struct CandidateGate {
    entered: std::sync::mpsc::SyncSender<()>,
    release: std::sync::mpsc::Receiver<()>,
    fail: bool,
}
struct Shared {
    ingress: Mutex<Ingress>,
    changed: Condvar,
    replies: Arc<AtomicUsize>,
    replacement: Arc<AtomicBool>,
    pause_busy: AtomicBool,
    shutdown_busy: AtomicBool,
}
#[derive(Clone)]
pub struct Controller {
    shared: Arc<Shared>,
    session: u64,
}
pub struct ObservationReader {
    shared: Arc<Shared>,
}
pub struct WorkerOwner {
    controller: Controller,
    thread: Option<JoinHandle<()>>,
}

impl WorkerOwner {
    pub fn spawn() -> Result<(Self, Controller, ObservationReader), Error> {
        let session = NEXT_SESSION
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
            .map_err(|_| Error::CounterExhausted)?;
        let mut queue = VecDeque::new();
        queue
            .try_reserve_exact(Limits::COMMANDS)
            .map_err(|_| Error::Allocation)?;
        let mut observations = VecDeque::new();
        observations
            .try_reserve_exact(Limits::OBSERVATIONS)
            .map_err(|_| Error::Allocation)?;
        let observation_slots_bytes = observations
            .capacity()
            .checked_mul(std::mem::size_of::<OrderedObservation>())
            .ok_or(Error::ResourceLimit)?;
        let worst_trace_heap =
            Limits::OBSERVATIONS * 32 * std::mem::size_of::<mipsion::trace::RegisterChange>();
        if observation_slots_bytes + worst_trace_heap > Limits::OBSERVATION_BYTES {
            return Err(Error::ResourceLimit);
        }
        let metrics = Metrics {
            command_slots_bytes: queue.capacity() * std::mem::size_of::<Envelope>(),
            // One producer can retain its emptied publishing frame after the
            // consumer releases capacity. It cannot retain another payload.
            reply_slots_upper_bound_bytes: (Limits::REPLIES + 1)
                * (std::mem::size_of::<ReplySlot>() + 2 * std::mem::size_of::<usize>())
                + Limits::REPLIES * Limits::PAYLOAD,
            ordinary_nested_payload_upper_bound_bytes: (Limits::COMMANDS + 2) * Limits::PAYLOAD,
            priority_slots_upper_bound_bytes: 2
                * (std::mem::size_of::<Control>()
                    + std::mem::size_of::<Completion<Result<Status, Error>>>()
                    + 2 * std::mem::size_of::<usize>()),
            observation_slots_bytes,
            source_order_tag_bytes: observations.capacity() * std::mem::size_of::<u64>(),
            fixed_structures_allowance_bytes: std::mem::size_of::<Actor>()
                + std::mem::size_of::<Shared>()
                + 4096,
            requested_stack_bytes: Limits::WORKER_STACK,
            ..Metrics::default()
        };
        let shared = Arc::new(Shared {
            ingress: Mutex::new(Ingress {
                queue,
                observations,
                source: None,
                observation_heap: 0,
                pause: None,
                shutdown: None,
                next_command: 0,
                consumer: true,
                detach_pending: false,
                closed: false,
                failed: false,
                exhausted: false,
                status: Status::empty(session),
                metrics,
                #[cfg(test)]
                candidate_gate: None,
                #[cfg(test)]
                completion_gate: None,
            }),
            changed: Condvar::new(),
            replies: Arc::new(AtomicUsize::new(0)),
            replacement: Arc::new(AtomicBool::new(false)),
            pause_busy: AtomicBool::new(false),
            shutdown_busy: AtomicBool::new(false),
        });
        let controller = Controller {
            shared: shared.clone(),
            session,
        };
        let actor_shared = shared.clone();
        let thread = thread::Builder::new()
            .name(format!("mipsion-simulation-{session}"))
            .stack_size(Limits::WORKER_STACK)
            .spawn(move || {
                if catch_unwind(AssertUnwindSafe(|| {
                    Actor::new(actor_shared.clone(), session).run()
                }))
                .is_err()
                {
                    fail_worker(&actor_shared);
                }
            })
            .map_err(|_| Error::BackendFailure)?;
        Ok((
            Self {
                controller: controller.clone(),
                thread: Some(thread),
            },
            controller,
            ObservationReader { shared },
        ))
    }
    pub fn shutdown(&mut self) -> Result<Status, Error> {
        let receipt = self.controller.shutdown();
        if let Some(handle) = self.thread.take()
            && handle.join().is_err()
        {
            return Err(Error::BackendFailure);
        }
        if self.controller.status().state == State::Faulted {
            return Err(Error::BackendFailure);
        }
        // A simultaneous shutdown caller already owns the independent slot.
        if receipt == Err(Error::Busy) {
            Ok(self.controller.status())
        } else {
            receipt
        }
    }
    pub fn is_joined(&self) -> bool {
        self.thread.is_none()
    }
}
impl Drop for WorkerOwner {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

impl Controller {
    pub fn submit(&self, command: Command) -> Result<Ticket, Error> {
        self.submit_owned(command)
            .map_err(|(error, _command)| error)
    }
    /// IPC artifact ownership changes only at the existing queue admission.
    /// Pre-admission errors return the exact owned payload to its caller.
    // Rejection returns the exact owned payload without allocating a Box.
    #[allow(clippy::result_large_err)]
    pub(crate) fn submit_owned(&self, command: Command) -> Result<Ticket, (Error, Command)> {
        let mut retained = Some(command);
        let result = (|| {
            let command = retained.as_ref().expect("payload before admission");
            command.validate_payload()?;
            let mut g = lock(&self.shared.ingress);
            if g.status.session != self.session {
                return Err(Error::WrongSession);
            }
            if g.failed {
                return Err(Error::BackendFailure);
            }
            if g.closed {
                return Err(Error::Closed);
            }
            if g.queue.len() == Limits::COMMANDS
                || self.shared.replies.load(Ordering::Acquire) == Limits::REPLIES
            {
                return Err(Error::Busy);
            }
            let Some(id) = g.next_command.checked_add(1).filter(|id| *id < u64::MAX) else {
                g.exhausted = true;
                self.shared.changed.notify_all();
                return Err(Error::CounterExhausted);
            };
            let replacement = if matches!(command, Command::Load { .. }) {
                self.shared
                    .replacement
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .map_err(|_| Error::Busy)?;
                Some(ReplacementPermit(self.shared.replacement.clone()))
            } else {
                None
            };
            g.next_command = id;
            let used = self.shared.replies.fetch_add(1, Ordering::AcqRel) + 1;
            let slot = Arc::new(ReplySlot {
                result: Completion::new(),
                _permit: Permit {
                    used: self.shared.replies.clone(),
                    released: AtomicBool::new(false),
                },
            });
            let generation = command.generation();
            #[cfg(test)]
            let completion_gate = g.completion_gate.take();
            g.queue.push_back(Envelope {
                id,
                command: retained.take().expect("single admission"),
                slot: slot.clone(),
                #[cfg(test)]
                completion_gate,
                _replacement: replacement,
            });
            g.metrics.command_high_water = g.metrics.command_high_water.max(g.queue.len());
            g.metrics.reply_high_water = g.metrics.reply_high_water.max(used);
            self.shared.changed.notify_all();
            Ok(Ticket {
                id,
                session: self.session,
                generation,
                slot,
            })
        })();
        result.map_err(|error| {
            (
                error,
                retained.expect("rejection precedes queue publication"),
            )
        })
    }
    pub fn status(&self) -> Status {
        lock(&self.shared.ingress).status
    }
    pub fn metrics(&self) -> Metrics {
        lock(&self.shared.ingress).metrics
    }
    /// The predicate must be pure and must not call the controller.
    pub fn wait_for(
        &self,
        timeout: Duration,
        predicate: impl Fn(Status) -> bool,
    ) -> Option<Status> {
        let deadline = Instant::now() + timeout;
        let mut g = lock(&self.shared.ingress);
        loop {
            if predicate(g.status) {
                return Some(g.status);
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let (next, timed) = self
                .shared
                .changed
                .wait_timeout(g, remaining)
                .unwrap_or_else(|e| e.into_inner());
            g = next;
            if timed.timed_out() && !predicate(g.status) {
                return None;
            }
        }
    }
    pub fn pause(&self) -> Result<Status, Error> {
        self.control(false)
    }
    pub fn shutdown(&self) -> Result<Status, Error> {
        self.control(true)
    }
    fn control(&self, shutdown: bool) -> Result<Status, Error> {
        let busy = if shutdown {
            &self.shared.shutdown_busy
        } else {
            &self.shared.pause_busy
        };
        busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Error::Busy)?;
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _release = Release(busy);
        let result = Arc::new(Completion::new());
        {
            let mut g = lock(&self.shared.ingress);
            if g.failed {
                return Err(Error::BackendFailure);
            }
            if g.closed {
                return if shutdown {
                    Ok(g.status)
                } else {
                    Err(Error::Closed)
                };
            }
            let Some(id) = g
                .next_command
                .checked_add(1)
                .filter(|id| shutdown || *id < u64::MAX)
            else {
                g.exhausted = true;
                self.shared.changed.notify_all();
                return Err(Error::CounterExhausted);
            };
            g.next_command = id;
            let control = Control {
                id,
                result: result.clone(),
            };
            if shutdown {
                g.shutdown = Some(control);
            } else {
                g.pause = Some(control);
            }
            self.shared.changed.notify_all();
        }
        result.take()
    }
    pub fn attach_observations(&self) -> Result<ObservationReader, Error> {
        let mut g = lock(&self.shared.ingress);
        if g.consumer || g.source.is_some() {
            return Err(Error::Busy);
        }
        g.consumer = true;
        self.shared.changed.notify_all();
        Ok(ObservationReader {
            shared: self.shared.clone(),
        })
    }
    #[cfg(test)]
    pub(crate) fn test_wait_control(&self, shutdown: bool) {
        let mut g = lock(&self.shared.ingress);
        while if shutdown {
            g.shutdown.is_none()
        } else {
            g.pause.is_none()
        } {
            g = self
                .shared
                .changed
                .wait(g)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
    #[cfg(test)]
    pub(crate) fn test_candidate_gate(
        &self,
        entered: std::sync::mpsc::SyncSender<()>,
        release: std::sync::mpsc::Receiver<()>,
        fail: bool,
    ) {
        lock(&self.shared.ingress).candidate_gate = Some(CandidateGate {
            entered,
            release,
            fail,
        });
    }
    #[cfg(test)]
    pub(super) fn test_completion_gate(
        &self,
        entered: std::sync::mpsc::SyncSender<()>,
        release: std::sync::mpsc::Receiver<()>,
    ) {
        lock(&self.shared.ingress).completion_gate = Some(CompletionGate { entered, release });
    }
    #[cfg(test)]
    pub(super) fn test_replacement_active(&self) -> bool {
        self.shared.replacement.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(super) fn test_replies(&self) -> usize {
        self.shared.replies.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(super) fn test_set_command_counter(&self, value: u64) {
        lock(&self.shared.ingress).next_command = value;
    }
}
impl ObservationReader {
    pub fn try_recv(&self) -> Option<Observation> {
        let mut g = lock(&self.shared.ingress);
        let value = g.observations.pop_front()?;
        g.observation_heap -= value.value.heap_bytes();
        self.shared.changed.notify_all();
        Some(value.value)
    }
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Observation> {
        let deadline = Instant::now() + timeout;
        let mut g = lock(&self.shared.ingress);
        loop {
            if let Some(value) = g.observations.pop_front() {
                g.observation_heap -= value.value.heap_bytes();
                self.shared.changed.notify_all();
                return Some(value.value);
            }
            if g.closed {
                return None;
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            g = self
                .shared
                .changed
                .wait_timeout(g, remaining)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    pub fn pending(&self) -> usize {
        lock(&self.shared.ingress).observations.len()
    }
}
impl Drop for ObservationReader {
    fn drop(&mut self) {
        let mut g = lock(&self.shared.ingress);
        g.consumer = false;
        g.detach_pending = true;
        self.shared.changed.notify_all();
    }
}

fn fail_worker(shared: &Shared) {
    let mut g = lock(&shared.ingress);
    g.failed = true;
    g.closed = true;
    g.status.state = State::Faulted;
    g.status.flow = Flow::Idle;
    g.status.stop = Some(StopReason::BackendError);
    g.queue.clear();
    g.pause.take();
    g.shutdown.take();
    shared.changed.notify_all();
}
enum ExecutionMode {
    Run,
    Cycle,
    Instruction { retired_at_start: Option<u64> },
}
struct Execution {
    mode: ExecutionMode,
    remaining: u64,
    request: Option<Envelope>,
}
struct Actor {
    shared: Arc<Shared>,
    status: Status,
    engine: Option<Engine>,
    initial: Option<Initial>,
    execution: Option<Execution>,
    breakpoints: Vec<u32>,
    hit: Option<(u64, u32, u64)>,
    bypass: Option<(u64, u32, u64)>,
}
impl Actor {
    fn new(shared: Arc<Shared>, session: u64) -> Self {
        Self {
            shared,
            status: Status::empty(session),
            engine: None,
            initial: None,
            execution: None,
            breakpoints: Vec::new(),
            hit: None,
            bypass: None,
        }
    }
    fn publish(&self) {
        let mut g = lock(&self.shared.ingress);
        g.status = self.status;
        self.shared.changed.notify_all();
    }
    fn cancel_execution(&mut self) {
        self.bypass = None;
        self.hit = None;
        if let Some(execution) = self.execution.take()
            && let Some(request) = execution.request
        {
            request.complete(Err(Error::Cancelled));
        }
    }
    fn stop(&mut self, reason: StopReason) {
        self.bypass = None;
        if !matches!(reason, StopReason::Breakpoint { .. }) {
            self.hit = None;
        }
        self.status.state = match reason {
            StopReason::GuestHalt => State::Halted,
            StopReason::UnsupportedInstruction { .. } => State::Unsupported,
            StopReason::CounterExhausted | StopReason::BackendError => State::Faulted,
            _ => State::Paused,
        };
        self.status.flow = Flow::Idle;
        self.status.stop = Some(reason);
        self.publish();
        if let Some(execution) = self.execution.take()
            && let Some(request) = execution.request
        {
            request.complete(Ok(Reply::status(ReplyKind::Stepped, self.status)));
        }
    }
    fn cancel_queued(&self, cutoff: u64, all: bool) {
        loop {
            let request = {
                let mut g = lock(&self.shared.ingress);
                let index = g
                    .queue
                    .iter()
                    .position(|e| all || e.id < cutoff && e.command.mutating());
                index.and_then(|index| g.queue.remove(index))
            };
            match request {
                Some(request) => request.complete(Err(Error::Cancelled)),
                None => break,
            }
        }
    }
    fn priority_pending(&self) -> bool {
        let g = lock(&self.shared.ingress);
        g.pause.is_some() || g.shutdown.is_some()
    }
    fn run(mut self) {
        let mut quantum = 0;
        loop {
            let mut g = lock(&self.shared.ingress);
            if let Some(shutdown) = g.shutdown.take() {
                g.closed = true;
                self.status.state = State::ShuttingDown;
                g.status = self.status;
                let superseded_pause = g.pause.take();
                drop(g);
                self.cancel_execution();
                self.cancel_queued(shutdown.id, true);
                self.status.state = State::Closed;
                self.status.flow = Flow::Idle;
                self.status.stop = Some(StopReason::Shutdown);
                self.publish();
                if let Some(pause) = superseded_pause {
                    pause.result.set(Err(Error::Cancelled));
                }
                shutdown.result.set(Ok(self.status));
                return;
            }
            if let Some(pause) = g.pause.take() {
                drop(g);
                let was_running = self.execution.is_some();
                if was_running {
                    self.cancel_execution();
                }
                self.cancel_queued(pause.id, false);
                if was_running {
                    self.status.state = State::Paused;
                    self.status.flow = Flow::Idle;
                    self.status.stop = Some(StopReason::UserPause);
                }
                self.publish();
                pause.result.set(Ok(self.status));
                continue;
            }
            if g.exhausted && self.status.state != State::Faulted {
                drop(g);
                self.stop(StopReason::CounterExhausted);
                continue;
            }
            if g.detach_pending {
                g.detach_pending = false;
                drop(g);
                if self.execution.is_some() {
                    self.stop(StopReason::ObservationConsumerDisconnected);
                }
                continue;
            }
            if let Some(request) = g.queue.pop_front() {
                drop(g);
                self.dispatch(request);
                quantum = 0;
                continue;
            }
            if self.execution.is_none() {
                drop(
                    self.shared
                        .changed
                        .wait(g)
                        .unwrap_or_else(|e| e.into_inner()),
                );
                continue;
            }
            if g.observations.len() == Limits::OBSERVATIONS {
                self.status.flow = Flow::WaitingForObservation;
                g.status = self.status;
                self.shared.changed.notify_all();
                drop(
                    self.shared
                        .changed
                        .wait(g)
                        .unwrap_or_else(|e| e.into_inner()),
                );
                continue;
            }
            drop(g);
            self.status.flow = Flow::Executing;
            self.advance();
            quantum += 1;
            if quantum == Limits::QUANTUM {
                quantum = 0;
                thread::yield_now();
            }
        }
    }
    fn dispatch(&mut self, mut request: Envelope) {
        if request
            .command
            .generation()
            .is_some_and(|g| g != self.status.generation)
        {
            request.complete(Err(Error::StaleGeneration));
            return;
        }
        if self.status.state == State::Faulted {
            request.complete(Err(Error::BackendFailure));
            return;
        }
        let command = std::mem::replace(&mut request.command, Command::Capabilities);
        let outcome = match command {
            Command::Load { spec, .. } => self
                .replace(Some(spec))
                .map(|_| Reply::status(ReplyKind::Loaded, self.status)),
            Command::Reset { .. } => self
                .replace(None)
                .map(|_| Reply::status(ReplyKind::Reset, self.status)),
            Command::Capabilities => Ok(Reply::status(ReplyKind::Capabilities, self.status)),
            Command::SourceMapping {
                loaded_revision,
                address,
                word,
                ..
            } => {
                if loaded_revision != self.status.loaded_revision {
                    Err(Error::StaleGeneration)
                } else {
                    self.initial
                        .as_ref()
                        .ok_or(Error::NoProgram)
                        .map(|initial| {
                            let mut reply = Reply::status(ReplyKind::Inspected, self.status);
                            reply.mapping = Some(initial.program.source_mapping(address, word));
                            reply
                        })
                }
            }
            Command::Inspect {
                address, length, ..
            } => self
                .engine
                .as_ref()
                .ok_or(Error::NoProgram)
                .and_then(|engine| {
                    let mut reply = Reply::status(ReplyKind::Inspected, self.status);
                    reply.inspection = Some(
                        engine.inspect(
                            address,
                            length,
                            self.initial
                                .as_ref()
                                .ok_or(Error::NoProgram)?
                                .program
                                .revisions(),
                        )?,
                    );
                    Ok(reply)
                }),
            Command::SetBreakpoints { mut addresses, .. } => {
                if self.engine.is_none() {
                    Err(Error::NoProgram)
                } else {
                    addresses.sort_unstable();
                    addresses.dedup();
                    self.breakpoints = addresses;
                    self.hit = None;
                    self.bypass = None;
                    Ok(Reply::status(ReplyKind::Breakpoints, self.status))
                }
            }
            Command::Run { max_boundaries, .. } => {
                match self.begin(ExecutionMode::Run, max_boundaries) {
                    Ok(()) => Ok(Reply::status(ReplyKind::Started, self.status)),
                    Err(error) => Err(error),
                }
            }
            Command::CycleStep { .. } => {
                if self.status.engine != Some(super::EngineKind::Pipeline) && self.engine.is_some()
                {
                    Err(Error::UnsupportedCapability)
                } else {
                    match self.begin(ExecutionMode::Cycle, 1) {
                        Ok(()) => {
                            self.execution.as_mut().unwrap().request = Some(request);
                            return;
                        }
                        Err(e) => Err(e),
                    }
                }
            }
            Command::InstructionStep { cycle_budget, .. } => {
                let retired_at_start = self
                    .engine
                    .as_ref()
                    .and_then(Engine::statistics)
                    .map(|s| s.retired);
                match self.begin(
                    ExecutionMode::Instruction { retired_at_start },
                    cycle_budget,
                ) {
                    Ok(()) => {
                        self.execution.as_mut().unwrap().request = Some(request);
                        return;
                    }
                    Err(e) => Err(e),
                }
            }
            #[cfg(test)]
            Command::TestGate {
                entered,
                release,
                panic,
            } => {
                entered.send(()).unwrap();
                release.recv().unwrap();
                assert!(!panic, "injected worker failure");
                Ok(Reply::status(ReplyKind::Capabilities, self.status))
            }
            #[cfg(test)]
            Command::TestCounters {
                generation,
                boundaries,
                observations,
            } => {
                self.status.generation = generation;
                self.status.boundaries = boundaries;
                self.status.observations = observations;
                self.publish();
                Ok(Reply::status(ReplyKind::Capabilities, self.status))
            }
        };
        request.complete(outcome);
    }
    fn begin(&mut self, mode: ExecutionMode, remaining: u64) -> Result<(), Error> {
        if self.engine.is_none() {
            return Err(Error::NoProgram);
        }
        if self.execution.is_some() {
            return Err(Error::AlreadyRunning);
        }
        if matches!(self.status.state, State::Halted | State::Unsupported) {
            return Err(Error::RequiresReset);
        }
        if !lock(&self.shared.ingress).consumer {
            return Err(Error::ConsumerDisconnected);
        }
        self.bypass = self.hit.take().filter(|&(generation, pc, sequence)| {
            generation == self.status.generation
                && self
                    .engine
                    .as_ref()
                    .and_then(|e| e.boundary_key(self.status.boundaries))
                    == Some((pc, sequence))
        });
        self.execution = Some(Execution {
            mode,
            remaining,
            request: None,
        });
        self.status.state = State::Running;
        self.status.flow = Flow::Executing;
        self.status.stop = None;
        self.publish();
        Ok(())
    }
    fn replace(&mut self, spec: Option<super::LoadSpec>) -> Result<(), Error> {
        let generation = self
            .status
            .generation
            .checked_add(1)
            .ok_or(Error::CounterExhausted)?;
        let revision = self
            .status
            .loaded_revision
            .checked_add(1)
            .ok_or(Error::CounterExhausted)?;
        let loading = spec.is_some();
        let replacement = spec.map(Initial::from_spec).transpose()?;
        let initial = replacement
            .as_ref()
            .or(self.initial.as_ref())
            .ok_or(Error::NoProgram)?;
        if self.priority_pending() {
            return Err(Error::Cancelled);
        }
        if let Some(source) = &lock(&self.shared.ingress).source {
            source.ready()?;
        }
        let old_bytes = self.initial.as_ref().map_or(0, Initial::buffer_bytes);
        let temporary = if loading {
            initial.buffer_bytes()
        } else {
            initial.memory_size
        };
        {
            let mut g = lock(&self.shared.ingress);
            g.metrics.transaction_buffer_peak =
                g.metrics.transaction_buffer_peak.max(old_bytes + temporary);
            let cache_peak = self
                .initial
                .as_ref()
                .map_or(0, |i| i.config.cache_allowance())
                + initial.config.cache_allowance();
            let m = g.metrics;
            let queues = m.command_slots_bytes
                + m.reply_slots_upper_bound_bytes
                + m.ordinary_nested_payload_upper_bound_bytes
                + m.priority_slots_upper_bound_bytes
                + Limits::OBSERVATION_BYTES;
            let modeled_peak = old_bytes
                + temporary
                + cache_peak
                + queues
                + m.fixed_structures_allowance_bytes
                + m.requested_stack_bytes;
            g.metrics.transaction_model_peak_bytes =
                g.metrics.transaction_model_peak_bytes.max(modeled_peak);
        }
        let candidate = initial.construct()?;
        #[cfg(test)]
        let candidate_gate = {
            let mut g = lock(&self.shared.ingress);
            g.candidate_gate.take()
        };
        #[cfg(test)]
        if let Some(gate) = candidate_gate {
            gate.entered.send(()).unwrap();
            gate.release.recv().unwrap();
            if gate.fail {
                return Err(Error::Allocation);
            }
        }
        // Linearize commit against priority admission. No machine construction under this lock.
        let mut g = lock(&self.shared.ingress);
        if g.pause.is_some() || g.shutdown.is_some() {
            return Err(Error::Cancelled);
        }
        if let Some(source) = g.source.as_mut() {
            source.ready()?;
            source.order += 1;
            source.markers.push_back(GenerationMarker::new(
                self.status,
                generation,
                revision,
                source.order,
                initial.config.kind(),
            ));
        }
        // Move the old machine out; destruction happens after releasing ingress.
        let old_engine = self.engine.replace(candidate);
        let old_initial = if let Some(replacement) = replacement {
            self.initial.replace(replacement)
        } else {
            None
        };
        self.status = Status {
            generation,
            loaded_revision: revision,
            state: State::Ready,
            engine: self.initial.as_ref().map(|i| i.config.kind()),
            ..Status::empty(self.status.session)
        };
        if self.status.engine == Some(super::EngineKind::Pipeline) {
            self.status.cycles = Some(0);
            self.status.retired = Some(0);
        }
        g.status = self.status;
        let initial = self.initial.as_ref().unwrap();
        g.metrics.retained_image_bytes = initial.program.image_capacity();
        g.metrics.retained_source_map_allowance = initial.program.source_map_allowance();
        g.metrics.modeled_memory_bytes = initial.memory_size;
        g.metrics.cache_heap_allowance_bytes = initial.config.cache_allowance();
        let geometry = match initial.config {
            super::EngineConfig::Pipeline(options) => options.caches,
            _ => None,
        };
        g.metrics.cache_logical_bytes = geometry.map_or(0, |c| {
            c.instruction.capacity() as usize + c.data.capacity() as usize
        });
        g.metrics.cache_max_resident_lines = geometry.map_or(0, |c| {
            [c.instruction, c.data]
                .iter()
                .map(|c| (c.capacity() / c.line_size()) as usize)
                .sum()
        });
        g.metrics.cache_max_resident_sets = geometry.map_or(0, |c| {
            c.instruction.sets() as usize + c.data.sets() as usize
        });
        g.metrics.generation_changes += 1;
        self.shared.changed.notify_all();
        drop(g);
        self.cancel_execution();
        if loading {
            self.breakpoints.clear();
        }
        drop(old_engine);
        drop(old_initial);
        Ok(())
    }
    fn advance(&mut self) {
        if self.status.boundaries >= Limits::GENERATION_BOUNDARIES
            || self.status.observations == u64::MAX
        {
            self.stop(StopReason::CounterExhausted);
            return;
        }
        let source_exhausted = {
            let g = lock(&self.shared.ingress);
            g.source
                .as_ref()
                .is_some_and(|s| s.order == u64::MAX || s.observations_produced == u64::MAX)
        };
        if source_exhausted {
            self.stop(StopReason::CounterExhausted);
            return;
        }
        let engine = self.engine.as_mut().expect("execution requires a machine");
        if let Some((pc, sequence)) = engine.boundary_key(self.status.boundaries) {
            let key = (self.status.generation, pc, sequence);
            if self.bypass.is_some_and(|b| b != key) {
                self.bypass = None;
            }
            if self.breakpoints.binary_search(&pc).is_ok() && self.bypass != Some(key) {
                self.hit = Some(key);
                let dynamic_sequence =
                    (self.status.engine == Some(super::EngineKind::Pipeline)).then_some(sequence);
                self.stop(StopReason::Breakpoint {
                    pc,
                    dynamic_sequence,
                });
                return;
            }
        }
        let Some((body, reason)) = engine.advance(self.status.boundaries + 1) else {
            let reason = if engine.cpu().is_halted() {
                StopReason::GuestHalt
            } else {
                StopReason::BackendError
            };
            self.stop(reason);
            return;
        };
        self.bypass = None;
        self.status.boundaries += 1;
        self.status.observations += 1;
        if let Some(stats) = engine.statistics() {
            self.status.cycles = Some(stats.cycles);
            self.status.retired = Some(stats.retired);
        }
        let observation = Observation {
            session: self.status.session,
            generation: self.status.generation,
            sequence: self.status.observations,
            body,
        };
        let heap = observation.heap_bytes();
        {
            let mut g = lock(&self.shared.ingress);
            assert!(
                g.observations.len() < Limits::OBSERVATIONS,
                "single producer reserved a slot"
            );
            g.observation_heap += heap;
            let order = if let Some(source) = g.source.as_mut() {
                source.order += 1;
                source.observations_produced += 1;
                source.order
            } else {
                0
            };
            g.observations.push_back(OrderedObservation {
                order,
                value: observation,
            });
            g.status = self.status;
            g.metrics.observation_high_water =
                g.metrics.observation_high_water.max(g.observations.len());
            g.metrics.observation_heap_high_water = g
                .metrics
                .observation_heap_high_water
                .max(g.observation_heap);
        }
        if let Some(reason) = reason {
            self.stop(reason);
            return;
        }
        let execution = self.execution.as_mut().unwrap();
        execution.remaining -= 1;
        let complete = match execution.mode {
            ExecutionMode::Run => None,
            ExecutionMode::Cycle => Some(StopReason::StepComplete),
            ExecutionMode::Instruction {
                retired_at_start: None,
            } => Some(StopReason::StepComplete),
            ExecutionMode::Instruction {
                retired_at_start: Some(start),
            } => (self.status.retired.is_some_and(|retired| retired > start))
                .then_some(StopReason::StepComplete),
        };
        if let Some(reason) = complete {
            self.stop(reason);
        } else if execution.remaining == 0 {
            self.stop(StopReason::ExecutionLimit);
        } else {
            self.publish();
        }
    }
}
