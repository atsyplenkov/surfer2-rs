//! Leftover-face collapse after a split.
//!
//! C++ fires a second same-time event that stops the leftover constraint
//! endpoint. The override applies only to the two-constraint leftover;
//! three-constraint leftovers `TriangleCollapse` later, and one-constraint
//! input is not this policy.

use crate::event::CollapseType;
use crate::wavefront::supporting_line::{SupportingLine, LINE_SIN_DEGENERATE};

/// How a just-born split successor moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SuccessorMotion {
    /// Well-conditioned intersection, including exact same-direction parallels
    /// that share a common normal.
    Finite,
    /// Supporting lines do not meet (opposing parallel / missing intersection).
    NonIntersecting,
    /// Intersection is non-finite or the supporting-line pair is poorly
    /// conditioned. Not a speed cap.
    Degenerate,
}

/// Scheduling / residual decision for a leftover face after a split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftoverSchedule {
    LeaveNatural,
    CollapseNow,
    /// Two-constraint degenerate: compute the natural collapse, then decide.
    ComputeNatural,
    /// Override is defined only for two-constraint leftovers.
    Unsupported,
}

/// Classify successor motion from the two supporting lines of the child.
///
/// Well-conditioned pairs (`|sin θ| ≥ 1e-4`) are `Finite`.
/// A finite (even huge) intersection of a poorly-conditioned pair is
/// `Degenerate`. Only exact parallels use the same-direction `Finite`
/// or opposing `NonIntersecting` rule.
pub(crate) fn classify_successor_motion(a: SupportingLine, b: SupportingLine) -> SuccessorMotion {
    let la = a.direction.x.hypot(a.direction.y);
    let lb = b.direction.x.hypot(b.direction.y);
    if !(la > 0.0 && lb > 0.0) {
        return SuccessorMotion::Degenerate;
    }
    let det = a.direction.x * b.direction.y - a.direction.y * b.direction.x;
    let sin_abs = det.abs() / (la * lb);
    if !sin_abs.is_finite() {
        return SuccessorMotion::Degenerate;
    }
    if sin_abs >= LINE_SIN_DEGENERATE {
        return SuccessorMotion::Finite;
    }
    let dot = a.direction.x * b.direction.x + a.direction.y * b.direction.y;
    if det != 0.0 {
        SuccessorMotion::Degenerate
    } else if dot > 0.0 {
        SuccessorMotion::Finite
    } else {
        SuccessorMotion::NonIntersecting
    }
}

/// Complete first-stage decision: no collapse, collapse now, or compute natural.
pub(crate) fn leftover_schedule(
    constraint_count: usize,
    motion: SuccessorMotion,
) -> LeftoverSchedule {
    match constraint_count {
        // 3-const stays natural (CollapseNow ate the far endpoint's
        // outgoing ridge). `schedule_leftover_collapse` still emits a
        // DCEL spoke when motion is NonIntersecting.
        3 => LeftoverSchedule::LeaveNatural,
        2 => match motion {
            SuccessorMotion::Finite => LeftoverSchedule::LeaveNatural,
            SuccessorMotion::NonIntersecting => LeftoverSchedule::CollapseNow,
            SuccessorMotion::Degenerate => LeftoverSchedule::ComputeNatural,
        },
        _ => LeftoverSchedule::Unsupported,
    }
}

/// Resolve [`LeftoverSchedule::ComputeNatural`] against the natural collapse type.
pub(crate) fn leftover_resolve(
    constraint_count: usize,
    motion: SuccessorMotion,
    natural: CollapseType,
) -> LeftoverSchedule {
    match leftover_schedule(constraint_count, motion) {
        LeftoverSchedule::ComputeNatural if natural == CollapseType::Never => {
            LeftoverSchedule::CollapseNow
        }
        LeftoverSchedule::ComputeNatural => LeftoverSchedule::LeaveNatural,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Point2;
    use crate::wavefront::supporting_line::{intersection_velocity, Domain};

    fn line(u: [f64; 2], v: [f64; 2], weight: f64) -> SupportingLine {
        SupportingLine::from_segment(Point2::from_array(u), Point2::from_array(v), weight).unwrap()
    }

    #[test]
    fn perpendicular_is_finite() {
        let a = line([0.0, 0.0], [1.0, 0.0], 1.0);
        let b = line([0.0, 0.0], [0.0, 1.0], 1.0);
        assert_eq!(classify_successor_motion(a, b), SuccessorMotion::Finite);
    }

    #[test]
    fn weighted_but_well_conditioned_is_finite() {
        let a = line([0.0, 0.0], [1.0, 0.0], 1e5);
        let b = line([0.0, 0.0], [0.0, 1.0], 1e5);
        assert_eq!(classify_successor_motion(a, b), SuccessorMotion::Finite);
    }

    #[test]
    fn weight_above_velocity_cap_stays_finite() {
        let a = line([0.0, 0.0], [1.0, 0.0], 1e7);
        let b = line([0.0, 0.0], [0.0, 1.0], 1e7);
        assert_eq!(classify_successor_motion(a, b), SuccessorMotion::Finite);
    }

    #[test]
    fn same_direction_parallel_is_finite() {
        let a = line([0.0, 0.0], [1.0, 0.0], 1.0);
        let b = line([0.0, 2.0], [1.0, 2.0], 1.0);
        assert_eq!(classify_successor_motion(a, b), SuccessorMotion::Finite);
    }

    #[test]
    fn opposing_parallel_is_non_intersecting() {
        let a = line([0.0, 0.0], [1.0, 0.0], 1.0);
        let b = line([1.0, 1.0], [0.0, 1.0], 1.0);
        assert_eq!(
            classify_successor_motion(a, b),
            SuccessorMotion::NonIntersecting
        );
    }

    #[test]
    fn nearly_parallel_is_degenerate() {
        let a = line([0.0, 0.0], [1.0, 0.0], 1.0);
        let b = line([0.0, 1.0], [1.0, 1.0 + 1e-5], 1.0);
        assert_eq!(classify_successor_motion(a, b), SuccessorMotion::Degenerate);
    }

    #[test]
    fn opposing_poorly_conditioned_is_weight_independent() {
        // |sin θ| ≈ 5e-5, opposing, finite intersection. Weight must not
        // flip Degenerate (unit) to NonIntersecting (via the 1e6 cap).
        for w in [1.0, 100.0] {
            let a = line([0.0, 0.0], [1.0, 0.0], w);
            let b = line([1.0, 1.0], [0.0, 1.0 + 5e-5], w);
            assert_eq!(
                classify_successor_motion(a, b),
                SuccessorMotion::Degenerate,
                "weight={w}"
            );
        }
        for w in [1.0, 100.0] {
            let a = line([0.0, 0.0], [1.0, 0.0], w);
            let b = line([1.0, 1.0], [0.0, 1.0 + 1e-7], w);
            assert_eq!(
                classify_successor_motion(a, b),
                SuccessorMotion::Degenerate,
                "finite intersection weight={w}"
            );
            let (_, velocity) = intersection_velocity(a, b, Domain::Bounded).unwrap();
            assert!((velocity.x / w + 2e7).abs() < 1.0);
        }
    }

    #[test]
    fn leftover_schedule_and_resolve_table() {
        use CollapseType::*;
        use LeftoverSchedule::*;
        use SuccessorMotion::*;
        let cases = [
            (3, Finite, TriangleCollapse, LeaveNatural, LeaveNatural),
            (3, Degenerate, Never, LeaveNatural, LeaveNatural),
            (3, NonIntersecting, Never, LeaveNatural, LeaveNatural),
            (2, Degenerate, Never, ComputeNatural, CollapseNow),
            (
                2,
                NonIntersecting,
                ConstraintCollapse,
                CollapseNow,
                CollapseNow,
            ),
            (2, NonIntersecting, Never, CollapseNow, CollapseNow),
            (2, Finite, ConstraintCollapse, LeaveNatural, LeaveNatural),
            (2, Finite, Never, LeaveNatural, LeaveNatural),
            (
                2,
                Degenerate,
                ConstraintCollapse,
                ComputeNatural,
                LeaveNatural,
            ),
            (1, Degenerate, Never, Unsupported, Unsupported),
            (1, NonIntersecting, Never, Unsupported, Unsupported),
            (0, Finite, Never, Unsupported, Unsupported),
        ];
        for (n, motion, natural, want_sched, want_resolved) in cases {
            assert_eq!(
                leftover_schedule(n, motion),
                want_sched,
                "schedule nconst={n} motion={motion:?}"
            );
            assert_eq!(
                leftover_resolve(n, motion, natural),
                want_resolved,
                "resolve nconst={n} motion={motion:?} natural={natural:?}"
            );
        }
    }
}
