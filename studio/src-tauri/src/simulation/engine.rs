use super::{Error, Limits, ObservationBody, StopReason, command::LoadSpec};
use mipsion::{
    assembler::{AssemblyWithMetadata, MAX_SOURCE_MAP_BYTES, SourceMap},
    cpu::Cpu,
    loader::raw::load_raw,
    memory::Memory,
    pipeline::{Pipeline, PipelineOptions, PipelineSnapshot, PipelineStatistics, Writeback},
    trace::{CpuSnapshot, TraceEvent},
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    Functional,
    Pipeline,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineConfig {
    Functional,
    Pipeline(PipelineOptions),
}
impl EngineConfig {
    pub fn kind(self) -> EngineKind {
        match self {
            Self::Functional => EngineKind::Functional,
            Self::Pipeline(_) => EngineKind::Pipeline,
        }
    }
    pub(super) fn cache_allowance(self) -> usize {
        let Self::Pipeline(options) = self else {
            return 0;
        };
        let Some(caches) = options.caches else {
            return 0;
        };
        [caches.instruction, caches.data]
            .iter()
            .map(|c| {
                // Rust1.91 BTree nodes have 11 K/V slots and 12 child pointers;
                // 1KiB per possible set + 64 transient nodes is conservative on x64.
                // Line headers use <=64 bytes; line bytes are power-of-two >=16.
                (c.sets() as usize + 64) * 1024
                    + (c.capacity() / c.line_size()) as usize * 64
                    + c.capacity() as usize
            })
            .sum()
    }
    fn validate(self) -> Result<(), Error> {
        if let Self::Pipeline(options) = self
            && let Some(cache) = options.caches
        {
            if !(1..=1_000_000).contains(&cache.miss_latency) {
                return Err(Error::InvalidConfiguration);
            }
            for c in [cache.instruction, cache.data] {
                if c.capacity() > Limits::CACHE
                    || c.line_size() < 16
                    || mipsion::cache::CacheConfig::new(c.capacity(), c.line_size(), c.ways())
                        .is_err()
                {
                    return Err(Error::InvalidConfiguration);
                }
            }
        }
        Ok(())
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RevisionTags {
    pub source: Option<u64>,
    pub assembled: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceMapping {
    pub revisions: RevisionTags,
    pub span: Option<mipsion::assembler::SourceSpan>,
    pub expansion_index: u32,
    pub expansion_count: u32,
}

pub struct ProgramImage {
    bytes: Vec<u8>,
    base: u32,
    metadata: Option<SourceMap>,
    revisions: RevisionTags,
}
impl ProgramImage {
    pub fn raw(bytes: Vec<u8>, base: u32) -> Result<Self, Error> {
        Self::make(bytes, base, None, RevisionTags::default())
    }
    /// Consumes metadata/image; symbol strings are not retained by the worker.
    pub fn assembled(value: AssemblyWithMetadata, revisions: RevisionTags) -> Result<Self, Error> {
        Self::make(
            value.assembly.bytes,
            value.assembly.load_address,
            Some(value.source_map),
            revisions,
        )
    }
    fn make(
        mut bytes: Vec<u8>,
        base: u32,
        metadata: Option<SourceMap>,
        revisions: RevisionTags,
    ) -> Result<Self, Error> {
        if bytes.is_empty() || base & 3 != 0 {
            return Err(Error::InvalidConfiguration);
        }
        let padded = bytes.len().checked_add(3).ok_or(Error::ResourceLimit)? & !3;
        if padded > Limits::IMAGE || bytes.capacity() > Limits::IMAGE {
            return Err(Error::ResourceLimit);
        }
        bytes
            .try_reserve_exact(padded - bytes.len())
            .map_err(|_| Error::Allocation)?;
        if bytes.capacity() > Limits::IMAGE {
            return Err(Error::ResourceLimit);
        }
        bytes.resize(padded, 0);
        base.checked_add(u32::try_from(padded - 1).map_err(|_| Error::ResourceLimit)?)
            .ok_or(Error::InvalidConfiguration)?;
        if let Some(map) = &metadata {
            for entry in map.instructions() {
                let end = entry
                    .image_offset()
                    .checked_add(4)
                    .ok_or(Error::InvalidConfiguration)?;
                let word = bytes
                    .get(entry.image_offset()..end)
                    .ok_or(Error::InvalidConfiguration)?;
                if base.checked_add(
                    u32::try_from(entry.image_offset()).map_err(|_| Error::InvalidConfiguration)?,
                ) != Some(entry.address())
                    || u32::from_le_bytes(word.try_into().map_err(|_| Error::InvalidConfiguration)?)
                        != entry.word()
                {
                    return Err(Error::InvalidConfiguration);
                }
            }
        }
        Ok(Self {
            bytes,
            base,
            metadata,
            revisions,
        })
    }
    pub fn source_mapping(&self, address: u32, word: u32) -> SourceMapping {
        let entry = self
            .metadata
            .as_ref()
            .and_then(|m| m.instruction_matching(address, word));
        SourceMapping {
            revisions: self.revisions,
            span: entry.and_then(|i| {
                self.metadata
                    .as_ref()?
                    .statements()
                    .get(i.statement_id())
                    .map(|s| s.source())
            }),
            expansion_index: entry.map_or(0, |i| i.expansion_index()),
            expansion_count: entry.map_or(0, |i| i.expansion_count()),
        }
    }
    pub fn image_capacity(&self) -> usize {
        self.bytes.capacity()
    }
    pub fn source_map_allowance(&self) -> usize {
        if self.metadata.is_some() {
            MAX_SOURCE_MAP_BYTES
        } else {
            0
        }
    }
    pub fn revisions(&self) -> RevisionTags {
        self.revisions
    }
    pub fn source_map(&self) -> Option<&SourceMap> {
        self.metadata.as_ref()
    }
}
impl LoadSpec {
    pub fn validate(&self) -> Result<(), Error> {
        self.engine.validate()?;
        if !(4..=Limits::MEMORY).contains(&self.memory_size) || self.memory_size & 3 != 0 {
            return Err(Error::InvalidConfiguration);
        }
        let end = (self.program.base as usize)
            .checked_add(self.program.bytes.len())
            .ok_or(Error::InvalidConfiguration)?;
        if end > self.memory_size
            || self.initial_cpu.read_pc() & 3 != 0
            || self.initial_cpu.exception_count() > u64::MAX - Limits::GENERATION_BOUNDARIES
        {
            return Err(Error::InvalidConfiguration);
        }
        // Validate the initial virtual entry through the actual Core MMU (including TLB).
        let entry = self
            .initial_cpu
            .resolve_address(self.initial_cpu.read_pc(), mipsion::mmu::AccessType::Fetch)
            .map_err(|_| Error::InvalidConfiguration)?;
        if (entry as usize)
            .checked_add(4)
            .is_none_or(|end| end > self.memory_size)
        {
            return Err(Error::InvalidConfiguration);
        }
        Ok(())
    }
}

pub(super) struct Initial {
    pub program: Arc<ProgramImage>,
    pub cpu: Cpu,
    pub memory_size: usize,
    pub config: EngineConfig,
}
impl Initial {
    pub fn from_spec(spec: LoadSpec) -> Result<Self, Error> {
        spec.validate()?;
        Ok(Self {
            program: Arc::new(spec.program),
            cpu: spec.initial_cpu,
            memory_size: spec.memory_size,
            config: spec.engine,
        })
    }
    pub fn construct(&self) -> Result<Engine, Error> {
        // Core's allocation is bounded but infallible; allocator abort is process-level.
        let mut memory = Memory::new(self.memory_size);
        load_raw(&mut memory, self.program.base, &self.program.bytes)
            .map_err(|_| Error::InvalidConfiguration)?;
        Ok(match self.config {
            EngineConfig::Functional => Engine::Functional {
                cpu: self.cpu.clone(),
                memory,
            },
            EngineConfig::Pipeline(options) => {
                Engine::Pipeline(Pipeline::with_options(self.cpu.clone(), memory, options))
            }
        })
    }
    pub fn buffer_bytes(&self) -> usize {
        self.memory_size + self.program.image_capacity() + self.program.source_map_allowance()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Architecture {
    pub cpu: CpuSnapshot,
    pub next_pc: u32,
    pub cp0_registers: [[Option<u32>; 8]; 32],
    pub tlb: [Option<mipsion::tlb::TlbEntry>; 32],
    pub cp1_raw: [u64; 32],
    pub fir: u32,
    pub fcsr: u32,
    pub halted: bool,
}
impl Architecture {
    pub fn capture(cpu: &Cpu) -> Self {
        Self {
            cpu: CpuSnapshot::capture(cpu),
            next_pc: cpu.read_next_pc(),
            cp0_registers: std::array::from_fn(|rd| {
                std::array::from_fn(|sel| cpu.cp0().read_reg(rd as u8, sel as u8))
            }),
            tlb: std::array::from_fn(|i| cpu.cp0().tlb().read(i)),
            cp1_raw: std::array::from_fn(|i| cpu.cp1().read_raw(i)),
            fir: cpu.cp1().read_fir(),
            fcsr: cpu.cp1().read_fcsr(),
            halted: cpu.is_halted(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub architecture: Architecture,
    pub pipeline: Option<PipelineSnapshot>,
    pub statistics: Option<PipelineStatistics>,
    pub memory_address: u32,
    pub memory: Vec<u8>,
    pub revisions: RevisionTags,
}
// Both alternatives own one bounded machine. No independently mutable shadow CPU.
#[allow(clippy::large_enum_variant)]
pub(super) enum Engine {
    Functional { cpu: Cpu, memory: Memory },
    Pipeline(Pipeline),
}
impl Engine {
    pub fn cpu(&self) -> &Cpu {
        match self {
            Self::Functional { cpu, .. } => cpu,
            Self::Pipeline(p) => p.cpu(),
        }
    }
    pub fn memory(&self) -> &Memory {
        match self {
            Self::Functional { memory, .. } => memory,
            Self::Pipeline(p) => p.memory(),
        }
    }
    pub fn statistics(&self) -> Option<PipelineStatistics> {
        match self {
            Self::Pipeline(p) => Some(p.statistics()),
            _ => None,
        }
    }
    pub fn snapshot(&self) -> Option<PipelineSnapshot> {
        match self {
            Self::Pipeline(p) => Some(p.snapshot()),
            _ => None,
        }
    }
    pub fn inspect(
        &self,
        address: u32,
        length: usize,
        revisions: RevisionTags,
    ) -> Result<Inspection, Error> {
        if length > Limits::PAYLOAD || !self.memory().contains_range(address, length) {
            return Err(Error::InvalidConfiguration);
        }
        let mut memory = Vec::new();
        memory
            .try_reserve_exact(length)
            .map_err(|_| Error::Allocation)?;
        if memory.capacity() > Limits::PAYLOAD {
            return Err(Error::ResourceLimit);
        }
        for i in 0..length {
            memory.push(self.memory().read_byte(address + i as u32));
        }
        Ok(Inspection {
            architecture: Architecture::capture(self.cpu()),
            pipeline: self.snapshot(),
            statistics: self.statistics(),
            memory_address: address,
            memory,
            revisions,
        })
    }
    pub fn boundary_key(&self, attempt: u64) -> Option<(u32, u64)> {
        match self {
            Self::Functional { cpu, .. } => Some((cpu.read_pc(), attempt)),
            Self::Pipeline(p) => p
                .snapshot()
                .mem_wb
                .map(|entry| (entry.instruction.pc, entry.instruction.sequence)),
        }
    }
    pub fn advance(&mut self, step: u64) -> Option<(ObservationBody, Option<StopReason>)> {
        if self.cpu().is_halted() {
            return None;
        }
        let body = match self {
            Self::Functional { cpu, memory } => {
                let before = CpuSnapshot::capture(cpu);
                cpu.step(memory);
                ObservationBody::Functional(TraceEvent::capture(step, &before, cpu))
            }
            Self::Pipeline(p) => ObservationBody::Pipeline(p.cycle_observed()?),
        };
        let reason = match &body {
            ObservationBody::Functional(trace) => {
                trace.exception.map(|e| StopReason::GuestException {
                    code: e.code,
                    epc: e.epc,
                    in_delay_slot: e.in_delay_slot,
                })
            }
            ObservationBody::Pipeline(cycle) => match cycle.event.writeback {
                Some(Writeback::Exception {
                    epc, in_delay_slot, ..
                }) => Some(StopReason::GuestException {
                    code: self.cpu().cp0().exception_code(),
                    epc,
                    in_delay_slot,
                }),
                Some(Writeback::Unsupported { pc, word, .. }) => {
                    Some(StopReason::UnsupportedInstruction { pc, word })
                }
                _ => None,
            },
        }
        .or_else(|| self.cpu().is_halted().then_some(StopReason::GuestHalt));
        Some((body, reason))
    }
}
