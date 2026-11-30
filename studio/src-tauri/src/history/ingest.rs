use super::*;
use crate::simulation::{Claim, Controller, HistorySource, SourceError, SourceEvent, WorkerOwner};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

static ACTIVE: AtomicBool = AtomicBool::new(false);
pub(super) struct SessionGuard;
impl Drop for SessionGuard {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}
pub(super) struct Shared {
    pub store: Mutex<store::Store>,
    pub pending: Mutex<Option<SourceEvent>>,
    pub controller: Controller,
    pub pool: Arc<query::Pool>,
    pub guard: Arc<SessionGuard>,
    pub changed: Condvar,
    #[cfg(test)]
    pub hook: Mutex<Option<Hook>>,
    #[cfg(test)]
    pub query_fail_after: std::sync::atomic::AtomicUsize,
}
struct Exit {
    source: Option<HistorySource>,
    fault: Option<Error>,
}
pub struct HistorySessionOwner {
    worker: WorkerOwner,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Exit>>,
    recovery: Option<HistorySource>,
}
#[derive(Clone)]
pub struct HistoryHandle {
    shared: Weak<Shared>,
}
#[derive(Debug, Clone, Copy)]
pub struct ShutdownReport {
    pub drained: bool,
    pub pending: usize,
    pub queued: usize,
    pub markers: usize,
    pub fault: Option<Error>,
    pub worker_error: Option<crate::simulation::Error>,
}
#[derive(Debug, Clone, Copy)]
pub struct FaultContext {
    pub error: Option<Error>,
    pub pending_order: Option<u64>,
    pub pending_identity: Option<Identity>,
    pub proven_gap: Option<(Identity, Identity)>,
}
#[derive(Debug, Clone, Copy)]
pub struct GenerationInfo {
    pub availability: Availability,
    pub generation: Option<Generation>,
    pub revision: u64,
    pub producer_as_of: crate::simulation::Status,
}
/// A fixed coherent cutover; no lease or live machine borrow escapes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TransportSnapshot {
    pub status: crate::simulation::Status,
    pub revision: u64,
    pub committed_order: u64,
    pub producer_order: u64,
    pub expired_through: u64,
    pub fault: Option<Error>,
    pub bounds: Option<(Identity, Identity)>,
    pub generations: [Option<Generation>; GENERATIONS],
}

fn fixed_bytes(controller: &Controller) -> Result<usize, Error> {
    // Includes slot inline storage, mutex/condvar headers, marker allocation,
    // worker order tags, Arc headers and the largest pending nested payload.
    // Thread stack and allocator bookkeeping are reported separately.
    let m = controller.metrics();
    std::mem::size_of::<Shared>()
        .checked_add(std::mem::size_of::<HistorySessionOwner>())
        .and_then(|n| n.checked_add(std::mem::size_of::<HistorySource>()))
        .and_then(|n| n.checked_add(std::mem::size_of::<query::Pool>() + 128))
        .and_then(|n| n.checked_add(m.source_marker_slots_bytes))
        .and_then(|n| n.checked_add(m.source_order_tag_bytes))
        .and_then(|n| n.checked_add(m.source_fixed_bytes))
        .ok_or(Error::ResourceLimit)
}
impl HistorySessionOwner {
    pub fn spawn(config: Config) -> Result<(Self, Controller, HistoryHandle), Error> {
        Self::create(
            config,
            #[cfg(test)]
            None,
        )
    }
    fn create(
        config: Config,
        #[cfg(test)] hook: Option<Hook>,
    ) -> Result<(Self, Controller, HistoryHandle), Error> {
        if ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(Error::Busy);
        }
        let guard = Arc::new(SessionGuard);
        let (worker, controller, reader) = WorkerOwner::spawn()?;
        let source = controller.enable_history(reader)?;
        let store = store::Store::new(
            config,
            controller.status().session,
            fixed_bytes(&controller)?,
        )?;
        let shared = Arc::new(Shared {
            store: Mutex::new(store),
            pending: Mutex::new(None),
            controller: controller.clone(),
            pool: Arc::new(query::Pool {
                state: Mutex::new(0),
            }),
            guard,
            changed: Condvar::new(),
            #[cfg(test)]
            hook: Mutex::new(hook),
            #[cfg(test)]
            query_fail_after: std::sync::atomic::AtomicUsize::new(usize::MAX),
        });
        let handle = HistoryHandle {
            shared: Arc::downgrade(&shared),
        };
        let thread = Some(start(shared.clone(), source)?);
        Ok((
            Self {
                worker,
                shared,
                thread,
                recovery: None,
            },
            controller,
            handle,
        ))
    }
    fn join(&mut self) -> Result<(), Error> {
        if let Some(thread) = self.thread.take() {
            let exit = thread.join().map_err(|_| Error::IngestPanicked)?;
            self.recovery = exit.source;
            if let Some(fault) = exit.fault {
                return Err(fault);
            }
        }
        Ok(())
    }
    /// Retry only ingestion. This never issues Run or changes machine intent.
    pub fn recover_ingestion(&mut self) -> Result<(), Error> {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished())
            && self
                .shared
                .store
                .lock()
                .map_err(|_| Error::Poisoned)?
                .fault
                .is_none()
        {
            return Err(Error::Busy);
        }
        let _ = self.join();
        // Hooks run outside locks. A poisoned ownership lock means invariants
        // cannot be established and is never blindly cleared.
        let mut store = self.shared.store.lock().map_err(|_| Error::Poisoned)?;
        let pending = self.shared.pending.lock().map_err(|_| Error::Poisoned)?;
        if let Some(event) = pending.as_ref() {
            store.validate(event)?;
        }
        store.fault = None;
        store.gap = None;
        drop(pending);
        drop(store);
        let source = match self.recovery.take() {
            Some(source) => source,
            None => self.shared.controller.reattach_history()?,
        };
        self.thread = Some(start(self.shared.clone(), source)?);
        Ok(())
    }
    /// Acknowledgment/worker join precede final drain; a query lease cannot block
    /// either priority command. Failed drain keeps the source and pending slot.
    pub fn shutdown(&mut self) -> Result<ShutdownReport, Error> {
        let worker_error = self.worker.shutdown().err();
        let join_error = self.join().err();
        let m = HistoryHandle {
            shared: Arc::downgrade(&self.shared),
        }
        .metrics()?;
        let fault = self
            .shared
            .store
            .lock()
            .map_err(|_| Error::Poisoned)?
            .fault
            .or(join_error);
        Ok(ShutdownReport {
            drained: m.pending_records == 0
                && m.queued_records == 0
                && m.queued_markers == 0
                && m.producer_order == self.shared.store.lock().map_err(|_| Error::Poisoned)?.order
                && fault.is_none(),
            pending: m.pending_records,
            queued: m.queued_records,
            markers: m.queued_markers,
            fault,
            worker_error,
        })
    }
    #[cfg(test)]
    pub(super) fn test_spawn(
        config: Config,
        hook: Hook,
    ) -> Result<(Self, Controller, HistoryHandle), Error> {
        Self::create(config, Some(hook))
    }
}
impl Drop for HistorySessionOwner {
    fn drop(&mut self) {
        // Explicit session invalidation on destruction. Weak handles do not
        // retain the ring. Existing response buffers remain caller-owned leases.
        let _ = self.shutdown();
    }
}
impl HistoryHandle {
    pub(crate) fn transport_snapshot(&self) -> Result<TransportSnapshot, Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        let store = shared.store.lock().map_err(|_| Error::Poisoned)?;
        let _pending = shared.pending.lock().map_err(|_| Error::Poisoned)?;
        let source = shared.controller.history_source_snapshot();
        let mut generations = [None; GENERATIONS];
        for (destination, value) in generations.iter_mut().zip(&store.generations) {
            *destination = Some(*value);
        }
        Ok(TransportSnapshot {
            status: source.status,
            revision: store.metrics.revision,
            committed_order: store.order,
            producer_order: source.order,
            expired_through: store.metrics.expired_through,
            fault: store.fault,
            bounds: store
                .ring
                .front()
                .zip(store.ring.back())
                .map(|(a, b)| (Identity::of(a), Identity::of(b))),
            generations,
        })
    }
    #[cfg(test)]
    pub(super) fn fail_query_after(&self, n: usize) {
        self.shared
            .upgrade()
            .unwrap()
            .query_fail_after
            .store(n, Ordering::Release);
    }
    pub fn forward(&self, request: RangeRequest) -> Result<QueryLease, Error> {
        self.range(request)
    }
    pub fn generation(&self, session: u64, generation: u64) -> Result<GenerationInfo, Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        let store = shared.store.lock().map_err(|_| Error::Poisoned)?;
        let _pending = shared.pending.lock().map_err(|_| Error::Poisoned)?;
        let source = shared.controller.history_source_snapshot();
        let value = store
            .generations
            .iter()
            .find(|g| g.session == session && g.generation == generation)
            .copied();
        let availability = if session != store.session {
            Availability::WrongSession
        } else if generation > 0 && generation <= store.metrics.expired_through {
            Availability::GenerationExpired
        } else if value.is_some() {
            Availability::Available
        } else if generation > 0 && generation <= source.status.generation {
            Availability::PendingIngestion
        } else {
            Availability::WrongGeneration
        };
        Ok(GenerationInfo {
            availability,
            generation: value,
            revision: store.metrics.revision,
            producer_as_of: source.status,
        })
    }
    pub fn bounds(&self) -> Result<Option<(Identity, Identity)>, Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        let store = shared.store.lock().map_err(|_| Error::Poisoned)?;
        Ok(store
            .ring
            .front()
            .zip(store.ring.back())
            .map(|(a, b)| (Identity::of(a), Identity::of(b))))
    }
    pub fn fault_context(&self) -> Result<FaultContext, Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        let store = shared.store.lock().map_err(|_| Error::Poisoned)?;
        let pending = shared.pending.lock().map_err(|_| Error::Poisoned)?;
        Ok(FaultContext {
            error: store.fault,
            pending_order: pending.as_ref().map(SourceEvent::order),
            pending_identity: pending
                .as_ref()
                .and_then(SourceEvent::observation)
                .map(Identity::of),
            proven_gap: store.gap.map(|(generation, first, last)| {
                (
                    Identity {
                        session: store.session,
                        generation,
                        sequence: first,
                    },
                    Identity {
                        session: store.session,
                        generation,
                        sequence: last,
                    },
                )
            }),
        })
    }
    pub fn range(&self, request: RangeRequest) -> Result<QueryLease, Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        query::range(&shared, request)
    }
    pub fn exact(&self, id: Identity) -> Result<QueryLease, Error> {
        self.range(RangeRequest {
            session: id.session,
            generation: id.generation,
            first: id.sequence,
            last: Some(id.sequence),
            limit: 1,
        })
    }
    pub fn metrics(&self) -> Result<Metrics, Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        let store = shared.store.lock().map_err(|_| Error::Poisoned)?;
        let pending = shared.pending.lock().map_err(|_| Error::Poisoned)?;
        let source = shared.controller.history_source_snapshot();
        let mut m = store.metrics;
        m.pending_records = usize::from(pending.is_some());
        m.pending_nested_bytes = pending
            .as_ref()
            .and_then(SourceEvent::observation)
            .map_or(Some(0), |o| o.checked_heap_bytes())
            .ok_or(Error::ResourceLimit)?;
        m.retained_bytes = m
            .retained_bytes
            .checked_add(m.pending_nested_bytes)
            .ok_or(Error::ResourceLimit)?;
        m.queued_records = source.queued_observations;
        m.queued_markers = source.queued_markers;
        m.produced = source.produced;
        m.producer_order = source.order;
        m.query_leases = *shared.pool.state.lock().map_err(|_| Error::Poisoned)?;
        m.query_reserved_bytes = m.query_leases * QUERY_BYTES;
        // Every accepted source observation has precisely one owner.
        let pending_observation =
            u64::from(pending.as_ref().is_some_and(|e| e.observation().is_some()));
        m.pending_observations = pending_observation as usize;
        if m.accepted
            .checked_add(pending_observation)
            .and_then(|v| v.checked_add(m.queued_records as u64))
            != Some(m.produced)
            || m.accepted != m.evicted + m.retained as u64
        {
            return Err(Error::Malformed);
        }
        Ok(m)
    }
    pub fn fault(&self) -> Result<Option<Error>, Error> {
        Ok(self
            .shared
            .upgrade()
            .ok_or(Error::SessionEnded)?
            .store
            .lock()
            .map_err(|_| Error::Poisoned)?
            .fault)
    }
    /// Deterministic watermark barrier, not a retry or scheduling sleep.
    pub fn wait_through(&self, order: u64, timeout: Duration) -> Result<(), Error> {
        let shared = self.shared.upgrade().ok_or(Error::SessionEnded)?;
        let deadline = Instant::now() + timeout;
        let mut store = shared.store.lock().map_err(|_| Error::Poisoned)?;
        loop {
            if store.order >= order {
                return Ok(());
            }
            if let Some(fault) = store.fault {
                return Err(fault);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::IncompleteDrain);
            }
            store = shared
                .changed
                .wait_timeout(store, remaining)
                .map_err(|_| Error::Poisoned)?
                .0;
        }
    }
}
fn start(shared: Arc<Shared>, source: HistorySource) -> Result<JoinHandle<Exit>, Error> {
    thread::Builder::new()
        .name("mipsion-history".into())
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| ingest(&shared, &source)));
            let fault = match result {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e),
                Err(_) => Some(Error::IngestPanicked),
            };
            if let Some(error) = fault {
                if let Ok(mut store) = shared.store.lock() {
                    let pending = shared.pending.lock().ok();
                    store.record_fault(error, pending.as_deref().and_then(Option::as_ref));
                }
                shared.changed.notify_all();
            }
            if fault == Some(Error::IngestPanicked) {
                drop(source);
                Exit {
                    source: None,
                    fault,
                }
            } else {
                Exit {
                    source: Some(source),
                    fault,
                }
            }
        })
        .map_err(|_| Error::Allocation)
}
fn ingest(shared: &Shared, source: &HistorySource) -> Result<(), Error> {
    loop {
        hook(shared, Phase::BeforeTransfer)?;
        match source
            .claim(&shared.pending, FUNCTIONAL_NESTED_MAX)
            .map_err(|e| match e {
                SourceError::Poisoned => Error::Poisoned,
                SourceError::TooLarge => Error::ResourceLimit,
                SourceError::Disabled => Error::Malformed,
            })? {
            Claim::Empty => {
                source.wait_ready();
                continue;
            }
            Claim::Closed(snapshot) => {
                return if snapshot.failed {
                    Err(Error::Worker(crate::simulation::Error::BackendFailure))
                } else {
                    Ok(())
                };
            }
            Claim::Pending => {}
        }
        hook(shared, Phase::AfterTransfer)?;
        hook(shared, Phase::BeforeCommit)?;
        {
            let mut store = shared.store.lock().map_err(|_| Error::Poisoned)?;
            let mut pending = shared.pending.lock().map_err(|_| Error::Poisoned)?;
            store.commit(&mut pending)?;
            shared.changed.notify_all();
        }
        hook(shared, Phase::AfterCommit)?;
        if shared
            .pending
            .lock()
            .map_err(|_| Error::Poisoned)?
            .is_some()
        {
            thread::yield_now();
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    BeforeTransfer,
    AfterTransfer,
    BeforeCommit,
    AfterCommit,
}
#[cfg(test)]
pub(super) struct Hook {
    pub phase: Phase,
    pub minimum_order: u64,
    pub panic: bool,
    pub entered: std::sync::mpsc::SyncSender<()>,
    pub release: std::sync::mpsc::Receiver<()>,
}
#[cfg(test)]
fn hook(shared: &Shared, phase: Phase) -> Result<(), Error> {
    let order = match phase {
        Phase::BeforeTransfer => shared.store.lock().unwrap().order.saturating_add(1),
        Phase::AfterCommit => shared.store.lock().unwrap().order,
        _ => shared
            .pending
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, SourceEvent::order),
    };
    let hook = {
        let mut h = shared.hook.lock().unwrap();
        if h.as_ref()
            .is_some_and(|h| h.phase == phase && order >= h.minimum_order)
        {
            h.take()
        } else {
            None
        }
    };
    if let Some(h) = hook {
        h.entered.send(()).unwrap();
        h.release.recv().unwrap();
        if h.panic {
            panic!("technical test: injected ownership boundary panic");
        }
        return Err(Error::Allocation);
    }
    Ok(())
}
#[cfg(not(test))]
fn hook(_shared: &Shared, _phase: Phase) -> Result<(), Error> {
    Ok(())
}
