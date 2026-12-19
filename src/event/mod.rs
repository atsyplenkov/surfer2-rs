//! Event queue, collapse specifications, and indexed heap.
//!
//! Upstream: `CollapseSpec.*`, `EventQueue.*`, `Heap.h`.

mod collapse;
mod indexed_heap;
mod queue;

pub use collapse::CollapseType;
pub(crate) use collapse::{CollapseSpec, EdgeCollapseType};
pub(crate) use queue::EventQueue;
