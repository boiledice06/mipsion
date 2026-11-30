//! Crate-private, single-consumer History source. No IPC or Core dependency changes.
use super::{Controller, Error, Ingress, Observation, ObservationReader, Status, lock};
use crate::simulation::EngineKind;
use std::{collections::VecDeque, sync::Mutex};

pub(crate) const MARKERS: usize = 128;
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GenerationMarker {
    pub session: u64,
    pub generation: u64,
    pub order: u64,
    pub previous_final_sequence: u64,
    pub loaded_revision: u64,
    engine: u8,
    padding: [u8; 7],
}
const _: () = assert!(std::mem::size_of::<GenerationMarker>() == 48);
impl GenerationMarker {
    pub(crate) fn new(
        status: Status,
        generation: u64,
        revision: u64,
        order: u64,
        engine: EngineKind,
    ) -> Self {
        Self {
            session: status.session,
            generation,
            order,
            previous_final_sequence: status.observations,
            loaded_revision: revision,
            engine: u8::from(engine == EngineKind::Pipeline),
            padding: [0; 7],
        }
    }
    pub fn engine(self) -> EngineKind {
        if self.engine == 0 {
            EngineKind::Functional
        } else {
            EngineKind::Pipeline
        }
    }
}
pub(super) struct OrderedObservation {
    pub order: u64,
    pub value: Observation,
}
pub(super) struct SourceJournal {
    pub markers: VecDeque<GenerationMarker>,
    pub order: u64,
    pub observations_produced: u64,
}
impl SourceJournal {
    pub fn ready(&self) -> Result<(), Error> {
        if self.markers.len() == MARKERS {
            return Err(Error::LifecycleBackpressure);
        }
        self.order.checked_add(1).ok_or(Error::CounterExhausted)?;
        Ok(())
    }
}
#[allow(clippy::large_enum_variant)]
pub(crate) enum SourceEvent {
    Marker(GenerationMarker),
    Observation { order: u64, value: Observation },
}
impl SourceEvent {
    pub fn order(&self) -> u64 {
        match self {
            Self::Marker(m) => m.order,
            Self::Observation { order, .. } => *order,
        }
    }
    pub fn observation(&self) -> Option<&Observation> {
        match self {
            Self::Observation { value, .. } => Some(value),
            _ => None,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceSnapshot {
    pub status: Status,
    pub queued_observations: usize,
    pub queued_markers: usize,
    pub produced: u64,
    pub order: u64,
    pub closed: bool,
    pub failed: bool,
}
pub(crate) fn snapshot(g: &Ingress) -> SourceSnapshot {
    SourceSnapshot {
        status: g.status,
        queued_observations: g.observations.len(),
        queued_markers: g.source.as_ref().map_or(0, |s| s.markers.len()),
        produced: g.source.as_ref().map_or(0, |s| s.observations_produced),
        order: g.source.as_ref().map_or(0, |s| s.order),
        closed: g.closed,
        failed: g.failed,
    }
}
pub(crate) enum Claim {
    Pending,
    Empty,
    Closed(SourceSnapshot),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceError {
    Poisoned,
    TooLarge,
    Disabled,
}
pub(crate) struct HistorySource {
    reader: ObservationReader,
}
impl Controller {
    pub(crate) fn enable_history(&self, reader: ObservationReader) -> Result<HistorySource, Error> {
        let mut markers = VecDeque::new();
        markers
            .try_reserve_exact(MARKERS)
            .map_err(|_| Error::Allocation)?;
        let mut g = lock(&self.shared.ingress);
        if g.status.generation != 0
            || g.status.state != crate::simulation::State::Empty
            || g.source.is_some()
        {
            return Err(Error::InvalidConfiguration);
        }
        g.metrics.source_marker_slots_bytes =
            markers.capacity() * std::mem::size_of::<GenerationMarker>();
        g.metrics.source_fixed_bytes = std::mem::size_of::<SourceJournal>();
        g.source = Some(SourceJournal {
            markers,
            order: 0,
            observations_produced: 0,
        });
        Ok(HistorySource { reader })
    }
    pub(crate) fn reattach_history(&self) -> Result<HistorySource, Error> {
        let mut g = lock(&self.shared.ingress);
        if g.consumer || g.source.is_none() {
            return Err(Error::Busy);
        }
        g.consumer = true;
        self.shared.changed.notify_all();
        Ok(HistorySource {
            reader: ObservationReader {
                shared: self.shared.clone(),
            },
        })
    }
    // Lock hierarchy: History store -> TransferSlot -> worker ingress.
    // This method performs only a fixed-size snapshot while ingress is held.
    pub(crate) fn history_source_snapshot(&self) -> SourceSnapshot {
        snapshot(&lock(&self.shared.ingress))
    }
    #[cfg(test)]
    pub(crate) fn test_oversize_source_record(&self) {
        let mut g = lock(&self.shared.ingress);
        let r = &mut g.observations.front_mut().unwrap().value;
        let old = r.checked_heap_bytes().unwrap();
        if let super::super::ObservationBody::Functional(t) = &mut r.body {
            t.register_changes.try_reserve_exact(64).unwrap();
        }
        let new = r.checked_heap_bytes().unwrap();
        g.observation_heap += new - old;
    }
    #[cfg(test)]
    pub(crate) fn test_source_sequence_gap(&self) {
        lock(&self.shared.ingress)
            .observations
            .front_mut()
            .unwrap()
            .value
            .sequence = 2;
    }
}
impl HistorySource {
    pub fn claim(
        &self,
        pending: &Mutex<Option<SourceEvent>>,
        nested_limit: usize,
    ) -> Result<Claim, SourceError> {
        let mut slot = pending.lock().map_err(|_| SourceError::Poisoned)?;
        if slot.is_some() {
            return Ok(Claim::Pending);
        }
        let mut g = lock(&self.reader.shared.ingress);
        let marker = g
            .source
            .as_ref()
            .ok_or(SourceError::Disabled)?
            .markers
            .front()
            .copied();
        let record = g.observations.front();
        let take_marker = marker.is_some_and(|m| record.is_none_or(|r| m.order < r.order));
        if take_marker {
            *slot = Some(SourceEvent::Marker(
                g.source.as_mut().unwrap().markers.pop_front().unwrap(),
            ));
        } else if let Some(record) = record {
            let bytes = record
                .value
                .checked_heap_bytes()
                .ok_or(SourceError::TooLarge)?;
            if bytes > nested_limit {
                return Err(SourceError::TooLarge);
            }
            // No callbacks, allocation, or fallible work between removing the
            // source value and publishing its ownership in the shared slot.
            let record = g.observations.pop_front().unwrap();
            g.observation_heap -= bytes;
            *slot = Some(SourceEvent::Observation {
                order: record.order,
                value: record.value,
            });
        } else if g.closed {
            return Ok(Claim::Closed(snapshot(&g)));
        } else {
            return Ok(Claim::Empty);
        }
        self.reader.shared.changed.notify_all();
        Ok(Claim::Pending)
    }
    pub fn wait_ready(&self) {
        let mut g = lock(&self.reader.shared.ingress);
        while g.observations.is_empty()
            && g.source.as_ref().is_none_or(|s| s.markers.is_empty())
            && !g.closed
        {
            g = self
                .reader
                .shared
                .changed
                .wait(g)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}
