//! Propagation statistics.

/// Counters accumulated during wavefront propagation.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Total number of processed events.
    pub events_processed: u64,
}
