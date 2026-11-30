use super::{ingest::Shared, *};
use crate::simulation::{Observation, ObservationBody, SourceSnapshot, Status};
use mipsion::{
    pipeline::{Cp0Snapshot, PipelineStatistics},
    trace::{RegisterChange, TraceEvent, TraceException},
};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    Evicted,
    NotRecorded,
    NotYetProduced,
    PendingIngestion,
    WrongSession,
    WrongGeneration,
    GenerationExpired,
    UnsupportedByEngine,
    HistoricalFieldUnavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Pc,
    NextPc,
    RegisterChanges,
    Gpr,
    Memory,
    FullCp0,
    Cp0Subset,
    Cp1,
    PipelineStages,
    Statistics,
    CacheContents,
    Exception,
    CommittedWrite,
}
#[derive(Debug, PartialEq, Eq)]
pub enum FieldValue<'a> {
    Address(u32),
    Changes(&'a [RegisterChange]),
    Cp0(Cp0Snapshot),
    Statistics(PipelineStatistics),
    Pipeline(&'a mipsion::pipeline::CycleObservation),
    Exception(Option<TraceException>),
    CommittedWrite(Option<mipsion::pipeline::CommittedWrite>),
}
#[derive(Debug, Clone, Copy)]
pub struct RangeRequest {
    pub session: u64,
    pub generation: u64,
    pub first: u64,
    pub last: Option<u64>,
    pub limit: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub first: u64,
    pub last: u64,
    pub availability: Availability,
}
pub(super) struct Pool {
    pub state: Mutex<usize>,
}
struct Permit {
    pool: Arc<Pool>,
    _guard: Arc<super::ingest::SessionGuard>,
    active: bool,
}
impl Permit {
    fn acquire(shared: &Shared) -> Result<Self, Error> {
        let mut n = shared.pool.state.lock().map_err(|_| Error::Poisoned)?;
        if *n == QUERY_LEASES {
            return Err(Error::Busy);
        }
        *n += 1;
        Ok(Self {
            pool: shared.pool.clone(),
            _guard: shared.guard.clone(),
            active: true,
        })
    }
    fn release(&mut self) {
        if self.active {
            let mut n = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
            *n -= 1;
            self.active = false;
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.release();
    }
}
/// Owned response; deliberately neither Clone nor detachable. Borrowed records
/// may be explicitly cloned by callers into their own, uncontrolled allocations.
pub struct QueryLease {
    records: Vec<Observation>,
    permit: Permit,
    pub revision: u64,
    pub producer_as_of: Status,
    pub generation: Option<Generation>,
    pub next_cursor: Option<u64>,
    pub gaps: [Option<Gap>; 8],
    pub allocated_bytes: usize,
    pub bounds: Option<(Identity, Identity)>,
}
impl Drop for QueryLease {
    fn drop(&mut self) {
        // Destroy every nested payload and the outer allocation before credit.
        drop(std::mem::take(&mut self.records));
        self.permit.release();
    }
}
impl QueryLease {
    pub fn records(&self) -> &[Observation] {
        &self.records
    }
    pub fn availability(&self, sequence: u64) -> Availability {
        if self
            .records
            .binary_search_by_key(&sequence, |r| r.sequence)
            .is_ok()
        {
            return Availability::Available;
        }
        self.gaps
            .iter()
            .flatten()
            .find(|g| (g.first..=g.last).contains(&sequence))
            .map_or(Availability::HistoricalFieldUnavailable, |g| g.availability)
    }
    pub fn field(&self, sequence: u64, field: Field) -> Result<FieldValue<'_>, Availability> {
        let r = self
            .records
            .binary_search_by_key(&sequence, |r| r.sequence)
            .ok()
            .map(|i| &self.records[i])
            .ok_or_else(|| self.availability(sequence))?;
        match (&r.body, field) {
            (ObservationBody::Functional(t), Field::Pc) => Ok(FieldValue::Address(t.pc)),
            (ObservationBody::Functional(t), Field::NextPc) => Ok(FieldValue::Address(t.next_pc)),
            (ObservationBody::Functional(t), Field::RegisterChanges) => {
                Ok(FieldValue::Changes(&t.register_changes))
            }
            (ObservationBody::Functional(t), Field::Exception) => {
                Ok(FieldValue::Exception(t.exception))
            }
            (ObservationBody::Pipeline(p), Field::Pc) => {
                Ok(FieldValue::Address(p.snapshot.architectural_pc))
            }
            (ObservationBody::Pipeline(p), Field::NextPc) => {
                Ok(FieldValue::Address(p.snapshot.architectural_next_pc))
            }
            (ObservationBody::Pipeline(p), Field::PipelineStages) => Ok(FieldValue::Pipeline(p)),
            (ObservationBody::Pipeline(p), Field::Cp0Subset) => Ok(FieldValue::Cp0(p.snapshot.cp0)),
            (ObservationBody::Pipeline(p), Field::Statistics) => {
                Ok(FieldValue::Statistics(p.snapshot.statistics))
            }
            (ObservationBody::Pipeline(p), Field::CommittedWrite) => {
                Ok(FieldValue::CommittedWrite(p.committed_write))
            }
            (ObservationBody::Pipeline(p), Field::Exception) => {
                Ok(FieldValue::Exception(match p.event.writeback {
                    Some(mipsion::pipeline::Writeback::Exception {
                        exception,
                        epc,
                        in_delay_slot,
                        ..
                    }) => Some(TraceException {
                        code: exception.code(),
                        epc,
                        in_delay_slot,
                    }),
                    _ => None,
                }))
            }
            (
                ObservationBody::Functional(_),
                Field::PipelineStages
                | Field::Statistics
                | Field::CommittedWrite
                | Field::CacheContents,
            ) => Err(Availability::UnsupportedByEngine),
            _ => Err(Availability::HistoricalFieldUnavailable),
        }
    }
}
fn clone_record(r: &Observation) -> Result<Observation, Error> {
    let body = match &r.body {
        ObservationBody::Pipeline(p) => ObservationBody::Pipeline(*p),
        ObservationBody::Functional(t) => {
            let mut changes = Vec::new();
            changes
                .try_reserve_exact(t.register_changes.len())
                .map_err(|_| Error::Allocation)?;
            if changes
                .capacity()
                .checked_mul(std::mem::size_of::<RegisterChange>())
                .ok_or(Error::ResourceLimit)?
                > FUNCTIONAL_NESTED_MAX
            {
                return Err(Error::ResourceLimit);
            }
            changes.extend_from_slice(&t.register_changes);
            ObservationBody::Functional(TraceEvent {
                step: t.step,
                pc: t.pc,
                next_pc: t.next_pc,
                instruction: t.instruction,
                mnemonic: t.mnemonic,
                register_changes: changes,
                hi_change: t.hi_change,
                lo_change: t.lo_change,
                exception: t.exception,
            })
        }
    };
    Ok(Observation {
        session: r.session,
        generation: r.generation,
        sequence: r.sequence,
        body,
    })
}
fn classify(
    store: &store::Store,
    source: SourceSnapshot,
    generation_info: Option<Generation>,
    req: RangeRequest,
    seq: u64,
) -> Availability {
    if req.session != store.session {
        return Availability::WrongSession;
    }
    if store.gap.is_some_and(|(generation, first, last)| {
        generation == req.generation && (first..=last).contains(&seq)
    }) {
        return Availability::NotRecorded;
    }
    if req.generation > 0 && req.generation <= store.metrics.expired_through {
        return Availability::GenerationExpired;
    }
    let Some(g) = generation_info else {
        return if req.generation > 0 && req.generation <= source.status.generation {
            Availability::PendingIngestion
        } else {
            Availability::WrongGeneration
        };
    };
    if seq <= g.evicted_through {
        return Availability::Evicted;
    }
    if seq <= g.committed {
        return if store
            .find(Identity {
                session: req.session,
                generation: req.generation,
                sequence: seq,
            })
            .is_ok()
        {
            Availability::Available
        } else {
            Availability::NotRecorded
        };
    }
    if let Some(last) = g.final_sequence {
        return if seq > last {
            Availability::NotRecorded
        } else {
            Availability::PendingIngestion
        };
    }
    if source.status.generation == g.generation {
        if seq <= source.status.observations {
            Availability::PendingIngestion
        } else if source.closed {
            Availability::NotRecorded
        } else {
            Availability::NotYetProduced
        }
    } else {
        Availability::PendingIngestion
    }
}
pub(super) fn range(shared: &Shared, req: RangeRequest) -> Result<QueryLease, Error> {
    if req.generation == 0
        || req.first == 0
        || req.limit == 0
        || req.limit > QUERY_RECORDS
        || req.last.is_some_and(|last| last < req.first)
    {
        return Err(Error::Configuration);
    }
    let permit = Permit::acquire(shared)?;
    let store = shared.store.lock().map_err(|_| Error::Poisoned)?;
    // A coherent producer watermark. No cloning while pending/ingress is held.
    let source = {
        let _pending = shared.pending.lock().map_err(|_| Error::Poisoned)?;
        shared.controller.history_source_snapshot()
    };
    let generation_info = store
        .generations
        .iter()
        .find(|g| g.session == req.session && g.generation == req.generation)
        .copied();
    let last = req
        .last
        .unwrap_or_else(|| {
            generation_info.map_or(req.first, |g| {
                g.final_sequence.unwrap_or_else(|| {
                    if source.status.generation == g.generation {
                        source.status.observations.max(req.first)
                    } else {
                        g.committed.max(req.first)
                    }
                })
            })
        })
        .max(req.first);
    let mut records = Vec::new();
    let worst = req
        .limit
        .checked_mul(std::mem::size_of::<Observation>() + FUNCTIONAL_NESTED_MAX)
        .and_then(|n| n.checked_add(std::mem::size_of::<QueryLease>()))
        .ok_or(Error::ResourceLimit)?;
    if worst > QUERY_BYTES {
        return Err(Error::ResourceLimit);
    }
    records
        .try_reserve_exact(req.limit)
        .map_err(|_| Error::Allocation)?;
    let start = store
        .find(Identity {
            session: req.session,
            generation: req.generation,
            sequence: req.first,
        })
        .unwrap_or_else(|i| i);
    let mut cursor = None;
    for r in store.ring.range(start..) {
        if r.session != req.session || r.generation != req.generation || r.sequence > last {
            break;
        }
        if records.len() == req.limit {
            cursor = Some(r.sequence);
            break;
        }
        #[cfg(test)]
        if shared
            .query_fail_after
            .load(std::sync::atomic::Ordering::Acquire)
            == records.len()
        {
            shared
                .query_fail_after
                .store(usize::MAX, std::sync::atomic::Ordering::Release);
            return Err(Error::Allocation);
        }
        records.push(clone_record(r)?);
    }
    let effective_last = cursor.map_or(last, |_| records.last().unwrap().sequence);
    let mut points = [u128::MAX; 10];
    points[0] = u128::from(req.first);
    points[1] = u128::from(effective_last) + 1;
    if let Some((generation, first, last)) = store.gap
        && generation == req.generation
    {
        points[5] = u128::from(first);
        points[6] = u128::from(last) + 1;
    }
    if let Some(g) = generation_info {
        points[2] = u128::from(g.evicted_through) + 1;
        points[3] = u128::from(g.committed) + 1;
        points[4] = u128::from(g.final_sequence.unwrap_or(source.status.observations)) + 1;
    }
    points.sort_unstable();
    let mut gaps = [None; 8];
    let mut n = 0;
    for pair in points.windows(2) {
        let a = pair[0].max(u128::from(req.first));
        let b = pair[1].min(u128::from(effective_last) + 1);
        if a >= b {
            continue;
        }
        let availability = classify(&store, source, generation_info, req, a as u64);
        if availability != Availability::Available {
            gaps[n] = Some(Gap {
                first: a as u64,
                last: (b - 1) as u64,
                availability,
            });
            n += 1;
        }
    }
    let allocated_bytes = records
        .capacity()
        .checked_mul(std::mem::size_of::<Observation>())
        .and_then(|b| b.checked_add(std::mem::size_of::<QueryLease>()))
        .ok_or(Error::ResourceLimit)?;
    let allocated_bytes = records
        .iter()
        .try_fold(allocated_bytes, |b, r| {
            b.checked_add(r.checked_heap_bytes()?)
        })
        .ok_or(Error::ResourceLimit)?;
    if allocated_bytes > QUERY_BYTES {
        return Err(Error::ResourceLimit);
    }
    let bounds = store
        .ring
        .front()
        .zip(store.ring.back())
        .map(|(a, b)| (Identity::of(a), Identity::of(b)));
    Ok(QueryLease {
        records,
        permit,
        revision: store.metrics.revision,
        producer_as_of: source.status,
        generation: generation_info,
        next_cursor: cursor,
        gaps,
        allocated_bytes,
        bounds,
    })
}
