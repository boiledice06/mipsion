use super::{CONTROL_BYTES, Error, WIRE_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Frame,
    Reply,
    Query,
    Pause,
    Shutdown,
    Ack,
    Resync,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Reserved,
    Published,
    Retired,
    Quarantined,
}
#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub token: u64,
    pub document: u64,
    pub epoch: u64,
    pub sequence: u64,
    pub kind: Kind,
    pub phase: Phase,
    pub bytes: usize,
    pub prefix: Option<(u64, u64)>,
    pub retired: bool,
}
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub frames: usize,
    pub replies: usize,
    pub controls: usize,
    pub retired: usize,
    pub quarantined: usize,
    pub reserved_bytes: usize,
    pub high_water_bytes: usize,
    pub high_water_frames: usize,
    pub high_water_replies: usize,
    pub publishing: usize,
    pub acknowledged_document: super::dto::Decimal,
    pub acknowledged_epoch: super::dto::Decimal,
    pub acknowledged_generation: super::dto::Decimal,
    pub acknowledged_sequence: super::dto::Decimal,
}
/// Slots survive epoch changes. Only receipt or verified native destruction
/// releases a published slot. No Drop-based premature credit reclamation.
#[derive(Clone, Default)]
pub struct Ledger {
    slots: [Option<Slot>; 24],
    next: u64,
    high: Metrics,
}
impl Ledger {
    pub fn kind(&self, token: u64) -> Option<Kind> {
        self.slots
            .iter()
            .flatten()
            .find(|s| s.token == token)
            .map(|s| s.kind)
    }
    pub fn reserve(
        &mut self,
        kind: Kind,
        document: u64,
        epoch: u64,
        sequence: u64,
    ) -> Result<u64, Error> {
        let used = self
            .slots
            .iter()
            .flatten()
            .filter(|s| s.kind == kind)
            .count();
        let limit = match kind {
            Kind::Frame => 4,
            Kind::Reply => 16,
            Kind::Query => 2,
            _ => 1,
        };
        if used >= limit {
            return Err(Error::Busy);
        }
        if matches!(kind, Kind::Reply | Kind::Query)
            && self
                .slots
                .iter()
                .flatten()
                .filter(|s| matches!(s.kind, Kind::Reply | Kind::Query))
                .count()
                >= 16
        {
            return Err(Error::Busy);
        }
        let token = self.next.checked_add(1).ok_or(Error::CounterExhausted)?;
        let index = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Busy)?;
        self.next = token;
        self.slots[index] = Some(Slot {
            token,
            document,
            epoch,
            sequence,
            kind,
            phase: Phase::Reserved,
            bytes: if matches!(kind, Kind::Frame | Kind::Reply | Kind::Query) {
                WIRE_BYTES
            } else {
                CONTROL_BYTES
            },
            prefix: None,
            retired: false,
        });
        self.update_high();
        Ok(token)
    }
    fn slot(&mut self, token: u64) -> Result<&mut Slot, Error> {
        self.slots
            .iter_mut()
            .flatten()
            .find(|s| s.token == token)
            .ok_or(Error::InvalidAck)
    }
    pub fn bind_prefix(&mut self, token: u64, generation: u64, through: u64) -> Result<(), Error> {
        let s = self.slot(token)?;
        if s.kind != Kind::Frame || s.phase != Phase::Reserved {
            return Err(Error::InvalidValue);
        }
        s.prefix = Some((generation, through));
        Ok(())
    }
    pub fn publish(&mut self, token: u64, bytes: usize) -> Result<(), Error> {
        let s = self.slot(token)?;
        if s.phase != Phase::Reserved || bytes > s.bytes {
            return Err(Error::InvalidValue);
        }
        s.phase = if s.retired {
            Phase::Retired
        } else {
            Phase::Published
        };
        s.bytes = bytes;
        Ok(())
    }
    pub fn rollback(&mut self, token: u64) -> Result<(), Error> {
        let i = self
            .slots
            .iter()
            .position(|s| s.is_some_and(|s| s.token == token))
            .ok_or(Error::InvalidAck)?;
        if self.slots[i].unwrap().phase != Phase::Reserved {
            return Err(Error::InvalidValue);
        }
        self.slots[i] = None;
        Ok(())
    }
    pub fn receipt(
        &mut self,
        token: u64,
        document: u64,
        epoch: u64,
        sequence: u64,
        bytes: usize,
    ) -> Result<bool, Error> {
        if token > self.next || token == 0 {
            return Err(Error::InvalidAck);
        }
        let Some(i) = self
            .slots
            .iter()
            .position(|s| s.is_some_and(|s| s.token == token))
        else {
            return Ok(false);
        };
        let s = self.slots[i].unwrap();
        if (s.document, s.epoch, s.sequence, s.bytes) != (document, epoch, sequence, bytes)
            || s.phase == Phase::Reserved
        {
            return Err(Error::InvalidAck);
        }
        if s.kind == Kind::Frame
            && self.slots.iter().flatten().any(|a| {
                a.kind == Kind::Frame
                    && a.document == document
                    && a.epoch == epoch
                    && a.sequence < sequence
            })
        {
            return Err(Error::OutOfOrderAck);
        }
        if let Some((generation, through)) = s.prefix {
            let key = (document, epoch, generation, through);
            let old = (
                self.high.acknowledged_document.0,
                self.high.acknowledged_epoch.0,
                self.high.acknowledged_generation.0,
                self.high.acknowledged_sequence.0,
            );
            if key > old {
                self.high.acknowledged_document = super::dto::Decimal(document);
                self.high.acknowledged_epoch = super::dto::Decimal(epoch);
                self.high.acknowledged_generation = super::dto::Decimal(generation);
                self.high.acknowledged_sequence = super::dto::Decimal(through);
            }
        }
        self.slots[i] = None;
        Ok(true)
    }
    pub fn retire_epoch(&mut self, document: u64, epoch: u64) {
        for s in self.slots.iter_mut().flatten() {
            if s.kind == Kind::Frame && s.document == document && s.epoch == epoch {
                s.retired = true;
                if s.phase == Phase::Published {
                    s.phase = Phase::Retired;
                }
            }
        }
    }
    pub fn quarantine(&mut self, token: u64) {
        if let Ok(s) = self.slot(token) {
            s.phase = Phase::Quarantined;
        }
    }
    pub fn quarantine_document(&mut self, document: u64) {
        for s in self.slots.iter_mut().flatten() {
            if s.document == document {
                s.phase = Phase::Quarantined;
            }
        }
    }
    /// Caller must possess proof minted by native lifecycle after publishers
    /// stopped, Pause completed and Tauri manager removed the old native view.
    pub(crate) fn destroyed(
        &mut self,
        proof: &super::dto::DestructionProof,
    ) -> Result<usize, Error> {
        if !proof.verified() {
            return Err(Error::RecoveryUnverified);
        }
        let mut count = 0;
        for s in &mut self.slots {
            if s.is_some_and(|s| s.document == proof.document.0) {
                *s = None;
                count += 1;
            }
        }
        Ok(count)
    }
    pub fn metrics(&self) -> Metrics {
        let mut m = self.high;
        m.frames = 0;
        m.replies = 0;
        m.controls = 0;
        m.retired = 0;
        m.quarantined = 0;
        m.reserved_bytes = 0;
        for s in self.slots.iter().flatten() {
            match s.kind {
                Kind::Frame => m.frames += 1,
                Kind::Reply | Kind::Query => m.replies += 1,
                _ => m.controls += 1,
            };
            m.reserved_bytes += s.bytes;
            m.retired += usize::from(s.retired);
            m.quarantined += usize::from(s.phase == Phase::Quarantined);
        }
        m
    }
    fn update_high(&mut self) {
        let m = self.metrics();
        self.high.high_water_bytes = self.high.high_water_bytes.max(m.reserved_bytes);
        self.high.high_water_frames = self.high.high_water_frames.max(m.frames);
        self.high.high_water_replies = self.high.high_water_replies.max(m.replies);
    }
}
