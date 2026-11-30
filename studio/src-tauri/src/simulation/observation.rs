use mipsion::{pipeline::CycleObservation, trace::TraceEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
// Fixed 64-slot storage is byte-budgeted at startup. Inline Core values avoid
// one heap allocation per modeled cycle and preserve their owned representation.
#[allow(clippy::large_enum_variant)]
pub enum ObservationBody {
    Functional(TraceEvent),
    Pipeline(CycleObservation),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub session: u64,
    pub generation: u64,
    pub sequence: u64,
    pub body: ObservationBody,
}
impl Observation {
    pub(crate) fn checked_heap_bytes(&self) -> Option<usize> {
        match &self.body {
            ObservationBody::Functional(t) => t
                .register_changes
                .capacity()
                .checked_mul(std::mem::size_of::<mipsion::trace::RegisterChange>()),
            ObservationBody::Pipeline(_) => Some(0),
        }
    }
    pub(super) fn heap_bytes(&self) -> usize {
        match &self.body {
            ObservationBody::Functional(trace) => {
                trace.register_changes.capacity()
                    * std::mem::size_of::<mipsion::trace::RegisterChange>()
            }
            ObservationBody::Pipeline(_) => 0,
        }
    }
}
