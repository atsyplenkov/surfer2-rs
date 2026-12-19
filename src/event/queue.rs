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
pub(crate) struct EventQueue {
    heap: IndexedHeap<CollapseSpec>,
    need_update: Vec<u32>,
    need_dropping: Vec<u32>,
    in_need_update: Vec<bool>,
    in_need_dropping: Vec<bool>,
}

impl EventQueue {
    /// Creates an empty queue with space for the given triangle count.
    pub(crate) fn with_capacity(n_triangles: usize) -> Self {
        Self {
            heap: IndexedHeap::with_payload_capacity(n_triangles),
            need_update: Vec::new(),
            need_dropping: Vec::new(),
            in_need_update: vec![false; n_triangles],
            in_need_dropping: vec![false; n_triangles],
        }
    }

    /// Grows the triangle lookup tables to cover at least `n` slots.
    pub(crate) fn ensure_capacity(&mut self, n: usize) {
        self.heap.ensure_payload_capacity(n);
        if self.in_need_update.len() < n {
            self.in_need_update.resize(n, false);
            self.in_need_dropping.resize(n, false);
        }
    }

    /// Counts queued triangles before pending changes are applied.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.heap.len()
    }

    /// Whether the event heap contains no triangles.
    pub(crate) fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Seed or replace the collapse for triangle `tidx`.
    pub(crate) fn seed(&mut self, tidx: u32, spec: CollapseSpec) {
        self.ensure_capacity(crate::index(tidx) + 1);
        self.heap.push(spec, tidx);
    }

    /// Borrows the next priority without removing it.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub(crate) fn peak(&self) -> Result<Option<&CollapseSpec>, PropagationError> {
        self.assert_no_pending()?;
        Ok(self.heap.peak().map(|e| &e.priority))
    }

    /// Peak payload and priority in one heap look.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub(crate) fn peak_event(&self) -> Result<Option<(u32, CollapseSpec)>, PropagationError> {
        self.assert_no_pending()?;
        Ok(self.heap.peak().map(|e| (e.payload, e.priority)))
    }

    /// Requests a priority refresh unless removal is already pending.
    pub(crate) fn needs_update(&mut self, tidx: u32) {
        self.ensure_capacity(crate::index(tidx) + 1);
        // Drop wins: a dying triangle must not be refreshed.
        if self.in_need_dropping[crate::index(tidx)] {
            return;
        }
        if !self.in_need_update[crate::index(tidx)] {
            self.in_need_update[crate::index(tidx)] = true;
            self.need_update.push(tidx);
        }
    }

    /// Schedules removal and cancels any pending refresh.
    pub(crate) fn needs_dropping(&mut self, tidx: u32) {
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
    }

    /// Drop pending first, then recompute priorities via `recompute(tidx) -> CollapseSpec`.
    ///
    /// # Errors
    /// Propagates the first error from `recompute`.
    pub(crate) fn process_pending_updates<F>(
        &mut self,
        mut recompute: F,
    ) -> Result<(), PropagationError>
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
        for (i, &tidx) in self.need_update.iter().enumerate() {
            let spec = match recompute(tidx) {
                Ok(spec) => spec,
                Err(err) => {
                    self.need_update.drain(..i);
                    return Err(err);
                }
            };
            self.in_need_update[crate::index(tidx)] = false;
            self.heap.push(spec, tidx);
        }
        self.need_update.clear();
        Ok(())
    }

    /// Checks that all deferred operations have been applied.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub(crate) fn assert_no_pending(&self) -> Result<(), PropagationError> {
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
    pub(crate) fn peak_is_never(&self) -> Result<bool, PropagationError> {
        Ok(self
            .peak_event()?
            .is_some_and(|(_, s)| s.type_ == CollapseType::Never))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_recomputes_only_failed_and_remaining_updates() {
        let mut queue = EventQueue::with_capacity(3);
        for id in 0..3 {
            queue.needs_update(id);
        }
        queue
            .process_pending_updates(|id| {
                if id == 1 {
                    return Err(PropagationError::TopologyInvariant {
                        detail: "retry".into(),
                    });
                }
                Ok(CollapseSpec::never(0))
            })
            .unwrap_err();
        queue.needs_update(2);
        assert!(queue.peak().is_err(), "pending priorities cannot be read");
        let mut retried = Vec::new();
        queue
            .process_pending_updates(|id| {
                retried.push(id);
                Ok(CollapseSpec::never(0))
            })
            .unwrap();
        assert_eq!(retried, [1, 2]);
        assert_eq!(queue.len(), 3);
    }
}
