//! Collapse specification and priority order.
//!
//! Upstream: `surf/src/CollapseSpec.h` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.
//!
//! **Enum discriminant order IS the priority order** (lower = earlier).
//! `FACE_HAS_INFINITELY_FAST_VERTEX_WEIGHTED` sits after `SPLIT_OR_FLIP_REFINE`,
//! not next to the opposing infinite-speed case.

use std::cmp::Ordering;

/// Upstream `EdgeCollapseType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i16)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum EdgeCollapseType {
    /// No collapse has been computed.
    Undefined = 1,
    /// The edge collapsed before the current time.
    Past,
    /// The edge has a scheduled collapse.
    Future,
    /// The endpoints coincide throughout their motion.
    Always,
    /// The endpoints never meet.
    Never,
}

/// Upstream `CollapseType` — source order is priority order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i16)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum CollapseType {
    /// No event has been computed.
    Undefined = 1,
    /// Opposing edges cause instantaneous motion.
    FaceHasInfinitelyFastVertexOpposing = 2,
    /// All three triangle vertices meet.
    TriangleCollapse = 3,
    /// A constrained side shrinks to a point.
    ConstraintCollapse = 4,
    /// An internal triangulation edge collapses.
    SpokeCollapse = 5,
    /// Refinement must distinguish a split from a flip.
    SplitOrFlipRefine = 6,
    /// Unequal weights cause instantaneous motion.
    FaceHasInfinitelyFastVertexWeighted = 7,
    /// A vertex crosses an internal edge.
    VertexMovesOverSpoke = 8,
    /// The counterclockwise vertex leaves the convex hull.
    CcwVertexLeavesCh = 9,
    /// The candidate event is invalid.
    InvalidEvent = 10,
    /// The triangle has no scheduled event.
    Never = 11,
}

impl CollapseType {
    /// Event kinds included in propagation statistics, in priority order.
    pub const ALL_COUNTED: [CollapseType; 9] = [
        CollapseType::FaceHasInfinitelyFastVertexOpposing,
        CollapseType::TriangleCollapse,
        CollapseType::ConstraintCollapse,
        CollapseType::SpokeCollapse,
        CollapseType::SplitOrFlipRefine,
        CollapseType::FaceHasInfinitelyFastVertexWeighted,
        CollapseType::VertexMovesOverSpoke,
        CollapseType::CcwVertexLeavesCh,
        CollapseType::InvalidEvent,
    ];

    /// Whether this event identifies a particular triangle side.
    #[inline]
    pub fn requires_relevant_edge(self) -> bool {
        matches!(
            self,
            CollapseType::FaceHasInfinitelyFastVertexWeighted
                | CollapseType::ConstraintCollapse
                | CollapseType::SpokeCollapse
                | CollapseType::SplitOrFlipRefine
                | CollapseType::VertexMovesOverSpoke
                | CollapseType::CcwVertexLeavesCh
        )
    }

    /// Whether the queue needs an additional tie breaker.
    #[inline]
    pub fn requires_secondary_key(self) -> bool {
        matches!(
            self,
            CollapseType::FaceHasInfinitelyFastVertexWeighted | CollapseType::VertexMovesOverSpoke
        )
    }
}

/// Fast-kernel collapse key (f64 time). Robust mode uses a parallel exact key.
#[derive(Debug, Clone, Copy)]
pub struct CollapseSpec {
    /// Component used for event ordering.
    pub component: i32,
    /// Kind of scheduled event.
    pub type_: CollapseType,
    /// Wavefront time of the event.
    pub time: f64,
    /// Local triangle side, or `-1` when no side applies.
    pub relevant_edge: i8,
    /// Tie breaker for simultaneous events of the same kind.
    pub secondary_key: f64,
}

impl CollapseSpec {
    pub(crate) fn side(self) -> usize {
        usize::try_from(self.relevant_edge).unwrap_or(usize::MAX)
    }

    /// Marks a triangle as having no scheduled collapse.
    pub fn never(component: i32) -> Self {
        Self {
            component,
            type_: CollapseType::Never,
            time: f64::INFINITY,
            relevant_edge: -1,
            secondary_key: 0.0,
        }
    }

    /// Schedules an event without a side or secondary key.
    pub fn new(component: i32, type_: CollapseType, time: f64) -> Self {
        debug_assert!(!type_.requires_relevant_edge(), "{type_:?} requires a side");
        Self {
            component,
            type_,
            time,
            relevant_edge: -1,
            secondary_key: 0.0,
        }
    }

    /// Schedules an event on a particular triangle side.
    pub fn with_edge(component: i32, type_: CollapseType, time: f64, edge: i8) -> Self {
        debug_assert!(
            type_.requires_relevant_edge(),
            "unexpected side for {type_:?}"
        );
        debug_assert!(
            !type_.requires_secondary_key(),
            "missing tie breaker for {type_:?}"
        );
        debug_assert!((0..3).contains(&edge), "invalid side {edge}");
        Self {
            component,
            type_,
            time,
            relevant_edge: edge,
            secondary_key: 0.0,
        }
    }

    /// Schedules a side event with an explicit tie breaker.
    pub fn with_edge_secondary(
        component: i32,
        type_: CollapseType,
        time: f64,
        edge: i8,
        secondary_key: f64,
    ) -> Self {
        debug_assert!(
            type_.requires_relevant_edge(),
            "unexpected side for {type_:?}"
        );
        debug_assert!(
            type_.requires_secondary_key(),
            "unexpected tie breaker for {type_:?}"
        );
        debug_assert!((0..3).contains(&edge), "invalid side {edge}");
        Self {
            component,
            type_,
            time,
            relevant_edge: edge,
            secondary_key,
        }
    }

    /// Upstream compare: component ↑, time ↑, type ↑, `secondary_key` ↓.
    pub fn cmp_priority(&self, other: &Self) -> Ordering {
        debug_assert!(
            self.type_ != CollapseType::Undefined,
            "undefined left event: {self:?}"
        );
        debug_assert!(
            other.type_ != CollapseType::Undefined,
            "undefined right event: {other:?}"
        );

        if self.type_ == CollapseType::Never {
            return if other.type_ == CollapseType::Never {
                Ordering::Equal
            } else {
                Ordering::Greater
            };
        }
        if other.type_ == CollapseType::Never {
            return Ordering::Less;
        }

        match self.component.cmp(&other.component) {
            Ordering::Equal => {}
            o => return o,
        }

        match cmp_f64_exact(self.time, other.time) {
            Ordering::Equal => {}
            o => return o,
        }

        match self.type_.cmp(&other.type_) {
            Ordering::Equal => {}
            o => return o,
        }

        if self.type_.requires_secondary_key() {
            // Higher secondary_key is more important → reverse order.
            return cmp_f64_exact(other.secondary_key, self.secondary_key);
        }

        Ordering::Equal
    }
}

impl PartialEq for CollapseSpec {
    fn eq(&self, other: &Self) -> bool {
        self.cmp_priority(other) == Ordering::Equal
    }
}

impl Eq for CollapseSpec {}

impl PartialOrd for CollapseSpec {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CollapseSpec {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_priority(other)
    }
}

/// Total order on f64 matching exact NT equality for finite values; NaN is largest.
fn cmp_f64_exact(a: f64, b: f64) -> Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_is_largest() {
        let n = CollapseSpec::never(0);
        let t = CollapseSpec::new(0, CollapseType::TriangleCollapse, 1.0);
        assert!(t < n);
        assert_eq!(n.cmp(&CollapseSpec::never(0)), Ordering::Equal);
    }

    #[test]
    fn component_before_time() {
        let a = CollapseSpec::new(0, CollapseType::TriangleCollapse, 5.0);
        let b = CollapseSpec::new(1, CollapseType::TriangleCollapse, 0.0);
        assert!(a < b);
    }

    #[test]
    fn type_order_matches_upstream() {
        assert!(CollapseType::FaceHasInfinitelyFastVertexOpposing < CollapseType::TriangleCollapse);
        assert!(
            CollapseType::SplitOrFlipRefine < CollapseType::FaceHasInfinitelyFastVertexWeighted
        );
        assert!(CollapseType::VertexMovesOverSpoke < CollapseType::CcwVertexLeavesCh);
    }

    #[test]
    fn secondary_key_descending() {
        let a =
            CollapseSpec::with_edge_secondary(0, CollapseType::VertexMovesOverSpoke, 1.0, 0, 10.0);
        let b =
            CollapseSpec::with_edge_secondary(0, CollapseType::VertexMovesOverSpoke, 1.0, 0, 3.0);
        // Higher secondary key first
        assert!(a < b);
    }

    #[test]
    fn equal_events_remain_equal() {
        let a = CollapseSpec::new(0, CollapseType::TriangleCollapse, 1.0);
        let b = CollapseSpec::new(0, CollapseType::TriangleCollapse, 1.0);
        assert_eq!(a.cmp(&b), Ordering::Equal);
    }
}
