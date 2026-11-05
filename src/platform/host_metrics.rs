//! Native counters collected on the client host, outside rendering.

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CpuCounters {
    pub total: u64,
    pub idle: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MemoryUsage {
    pub used: u64,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct NetworkCounters {
    pub interface: String,
    pub received: u64,
    pub sent: u64,
}

#[derive(Default)]
pub(crate) struct HostCounters {
    pub cpu: Option<CpuCounters>,
    pub memory: Option<MemoryUsage>,
    pub network: Option<Vec<NetworkCounters>>,
}
