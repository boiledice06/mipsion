//! Studio-only, versioned bounded transport. Core remains dependency-free.
pub mod dto;
mod egress;
mod lifecycle;
pub mod native;
pub mod protocol;
pub mod resources;
mod session;
pub mod validate;
pub use session::Backend;
#[cfg(test)]
mod tests;

pub const SCHEMA: u32 = 1;
pub const BATCH_RECORDS: usize = 64;
pub const WIRE_BYTES: usize = 256 * 1024;
pub const SOURCE_BYTES: usize = 256 * 1024;
pub const REQUEST_BYTES: usize = 2 * 1024 * 1024;
pub const CONTROL_BYTES: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Error {
    Busy,
    Closed,
    StaleSession,
    StaleDocument,
    StaleGeneration,
    StaleArtifact,
    DuplicateRequest,
    RequestExpired,
    InvalidSchema,
    InvalidValue,
    ResourceLimit,
    Allocation,
    CounterExhausted,
    InvalidAck,
    OutOfOrderAck,
    SingleRecordTooLarge,
    RecoveryRequired,
    RecoveryUnverified,
    Cancelled,
    BackendFailure,
    IncompleteDrain,
    NoProgram,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}

pub(crate) fn lock<T>(value: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bounded serialization; never allocates an unbounded to_value/to_string tree.
pub fn json<T: serde::Serialize>(value: &T, limit: usize) -> Result<String, Error> {
    struct Writer {
        bytes: Vec<u8>,
        limit: usize,
        allocation_failed: bool,
    }
    impl std::io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let needed = self
                .bytes
                .len()
                .checked_add(bytes.len())
                .filter(|n| *n <= self.limit)
                .ok_or(std::io::ErrorKind::FileTooLarge)?;
            if needed > self.bytes.capacity() {
                let target = self
                    .bytes
                    .capacity()
                    .max(64)
                    .saturating_mul(2)
                    .max(needed)
                    .min(self.limit);
                if self
                    .bytes
                    .try_reserve_exact(target - self.bytes.len())
                    .is_err()
                {
                    self.allocation_failed = true;
                    return Err(std::io::ErrorKind::OutOfMemory.into());
                }
            }
            // Vec growth can overallocate; do not retain that excess.
            if self.bytes.capacity() > self.limit {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut w = Writer {
        bytes: Vec::new(),
        limit,
        allocation_failed: false,
    };
    serde_json::to_writer(&mut w, value).map_err(|_| {
        if w.allocation_failed {
            Error::Allocation
        } else {
            Error::ResourceLimit
        }
    })?;
    String::from_utf8(w.bytes).map_err(|_| Error::InvalidValue)
}
