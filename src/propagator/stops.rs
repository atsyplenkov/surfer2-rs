//! Co-timed stop links, in the order in which the vertices stopped.

use super::{Point2, Propagator};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub(super) struct StopIndex {
    cells: BTreeSet<(i64, i64, usize)>,
    indexed: usize,
}

impl StopIndex {
    pub(super) fn clear(&mut self) {
        self.cells.clear();
        self.indexed = 0;
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "Floor selects a grid cell; extreme coordinates saturate at the grid limits"
)]
fn cell(p: Point2, width: f64) -> (i64, i64) {
    ((p.x / width).floor() as i64, (p.y / width).floor() as i64)
}

impl Propagator {
    pub(super) fn seal_stops(&mut self, time: f64) {
        let tolerance = self.stop_tolerance();
        let width = 2. * tolerance;
        let ids = &self.kt.seal_candidates;
        let index = &mut self.stops;
        if index.indexed == ids.len() && self.kt.amended_stops.is_empty() {
            return;
        }
        let mut changed = Vec::new();
        for (id, old) in self.kt.amended_stops.drain(..) {
            let (x, y) = cell(old, width);
            if let Some(key) = index
                .cells
                .range((x, y, 0)..=(x, y, usize::MAX))
                .find(|&&(_, _, i)| ids[i] == id)
                .copied()
            {
                index.cells.remove(&key);
                changed.push(key.2);
            }
        }

        let stop = |i: usize| {
            let v = &self.kt.vertices[ids[i]];
            let t = v.time_stop?;
            if (t - time).abs() <= 1e-9 * (1. + time.abs()) {
                v.pos_stop
            } else {
                None
            }
        };
        // A head-to-head link fills each empty side independently. Keep
        // only its first partner in the original nested-loop order, even
        // if many stops share one point or an earlier stop has moved.
        let mut links = BTreeMap::new();
        for i in changed.into_iter().chain(index.indexed..ids.len()) {
            let Some(p) = stop(i) else { continue };
            let (x, y) = cell(p, width);
            for col in x.saturating_sub(1)..=x.saturating_add(1) {
                let first = (col, y.saturating_sub(1), 0);
                let last = (col, y.saturating_add(1), usize::MAX);
                for &(_, _, j) in index.cells.range(first..=last) {
                    if stop(j).is_some_and(|q| p.distance_to(q) <= tolerance) {
                        let (early, late) = (i.min(j), i.max(j));
                        for (slot, other) in [((early, 1), late), ((late, 0), early)] {
                            let first = links.entry(slot).or_insert(other);
                            *first = other.min(*first);
                        }
                    }
                }
            }
            index.cells.insert((x, y, i));
        }
        index.indexed = ids.len();

        for ((i, side), j) in links {
            self.kt.vertices[ids[i]].next_vertex[side].get_or_insert(ids[j]);
        }
    }
}
