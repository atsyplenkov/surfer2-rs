//! Offset contours derived from the skeleton DCEL.
//!
//! Upstream: `SkeletonDCEL::make_offset` in `surf/src/SkeletonDCEL.cpp`.
//! No `z <= epsilon` heuristic: intersections use exact time comparisons.
//! Chains are joined through twin adjacency, not coordinate matching.

use crate::dcel::{ArcGeometry, Skeleton};
use crate::error::SkeletonError;
use crate::geometry::Point2;

/// One connected contour at a fixed wavefront time.
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetPolyline {
    /// Contour vertices in traversal order.
    pub points: Vec<Point2>,
    /// Whether the chain returns to its starting point.
    pub closed: bool,
    /// Face index of the seed chain.
    pub face: usize,
    /// Wavefront time used to extract the contour.
    pub time: f64,
}

struct OffsetChain {
    face: usize,
    pts: Vec<Point2>,
    start_he: usize,
    end_he: usize,
}

/// Compute offset polylines at roof height / wavefront time `time`.
/// At an event, returns the post-event contours plus a separate open
/// two-point polyline for each ridge where a face ends at exactly `time`.
///
/// # Errors
/// Returns an error for negative or nonfinite time, an unclosed face cycle,
/// or unpaired crossings of a face.
pub fn offset(skeleton: &Skeleton, time: f64) -> Result<Vec<OffsetPolyline>, SkeletonError> {
    if !time.is_finite() || time < 0.0 {
        return Err(SkeletonError::Offset {
            time,
            detail: "offset time must be finite and non-negative".into(),
        });
    }
    if skeleton.halfedges.is_empty() {
        return Ok(vec![]);
    }

    let mut pieces: Vec<OffsetChain> = Vec::new();
    let mut ridges = Vec::new();
    for (fi, face) in skeleton.faces().iter().enumerate() {
        let Some(start_he) = face.halfedge else {
            continue;
        };
        collect_face_chains(
            skeleton,
            fi,
            crate::index(start_he.0),
            time,
            &mut pieces,
            &mut ridges,
        )?;
    }

    let mut contours = join_by_twins(skeleton, pieces, time);
    contours.extend(ridges);
    Ok(contours)
}

// A level ridge ends a face when both neighboring arcs descend from it.
// If both faces continue, the ridge would bridge two separate contours.
fn ends_face(sk: &Skeleton, id: usize, time: f64) -> bool {
    let he = &sk.halfedges[id];
    let prev = &sk.halfedges[crate::index(he.prev.0)];
    let next = &sk.halfedges[crate::index(he.next.0)];
    let after = &sk.halfedges[crate::index(next.twin.0)];
    sk.nodes[crate::index(prev.origin.0)].time < time
        && sk.nodes[crate::index(after.origin.0)].time < time
}

fn collect_face_chains(
    skeleton: &Skeleton,
    fi: usize,
    start_he: usize,
    time: f64,
    pieces: &mut Vec<OffsetChain>,
    ridges: &mut Vec<OffsetPolyline>,
) -> Result<(), SkeletonError> {
    let n = skeleton.halfedges.len();
    let mut hits = Vec::new();
    let mut he_id = start_he;
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > n + 2 {
            return Err(SkeletonError::Offset {
                time,
                detail: format!("face {fi} cycle did not close"),
            });
        }
        if let Some(p) = intersect_arc_at_time(skeleton, he_id, time, ridges) {
            hits.push((he_id, p));
        }
        let next = crate::index(skeleton.halfedges[he_id].next.0);
        if next == start_he {
            break;
        }
        he_id = next;
    }
    // A horizontal slice of a roof face is collinear but may be disconnected.
    // Pair crossings along the slice, independent of the cycle's starting edge.
    if hits.len() % 2 != 0 {
        return Err(SkeletonError::Offset {
            time,
            detail: format!("face {fi} has {} unpaired slice crossings", hits.len()),
        });
    }
    if hits.len() > 2 {
        let (mut lo, mut hi) = (hits[0].1, hits[0].1);
        for &(_, p) in &hits {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
        if hi.x - lo.x >= hi.y - lo.y {
            hits.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        } else {
            hits.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
        }
    }
    for pair in hits.chunks_exact(2) {
        let (start_he, a) = pair[0];
        let (end_he, b) = pair[1];
        // Distinct crossings can round to the same point just before a
        // collapse. Keep both twin links without emitting a duplicate point.
        pieces.push(OffsetChain {
            face: fi,
            start_he,
            end_he,
            pts: if a == b { vec![a] } else { vec![a, b] },
        });
    }
    Ok(())
}

fn join_by_twins(
    skeleton: &Skeleton,
    mut pieces: Vec<OffsetChain>,
    time: f64,
) -> Vec<OffsetPolyline> {
    let n = pieces.len();
    if n == 0 {
        return Vec::new();
    }
    let mut start_of: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut end_of: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        start_of.insert(p.start_he, i);
        end_of.insert(p.end_he, i);
    }
    let mut used = vec![false; n];
    let mut out = Vec::new();

    for i in 0..n {
        if used[i] {
            continue;
        }
        used[i] = true;
        let face = pieces[i].face;
        let mut pts = std::mem::take(&mut pieces[i].pts);
        let mut start_he = pieces[i].start_he;
        let mut end_he = pieces[i].end_he;

        loop {
            let twin = crate::index(skeleton.halfedges[end_he].twin.0);
            if let Some(&j) = start_of.get(&twin) {
                if !used[j] {
                    used[j] = true;
                    pts.extend(std::mem::take(&mut pieces[j].pts).into_iter().skip(1));
                    end_he = pieces[j].end_he;
                    continue;
                }
            }
            if let Some(&j) = end_of.get(&twin) {
                if !used[j] {
                    used[j] = true;
                    pts.extend(std::mem::take(&mut pieces[j].pts).into_iter().rev().skip(1));
                    end_he = pieces[j].start_he;
                    continue;
                }
            }
            break;
        }
        loop {
            let twin = crate::index(skeleton.halfedges[start_he].twin.0);
            if let Some(&j) = end_of.get(&twin) {
                if !used[j] {
                    used[j] = true;
                    let mut prefix = std::mem::take(&mut pieces[j].pts);
                    prefix.pop();
                    prefix.append(&mut pts);
                    pts = prefix;
                    start_he = pieces[j].start_he;
                    continue;
                }
            }
            if let Some(&j) = start_of.get(&twin) {
                if !used[j] {
                    used[j] = true;
                    let mut prefix: Vec<Point2> = std::mem::take(&mut pieces[j].pts)
                        .into_iter()
                        .rev()
                        .collect();
                    prefix.pop();
                    prefix.append(&mut pts);
                    pts = prefix;
                    start_he = pieces[j].end_he;
                    continue;
                }
            }
            break;
        }

        let closed = crate::index(skeleton.halfedges[end_he].twin.0) == start_he && pts.len() >= 3;
        if closed && pts.first() != pts.last() {
            pts.push(pts[0]);
        }
        if pts.len() < 2 {
            continue;
        }
        out.push(OffsetPolyline {
            points: pts,
            closed,
            face,
            time,
        });
    }
    out
}

fn intersect_arc_at_time(
    skeleton: &Skeleton,
    he_id: usize,
    time: f64,
    ridges: &mut Vec<OffsetPolyline>,
) -> Option<Point2> {
    let he = &skeleton.halfedges[he_id];
    let twin = crate::index(he.twin.0);
    let origin = &skeleton.nodes[crate::index(he.origin.0)];
    let dest_node = &skeleton.nodes[crate::index(skeleton.halfedges[twin].origin.0)];

    match &he.geometry {
        ArcGeometry::Segment(seg) => {
            let t0 = origin.time;
            let t1 = dest_node.time;
            if !t0.is_finite() || !t1.is_finite() {
                return None;
            }
            if t0.to_bits() == time.to_bits() && t1.to_bits() == time.to_bits() {
                // Emit a shared terminal ridge once, outside the crossing pairs.
                if seg.start != seg.end
                    && ends_face(skeleton, he_id, time)
                    && (he_id < twin || !ends_face(skeleton, twin, time))
                {
                    ridges.push(OffsetPolyline {
                        points: vec![seg.start, seg.end],
                        closed: false,
                        face: crate::index(he.face.0),
                        time,
                    });
                }
                return None;
            }
            let (t_lo, t_hi, p_lo, p_hi) = if t0 <= t1 {
                (t0, t1, seg.start, seg.end)
            } else {
                (t1, t0, seg.end, seg.start)
            };
            // Use the post-event front: include births, exclude stops and level edges.
            if time < t_lo || time >= t_hi {
                return None;
            }
            let alpha = (time - t_lo) / (t_hi - t_lo);
            Some(Point2::new(
                p_lo.x + alpha * (p_hi.x - p_lo.x),
                p_lo.y + alpha * (p_hi.y - p_lo.y),
            ))
        }
        ArcGeometry::Ray(ray) => {
            let t0 = origin.time.min(dest_node.time);
            if !t0.is_finite() || time < t0 {
                return None;
            }
            let dt = time - t0;
            Some(Point2::new(
                ray.origin.x + dt * ray.direction.x,
                ray.origin.y + dt * ray.direction.y,
            ))
        }
        ArcGeometry::Input(_) | ArcGeometry::InfinityChord => None,
    }
}
