//! Collapse-event prediction for the kinetic triangulation.
//!
//! Upstream: `surf/src/KineticTriangle.*` `compute_collapse` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.

use crate::error::PropagationError;
use crate::event::{CollapseSpec, CollapseType};
use crate::geometry::Point2;
use crate::numeric::RootFormula;
use crate::triangulation::kinetic::event_side;
use crate::triangulation::kinetic::{ccw, cw, KineticTriangle, KineticTriangulation};
use crate::wavefront::edge::{compute_edge_collapse_f64, EdgeCollapseSpec, WavefrontEdge};
use crate::wavefront::supporting_line::{intersect_lines, SupportingLine};
use crate::wavefront::vertex::{InfiniteSpeedType, WavefrontVertex};

pub(crate) fn compute_collapse(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    time_now: f64,
) -> Result<CollapseSpec, PropagationError> {
    if let Some(c) = t.collapse_cache {
        return Ok(c);
    }
    if t.is_dead || t.is_dying {
        return Ok(CollapseSpec::never(t.component));
    }

    // Infinite speed check
    let mut inf = InfiniteSpeedType::None;
    for &vid in t.vertices.iter().flatten() {
        if let Some(v) = kt.vertices.get(vid) {
            match v.infinite_speed {
                InfiniteSpeedType::Opposing => {
                    inf = InfiniteSpeedType::Opposing;
                    break;
                }
                InfiniteSpeedType::Weighted => inf = InfiniteSpeedType::Weighted,
                InfiniteSpeedType::None => {}
            }
        }
    }
    if inf == InfiniteSpeedType::Opposing {
        return Ok(CollapseSpec::new(
            t.component,
            CollapseType::FaceHasInfinitelyFastVertexOpposing,
            time_now,
        ));
    }
    if inf == InfiniteSpeedType::Weighted {
        // Pick constrained edge with max weight
        let mut best_edge = -1i8;
        let mut best_w = f64::NEG_INFINITY;
        for (s, &edge) in t.wavefronts.iter().enumerate() {
            if let Some(eid) = edge {
                if let Some(e) = kt.edges.get(eid) {
                    let w = e.supporting_line.weight;
                    if w > best_w {
                        best_w = w;
                        best_edge = event_side(s);
                    }
                }
            }
        }
        if best_edge >= 0 {
            return Ok(CollapseSpec::with_edge_secondary(
                t.component,
                CollapseType::FaceHasInfinitelyFastVertexWeighted,
                time_now,
                best_edge,
                best_w,
            ));
        }
        return Ok(CollapseSpec::new(
            t.component,
            CollapseType::InvalidEvent,
            time_now,
        ));
    }

    // Count constraints
    let mut n_const = 0;
    let mut const_sides = [false; 3];
    for (s, is_const) in const_sides.iter_mut().enumerate() {
        if t.wavefronts[s].is_some() {
            *is_const = true;
            n_const += 1;
        }
    }

    let unbounded = t.is_unbounded
        || kt
            .infinite_vertex
            .is_some_and(|inf| t.vertices.contains(&Some(inf)));
    if unbounded {
        return Ok(compute_unbounded_fast(kt, t, time_now));
    }

    match n_const {
        3 => {
            // C++ compute_collapse_bounded_constrained_3: 3-const is always
            // a triangle collapse (asserts all three edges collapse together).
            let mut time = time_now;
            let mut best = -1.0;
            for s in 0..3 {
                if let Some(tc) = constraint_collapse_time(kt, t, s, time_now) {
                    // The slow pair's time quotient can lose many digits.
                    // Use the fastest closing side to evaluate the common root.
                    let edge = &kt.edges[t.wavefronts[s].expect("all three sides are constrained")];
                    let [a, b] = edge.endpoints.map(|id| kt.vertices[id].velocity);
                    let speed = (a.x - b.x).abs().max((a.y - b.y).abs());
                    if tc.is_finite() && speed > best {
                        best = speed;
                        time = tc;
                    }
                }
            }
            Ok(CollapseSpec::new(
                t.component,
                CollapseType::TriangleCollapse,
                time,
            ))
        }
        2 => Ok(collapse_bounded_constrained_2(kt, t, time_now)),
        1 => Ok(collapse_bounded_constrained_1(kt, t, time_now)),
        0 => compute_flip_event_fast(kt, t, time_now),
        _ => Ok(CollapseSpec::never(t.component)),
    }
}

fn collapse_bounded_constrained_2(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    time_now: f64,
) -> CollapseSpec {
    let mut specs = Vec::new();
    for s in 0..3 {
        if t.wavefronts[s].is_none() {
            continue;
        }
        if let Some(tc) = constraint_collapse_time(kt, t, s, time_now) {
            specs.push(CollapseSpec::with_edge(
                t.component,
                CollapseType::ConstraintCollapse,
                tc,
                event_side(s),
            ));
        }
    }
    let tip = t
        .wavefronts
        .iter()
        .position(Option::is_none)
        .expect("two constraints leave one free side");
    let a = &kt.vertices[t.vertex(ccw(tip))];
    let b = &kt.vertices[t.vertex(cw(tip))];
    let first_time = specs.iter().map(|s| s.time).fold(f64::INFINITY, f64::min);
    if first_time.is_finite()
        && kt.bounded_unit_speed()
        && parallel_flanks_meet(kt, a, b, first_time)
    {
        return CollapseSpec::new(t.component, CollapseType::TriangleCollapse, first_time);
    }
    let corner = &kt.vertices[t.vertex(tip)];
    match specs.len() {
        0 => {
            let inverted = signed_area_at(kt, t, time_now) < 0.;
            if kt.bounded_unit_speed() {
                for s in 0..3 {
                    if t.wavefronts[s].is_none() {
                        continue;
                    }
                    let a = &kt.vertices[t.vertex(ccw(s))];
                    let b = &kt.vertices[t.vertex(cw(s))];
                    if reflex_contact_at_birth(a, b, time_now) {
                        return CollapseSpec::with_edge(
                            t.component,
                            CollapseType::ConstraintCollapse,
                            time_now,
                            event_side(s),
                        );
                    }
                    if inverted
                        && a.velocity == b.velocity
                        && a.position_at(time_now) != b.position_at(time_now)
                    {
                        return CollapseSpec::never(t.component);
                    }
                }
            }
            if !inverted {
                return CollapseSpec::never(t.component);
            }
            // Both edges can appear to grow after a fast tip has
            // already passed a common stop within its birth time step.
            if kt.bounded_unit_speed() && meets_at_birth(corner, a, b, time_now) {
                return CollapseSpec::new(t.component, CollapseType::TriangleCollapse, time_now);
            }
            if both_constraints_growing(kt, t, time_now) {
                return CollapseSpec::never(t.component);
            }
            if kt.bounded_unit_speed() {
                if let Some(first) = first_flank_at_birth(corner, a, b, tip, time_now) {
                    return CollapseSpec::with_edge(
                        t.component,
                        CollapseType::ConstraintCollapse,
                        time_now,
                        event_side(first),
                    );
                }
            }
            CollapseSpec::new(t.component, CollapseType::TriangleCollapse, time_now)
        }
        1 => specs[0],
        _ => {
            let last_time = specs[0].time.max(specs[1].time);
            if last_time - first_time > 1e-15 * (1.0 + first_time.abs()) {
                let first = specs[0].min(specs[1]);
                if kt.bounded_unit_speed() && would_invert_neighbor(kt, t, first.side()) {
                    return CollapseSpec::never(t.component);
                }
                return first;
            }
            if kt.bounded_unit_speed() {
                if let Some(first) = tied_flank(corner, a, b, tip, first_time, last_time) {
                    return CollapseSpec::with_edge(
                        t.component,
                        CollapseType::ConstraintCollapse,
                        first_time,
                        event_side(first),
                    );
                }
            }
            CollapseSpec::new(t.component, CollapseType::TriangleCollapse, first_time)
        }
    }
}

fn meets_at_birth(
    corner: &WavefrontVertex,
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    time: f64,
) -> bool {
    let roundoff = crate::geometry::unit_speed_roundoff(time);
    let p = a.position_at(time);
    a.is_initial
        && b.is_initial
        && corner.is_fast()
        && corner.time_start.to_bits() == time.to_bits()
        && p.distance_to(b.position_at(time)) <= roundoff
        && p.distance_to(corner.position_at(time)) <= roundoff * corner.speed_bound()
}

// A fast tip can reach distinct flanks within one time ulp. Compare
// them at the earlier estimate, before either can pass the other.
fn tied_flank(
    corner: &WavefrontVertex,
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    tip: usize,
    first: f64,
    last: f64,
) -> Option<usize> {
    let initial = a.is_initial && b.is_initial;
    if !initial && !corner.is_fast() {
        return None;
    }
    let v = corner.velocity;
    let side = first_flank(a, b, tip, first, v);
    if side.is_some() || !initial || !corner.is_fast() {
        return side;
    }
    // If only the later estimate resolves the gap, its sign can be
    // reversed. The separation perpendicular to relative motion is
    // independent of time. Orient that axis along the tip's travel.
    first_flank(a, b, tip, last, v)?;
    let normal = Point2::new(b.velocity.y - a.velocity.y, a.velocity.x - b.velocity.x);
    let dot = v.x * normal.x + v.y * normal.y;
    if dot == 0. {
        return None;
    }
    let direction = Point2::new(normal.x * dot.signum(), normal.y * dot.signum());
    first_flank(a, b, tip, first, direction)
}

// Project the relative separation before rounding either flank to
// world coordinates. A tie is a point collapse only within that error.
fn first_flank(
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    tip: usize,
    time: f64,
    direction: Point2,
) -> Option<usize> {
    let delta = a.relative_position(b, time);
    let err = a.relative_error(b, time);
    let along = delta.x * direction.x + delta.y * direction.y;
    if along.abs() > err.x * direction.x.abs() + err.y * direction.y.abs() {
        Some(if along < 0. { cw(tip) } else { ccw(tip) })
    } else {
        None
    }
}

// A fast tip can already be past both flanks when evaluated at birth.
// The direction from its recorded start to their midpoint orders them
// by distance, so the farther constraint survives the first collapse.
fn first_flank_at_birth(
    corner: &WavefrontVertex,
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    tip: usize,
    time: f64,
) -> Option<usize> {
    if corner.is_initial
        || !a.is_initial
        || !b.is_initial
        || corner.time_start.to_bits() != time.to_bits()
    {
        return None;
    }
    let start = corner.pos_start;
    let p = a.position_at(time);
    let q = b.position_at(time);
    let reach = crate::geometry::unit_speed_roundoff(time) * corner.speed_bound();
    if start.distance_to(p).max(start.distance_to(q)) > reach {
        return None;
    }
    nearer_flank(a, b, tip, time, start)
}

pub(crate) fn nearer_flank(
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    tip: usize,
    time: f64,
    start: Point2,
) -> Option<usize> {
    let p = a.position_at(time);
    let q = b.position_at(time);
    let direction = Point2::new(
        (p.x - start.x) + (q.x - start.x),
        (p.y - start.y) + (q.y - start.y),
    );
    first_flank(a, b, tip, time, direction)
}

// The endpoints of a growing reflex edge may already touch at birth.
// Compare the recorded start before extrapolation can invert the sliver.
fn reflex_contact_at_birth(a: &WavefrontVertex, b: &WavefrontVertex, time: f64) -> bool {
    let (child, other) = if a.time_start > b.time_start {
        (a, b)
    } else {
        (b, a)
    };
    child.time_start.to_bits() == time.to_bits()
        && !child.is_initial
        && child.is_reflex_or_straight()
        && other.is_reflex_or_straight()
        && child.pos_start.distance_to(other.position_at(time))
            <= f64::EPSILON
                * (time * child.speed_bound() + child.pos_start.x.abs() + child.pos_start.y.abs())
}

// At a tip with collinear outer supports, a single edge collapse
// would leave a spurious corner between the two reflex flanks.
fn parallel_flanks_meet(
    kt: &KineticTriangulation,
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    time: f64,
) -> bool {
    let (Some(outgoing), Some(incoming)) = (a.incident_edges[1], b.incident_edges[0]) else {
        return false;
    };
    let left = kt.edges[outgoing].supporting_line;
    let right = kt.edges[incoming].supporting_line;
    let p = a.position_at(time);
    a.is_reflex_or_straight()
        && b.is_reflex_or_straight()
        && p.distance_to(b.position_at(time)) <= 2. * f64::EPSILON * (p.x.abs() + p.y.abs() + time)
        && left.parallel_within_roundoff(right)
        && left.normal.x * right.normal.x + left.normal.y * right.normal.y > 0.
}

// A two-constraint triangle transfers its surviving edge across its
// only spoke. If this would make a right turn with the neighbor's sole
// constraint, that triangle would immediately have negative area. Its
// split must happen first, even if the two times round in reverse order.
fn would_invert_neighbor(
    kt: &KineticTriangulation,
    triangle: &KineticTriangle,
    side: usize,
) -> bool {
    let Some(&id) = triangle.neighbors.iter().flatten().next() else {
        return false;
    };
    let mut edges = kt.triangles[id].wavefronts.iter().flatten();
    let (Some(&adjacent), None) = (edges.next(), edges.next()) else {
        return false;
    };
    let [a, b] = kt.edges[triangle.wavefronts[side].expect("the tested side is constrained")]
        .endpoints
        .map(|v| &kt.vertices[v]);
    let (Some(left), Some(right)) = (a.incident_edges[0], b.incident_edges[1]) else {
        return false;
    };
    if adjacent != left && adjacent != right {
        return false;
    }
    let u = kt.edges[left].supporting_line.direction;
    let v = kt.edges[right].supporting_line.direction;
    u.x * v.y < u.y * v.x
}

// After a flip, roundoff can reverse the orientation of a nearly collinear
// triangle. Two forward, lengthening wavefront edges rule out a point collapse.
fn both_constraints_growing(
    kt: &KineticTriangulation,
    triangle: &KineticTriangle,
    time: f64,
) -> bool {
    triangle.wavefronts.iter().flatten().all(|&id| {
        let edge = &kt.edges[id];
        let [a, b] = edge.endpoints.map(|v| &kt.vertices[v]);
        let (p, q) = edge_origins(kt, edge);
        let direction = edge.supporting_line.direction;
        let length = (q.x - p.x) * direction.x + (q.y - p.y) * direction.y;
        let growth = (b.velocity.x - a.velocity.x) * direction.x
            + (b.velocity.y - a.velocity.y) * direction.y;
        growth > 0.0 && growth.mul_add(time, length) > 0.0
    })
}

fn edge_origins(kt: &KineticTriangulation, e: &WavefrontEdge) -> (Point2, Point2) {
    let [a, b] = e.endpoints.map(|id| &kt.vertices[id]);
    // Nearly equal endpoint velocities amplify cancellation in both
    // differences of the time quotient. Reconstruct the two intersections
    // relative to their common support before rounding to world coordinates.
    if !(a.is_initial && b.is_initial) && kt.bounded_unit_speed() {
        let line = e.supporting_line;
        let origin = |v: &WavefrontVertex, side: usize| {
            if v.is_initial || v.angle == crate::wavefront::vertex::AngleType::Straight {
                return Some(Point2::new(
                    v.pos_zero.x - line.point.x,
                    v.pos_zero.y - line.point.y,
                ));
            }
            let other = kt.edges[v.incident_edges[side]?].supporting_line;
            let offset = Point2::new(other.point.x - line.point.x, other.point.y - line.point.y);
            intersect_lines(Point2::new(0., 0.), line.direction, offset, other.direction)
        };
        if let (Some(p), Some(q)) = (origin(a, 0), origin(b, 1)) {
            return (p, q);
        }
    }
    (a.pos_zero, b.pos_zero)
}

fn edge_collapse(kt: &KineticTriangulation, edge: &WavefrontEdge, now: f64) -> EdgeCollapseSpec {
    let [a, b] = edge.endpoints.map(|id| &kt.vertices[id]);
    let (p, q) = edge_origins(kt, edge);
    let result = compute_edge_collapse_f64(
        p,
        a.velocity,
        q,
        b.velocity,
        edge.supporting_line.direction,
        now,
    );
    if result.type_ == crate::event::EdgeCollapseType::Past
        && kt.bounded_unit_speed()
        && (a.time_start.to_bits() == now.to_bits() || b.time_start.to_bits() == now.to_bits())
        && now > 0.
    {
        let direction = edge.supporting_line.direction;
        let closing = (a.velocity.x - b.velocity.x) * direction.x
            + (a.velocity.y - b.velocity.y) * direction.y;
        let pa = a.position_at(now);
        let pb = b.position_at(now);
        // Nearly parallel supports amplify error in the intersection
        // at time zero. Measure that drift against the known birth point.
        let error = |v: &WavefrontVertex| {
            if v.angle == crate::wavefront::vertex::AngleType::Acute && !v.is_initial {
                v.position_at(v.time_start).distance_to(v.pos_start)
            } else {
                0.
            }
        };
        if closing > 0.
            && pa.distance_to(pb)
                <= 4. * f64::EPSILON * (pa.x.abs() + pa.y.abs() + now) + error(a) + error(b)
        {
            return EdgeCollapseSpec {
                type_: crate::event::EdgeCollapseType::Future,
                time: now,
            };
        }
    }
    result
}

fn collapse_bounded_constrained_1(
    kt: &KineticTriangulation,
    triangle: &KineticTriangle,
    time_now: f64,
) -> CollapseSpec {
    use crate::event::EdgeCollapseType;
    use crate::numeric::determinant_poly_f64;

    let c_idx = (0..3)
        .find(|&s| triangle.wavefronts[s].is_some())
        .expect("one side is constrained");
    let Some(eid) = triangle.wavefronts[c_idx] else {
        return CollapseSpec::never(triangle.component);
    };
    let Some(constraint) = kt.edges.get(eid) else {
        return CollapseSpec::never(triangle.component);
    };
    let (Some(v0), Some(v1)) = (
        kt.vertices.get(constraint.endpoints[0]),
        kt.vertices.get(constraint.endpoints[1]),
    ) else {
        return CollapseSpec::never(triangle.component);
    };
    // Rust f64 catch-up, not upstream. C++ compute_split_or_flip_event_
    // bounded_constrained_1 (c42f9a7): collapse_time > now → future SOF;
    // == now → accept/sign; < now → NEVER; ALWAYS → SOF at now. No past
    // window. After a late flip, f64 can leave the opposite vertex already
    // on-segment with tc a few µs in the past while a later det root hides
    // the split — emit now-time SOF only for on-segment ≤1e-4 s hits.
    // Do not widen into a global near-miss→split rule.
    if missed_on_segment_split(kt, triangle, c_idx, time_now) {
        return CollapseSpec::with_edge(
            triangle.component,
            CollapseType::SplitOrFlipRefine,
            time_now,
            event_side(c_idx),
        );
    }
    let edge = edge_collapse(kt, constraint, time_now);
    if let Some(event) = bounded_support_event(kt, triangle, c_idx, constraint, edge, time_now) {
        return event;
    }
    let mut ps = [[0.0; 2]; 3];
    let mut vs = [[0.0; 2]; 3];
    for i in 0..3 {
        let vid = triangle.vertex(i);
        let v = &kt.vertices[vid];
        ps[i] = [v.pos_zero.x, v.pos_zero.y];
        vs[i] = [v.velocity.x, v.velocity.y];
    }
    let det = determinant_poly_f64(ps[0], vs[0], ps[1], vs[1], ps[2], vs[2]);

    let parallel = matches!(
        edge.type_,
        EdgeCollapseType::Always | EdgeCollapseType::Never
    );
    if parallel {
        if edge.type_ == EdgeCollapseType::Always
            || leftover_constraint_already_a_point(v0, v1, time_now)
        {
            return CollapseSpec::with_edge(
                triangle.component,
                CollapseType::ConstraintCollapse,
                time_now,
                event_side(c_idx),
            );
        }
        // NEVER: only a linear area polynomial can still be a split/flip.
        // Degree 0 (already-flat leftover) or 2 → C++ emits NEVER, not a
        // now-time SplitOrFlipRefine on the zero-length constraint.
        if det.degree() == 1 {
            return split_or_flip_from_det(triangle, c_idx, det, time_now);
        }
        return CollapseSpec::never(triangle.component);
    }

    let candidate = if edge.type_ == EdgeCollapseType::Future {
        Some(CollapseSpec::with_edge(
            triangle.component,
            CollapseType::ConstraintCollapse,
            edge.time,
            event_side(c_idx),
        ))
    } else {
        None
    };

    if det.degree() == 2 {
        if let Some(cand) = candidate {
            let a = det.c[2];
            let b = det.c[1];
            let derivative = 2.0 * a * cand.time + b;
            if a < 0.0 || derivative <= 0.0 {
                return cand;
            }
        }
        return split_or_flip_from_det(triangle, c_idx, det, time_now);
    }

    if let Some(cand) = candidate {
        return cand;
    }
    split_or_flip_from_det(triangle, c_idx, det, time_now)
}

fn bounded_support_event(
    kt: &KineticTriangulation,
    triangle: &KineticTriangle,
    c_idx: usize,
    constraint: &WavefrontEdge,
    edge: EdgeCollapseSpec,
    time_now: f64,
) -> Option<CollapseSpec> {
    use crate::event::EdgeCollapseType;
    // For a bounded unit-speed wavefront the area factors into edge
    // length and height above the moving support. Compare their roots
    // directly: the expanded quadratic can confuse a short edge collapse
    // with an earlier hit on the extension of its supporting line.
    let v = &kt.vertices[triangle.vertex(c_idx)];
    let line = constraint.supporting_line;
    let approach =
        line.weight - v.velocity.x * line.normal_unit.x - v.velocity.y * line.normal_unit.y;
    if approach <= 0. && kt.bounded_unit_speed() && edge.type_ == EdgeCollapseType::Past {
        return Some(CollapseSpec::never(triangle.component));
    }
    if approach > 0.0 && kt.bounded_unit_speed() && edge.type_ != EdgeCollapseType::Always {
        let hit = time_vertex_on_supporting_line(v, line);
        if let Some(time) = hit.filter(|triangle| {
            (*triangle > time_now || (*triangle >= time_now && v.is_reflex_or_straight()))
                && triangle.is_finite()
                && (edge.type_ != EdgeCollapseType::Future || *triangle < edge.time)
        }) {
            return Some(CollapseSpec::with_edge(
                triangle.component,
                CollapseType::SplitOrFlipRefine,
                time,
                event_side(c_idx),
            ));
        }
        if edge.type_ == EdgeCollapseType::Future {
            return Some(CollapseSpec::with_edge(
                triangle.component,
                CollapseType::ConstraintCollapse,
                edge.time,
                event_side(c_idx),
            ));
        }
    }

    None
}

/// Leftover 1-const after a same-time collapse: both endpoints sit on one
/// point with the same velocity. C++ `compute_collapse` sees matching
/// `pos_zero` (ALWAYS). Back-projected `pos_zero` can miss that by ULPs,
/// so the edge looks like NEVER and would otherwise become a now-time
/// split on a zero-length constraint.
fn leftover_constraint_already_a_point(
    v0: &WavefrontVertex,
    v1: &WavefrontVertex,
    time_now: f64,
) -> bool {
    if v0.velocity != v1.velocity {
        return false;
    }
    let p0 = v0.position_at(time_now);
    let p1 = v1.position_at(time_now);
    p0 == p1
}

/// C++ `get_time_vertex_on_supporting_line`.
fn time_vertex_on_supporting_line(v: &WavefrontVertex, e: SupportingLine) -> Option<f64> {
    // Parallel edges of different lengths must use the same normal scale:
    // rounding simultaneous hits to different times can flip a spoke back.
    let scale = e.direction.x.abs().max(e.direction.y.abs());
    let nx = -e.direction.y / scale;
    let ny = e.direction.x / scale;
    let pqx = v.pos_zero.x - e.point.x;
    let pqy = v.pos_zero.y - e.point.y;
    let scaled_distance = pqx * nx + pqy * ny;
    let scaled_edge_speed = e.weight * nx.hypot(ny);
    let scaled_vertex_speed = v.velocity.x * nx + v.velocity.y * ny;
    let approach = scaled_edge_speed - scaled_vertex_speed;
    if approach == 0.0 {
        return (scaled_distance == 0.0).then_some(f64::NEG_INFINITY);
    }
    Some(scaled_distance / approach)
}

fn line_hit_is_recent(tc: f64, time_now: f64, slop: f64) -> bool {
    tc.is_finite() && tc <= time_now && time_now - tc <= slop
}

/// Narrow f64 late-flip catch-up: opposite vertex is on the constraint
/// segment and the supporting-line hit was ≤1e-4 s earlier (lake
/// south-reflex after the long-spoke flip). Upstream has no equivalent
/// past window — see comment at the call site.
fn missed_on_segment_split(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    c_idx: usize,
    time_now: f64,
) -> bool {
    const LINE_HIT_SLOP: f64 = 1e-4;
    let Some(vid) = t.vertices[c_idx] else {
        return false;
    };
    let Some(v) = kt.vertices.get(vid) else {
        return false;
    };
    if !v.is_reflex_or_straight() {
        return false;
    }
    let Some(eid) = t.wavefronts[c_idx] else {
        return false;
    };
    let Some(e) = kt.edges.get(eid) else {
        return false;
    };
    let Some(tc) = time_vertex_on_supporting_line(v, e.supporting_line) else {
        return false;
    };
    // Always-on-line is `NEG_INFINITY` (non-finite). That is infinitely
    // old, not "at most LINE_HIT_SLOP seconds late".
    if !line_hit_is_recent(tc, time_now, LINE_HIT_SLOP) {
        return false;
    }
    let Some(va) = t.vertices[ccw(c_idx)] else {
        return false;
    };
    let Some(vb) = t.vertices[cw(c_idx)] else {
        return false;
    };
    let (da, db, ab) = split_offsets(kt, v, &kt.vertices[va], &kt.vertices[vb], time_now);
    (ab.x != 0.0 || ab.y != 0.0)
        && da.x * ab.x + da.y * ab.y >= 0.0
        && db.x * ab.x + db.y * ab.y <= 0.0
}

/// Use the same endpoint test for late-hit prediction and split refinement.
/// Two corners can meet within one world-coordinate ulp while a short
/// edge between them still has a finite lifetime.
pub(crate) fn split_offsets(
    kt: &KineticTriangulation,
    v: &WavefrontVertex,
    a: &WavefrontVertex,
    b: &WavefrontVertex,
    time: f64,
) -> (Point2, Point2, Point2) {
    let pos = v.position_at(time);
    let relative = |other: &WavefrontVertex, p: Point2| {
        // A simultaneous split can create the endpoint of this spoke.
        // Check its recorded birth and the relative trajectories before
        // treating a rounding gap as a second split.
        if kt.bounded_unit_speed()
            && !other.is_initial
            && other.time_start.to_bits() == time.to_bits()
        {
            let tolerance = crate::geometry::unit_speed_roundoff(time);
            let delta = v.relative_position(other, time);
            if pos.distance_to(other.pos_start) <= tolerance && delta.x.hypot(delta.y) <= tolerance
            {
                return Point2::new(0.0, 0.0);
            }
        }
        if v.is_initial && other.is_initial && kt.bounded_unit_speed() {
            let delta = v.relative_position(other, time);
            if v.is_reflex_or_straight()
                && other.is_reflex_or_straight()
                && delta.x.hypot(delta.y) <= crate::geometry::unit_speed_roundoff(time)
            {
                return Point2::new(0., 0.);
            }
            let err = v.relative_error(other, time);
            if delta.x.abs() <= err.x && delta.y.abs() <= err.y {
                return Point2::new(0.0, 0.0);
            }
            delta
        } else {
            Point2::new(pos.x - p.x, pos.y - p.y)
        }
    };
    let pa = a.position_at(time);
    let pb = b.position_at(time);
    (
        relative(a, pa),
        relative(b, pb),
        Point2::new(pb.x - pa.x, pb.y - pa.y),
    )
}

fn split_or_flip_from_det(
    t: &KineticTriangle,
    c_idx: usize,
    det: crate::numeric::Poly2,
    time_now: f64,
) -> CollapseSpec {
    let Some(split_time) = det.next_root_from(time_now) else {
        return CollapseSpec::never(t.component);
    };
    CollapseSpec::with_edge(
        t.component,
        CollapseType::SplitOrFlipRefine,
        split_time,
        event_side(c_idx),
    )
}

fn signed_area_at(kt: &KineticTriangulation, t: &KineticTriangle, time: f64) -> f64 {
    let [Some(a), Some(b), Some(c)] = t.vertices else {
        return 0.0;
    };
    let pa = kt.vertices[a].position_at(time);
    let pb = kt.vertices[b].position_at(time);
    let pc = kt.vertices[c].position_at(time);
    (pb.x - pa.x) * (pc.y - pa.y) - (pb.y - pa.y) * (pc.x - pa.x)
}

fn constraint_collapse_time(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    side: usize,
    now: f64,
) -> Option<f64> {
    use crate::event::EdgeCollapseType;
    let eid = t.wavefronts[side]?;
    let e = kt.edges.get(eid)?;
    let spec = edge_collapse(kt, e, now);
    match spec.type_ {
        EdgeCollapseType::Future | EdgeCollapseType::Always => Some(spec.time.max(now)),
        _ => None,
    }
}

fn compute_flip_event_fast(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    time_now: f64,
) -> Result<CollapseSpec, PropagationError> {
    let could_flip = t.vertices.iter().flatten().any(|&vid| {
        kt.vertices
            .get(vid)
            .is_some_and(super::super::wavefront::vertex::WavefrontVertex::is_reflex_or_straight)
    });
    if !could_flip {
        return Ok(CollapseSpec::never(t.component));
    }
    let result = generic_collapse_fast(kt, t, time_now)?;
    if result.type_ == CollapseType::VertexMovesOverSpoke {
        let i = result.side();
        let reflex = t.vertices[i]
            .and_then(|vid| kt.vertices.get(vid))
            .is_some_and(super::super::wavefront::vertex::WavefrontVertex::is_reflex_or_straight);
        if !reflex {
            return Ok(CollapseSpec::never(t.component));
        }
    }
    Ok(result)
}

fn generic_collapse_fast(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    time_now: f64,
) -> Result<CollapseSpec, PropagationError> {
    use crate::numeric::determinant_poly_f64;

    let mut ps = [[0.0; 2]; 3];
    let mut vs = [[0.0; 2]; 3];
    for i in 0..3 {
        let vid = t.vertices[i].ok_or_else(|| PropagationError::TopologyInvariant {
            detail: "generic collapse missing vertex".into(),
        })?;
        let v = kt
            .vertices
            .get(vid)
            .ok_or_else(|| PropagationError::TopologyInvariant {
                detail: "generic collapse dangling vertex".into(),
            })?;
        // Position polynomials are relative to t=0: pos_zero + t * vel
        ps[i] = [v.pos_zero.x, v.pos_zero.y];
        vs[i] = [v.velocity.x, v.velocity.y];
    }
    let det = determinant_poly_f64(ps[0], vs[0], ps[1], vs[1], ps[2], vs[2]);
    let formula = if kt.bounded_unit_speed() {
        RootFormula::Stable
    } else {
        RootFormula::Direct
    };
    let mut origin = 0.;
    let mut local = det;
    // An axis-aligned moving spoke factors the determinant. Use the
    // height root directly if it crosses from positive to negative area.
    if formula == RootFormula::Stable {
        for i in 0..3 {
            let j = ccw(i);
            let k = cw(i);
            for d in 0..2 {
                #[expect(
                    clippy::float_cmp,
                    reason = "Factoring requires an exactly shared coordinate and velocity"
                )]
                if ps[i][d] == ps[j][d] && vs[i][d] == vs[j][d] && vs[k][d] != vs[i][d] {
                    let hit = (ps[i][d] - ps[k][d]) / (vs[k][d] - vs[i][d]);
                    if hit >= time_now && 2. * det.c[2] * hit + det.c[1] < 0. {
                        return Ok(classify_at_time(kt, t, hit));
                    }
                }
            }
        }
    }
    if formula == RootFormula::Stable && det.c[2] != 0. {
        let [constant, linear, quadratic] = det.c;
        // When the discriminant loses five decimal digits, recompute
        // the area near the double root using relative trajectories.
        if (linear * linear - 4. * quadratic * constant).abs() < 1e-5 * linear * linear {
            origin = -0.5 * linear / quadratic;
            let [base, second, third] = t
                .vertices
                .map(|id| &kt.vertices[id.expect("vertices checked above")]);
            let left = second.relative_position(base, origin);
            let right = third.relative_position(base, origin);
            local = determinant_poly_f64(
                [0., 0.],
                vs[0],
                [left.x, left.y],
                vs[1],
                [right.x, right.y],
                vs[2],
            );
        }
    }
    let Some(dt) = local.generic_collapse_time(time_now - origin, formula) else {
        return Ok(CollapseSpec::never(t.component));
    };
    let collapse_time = origin + dt;

    // Classify at collapse time
    Ok(classify_at_time(kt, t, collapse_time))
}

fn classify_at_time(kt: &KineticTriangulation, t: &KineticTriangle, time: f64) -> CollapseSpec {
    let vertices = t
        .vertices
        .map(|id| &kt.vertices[id.expect("live triangle has all three corners")]);
    let mut zero_edges = 0;
    let mut zero_side = 0;
    let mut lengths = [0.0; 3];
    for (s, length) in lengths.iter_mut().enumerate() {
        let (a, b) = (vertices[ccw(s)], vertices[cw(s)]);
        // Even when two corners round to the same point the longer
        // spoke determines which diagonal to flip.
        *length = if kt.bounded_unit_speed() {
            let d = a.relative_position(b, time);
            d.x.hypot(d.y)
        } else {
            a.position_at(time).distance_to(b.position_at(time))
        };
    }
    let max_l = lengths[0].max(lengths[1]).max(lengths[2]);
    // Fast kernel: det root is not exact; treat a collapsed spoke as zero
    // when it is tiny vs the other sides (C++ uses exact NT == 0).
    let eps = 1e-9 * (1.0 + max_l);
    for (s, &length) in lengths.iter().enumerate() {
        if length <= eps {
            // A short spoke is not a collapse if its endpoints miss
            // each other. Check the component perpendicular to relative
            // motion, independent of the rounding of the area root.
            let (a, b) = (vertices[ccw(s)], vertices[cw(s)]);
            if kt.bounded_unit_speed() {
                let dx = a.pos_zero.x - b.pos_zero.x;
                let dy = a.pos_zero.y - b.pos_zero.y;
                let vx = a.velocity.x - b.velocity.x;
                let vy = a.velocity.y - b.velocity.y;
                let error = 8.0 * f64::EPSILON * (dx.abs() + dy.abs()) * (vx.abs() + vy.abs());
                if (dx * vy - dy * vx).abs() > error {
                    continue;
                }
            }
            zero_edges += 1;
            zero_side = s;
        }
    }
    if zero_edges == 2 {
        zero_edges = 3;
    }
    match zero_edges {
        3 => CollapseSpec::new(t.component, CollapseType::TriangleCollapse, time),
        1 => {
            if t.wavefronts[zero_side].is_some() {
                CollapseSpec::with_edge(
                    t.component,
                    CollapseType::ConstraintCollapse,
                    time,
                    event_side(zero_side),
                )
            } else {
                CollapseSpec::with_edge(
                    t.component,
                    CollapseType::SpokeCollapse,
                    time,
                    event_side(zero_side),
                )
            }
        }
        0 => {
            // Longest edge
            let mut best = 0;
            for s in 1..3 {
                if lengths[s] > lengths[best] {
                    best = s;
                }
            }
            CollapseSpec::with_edge_secondary(
                t.component,
                CollapseType::VertexMovesOverSpoke,
                time,
                event_side(best),
                lengths[best] * lengths[best],
            )
        }
        _ => CollapseSpec::with_edge(
            t.component,
            CollapseType::SplitOrFlipRefine,
            time,
            event_side(zero_side),
        ),
    }
}

fn compute_unbounded_fast(
    kt: &KineticTriangulation,
    t: &KineticTriangle,
    time_now: f64,
) -> CollapseSpec {
    let Some(inf) = kt.infinite_vertex else {
        return CollapseSpec::never(t.component);
    };
    let Some(idx) = t.vertices.iter().position(|v| *v == Some(inf)) else {
        return CollapseSpec::never(t.component);
    };

    let edge_collapse = if t.wavefronts[idx].is_some() {
        match constraint_collapse_time(kt, t, idx, time_now) {
            Some(tc) => CollapseSpec::with_edge(
                t.component,
                CollapseType::ConstraintCollapse,
                tc,
                event_side(idx),
            ),
            None => CollapseSpec::never(t.component),
        }
    } else {
        CollapseSpec::never(t.component)
    };

    let Some(nid) = t.neighbors[cw(idx)] else {
        return edge_collapse;
    };
    let neighbor = match kt.triangles.get(nid) {
        Some(neighbor) if neighbor.live() => neighbor,
        _ => return edge_collapse,
    };
    let Some(nidx) = neighbor.vertices.iter().position(|v| *v == Some(inf)) else {
        return edge_collapse;
    };

    let this_c = t.wavefronts[idx].is_some();
    let n_c = neighbor.wavefronts[nidx].is_some();
    if this_c && n_c {
        return edge_collapse;
    }
    if this_c || n_c {
        let (eid, vid) = if this_c {
            (t.wavefronts[idx], neighbor.vertices[ccw(nidx)])
        } else {
            (neighbor.wavefronts[nidx], t.vertices[cw(idx)])
        };
        let (Some(eid), Some(vid)) = (eid, vid) else {
            return edge_collapse;
        };
        if Some(vid) == kt.infinite_vertex {
            return edge_collapse;
        }
        let edge = &kt.edges[eid];
        let v = &kt.vertices[vid];
        let leaves = vertex_leaves_ch(v, &edge.supporting_line, time_now);
        let vertex_spec = match leaves {
            Some(tc) => CollapseSpec::with_edge(
                t.component,
                CollapseType::CcwVertexLeavesCh,
                tc,
                event_side(idx),
            ),
            None => CollapseSpec::never(t.component),
        };
        return if vertex_spec.cmp_priority(&edge_collapse) == std::cmp::Ordering::Less {
            vertex_spec
        } else {
            edge_collapse
        };
    }

    let (Some(u), Some(v), Some(w)) = (
        t.vertices[cw(idx)],
        t.vertices[ccw(idx)],
        neighbor.vertices[ccw(nidx)],
    ) else {
        return CollapseSpec::never(t.component);
    };
    if [u, v, w].iter().any(|x| kt.infinite_vertex == Some(*x)) {
        return CollapseSpec::never(t.component);
    }
    let vu = &kt.vertices[u];
    let vv = &kt.vertices[v];
    let vw = &kt.vertices[w];
    if vu.velocity == vv.velocity && vv.velocity == vw.velocity {
        return CollapseSpec::never(t.component);
    }
    match generic_collapse_time_3(vu, vv, vw, time_now) {
        Some(tc) => CollapseSpec::with_edge(
            t.component,
            CollapseType::CcwVertexLeavesCh,
            tc,
            event_side(idx),
        ),
        None => CollapseSpec::never(t.component),
    }
}

fn vertex_leaves_ch(
    v: &WavefrontVertex,
    e: &crate::wavefront::supporting_line::SupportingLine,
    time_now: f64,
) -> Option<f64> {
    let approach = e.weight - (v.velocity.x * e.normal_unit.x + v.velocity.y * e.normal_unit.y);
    if approach > 0.0 {
        return None;
    }
    let dist =
        (v.pos_zero.x - e.point.x) * e.normal_unit.x + (v.pos_zero.y - e.point.y) * e.normal_unit.y;
    if approach == 0.0 {
        return None;
    }
    let tc = dist / approach;
    // `-0.0 >= 0.0` is true; already-on-line is not a future leave (C++ NEVER).
    if tc > time_now {
        Some(tc)
    } else {
        None
    }
}

fn generic_collapse_time_3(
    u: &WavefrontVertex,
    v: &WavefrontVertex,
    w: &WavefrontVertex,
    time_now: f64,
) -> Option<f64> {
    use crate::numeric::determinant_poly_f64;
    let det = determinant_poly_f64(
        [u.pos_zero.x, u.pos_zero.y],
        [u.velocity.x, u.velocity.y],
        [v.pos_zero.x, v.pos_zero.y],
        [v.velocity.x, v.velocity.y],
        [w.pos_zero.x, w.pos_zero.y],
        [w.velocity.x, w.velocity.y],
    );
    if det.degree() == 0 {
        // Always-colinear CH triple: they are not leaving (C++ NEVER).
        return None;
    }
    det.generic_collapse_time(time_now, RootFormula::Direct)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn south_edge_line_hit_is_6us_before_det_root() {
        // Input 445 vs south constraint 1386–1387. C++ line-hit is
        // 23.173298; the triangle det root is 23.173305.
        let sl = SupportingLine::from_segment(
            Point2::new(539_555.978_609, 7_037_179.372_629),
            Point2::new(539_580.372_538, 7_037_179.372_523),
            1.0,
        )
        .unwrap();
        let mut v = WavefrontVertex::new_kinetic(
            Point2::new(539_554.352_973, 7_037_225.719_239),
            Point2::new(-0.081_969_745_875_095_78, -0.999_999_918_043_613_4),
            0.0,
            InfiniteSpeedType::None,
        );
        v.angle = crate::wavefront::vertex::AngleType::Reflex;
        let tc = time_vertex_on_supporting_line(&v, sl).unwrap();
        assert!((tc - 23.173_298).abs() < 1e-5, "line-hit {tc}");
        assert!(tc < 23.173_305);
        let pos = v.position_at(23.173_305_306_854);
        let a = Point2::new(539_552.841_229, 7_037_202.545_948);
        let b = Point2::new(539_584.573_643, 7_037_202.545_810);
        let ab2 = (b.x - a.x).hypot(b.y - a.y).powi(2);
        let tparam = ((pos.x - a.x) * (b.x - a.x) + (pos.y - a.y) * (b.y - a.y)) / ab2;
        assert!(
            tparam < 0.0,
            "first event stays off-segment tparam={tparam}"
        );
    }

    #[test]
    fn always_on_line_is_not_a_recent_hit() {
        let sl = SupportingLine::from_segment(Point2::new(0.0, 0.0), Point2::new(2.0, 0.0), 1.0)
            .unwrap();
        // On the line at t=0 and matching the supporting-line speed, so
        // C++ reports the vertex as always-on-line (`-∞`).
        let v = WavefrontVertex::new_kinetic(
            Point2::new(0.5, 0.0),
            Point2::new(0.0, 1.0),
            0.0,
            InfiniteSpeedType::None,
        );
        let tc = time_vertex_on_supporting_line(&v, sl).unwrap();
        assert!(
            !tc.is_finite() && tc.is_sign_negative(),
            "expected -∞, got {tc}"
        );
        assert!(!line_hit_is_recent(tc, 0.0, 1e-4));
        assert!(!line_hit_is_recent(tc, 10.0, 1e-4));
        assert!(line_hit_is_recent(23.173_298, 23.173_305, 1e-4));
        assert!(!line_hit_is_recent(23.0, 23.173_305, 1e-4));
    }
}
