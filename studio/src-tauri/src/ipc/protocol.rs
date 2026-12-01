use super::{Error, SCHEMA, dto::*};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub session: Decimal,
    pub document: Decimal,
    pub request_id: Decimal,
    pub expected_generation: Decimal,
    pub action: Action,
}
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    Snapshot,
    Capabilities,
    Assemble {
        source: String,
        base: u32,
        #[serde(rename = "sourceRevision")]
        source_revision: Decimal,
    },
    Load {
        artifact: Decimal,
        #[serde(rename = "sourceRevision")]
        source_revision: Decimal,
        #[serde(rename = "memorySize")]
        memory_size: u32,
        entry: u32,
        engine: Engine,
    },
    Run {
        boundaries: Decimal,
    },
    InstructionStep {
        budget: Decimal,
    },
    CycleStep,
    Reset,
    SetBreakpoints {
        addresses: Vec<u32>,
    },
    Inspect {
        address: u32,
        length: u32,
    },
    History {
        generation: Decimal,
        first: Decimal,
        last: Option<Decimal>,
        limit: u32,
    },
    Bounds,
    Generation {
        generation: Decimal,
    },
    SourceMapping {
        #[serde(rename = "loadedRevision")]
        loaded_revision: Decimal,
        address: u32,
        word: u32,
    },
    CancelAssembly,
    Metrics,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Engine {
    Functional,
    Pipeline {
        forwarding: bool,
        caches: Option<Caches>,
    },
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Cache {
    pub capacity: u32,
    pub line_size: u32,
    pub ways: u32,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Caches {
    pub instruction: Cache,
    pub data: Cache,
    pub miss_latency: u32,
}
impl Engine {
    pub fn config(self) -> Result<crate::simulation::EngineConfig, Error> {
        use crate::simulation::EngineConfig;
        let cache = |c: Cache| {
            if c.capacity > 64 * 1024 || c.line_size < 16 {
                return Err(Error::InvalidValue);
            }
            mipsion::cache::CacheConfig::new(c.capacity, c.line_size, c.ways)
                .map_err(|_| Error::InvalidValue)
        };
        Ok(match self {
            Self::Functional => EngineConfig::Functional,
            Self::Pipeline { forwarding, caches } => {
                EngineConfig::Pipeline(mipsion::pipeline::PipelineOptions {
                    forwarding,
                    caches: match caches {
                        None => None,
                        Some(c) => {
                            if !(1..=1_000_000).contains(&c.miss_latency) {
                                return Err(Error::InvalidValue);
                            }
                            Some(mipsion::pipeline::CacheModelConfig {
                                instruction: cache(c.instruction)?,
                                data: cache(c.data)?,
                                miss_latency: c.miss_latency,
                            })
                        }
                    },
                })
            }
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub token: Decimal,
    pub document: Decimal,
    pub epoch: Decimal,
    pub sequence: Decimal,
    pub bytes: u32,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub capabilities: Option<CapabilitiesDto>,
    pub status_revision: Decimal,
    pub status: StatusDto,
    pub history_revision: Decimal,
    pub committed_order: Decimal,
    pub producer_order: Decimal,
    pub expired_through: Decimal,
    pub bounds: Option<(IdentityDto, IdentityDto)>,
    pub generations: Vec<GenerationDto>,
    pub history_fault: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub schema_version: u32,
    pub document: Decimal,
    pub snapshot: Snapshot,
    pub limits: Limits,
    pub receipt: Receipt,
    pub artifact: Option<ArtifactIdentity>,
    pub load_dispositions: Vec<LoadDisposition>,
    pub load_journal_expired: bool,
}
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactIdentity {
    pub artifact: Decimal,
    pub source_revision: Decimal,
}
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadDisposition {
    pub document: Decimal,
    pub request_id: Decimal,
    pub artifact: Decimal,
    pub consumed: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub batch_records: u32,
    pub batch_bytes: u32,
    pub frames: u32,
    pub replies: u32,
    pub source_bytes: u32,
    pub cache_bytes: u32,
    pub cache_records: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            batch_records: 64,
            batch_bytes: 256 * 1024,
            frames: 4,
            replies: 16,
            source_bytes: 256 * 1024,
            cache_bytes: 32 * 1024 * 1024,
            cache_records: 8192,
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
// Fixed inline response storage avoids an additional infallible Box allocation.
#[allow(clippy::large_enum_variant)]
pub enum Output {
    Snapshot,
    Capabilities {
        status: StatusDto,
        capabilities: Option<CapabilitiesDto>,
    },
    Assembled {
        artifact: Decimal,
        #[serde(rename = "sourceRevision")]
        source_revision: Decimal,
        #[serde(rename = "imageBytes")]
        image_bytes: u32,
        #[serde(rename = "invalidatedArtifact")]
        invalidated_artifact: Option<Decimal>,
    },
    Worker {
        #[serde(rename = "commandId")]
        command_id: Decimal,
        status: Option<StatusDto>,
        error: Option<String>,
        #[serde(rename = "artifactConsumed")]
        artifact_consumed: bool,
        artifact: Option<Decimal>,
        inspection: Option<InspectionDto>,
    },
    History {
        generation: Option<GenerationDto>,
        records: Vec<ObservationDto>,
        gaps: Vec<GapDto>,
        #[serde(rename = "nextCursor")]
        next_cursor: Option<Decimal>,
        #[serde(rename = "historyRevision")]
        history_revision: Decimal,
        #[serde(rename = "producerAsOf")]
        producer_as_of: StatusDto,
    },
    Bounds(Option<(IdentityDto, IdentityDto)>),
    Generation {
        availability: AvailabilityDto,
        generation: Option<GenerationDto>,
    },
    SourceMapping {
        status: StatusDto,
        source: Option<Decimal>,
        assembled: Option<Decimal>,
        span: Option<[u32; 4]>,
        #[serde(rename = "expansionIndex")]
        expansion_index: u32,
        #[serde(rename = "expansionCount")]
        expansion_count: u32,
    },
    Cancelled,
    Metrics {
        delivery: super::resources::Metrics,
        history: MetricsDto,
    },
    Diagnostic {
        line: u32,
        column: u32,
        category: String,
        message: String,
        #[serde(rename = "messageTruncated")]
        message_truncated: bool,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)]
pub enum Payload {
    Reply {
        #[serde(rename = "requestId")]
        request_id: Decimal,
        live: Option<Snapshot>,
        outcome: WordResult<Output, Error>,
    },
    Observations {
        #[serde(rename = "statusRevision")]
        status_revision: Decimal,
        #[serde(rename = "producerAsOf")]
        producer_as_of: StatusDto,
        #[serde(rename = "historyRevision")]
        history_revision: Decimal,
        generation: GenerationDto,
        records: Vec<ObservationDto>,
    },
    Generation {
        first: Decimal,
        #[serde(rename = "statusRevision")]
        status_revision: Decimal,
        #[serde(rename = "producerAsOf")]
        producer_as_of: StatusDto,
        #[serde(rename = "historyRevision")]
        history_revision: Decimal,
        generation: GenerationDto,
    },
    StreamGap {
        availability: AvailabilityDto,
        requested: IdentityDto,
        #[serde(rename = "statusRevision")]
        status_revision: Decimal,
        #[serde(rename = "producerAsOf")]
        producer_as_of: StatusDto,
    },
    StreamError {
        error: Error,
        requested: IdentityDto,
    },
    Status {
        error: Option<Error>,
        #[serde(rename = "statusRevision")]
        status_revision: Decimal,
        status: StatusDto,
    },
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub schema_version: u32,
    pub session: Decimal,
    pub receipt: Receipt,
    pub payload: Payload,
}
impl Message {
    /// Preserve the largest transmitted prefix, including the full envelope.
    /// Each failed attempt drops its JSON scratch before the next attempt.
    pub fn encode_prefix(&mut self) -> Result<String, Error> {
        loop {
            let records = match &mut self.payload {
                Payload::Observations { records, .. } => Some(records),
                Payload::Reply {
                    outcome: WordResult::Ok(Output::History { records, .. }),
                    ..
                } => Some(records),
                _ => None,
            };
            if records
                .as_ref()
                .is_some_and(|r| r.len() > super::BATCH_RECORDS)
            {
                return Err(Error::InvalidValue);
            }
            match self.encode(super::WIRE_BYTES) {
                Ok(body) => return Ok(body),
                Err(Error::ResourceLimit) => {
                    let records = match &mut self.payload {
                        Payload::Observations { records, .. } => records,
                        Payload::Reply {
                            outcome: WordResult::Ok(Output::History { records, .. }),
                            ..
                        } => records,
                        _ => return Err(Error::ResourceLimit),
                    };
                    if records.len() <= 1 {
                        return Err(Error::SingleRecordTooLarge);
                    }
                    let removed = records.pop().unwrap();
                    if let Payload::Reply {
                        outcome:
                            WordResult::Ok(Output::History {
                                records,
                                gaps,
                                next_cursor,
                                ..
                            }),
                        ..
                    } = &mut self.payload
                    {
                        *next_cursor = Some(removed.sequence);
                        let last = records.last().unwrap().sequence.0;
                        gaps.retain(|g| g.first.0 <= last);
                        for gap in gaps {
                            gap.last.0 = gap.last.0.min(last);
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
    pub fn encode(&mut self, limit: usize) -> Result<String, Error> {
        for _ in 0..4 {
            let body = super::json(self, limit)?;
            let len = u32::try_from(body.len()).map_err(|_| Error::ResourceLimit)?;
            if len == self.receipt.bytes {
                return Ok(body);
            }
            self.receipt.bytes = len;
        }
        Err(Error::InvalidValue)
    }
    pub fn new(
        session: u64,
        token: u64,
        document: u64,
        epoch: u64,
        sequence: u64,
        payload: Payload,
    ) -> Self {
        Self {
            schema_version: SCHEMA,
            session: Decimal(session),
            receipt: Receipt {
                token: Decimal(token),
                document: Decimal(document),
                epoch: Decimal(epoch),
                sequence: Decimal(sequence),
                bytes: 0,
            },
            payload,
        }
    }
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ack {
    pub schema_version: u32,
    pub session: Decimal,
    pub document: Decimal,
    pub previous: Option<Receipt>,
    pub receipts: Vec<Receipt>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlReply {
    pub delivery: super::resources::Metrics,
    pub schema_version: u32,
    pub session: Decimal,
    pub receipt: Receipt,
    pub status_revision: Decimal,
    pub current: StatusDto,
    pub stopped: Option<StatusDto>,
    pub result: WordResult<ControlResult, Error>,
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)]
pub enum ControlResult {
    Ack {
        released: u32,
    },
    Paused,
    Shutdown {
        drained: bool,
        pending: u32,
        queued: u32,
        markers: u32,
        fault: Option<String>,
        #[serde(rename = "workerError")]
        worker_error: Option<String>,
    },
    Subscribed {
        epoch: Decimal,
        cutover: Snapshot,
    },
    Disposed,
    RecoveryScheduled,
    HistoryRecovered,
}
impl ControlReply {
    pub fn encode(&mut self) -> Result<String, Error> {
        for _ in 0..4 {
            let body = super::json(self, super::CONTROL_BYTES)?;
            if body.len() == self.receipt.bytes as usize {
                return Ok(body);
            }
            self.receipt.bytes = body.len() as u32;
        }
        Err(Error::InvalidValue)
    }
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriorityRequest {
    pub schema_version: u32,
    pub session: Decimal,
    pub document: Decimal,
    pub request_id: Decimal,
    pub action: Priority,
}
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Priority {
    Pause,
    Shutdown,
    Subscribe { generation: Decimal, first: Decimal },
    Resync { generation: Decimal, first: Decimal },
    Dispose,
    RecoverHistory,
    RecoverView,
    Close,
}
