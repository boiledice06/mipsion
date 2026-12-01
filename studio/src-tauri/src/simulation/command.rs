use super::{
    engine::{EngineConfig, Inspection, ProgramImage},
    error::Error,
    session::{Capabilities, Status},
};
use mipsion::cpu::Cpu;

pub struct LoadSpec {
    pub program: ProgramImage,
    pub initial_cpu: Cpu,
    pub memory_size: usize,
    pub engine: EngineConfig,
}
// Cpu's seed is fixed-size. Keeping it inline avoids a separate unbounded payload.
#[allow(clippy::large_enum_variant)]
pub enum Command {
    Load {
        expected_generation: u64,
        spec: LoadSpec,
    },
    Run {
        expected_generation: u64,
        max_boundaries: u64,
    },
    InstructionStep {
        expected_generation: u64,
        cycle_budget: u64,
    },
    CycleStep {
        expected_generation: u64,
    },
    Reset {
        expected_generation: u64,
    },
    SetBreakpoints {
        expected_generation: u64,
        addresses: Vec<u32>,
    },
    Inspect {
        expected_generation: u64,
        address: u32,
        length: usize,
    },
    SourceMapping {
        expected_generation: u64,
        loaded_revision: u64,
        address: u32,
        word: u32,
    },
    Capabilities,
    #[cfg(test)]
    TestGate {
        entered: std::sync::mpsc::SyncSender<()>,
        release: std::sync::mpsc::Receiver<()>,
        panic: bool,
    },
    #[cfg(test)]
    TestCounters {
        generation: u64,
        boundaries: u64,
        observations: u64,
    },
}
impl Command {
    pub(super) fn generation(&self) -> Option<u64> {
        match self {
            Self::Load {
                expected_generation,
                ..
            }
            | Self::Run {
                expected_generation,
                ..
            }
            | Self::InstructionStep {
                expected_generation,
                ..
            }
            | Self::CycleStep {
                expected_generation,
            }
            | Self::Reset {
                expected_generation,
            }
            | Self::SetBreakpoints {
                expected_generation,
                ..
            }
            | Self::SourceMapping {
                expected_generation,
                ..
            }
            | Self::Inspect {
                expected_generation,
                ..
            } => Some(*expected_generation),
            Self::Capabilities => None,
            #[cfg(test)]
            Self::TestGate { .. } => None,
            #[cfg(test)]
            Self::TestCounters { .. } => None,
        }
    }
    pub(super) fn mutating(&self) -> bool {
        !matches!(
            self,
            Self::Inspect { .. } | Self::SourceMapping { .. } | Self::Capabilities
        )
    }
    pub(super) fn validate_payload(&self) -> Result<(), Error> {
        match self {
            Self::Run { max_boundaries, .. }
                if !(1..=super::Limits::RUN_MAX).contains(max_boundaries) =>
            {
                Err(Error::ResourceLimit)
            }
            Self::InstructionStep { cycle_budget, .. }
                if !(1..=super::Limits::STEP_MAX).contains(cycle_budget) =>
            {
                Err(Error::ResourceLimit)
            }
            Self::SetBreakpoints { addresses, .. }
                if addresses.len() > super::Limits::BREAKPOINTS
                    || addresses
                        .capacity()
                        .checked_mul(4)
                        .ok_or(Error::ResourceLimit)?
                        > super::Limits::PAYLOAD
                    || addresses.iter().any(|pc| pc & 3 != 0) =>
            {
                Err(Error::InvalidConfiguration)
            }
            Self::Inspect { length, .. } if *length > super::Limits::PAYLOAD => {
                Err(Error::ResourceLimit)
            }
            Self::Load { spec, .. } => spec.validate(),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyKind {
    Loaded,
    Reset,
    Started,
    Stepped,
    Breakpoints,
    Inspected,
    Capabilities,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub kind: ReplyKind,
    pub status: Status,
    pub capabilities: Option<Capabilities>,
    pub inspection: Option<Inspection>,
    pub mapping: Option<super::engine::SourceMapping>,
}
impl Reply {
    pub(super) fn status(kind: ReplyKind, status: Status) -> Self {
        Self {
            kind,
            status,
            capabilities: status.engine.map(Capabilities::for_engine),
            inspection: None,
            mapping: None,
        }
    }
}
pub type Outcome = Result<Reply, Error>;
