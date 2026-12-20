//! Weighted supporting line of a wavefront edge.
//!
//! Upstream: `surf/src/WavefrontSupportingLine.h` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.

use crate::geometry::Point2;

/// Below this sine the supporting-line solve amplifies errors by at least 1e4.
pub(super) const LINE_SIN_DEGENERATE: f64 = 1e-4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Domain {
    Bounded,
    Unbounded,
}

/// Line through two input points with multiplicative weight speed.
///
/// Normal points left of directed edge (u → v) and has length `weight`
/// (unit normal × weight). Offset at time `t` is translation by `t * normal`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SupportingLine {
    /// Point on the line at t=0.
    pub point: Point2,
    /// Direction u → v (not necessarily unit).
    pub direction: Point2,
    /// Normal speed of the moving line.
    pub weight: f64,
    /// Unit normal (left of direction).
    pub normal_unit: Point2,
    /// `normal_unit * weight` — velocity of the supporting line.
    pub normal: Point2,
}

impl SupportingLine {
    // Short, translated input segments lose precision when subtracting
    // endpoints. Bound cancellation in the two products of the cross
    // separately so an explicitly nonzero rise against a level edge survives.
    pub(crate) fn parallel_within_roundoff(self, other: Self) -> bool {
        let u = self.direction;
        let v = other.direction;
        let xy = u.x * v.y;
        let yx = u.y * v.x;
        let uncertainty =
            |line: Self, d: Point2| (line.point.x * d.y).abs() + (line.point.y * d.x).abs();
        let cross = xy - yx;
        cross == 0.
            || (xy * yx > 0.
                && cross.abs()
                    <= f64::EPSILON
                        * (uncertainty(self, v) + uncertainty(other, u) + xy.abs() + yx.abs()))
    }

    /// Constructs a moving line from an anchor and a nonzero direction.
    pub(crate) fn from_point_dir(point: Point2, direction: Point2, weight: f64) -> Option<Self> {
        let len = direction.x.hypot(direction.y);
        if !(len > 0.0 && weight.is_finite() && weight > 0.0) {
            return None;
        }
        let normal_unit = Point2::new(-direction.y / len, direction.x / len);
        let normal = Point2::new(normal_unit.x * weight, normal_unit.y * weight);
        Some(Self {
            point,
            direction,
            weight,
            normal_unit,
            normal,
        })
    }

    /// Uses the directed segment as the initial line, rejecting coincident endpoints.
    pub(crate) fn from_segment(u: Point2, v: Point2, weight: f64) -> Option<Self> {
        Self::from_point_dir(u, Point2::new(v.x - u.x, v.y - u.y), weight)
    }

    /// Line origin at time t (point translated by t*normal); direction unchanged.
    pub(crate) fn point_at(self, t: f64) -> Point2 {
        Point2::new(
            self.point.x + t * self.normal.x,
            self.point.y + t * self.normal.y,
        )
    }

    /// Evaluate signed distance orientation of point vs line at time 0.
    pub(crate) fn orientation_point(self, p: Point2) -> f64 {
        // cross(direction, p - point)
        let dx = p.x - self.point.x;
        let dy = p.y - self.point.y;
        self.direction.x * dy - self.direction.y * dx
    }
}

/// Intersect two lines given as point+direction. Returns None if parallel.
pub(crate) fn intersect_lines(p0: Point2, d0: Point2, p1: Point2, d1: Point2) -> Option<Point2> {
    // p0 + s d0 = p1 + u d1
    // s d0x - u d1x = p1x - p0x
    // s d0y - u d1y = p1y - p0y
    let det = d0.x * d1.y - d0.y * d1.x;
    if det == 0.0 {
        return None;
    }
    let rhsx = p1.x - p0.x;
    let rhsy = p1.y - p0.y;
    let s = (rhsx * d1.y - rhsy * d1.x) / det;
    Some(Point2::new(p0.x + s * d0.x, p0.y + s * d0.y))
}

/// C++ `compute_velocity` + `make_vertex` `pos_zero`.
///
/// Intersecting lines: t=0 intersection and constant velocity.
/// Parallel same-direction: common normal; `pos_zero = pos - time * normal`.
pub(crate) fn wavefront_vertex_motion(
    a: SupportingLine,
    b: SupportingLine,
    pos: Point2,
    time: f64,
    domain: Domain,
) -> (Point2, Point2) {
    #[expect(
        clippy::float_cmp,
        reason = "Only unit-speed successors use the parallel limit"
    )]
    let parallel = domain == Domain::Bounded
        && time > 0.
        && a.weight == 1.
        && b.weight == 1.
        && a.parallel_within_roundoff(b);
    if !parallel {
        if let Some(motion) = intersection_velocity(a, b, domain) {
            return motion;
        }
    }
    // orientation(a.dir, perp_cw(b.dir)) < 0 ⇔ a·b > 0 ⇔ same direction
    let dot = a.direction.x * b.direction.x + a.direction.y * b.direction.y;
    if dot > 0.0 {
        let vel = a.normal;
        (Point2::new(pos.x - time * vel.x, pos.y - time * vel.y), vel)
    } else {
        (pos, Point2::new(0.0, 0.0))
    }
}

/// Differentiate the two moving-line equations instead of subtracting
/// world-space intersections. Keep upstream's offset-one evaluation for
/// well-conditioned weighted and unbounded sectors (including bevels).
pub(crate) fn intersection_velocity(
    a: SupportingLine,
    b: SupportingLine,
    domain: Domain,
) -> Option<(Point2, Point2)> {
    let p0 = intersect_lines(a.point, a.direction, b.point, b.direction)?;
    let (u, v) = (a.normal_unit, b.normal_unit);
    let near_parallel = (u.x * v.y - u.y * v.x).abs() < LINE_SIN_DEGENERATE;
    let dot = u.x * v.x + u.y * v.y;
    #[expect(
        clippy::float_cmp,
        reason = "Equal-speed and unit-speed formulas require exact input weights"
    )]
    let vel = if domain == Domain::Bounded && a.weight == 1.0 && b.weight == 1.0 && dot == 0.0 {
        // At a right angle the velocity is the sum of perpendicular unit
        // normals. Rotate the first one so cancelling components stay zero
        // even when the edges have different lengths.
        let turn = (u.x * v.y - u.y * v.x).signum();
        Point2::new(u.x - turn * u.y, u.y + turn * u.x)
    } else if near_parallel && dot > 0.0 && a.weight == b.weight {
        // The sum of normals has dot product 1 + cos(theta) with
        // each normal. This avoids a small divisor for like directions.
        let scale = a.weight / (1.0 + dot);
        Point2::new((u.x + v.x) * scale, (u.y + v.y) * scale)
    } else if near_parallel || (domain == Domain::Bounded && a.weight == 1.0 && b.weight == 1.0) {
        intersect_lines(a.normal, a.direction, b.normal, b.direction)?
    } else {
        let p1 = intersect_lines(a.point_at(1.0), a.direction, b.point_at(1.0), b.direction)?;
        Point2::new(p1.x - p0.x, p1.y - p0.y)
    };
    if !vel.x.is_finite() || !vel.y.is_finite() {
        return None;
    }
    Some((p0, vel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_square_edge_normal() {
        let s = SupportingLine::from_segment(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0), 1.0)
            .unwrap();
        // Left of bottom edge is +y
        assert!((s.normal_unit.x).abs() < 1e-15);
        assert!((s.normal_unit.y - 1.0).abs() < 1e-15);
    }

    #[test]
    fn parallel_same_dir_uses_normal() {
        let a = SupportingLine::from_segment(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0), 1.0)
            .unwrap();
        let b = SupportingLine::from_segment(Point2::new(0.0, 2.0), Point2::new(1.0, 2.0), 1.0)
            .unwrap();
        let pos = Point2::new(0.5, 1.0);
        let (p0, vel) = wavefront_vertex_motion(a, b, pos, 1.0, Domain::Bounded);
        assert!((vel.x).abs() < 1e-12);
        assert!((vel.y - 1.0).abs() < 1e-12);
        assert!((p0.y - 0.0).abs() < 1e-12);
    }

    #[test]
    fn perpendicular_intersection() {
        let a = SupportingLine::from_segment(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0), 1.0)
            .unwrap();
        let b = SupportingLine::from_segment(Point2::new(0.0, 0.0), Point2::new(0.0, 1.0), 1.0)
            .unwrap();
        let (p, v) = intersection_velocity(a, b, Domain::Bounded).unwrap();
        assert!((p.x).abs() < 1e-12 && (p.y).abs() < 1e-12);
        // Both normals: a→(0,1), b→(-1,0); intersection moves NW
        assert!(v.x < 0.0 && v.y > 0.0);
    }
}
