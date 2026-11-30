#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Busy,
    LifecycleBackpressure,
    Closed,
    NoProgram,
    StaleGeneration,
    WrongSession,
    AlreadyRunning,
    RequiresReset,
    UnsupportedCapability,
    InvalidConfiguration,
    ResourceLimit,
    Allocation,
    CounterExhausted,
    ConsumerDisconnected,
    Cancelled,
    BackendFailure,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
