//! Circulate incident triangles around a kinetic vertex.
//!
//! Upstream: `AroundVertexIterator` in `KineticTriangulation.h`.

use super::kinetic::{KineticTriangulation, Side, TriangleId};

/// One C++ `AroundVertexIterator` step.
///
/// Pass `cw` for `++` and `ccw` for `--`.
pub(crate) fn step_around(
    kt: &KineticTriangulation,
    tid: TriangleId,
    v_idx: Side,
    turn: fn(Side) -> Side,
) -> Option<(TriangleId, Side)> {
    let t = kt.triangles.get(tid)?;
    // C++ never circulates around the infinite vertex (the unbounded
    // ring is a cycle). Walking it does not terminate.
    if kt.infinite_vertex.is_some() && t.vertices[v_idx] == kt.infinite_vertex {
        return None;
    }
    let next = t.neighbors[turn(v_idx)]?;
    let t_in_n = kt.neighbor_side(next, tid)?;
    let v_in_n = turn(t_in_n);
    Some((next, v_in_n))
}

/// Walk `++`/`--` until there is no neighbor (C++ `most_cw` / `most_ccw`).
pub(crate) fn most_around(
    kt: &KineticTriangulation,
    tid: TriangleId,
    v_idx: Side,
    turn: fn(Side) -> Side,
) -> (TriangleId, Side) {
    let mut cur = (tid, v_idx);
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > 10_000 {
            return cur;
        }
        match step_around(kt, cur.0, cur.1, turn) {
            Some(n) => {
                if n.0 == tid {
                    return cur;
                }
                cur = n;
            }
            None => return cur,
        }
    }
}
