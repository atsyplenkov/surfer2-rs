//! Circulate incident triangles around a kinetic vertex.
//!
//! Upstream: `AroundVertexIterator` in `KineticTriangulation.h`.

use super::kinetic::{ccw, cw, KineticTriangulation, Side, TriangleId};
use crate::error::PropagationError;
use crate::wavefront::edge::EdgeId;

pub(crate) type Corner = (TriangleId, Side);

/// Collect a finite vertex's incident corners up to the constraint in `turn`'s direction.
/// Return the constraint and include the terminal corner in `path`.
pub(crate) fn collect_fan(
    kt: &KineticTriangulation,
    start: Corner,
    turn: impl Fn(Side) -> Side + Copy,
    path: &mut Vec<Corner>,
) -> Result<EdgeId, PropagationError> {
    path.clear();
    let mut cur = start;
    loop {
        let (id, i) = cur;
        let t = &kt.triangles[id];
        let invalid = |why: &str| PropagationError::TopologyInvariant {
            detail: format!("fan from {start:?} at {cur:?}: {why}"),
        };
        let vertex = t.vertices[i];
        if !t.live()
            || vertex.is_none()
            || vertex == kt.infinite_vertex
            || t.vertices[cw(i)] == vertex
            || t.vertices[ccw(i)] == vertex
        {
            return Err(invalid("expected one finite fan vertex in a live triangle"));
        }
        path.push(cur);
        let side = turn(i);
        if t.neighbors[side].is_none() {
            return t.wavefronts[side]
                .filter(|&e| kt.edges.get(e).is_some_and(|edge| !edge.dead))
                .ok_or_else(|| invalid("missing terminal constraint"));
        }
        let next_corner = step_around(kt, cur, turn)?;
        // Each step is reversible: the back side identifies the previous triangle
        // and its first link to us identifies the previous corner. Thus the first
        // repeated corner in a fixed mesh can only be the start.
        if next_corner == start {
            return Err(invalid("cycle before terminal constraint"));
        }
        cur = next_corner;
    }
}

/// Cross a spoke in the `cw` or `ccw` direction, preserving the fan vertex.
#[inline]
pub(crate) fn step_around(
    kt: &KineticTriangulation,
    (id, i): Corner,
    turn: impl Fn(Side) -> Side + Copy,
) -> Result<Corner, PropagationError> {
    let t = &kt.triangles[id];
    let side = turn(i);
    let invalid = |why: &str| PropagationError::TopologyInvariant {
        detail: format!("fan at {id:?} corner {i}, side {side}: {why}"),
    };
    let next = t.neighbors[side].ok_or_else(|| invalid("missing neighbor"))?;
    if t.wavefronts[side].is_some() || t.neighbors[..side].contains(&Some(next)) {
        return Err(invalid("ambiguous neighbor"));
    }
    let back = kt
        .neighbor_side(next, id)
        .ok_or_else(|| invalid("missing reciprocal link"))?;
    let n = &kt.triangles[next];
    // A dying triangle can transfer a constraint before its links are removed.
    if !t.is_dying && n.wavefronts[back].is_some() {
        return Err(invalid("reciprocal side is constrained"));
    }
    if n.vertices[turn(back)] != t.vertices[i] {
        return Err(invalid("spoke does not share the fan vertex"));
    }
    Ok((next, turn(back)))
}
