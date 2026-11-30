//! Bounded, observation-only historical inspection. Never reads a live machine.
mod ingest;
mod query;
mod store;
#[cfg(test)]
mod tests;
pub(crate) use ingest::TransportSnapshot;
pub use ingest::{
    FaultContext, GenerationInfo, HistoryHandle, HistorySessionOwner, ShutdownReport,
};
#[cfg(test)]
pub(crate) static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub use query::{Availability, Field, FieldValue, Gap, QueryLease, RangeRequest};
pub use store::{Config, Generation, Identity, Metrics};

pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const FIXED_RESERVE: usize = 32 * 1024;
pub const FUNCTIONAL_NESTED_MAX: usize = 512;
pub const GENERATIONS: usize = 128;
pub const QUERY_BYTES: usize = 128 * 1024;
pub const QUERY_LEASES: usize = 4;
pub const QUERY_RECORDS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Busy,
    Configuration,
    Allocation,
    ResourceLimit,
    Ordering,
    Malformed,
    Poisoned,
    CounterExhausted,
    SessionEnded,
    IngestPanicked,
    IncompleteDrain,
    Worker(crate::simulation::Error),
}
impl From<crate::simulation::Error> for Error {
    fn from(value: crate::simulation::Error) -> Self {
        Self::Worker(value)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
