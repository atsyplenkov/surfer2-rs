//! Event queue with pending update/drop batching.
//!
//! Upstream: `surf/src/EventQueue.*` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.
//!
//! `process_pending_updates`: drop all first, then update all.

use super::collapse::{CollapseSpec, CollapseType};
use super::indexed_heap::IndexedHeap;
use crate::error::PropagationError;

/// One queue item per live triangle (`tidx` dense).
#[derive(Debug, Clone)]
pub struct EventQueue {
    heap: IndexedHeap<CollapseSpec>,
    need_update: Vec<u32>,
    need_dropping: Vec<u32>,
    in_need_update: Vec<bool>,
    in_need_dropping: Vec<bool>,
}

impl EventQueue {
    /// Creates an empty queue with space for the given triangle count.
    pub fn with_capacity(n_triangles: usize) -> Self {
        Self {
            heap: IndexedHeap::with_payload_capacity(n_triangles),
            need_update: Vec::new(),
            need_dropping: Vec::new(),
            in_need_update: vec![false; n_triangles],
            in_need_dropping: vec![false; n_triangles],
        }
    }

    /// Grows the triangle lookup tables to cover at least `n` slots.
    pub fn ensure_capacity(&mut self, n: usize) {
        self.heap.ensure_payload_capacity(n);
        if self.in_need_update.len() < n {
            self.in_need_update.resize(n, false);
            self.in_need_dropping.resize(n, false);
        }
    }

    /// Counts queued triangles before pending changes are applied.
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// Whether the event heap contains no triangles.
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Seed or replace the collapse for triangle `tidx`.
    pub fn seed(&mut self, tidx: u32, spec: CollapseSpec) {
        self.ensure_capacity(crate::index(tidx) + 1);
        self.heap.push(spec, tidx);
    }

    /// Borrows the next priority without removing it.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub fn peak(&self) -> Result<Option<&CollapseSpec>, PropagationError> {
        self.assert_no_pending()?;
        Ok(self.heap.peak().map(|e| &e.priority))
    }

    /// Peak payload and priority in one heap look.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub fn peak_event(&self) -> Result<Option<(u32, CollapseSpec)>, PropagationError> {
        self.assert_no_pending()?;
        Ok(self.heap.peak().map(|e| (e.payload, e.priority)))
    }

    /// Requests a priority refresh unless removal is already pending.
    ///
    /// # Errors
    /// Scheduling a refresh is currently infallible.
    pub fn needs_update(&mut self, tidx: u32) -> Result<(), PropagationError> {
        self.ensure_capacity(crate::index(tidx) + 1);
        // Drop wins: a dying triangle must not be refreshed.
        if self.in_need_dropping[crate::index(tidx)] {
            return Ok(());
        }
        if !self.in_need_update[crate::index(tidx)] {
            self.in_need_update[crate::index(tidx)] = true;
            self.need_update.push(tidx);
        }
        Ok(())
    }

    /// Schedules removal and cancels any pending refresh.
    ///
    /// # Errors
    /// Scheduling removal is currently infallible.
    pub fn needs_dropping(&mut self, tidx: u32) -> Result<(), PropagationError> {
        self.ensure_capacity(crate::index(tidx) + 1);
        // If previously queued for update, cancel the update.
        if self.in_need_update[crate::index(tidx)] {
            self.in_need_update[crate::index(tidx)] = false;
            self.need_update.retain(|&x| x != tidx);
        }
        if !self.in_need_dropping[crate::index(tidx)] {
            self.in_need_dropping[crate::index(tidx)] = true;
            self.need_dropping.push(tidx);
        }
        Ok(())
    }

    /// Drop pending first, then recompute priorities via `recompute(tidx) -> CollapseSpec`.
    ///
    /// # Errors
    /// Propagates the first error from `recompute`.
    pub fn process_pending_updates<F>(&mut self, mut recompute: F) -> Result<(), PropagationError>
    where
        F: FnMut(u32) -> Result<CollapseSpec, PropagationError>,
    {
        // Drop phase
        let dropping = std::mem::take(&mut self.need_dropping);
        for tidx in dropping {
            self.in_need_dropping[crate::index(tidx)] = false;
            self.heap.remove_payload(tidx);
        }

        // Update phase — push always upserts, including NEVER (so peak can see termination).
        let updating = std::mem::take(&mut self.need_update);
        for tidx in updating {
            self.in_need_update[crate::index(tidx)] = false;
            let spec = recompute(tidx)?;
            self.heap.push(spec, tidx);
        }
        Ok(())
    }

    /// Checks that all deferred operations have been applied.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub fn assert_no_pending(&self) -> Result<(), PropagationError> {
        if !self.need_update.is_empty() || !self.need_dropping.is_empty() {
            return Err(PropagationError::TopologyInvariant {
                detail: "event queue has pending updates".into(),
            });
        }
        Ok(())
    }

    /// True when the peak event is `Never` (or the queue reports a Never peak).
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub fn peak_is_never(&self) -> Result<bool, PropagationError> {
        Ok(self
            .peak_event()?
            .is_some_and(|(_, s)| s.type_ == CollapseType::Never))
    }
}
