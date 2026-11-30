use super::*;
use crate::simulation::{EngineKind, GenerationMarker, Observation, ObservationBody, SourceEvent};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
    pub session: u64,
    pub generation: u64,
    pub sequence: u64,
}
impl Identity {
    pub fn of(value: &Observation) -> Self {
        Self {
            session: value.session,
            generation: value.generation,
            sequence: value.sequence,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub bytes: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self { bytes: MAX_BYTES }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation {
    pub session: u64,
    pub generation: u64,
    pub loaded_revision: u64,
    pub engine: EngineKind,
    pub committed: u64,
    pub final_sequence: Option<u64>,
    pub evicted_through: u64,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub accepted: u64,
    pub evicted: u64,
    pub retained: usize,
    pub revision: u64,
    pub expired_through: u64,
    pub ring_capacity: usize,
    pub ring_bytes: usize,
    pub nested_bytes: usize,
    pub nested_high_water: usize,
    pub generation_capacity: usize,
    pub generation_bytes: usize,
    pub fixed_measured: usize,
    pub fixed_reserved: usize,
    pub retained_bytes: usize,
    pub worst_case_bytes: usize,
    pub budget: usize,
    pub pending_nested_bytes: usize,
    pub pending_records: usize,
    pub pending_observations: usize,
    pub queued_records: usize,
    pub queued_markers: usize,
    pub produced: u64,
    pub producer_order: u64,
    pub query_leases: usize,
    pub query_reserved_bytes: usize,
}
pub(super) struct Store {
    pub ring: VecDeque<Observation>,
    pub generations: VecDeque<Generation>,
    pub metrics: Metrics,
    pub session: u64,
    pub order: u64,
    pub fault: Option<Error>,
    pub gap: Option<(u64, u64, u64)>,
}
impl Store {
    pub fn new(config: Config, session: u64, fixed_measured: usize) -> Result<Self, Error> {
        let stride = std::mem::size_of::<Observation>()
            .checked_add(FUNCTIONAL_NESTED_MAX)
            .ok_or(Error::ResourceLimit)?;
        if fixed_measured > FIXED_RESERVE
            || !(FIXED_RESERVE + stride..=MAX_BYTES).contains(&config.bytes)
        {
            return Err(Error::Configuration);
        }
        let mut generations = VecDeque::new();
        generations
            .try_reserve_exact(GENERATIONS)
            .map_err(|_| Error::Allocation)?;
        let generation_bytes = generations
            .capacity()
            .checked_mul(std::mem::size_of::<Generation>())
            .ok_or(Error::ResourceLimit)?;
        // Generation storage is inside the fixed reserve, not an uncounted side index.
        let fixed_measured = fixed_measured
            .checked_add(generation_bytes)
            .ok_or(Error::ResourceLimit)?;
        if fixed_measured
            .checked_add(FUNCTIONAL_NESTED_MAX)
            .ok_or(Error::ResourceLimit)?
            > FIXED_RESERVE
        {
            return Err(Error::ResourceLimit);
        }
        let slots = (config.bytes - FIXED_RESERVE) / stride;
        let mut ring = VecDeque::new();
        ring.try_reserve_exact(slots)
            .map_err(|_| Error::Allocation)?;
        let worst_case_bytes = ring
            .capacity()
            .checked_mul(stride)
            .and_then(|n| n.checked_add(FIXED_RESERVE))
            .ok_or(Error::ResourceLimit)?;
        if worst_case_bytes > config.bytes {
            return Err(Error::ResourceLimit);
        }
        let ring_bytes = ring.capacity() * std::mem::size_of::<Observation>();
        let ring_capacity = ring.capacity();
        let generation_capacity = generations.capacity();
        Ok(Self {
            ring,
            generations,
            session,
            order: 0,
            fault: None,
            gap: None,
            metrics: Metrics {
                ring_capacity,
                ring_bytes,
                generation_capacity,
                generation_bytes,
                fixed_measured,
                fixed_reserved: FIXED_RESERVE,
                retained_bytes: fixed_measured + ring_bytes,
                worst_case_bytes,
                budget: config.bytes,
                ..Metrics::default()
            },
        })
    }
    fn evict(&mut self) -> Result<(), Error> {
        let record = self.ring.front().ok_or(Error::Malformed)?;
        let bytes = record.checked_heap_bytes().ok_or(Error::ResourceLimit)?;
        let generation_info = self
            .generations
            .iter_mut()
            .find(|g| g.generation == record.generation)
            .ok_or(Error::Malformed)?;
        let evicted = self
            .metrics
            .evicted
            .checked_add(1)
            .ok_or(Error::CounterExhausted)?;
        generation_info.evicted_through = record.sequence;
        self.metrics.nested_bytes -= bytes;
        self.ring.pop_front();
        self.metrics.evicted = evicted;
        Ok(())
    }
    pub fn validate(&self, event: &SourceEvent) -> Result<(), Error> {
        if event.order() != self.order.checked_add(1).ok_or(Error::CounterExhausted)? {
            return Err(Error::Ordering);
        }
        self.metrics
            .revision
            .checked_add(1)
            .ok_or(Error::CounterExhausted)?;
        match event {
            SourceEvent::Marker(m) => self.validate_marker(*m),
            SourceEvent::Observation { value, .. } => {
                let g = self.generations.back().ok_or(Error::Ordering)?;
                if value.session != self.session
                    || value.generation != g.generation
                    || value.sequence
                        != g.committed.checked_add(1).ok_or(Error::CounterExhausted)?
                {
                    return Err(Error::Ordering);
                }
                if !matches!(
                    (&value.body, g.engine),
                    (ObservationBody::Functional(_), EngineKind::Functional)
                        | (ObservationBody::Pipeline(_), EngineKind::Pipeline)
                ) {
                    return Err(Error::Malformed);
                }
                if value.checked_heap_bytes().ok_or(Error::ResourceLimit)? > FUNCTIONAL_NESTED_MAX {
                    return Err(Error::ResourceLimit);
                }
                self.metrics
                    .accepted
                    .checked_add(1)
                    .ok_or(Error::CounterExhausted)?;
                Ok(())
            }
        }
    }
    pub fn record_fault(&mut self, error: Error, pending: Option<&SourceEvent>) {
        self.fault = Some(error);
        if error != Error::Ordering {
            return;
        }
        if let Some(SourceEvent::Observation { order, value }) = pending
            && Some(*order) == self.order.checked_add(1)
            && value.session == self.session
            && let Some(g) = self.generations.back()
            && g.generation == value.generation
            && let Some(expected) = g.committed.checked_add(1)
            && value.sequence > expected
        {
            if let Some(revision) = self.metrics.revision.checked_add(1) {
                self.gap = Some((g.generation, expected, value.sequence - 1));
                self.metrics.revision = revision;
            } else {
                self.fault = Some(Error::CounterExhausted);
            }
        }
    }
    fn validate_marker(&self, m: GenerationMarker) -> Result<(), Error> {
        let previous = self.generations.back();
        if m.session != self.session
            || m.generation
                != previous
                    .map_or(Some(1), |g| g.generation.checked_add(1))
                    .ok_or(Error::CounterExhausted)?
            || m.previous_final_sequence != previous.map_or(0, |g| g.committed)
        {
            return Err(Error::Ordering);
        }
        Ok(())
    }
    // All recoverable validation precedes pending.take(). Capacity is reserved
    // once; moving the owned event into its destination cannot allocate.
    pub fn commit(&mut self, pending: &mut Option<SourceEvent>) -> Result<(), Error> {
        let event = pending.as_ref().ok_or(Error::Malformed)?;
        self.validate(event)?;
        if matches!(event, SourceEvent::Marker(_)) && self.generations.len() == GENERATIONS {
            let oldest = self.generations.front().unwrap().generation;
            // Bound each lock hold; pending remains owned across these quanta.
            for _ in 0..QUERY_RECORDS {
                if self.ring.front().is_none_or(|r| r.generation != oldest) {
                    break;
                }
                self.evict()?;
            }
            if self.ring.front().is_some_and(|r| r.generation == oldest) {
                self.metrics.revision += 1;
                self.refresh();
                return Ok(());
            }
            self.metrics.expired_through = oldest;
            self.generations.pop_front();
        }
        if matches!(event, SourceEvent::Observation { .. })
            && self.ring.len() == self.ring.capacity()
        {
            self.evict()?;
        }
        let event = pending.take().unwrap();
        self.order = event.order();
        match event {
            SourceEvent::Marker(m) => {
                if let Some(g) = self.generations.back_mut() {
                    g.final_sequence = Some(m.previous_final_sequence);
                }
                self.generations.push_back(Generation {
                    session: m.session,
                    generation: m.generation,
                    loaded_revision: m.loaded_revision,
                    engine: m.engine(),
                    committed: 0,
                    final_sequence: None,
                    evicted_through: 0,
                });
            }
            SourceEvent::Observation { value, .. } => {
                self.metrics.nested_bytes += value.checked_heap_bytes().unwrap();
                self.metrics.accepted += 1;
                self.generations.back_mut().unwrap().committed = value.sequence;
                self.ring.push_back(value);
            }
        }
        self.metrics.revision += 1;
        self.refresh();
        Ok(())
    }
    fn refresh(&mut self) {
        self.metrics.retained = self.ring.len();
        self.metrics.nested_high_water = self
            .metrics
            .nested_high_water
            .max(self.metrics.nested_bytes);
        self.metrics.retained_bytes =
            self.metrics.fixed_measured + self.metrics.ring_bytes + self.metrics.nested_bytes;
    }
    pub fn find(&self, id: Identity) -> Result<usize, usize> {
        self.ring.binary_search_by_key(&id, Identity::of)
    }
}
