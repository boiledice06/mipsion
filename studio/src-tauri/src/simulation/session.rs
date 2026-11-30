use super::engine::EngineKind;

pub struct Limits;
impl Limits {
    pub const COMMANDS: usize = 32;
    pub const REPLIES: usize = 64;
    pub const OBSERVATIONS: usize = 64;
    pub const OBSERVATION_BYTES: usize = 1024 * 1024;
    pub const PAYLOAD: usize = 4096;
    pub const IMAGE: usize = 16 * 1024 * 1024;
    pub const MEMORY: usize = 64 * 1024 * 1024;
    pub const CACHE: u32 = 64 * 1024;
    pub const BREAKPOINTS: usize = 256;
    pub const QUANTUM: usize = 64;
    pub const STEP_DEFAULT: u64 = 100_000;
    pub const STEP_MAX: u64 = 1_000_000;
    pub const RUN_MAX: u64 = 100_000_000;
    pub const GENERATION_BOUNDARIES: u64 = 1_000_000_000_000;
    pub const WORKER_STACK: usize = 2 * 1024 * 1024;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Empty,
    Ready,
    Running,
    Paused,
    Halted,
    Unsupported,
    Faulted,
    ShuttingDown,
    Closed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Idle,
    Executing,
    WaitingForObservation,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    UserPause,
    StepComplete,
    ExecutionLimit,
    Breakpoint {
        pc: u32,
        dynamic_sequence: Option<u64>,
    },
    GuestException {
        code: u32,
        epc: u32,
        in_delay_slot: bool,
    },
    GuestHalt,
    UnsupportedInstruction {
        pc: u32,
        word: u32,
    },
    Cancellation,
    ObservationConsumerDisconnected,
    BackendError,
    CounterExhausted,
    Shutdown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub instruction_step: bool,
    pub cycle_step: bool,
    pub pipeline_observations: bool,
    pub retirement_count: bool,
    pub address_breakpoints: bool,
}
impl Capabilities {
    pub fn for_engine(kind: EngineKind) -> Self {
        let pipeline = kind == EngineKind::Pipeline;
        Self {
            instruction_step: true,
            cycle_step: pipeline,
            pipeline_observations: pipeline,
            retirement_count: pipeline,
            address_breakpoints: true,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub session: u64,
    pub generation: u64,
    pub loaded_revision: u64,
    pub state: State,
    pub flow: Flow,
    pub stop: Option<StopReason>,
    pub engine: Option<EngineKind>,
    pub boundaries: u64,
    pub observations: u64,
    pub cycles: Option<u64>,
    pub retired: Option<u64>,
}
impl Status {
    pub(super) fn empty(session: u64) -> Self {
        Self {
            session,
            generation: 0,
            loaded_revision: 0,
            state: State::Empty,
            flow: Flow::Idle,
            stop: None,
            engine: None,
            boundaries: 0,
            observations: 0,
            cycles: None,
            retired: None,
        }
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub command_high_water: usize,
    pub reply_high_water: usize,
    pub observation_high_water: usize,
    pub observation_heap_high_water: usize,
    pub command_slots_bytes: usize,
    pub reply_slots_upper_bound_bytes: usize,
    pub ordinary_nested_payload_upper_bound_bytes: usize,
    pub priority_slots_upper_bound_bytes: usize,
    pub observation_slots_bytes: usize,
    pub source_marker_slots_bytes: usize,
    pub source_order_tag_bytes: usize,
    pub source_fixed_bytes: usize,
    pub retained_image_bytes: usize,
    /// Conservative allowance: SourceMap's private capacity is bounded by Core.
    pub retained_source_map_allowance: usize,
    pub modeled_memory_bytes: usize,
    pub cache_logical_bytes: usize,
    pub cache_max_resident_lines: usize,
    pub cache_max_resident_sets: usize,
    /// Conservative Rust 1.91 x64 structural allowance, not measured heap/RSS.
    pub cache_heap_allowance_bytes: usize,
    pub fixed_structures_allowance_bytes: usize,
    pub requested_stack_bytes: usize,
    pub transaction_model_peak_bytes: usize,
    /// Buffer model only; excludes Core cache node/allocator bookkeeping and process RSS.
    pub transaction_buffer_peak: usize,
    pub generation_changes: u64,
}
