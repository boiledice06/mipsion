//! A single mutable machine, bounded control, and owned Core observations.
mod actor;
mod command;
mod engine;
mod error;
mod observation;
mod session;

pub(crate) use actor::{
    Claim, GenerationMarker, HistorySource, SourceError, SourceEvent, SourceSnapshot,
};
pub use actor::{Controller, ObservationReader, Ticket, WorkerOwner};
pub use command::{Command, LoadSpec, Outcome, Reply, ReplyKind};
pub use engine::{Architecture, EngineConfig, EngineKind, Inspection, ProgramImage, RevisionTags};
pub use error::Error;
pub use observation::{Observation, ObservationBody};
pub use session::{Capabilities, Flow, Limits, Metrics, State, Status, StopReason};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod editor_tests;
