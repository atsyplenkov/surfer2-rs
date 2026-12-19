//! Indexed mutable binary min-heap.
//!
//! Upstream: `surf/src/Heap.h` (rev c42f9a7).
//! Copyright 2011–2019 Peter Palfrader — GPL-3.0-or-later.
//!
//! Equal priorities do not reorder parent↔child. No arbitrary ID tiebreak.

use std::cmp::Ordering;

/// Only entries reachable through `by_payload` have a live heap position.
#[derive(Debug, Clone)]
pub(super) struct HeapEntry<P> {
    pub priority: P,
    // At most one live entry per u32 payload, so positions also fit in u32.
    idx_in_heap: u32,
    /// Dense triangle index.
    pub payload: u32,
}

/// Min-heap over entries addressed by dense payload indices via side map.
#[derive(Debug, Clone)]
pub(super) struct IndexedHeap<P> {
    /// Heap array of entry indices into `entries`.
    heap: Vec<usize>,
    entries: Vec<HeapEntry<P>>,
    /// payload → entry index (`usize::MAX` = none).
    by_payload: Vec<usize>,
}

impl<P: Ord + Clone> IndexedHeap<P> {
    pub(super) fn new() -> Self {
        Self {
            heap: Vec::new(),
            entries: Vec::new(),
            by_payload: Vec::new(),
        }
    }

    pub(super) fn with_payload_capacity(n: usize) -> Self {
        Self {
            heap: Vec::with_capacity(n),
            entries: Vec::with_capacity(n),
            by_payload: vec![usize::MAX; n],
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.heap.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    pub(super) fn ensure_payload_capacity(&mut self, n: usize) {
        if self.by_payload.len() < n {
            self.by_payload.resize(n, usize::MAX);
        }
    }

    pub(super) fn peak(&self) -> Option<&HeapEntry<P>> {
        self.heap.first().map(|&i| &self.entries[i])
    }

    pub(super) fn push(&mut self, priority: P, payload: u32) {
        let slot = crate::index(payload);
        self.ensure_payload_capacity(slot + 1);
        let ei = self.by_payload[slot];
        if ei != usize::MAX {
            self.entries[ei].priority = priority;
            self.fix_idx(crate::index(self.entries[ei].idx_in_heap));
            return;
        }
        let ei = self.entries.len();
        self.entries.push(HeapEntry {
            priority,
            idx_in_heap: crate::mesh_id(self.heap.len()),
            payload,
        });
        self.by_payload[slot] = ei;
        self.heap.push(ei);
        self.sift_up(self.heap.len() - 1);
    }

    pub(super) fn remove_payload(&mut self, payload: u32) -> bool {
        let Some(&ei) = self.by_payload.get(crate::index(payload)) else {
            return false;
        };
        if ei == usize::MAX {
            return false;
        }
        self.remove_at(crate::index(self.entries[ei].idx_in_heap));
        true
    }

    #[cfg(test)]
    fn pop(&mut self) -> Option<HeapEntry<P>> {
        if self.heap.is_empty() {
            return None;
        }
        let ei = self.heap[0];
        self.remove_at(0);
        Some(self.entries[ei].clone())
    }

    fn remove_at(&mut self, idx: usize) {
        let last = self.heap.len() - 1;
        if idx != last {
            self.swap_idx(idx, last);
        }
        let ei = self.heap.pop().expect("removal requires an occupied slot");
        self.by_payload[crate::index(self.entries[ei].payload)] = usize::MAX;
        if idx < self.heap.len() {
            self.fix_idx(idx);
        }
    }

    fn fix_idx(&mut self, idx: usize) {
        if idx > 0 && self.less_or_eq(idx, Self::parent(idx)) {
            // May need sift up if smaller than parent (use < for strict)
            if self.less(idx, Self::parent(idx)) {
                self.sift_up(idx);
                return;
            }
        }
        self.sift_down(idx);
    }

    fn sift_up(&mut self, mut child: usize) {
        while child > 0 {
            let parent = Self::parent(child);
            if !self.less(child, parent) {
                break;
            }
            self.swap_idx(child, parent);
            child = parent;
        }
    }

    fn sift_down(&mut self, mut root: usize) {
        let len = self.heap.len();
        loop {
            let left = Self::left(root);
            if left >= len {
                break;
            }
            let right = Self::right(root);
            // No right child: left wins without comparison.
            let smallest = if right >= len || self.less_or_eq(left, right) {
                left
            } else {
                right
            };
            if !self.less(smallest, root) {
                break;
            }
            self.swap_idx(root, smallest);
            root = smallest;
        }
    }

    fn less(&self, i: usize, j: usize) -> bool {
        self.prio(i).cmp(self.prio(j)) == Ordering::Less
    }

    fn less_or_eq(&self, i: usize, j: usize) -> bool {
        matches!(
            self.prio(i).cmp(self.prio(j)),
            Ordering::Less | Ordering::Equal
        )
    }

    fn prio(&self, heap_idx: usize) -> &P {
        &self.entries[self.heap[heap_idx]].priority
    }

    fn swap_idx(&mut self, a: usize, b: usize) {
        self.heap.swap(a, b);
        let ea = self.heap[a];
        let eb = self.heap[b];
        self.entries[ea].idx_in_heap = crate::mesh_id(a);
        self.entries[eb].idx_in_heap = crate::mesh_id(b);
    }

    #[inline]
    fn parent(i: usize) -> usize {
        (i - 1) / 2
    }
    #[inline]
    fn left(i: usize) -> usize {
        i * 2 + 1
    }
    #[inline]
    fn right(i: usize) -> usize {
        i * 2 + 2
    }

    #[cfg(test)]
    fn is_heap(&self) -> bool {
        for i in 1..self.heap.len() {
            let p = Self::parent(i);
            if self.less(i, p) {
                return false;
            }
        }
        for (hi, &ei) in self.heap.iter().enumerate() {
            if crate::index(self.entries[ei].idx_in_heap) != hi {
                return false;
            }
        }
        true
    }
}

impl<P: Ord + Clone> Default for IndexedHeap<P> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{CollapseSpec, CollapseType};

    #[test]
    fn collapse_entries_fit_two_per_cache_line() {
        let bytes = std::mem::size_of::<HeapEntry<CollapseSpec>>();
        assert!(bytes <= 32, "collapse entry grew to {bytes} bytes");
    }

    #[test]
    fn removed_payload_can_be_requeued_after_a_swap() {
        let mut heap = IndexedHeap::new();
        heap.push(1, 0);
        heap.push(2, 1);
        heap.push(3, 2);
        assert!(heap.remove_payload(0));
        assert!(!heap.remove_payload(0));
        heap.push(0, 2);
        heap.push(4, 0);
        assert_eq!(heap.pop().map(|entry| entry.payload), Some(2));
        assert_eq!(heap.pop().map(|entry| entry.payload), Some(1));
        assert_eq!(heap.pop().map(|entry| entry.payload), Some(0));
        assert!(heap.is_empty());
    }

    #[test]
    fn push_pop_sorted() {
        let mut h = IndexedHeap::new();
        for (i, t) in [3.0, 1.0, 2.0, 0.5].iter().enumerate() {
            h.push(
                CollapseSpec::new(0, CollapseType::TriangleCollapse, *t),
                crate::mesh_id(i),
            );
        }
        assert!(h.is_heap());
        let mut times = Vec::new();
        while let Some(e) = h.pop() {
            times.push(e.priority.time);
        }
        assert_eq!(times, vec![0.5, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn equal_keys_stable_heap_property() {
        let mut h = IndexedHeap::new();
        let p = CollapseSpec::new(0, CollapseType::TriangleCollapse, 1.0);
        h.push(p, 0);
        h.push(p, 1);
        h.push(p, 2);
        assert!(h.is_heap());
        assert_eq!(h.len(), 3);
    }
}
