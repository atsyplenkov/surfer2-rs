//! Static constrained Delaunay triangulation and planar region labeling.
//!
//! Upstream: `surf/src/BasicTriangulation.*` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.
//!
//! Spade is confined here; no Spade handle crosses into the kinetic engine.

use std::collections::{HashMap, HashSet, VecDeque};

use spade::{ConstrainedDelaunayTriangulation, Point2 as SpadePoint, Triangulation as _};

use crate::error::{InputError, TriangulationError};
use crate::geometry::Point2;
use crate::input::Pslg;

/// Owned static triangulation copied out of Spade.
#[derive(Debug, Clone)]
pub struct BasicTriangulation {
    /// Coordinates indexed by the triangulation's vertex indices.
    pub vertices: Vec<Point2>,
    /// Finite triangles as vertex index triples (CCW).
    pub triangles: Vec<[usize; 3]>,
    /// For each triangle side i (opposite vertex i? we store side as edge opposite
    /// to vertices\[i\] standard: side i connects vertices\[(i+1)%3\]–\[(i+2)%3\]).
    /// Neighbor triangle index or `None` if boundary/wavefront constraint.
    pub neighbors: Vec<[Option<usize>; 3]>,
    /// If side is constrained, `Some(input_edge_id)`.
    pub constraints: Vec<[Option<u32>; 3]>,
    /// Component id per finite triangle; `None` = exterior / unrestricted.
    pub components: Vec<Option<u32>>,
    /// Largest assigned component index, if any.
    pub max_component: Option<u32>,
    /// Convex-hull edge → infinite-face component from C++-style tagging.
    /// Each entry is `(finite_ti, side, component)` for one CH edge.
    pub infinite_hull: Vec<(usize, usize, u32)>,
    /// Infinite outer face sentinel — not stored as triangle; boundary sides
    /// with no neighbor are outer.
    pub input_edge_endpoints: Vec<[usize; 2]>,
}

// Spade 2.x requires position on the vertex type. Store coordinates in VData.
#[derive(Clone, Debug)]
struct VertexData {
    x: f64,
    y: f64,
    input_index: usize,
}

impl spade::HasPosition for VertexData {
    type Scalar = f64;
    fn position(&self) -> SpadePoint<f64> {
        SpadePoint::new(self.x, self.y)
    }
}

type Cdt2 = ConstrainedDelaunayTriangulation<VertexData>;

/// Builds a constrained Delaunay mesh and labels its planar components.
///
/// # Errors
/// Reports vertex insertion, constraint recovery or region labeling failures.
pub fn build_basic_triangulation(pslg: &Pslg) -> Result<BasicTriangulation, TriangulationError> {
    if pslg.vertices().is_empty() || pslg.edges().is_empty() {
        return Err(TriangulationError::RegionClassification);
    }

    let mut cdt: Cdt2 = ConstrainedDelaunayTriangulation::new();
    let mut input_to_handle = Vec::with_capacity(pslg.vertex_count());

    for (i, p) in pslg.vertices().iter().enumerate() {
        let handle = cdt
            .insert(VertexData {
                x: p.x,
                y: p.y,
                input_index: i,
            })
            .map_err(|_| TriangulationError::VertexInsertion { index: i })?;
        input_to_handle.push(handle);
    }

    // Spade merges coincident vertices (e.g. a hole touching the exterior).
    // Use its surviving input index consistently for faces and constraints.
    let input_edge_endpoints: Vec<[usize; 2]> = pslg
        .edges()
        .iter()
        .map(|e| {
            e.vertices
                .map(|i| cdt.vertex(input_to_handle[i]).data().input_index)
        })
        .collect();

    // Map canonical endpoint pair → input edge id and insert constraints.
    let mut edge_lookup: HashMap<(usize, usize), u32> = HashMap::with_capacity(pslg.edges().len());
    for (ei, e) in pslg.edges().iter().enumerate() {
        let [a, b] = input_edge_endpoints[ei];
        let (a, b) = canonical(a, b);
        if let Some(first) = edge_lookup.insert((a, b), crate::mesh_id(ei)) {
            return Err(TriangulationError::CoincidentConstraints {
                first: crate::index(first),
                second: ei,
            });
        }
        let h0 = input_to_handle[e.vertices[0]];
        let h1 = input_to_handle[e.vertices[1]];
        let _added = cdt.add_constraint(h0, h1);
    }

    // Verify constraints exist unsplit: for each input edge, directed edge present.
    for (ei, e) in pslg.edges().iter().enumerate() {
        let h0 = input_to_handle[e.vertices[0]];
        let h1 = input_to_handle[e.vertices[1]];
        let found = cdt.get_edge_from_neighbors(h0, h1).is_some()
            || cdt.get_edge_from_neighbors(h1, h0).is_some();
        if !found {
            return Err(TriangulationError::ConstraintSplitOrLost { edge: ei });
        }
    }

    let triangles = finite_triangles(&cdt, pslg.vertices());
    let n = triangles.len();
    let mut neighbors = vec![[None; 3]; n];
    let mut constraints = vec![[None; 3]; n];
    let mut directed: HashMap<(usize, usize), usize> = HashMap::with_capacity(n * 3);
    for (ti, tri) in triangles.iter().enumerate() {
        for s in 0..3 {
            let a = tri[(s + 1) % 3];
            let b = tri[(s + 2) % 3];
            directed.insert((a, b), ti);
            if let Some(&eid) = edge_lookup.get(&canonical(a, b)) {
                constraints[ti][s] = Some(eid);
            }
        }
    }
    for (ti, tri) in triangles.iter().enumerate() {
        for s in 0..3 {
            let a = tri[(s + 1) % 3];
            let b = tri[(s + 2) % 3];
            if let Some(&tj) = directed.get(&(b, a)) {
                neighbors[ti][s] = Some(tj);
            }
        }
    }

    // C++ `tag_components` floods through infinite CDT faces. Build a
    // temporary infinite-face ring (hull edges) so unconstrained exterior
    // adjacency matches CGAL; do not mutate finite `neighbors` (hull
    // attachment and interior selection need `None` on the boundary).
    let (aug_neighbors, aug_constraints, hull) =
        augment_with_infinite_ring(&cdt, &triangles, &neighbors, &constraints);

    let first = input_edge_endpoints
        .first()
        .ok_or(TriangulationError::RegionClassification)?;
    let [u, v] = *first;
    // Seed only the face left of the first input edge (v ccw of u). The
    // right face is discovered across that constraint; if the flood already
    // reached it around a degree-1 tip (or via the infinite ring), both
    // sides share a component. Seeding both immediately splits a spur.
    let left = directed.get(&(u, v)).copied().or_else(|| {
        // A clockwise hull edge has the infinite face on its left. It must
        // seed the same flood as a finite face, rather than leaving every
        // finite triangle unvisited and assigning each a separate component.
        hull.iter()
            .position(|&(_, _, a, b)| a == v && b == u)
            .map(|k| n + k)
    });

    let (assigned, max_component) = label_components(left, n, &aug_neighbors, &aug_constraints);
    let components = assigned[..n].to_vec();
    let infinite_hull: Vec<(usize, usize, u32)> = hull
        .iter()
        .enumerate()
        .filter_map(|(k, &(ti, s, _, _))| assigned[n + k].map(|c| (ti, s, c)))
        .collect();

    Ok(BasicTriangulation {
        vertices: pslg.vertices().to_vec(),
        triangles,
        neighbors,
        constraints,
        components,
        max_component,
        infinite_hull,
        input_edge_endpoints,
    })
}

fn finite_triangles(cdt: &Cdt2, vertices: &[Point2]) -> Vec<[usize; 3]> {
    // Collect finite faces
    let mut triangles = Vec::new();
    for face in cdt.inner_faces() {
        let vs = face.vertices();
        if vs.len() != 3 {
            continue;
        }
        let tri = [
            vs[0].data().input_index,
            vs[1].data().input_index,
            vs[2].data().input_index,
        ];
        triangles.push(ensure_ccw(vertices, tri));
    }

    triangles
}

fn label_components(
    left: Option<usize>,
    n: usize,
    aug_neighbors: &[[Option<usize>; 3]],
    aug_constraints: &[[Option<u32>; 3]],
) -> (Vec<Option<u32>>, Option<u32>) {
    let n_aug = aug_neighbors.len();
    let mut assigned = vec![None; n_aug];
    let mut queued_potential = vec![false; n_aug];
    let mut queued_this = vec![false; n_aug];
    let mut max_component = None;

    let mut potential: VecDeque<usize> = VecDeque::new();
    if let Some(t) = left {
        queued_potential[t] = true;
        potential.push_back(t);
    }

    while let Some(f0) = potential.pop_front() {
        if queued_this[f0] {
            continue;
        }
        let comp = max_component.map_or(0, |id| id + 1);
        max_component = Some(comp);
        let mut this_component: VecDeque<usize> = VecDeque::new();
        queued_this[f0] = true;
        this_component.push_back(f0);

        while let Some(f1) = this_component.pop_front() {
            assigned[f1] = Some(comp);
            for s in 0..3 {
                let Some(nbi) = aug_neighbors[f1][s] else {
                    continue;
                };
                if aug_constraints[f1][s].is_some() {
                    if !queued_potential[nbi] {
                        queued_potential[nbi] = true;
                        potential.push_back(nbi);
                    }
                } else if !queued_this[nbi] {
                    queued_this[nbi] = true;
                    queued_potential[nbi] = true;
                    this_component.push_back(nbi);
                }
            }
        }
    }

    // Finite faces only in the stored labeling. C++ also labels infinite
    // faces; max_component still reflects seeds that may have been infinite.

    // Any finite face still unlabeled is disconnected from the seed even via
    // the infinite ring — keep a distinct id rather than leaving None.
    for c in &mut assigned[..n] {
        if c.is_none() {
            let id = max_component.map_or(0, |m| m + 1);
            *c = Some(id);
            max_component = Some(id);
        }
    }

    (assigned, max_component)
}

/// Temporary infinite faces for one convex-hull edge each, linked in a ring
/// at the infinite vertex — mirrors CGAL's infinite faces for tagging only.
/// Hull entries are `(ti, s, a=ccw, b=cw)`.
fn augment_with_infinite_ring(
    cdt: &Cdt2,
    triangles: &[[usize; 3]],
    neighbors: &[[Option<usize>; 3]],
    constraints: &[[Option<u32>; 3]],
) -> (
    Vec<[Option<usize>; 3]>,
    Vec<[Option<u32>; 3]>,
    Vec<(usize, usize, usize, usize)>,
) {
    let n = triangles.len();
    // Keep finite-face order for queue and component tie breaks. Spade's
    // outer face includes every subdivision of a straight hull side.
    let mut boundary: HashSet<_> = cdt
        .convex_hull()
        .map(|edge| canonical(edge.from().data().input_index, edge.to().data().input_index))
        .collect();
    let mut hull = Vec::with_capacity(boundary.len());
    let mut unmatched = HashMap::new();
    let mut aug_neighbors = neighbors.to_vec();
    for ti in 0..n {
        for s in 0..3 {
            if neighbors[ti][s].is_some() {
                continue;
            }
            let a = triangles[ti][(s + 1) % 3];
            let b = triangles[ti][(s + 2) % 3];
            let key = canonical(a, b);
            if boundary.remove(&key) {
                hull.push((ti, s, a, b));
            } else if constraints[ti][s].is_none() {
                // Collinear twins can lack a reverse directed side.
                if let Some((other, side)) = unmatched.remove(&key) {
                    aug_neighbors[ti][s] = Some(other);
                    aug_neighbors[other][side] = Some(ti);
                } else {
                    unmatched.insert(key, (ti, s));
                }
            }
        }
    }

    let n_inf = hull.len();
    let n_aug = n + n_inf;
    let mut aug_constraints = constraints.to_vec();
    aug_neighbors.resize(n_aug, [None; 3]);
    aug_constraints.resize(n_aug, [None; 3]);

    let mut outgoing = HashMap::with_capacity(n_inf);
    for (k, &(ti, s, a, _)) in hull.iter().enumerate() {
        let inf = n + k;
        outgoing.insert(a, inf);
        aug_neighbors[ti][s] = Some(inf);
        aug_neighbors[inf][0] = Some(ti);
        aug_constraints[inf][0] = constraints[ti][s];
    }

    // Ring at ∞: side 2 of U (∞–b) meets side 1 of U' with vertices[2]=b.
    for (i, &(_, _, _a, b)) in hull.iter().enumerate() {
        if let Some(&next) = outgoing.get(&b) {
            aug_neighbors[n + i][2] = Some(next);
            aug_neighbors[next][1] = Some(n + i);
        }
    }

    (aug_neighbors, aug_constraints, hull)
}

/// Odd/even interior selection for a polygon CDT: faces reachable from outer
/// by crossing an odd number of constraints form the interior.
///
/// # Errors
/// Returns a classification error if no interior can be identified.
///
/// # Panics
/// Panics if neighbor indices or side arrays are inconsistent with the triangles.
pub(crate) fn select_polygon_interior(
    basic: &BasicTriangulation,
) -> Result<Vec<usize>, TriangulationError> {
    let n = basic.triangles.len();
    if n == 0 {
        return Err(TriangulationError::RegionClassification);
    }
    // Boundary faces: any triangle with a null neighbor side that is constrained
    // (outer boundary) or unconstrained (should not happen in closed polygon).
    // Parity BFS from outside: start at a virtual outer, cross every boundary side.
    let mut parity = vec![None; n]; // Some(odd)=interior candidate
    let mut q = VecDeque::new();

    // Mark all triangles with a missing neighbor as adjacent to exterior with
    // parity = (constraint on that side ? 1 : 0)
    for (ti, slot) in parity.iter_mut().enumerate() {
        for s in 0..3 {
            if basic.neighbors[ti][s].is_none() {
                let p = u8::from(basic.constraints[ti][s].is_some());
                match *slot {
                    None => {
                        *slot = Some(p);
                        q.push_back(ti);
                    }
                    Some(old) => {
                        if old != p {
                            // conflicting — still take min discovery
                        }
                    }
                }
            }
        }
    }

    if q.is_empty() {
        // No boundary? Fully constrained internal only — treat component of max size with odd
        return Err(TriangulationError::RegionClassification);
    }

    while let Some(t) = q.pop_front() {
        let p = parity[t].expect("only labeled triangles are queued");
        for s in 0..3 {
            if let Some(nb) = basic.neighbors[t][s] {
                let cross = u8::from(basic.constraints[t][s].is_some());
                let np = p ^ cross;
                if parity[nb].is_none() {
                    parity[nb] = Some(np);
                    q.push_back(nb);
                }
            }
        }
    }

    let interior: Vec<usize> = parity
        .iter()
        .enumerate()
        .filter_map(|(i, p)| if p == &Some(1) { Some(i) } else { None })
        .collect();

    if interior.is_empty() {
        return Err(TriangulationError::RegionClassification);
    }

    // Connectivity of interior under non-constraint adjacency
    let mut seen = vec![false; n];
    let mut stack = vec![interior[0]];
    seen[interior[0]] = true;
    let mut count = 0;
    while let Some(t) = stack.pop() {
        count += 1;
        for s in 0..3 {
            if basic.constraints[t][s].is_some() {
                continue;
            }
            if let Some(nb) = basic.neighbors[t][s] {
                if parity[nb] == Some(1) && !seen[nb] {
                    seen[nb] = true;
                    stack.push(nb);
                }
            }
        }
    }
    if count != interior.len() {
        return Err(TriangulationError::RegionClassification);
    }
    Ok(interior)
}

fn ensure_ccw(verts: &[Point2], tri: [usize; 3]) -> [usize; 3] {
    let a = verts[tri[0]];
    let b = verts[tri[1]];
    let c = verts[tri[2]];
    let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if cross < 0.0 {
        [tri[0], tri[2], tri[1]]
    } else {
        tri
    }
}

fn canonical(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

impl From<InputError> for TriangulationError {
    fn from(_: InputError) -> Self {
        TriangulationError::RegionClassification
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Polygon;

    #[test]
    fn square_cdt() {
        let poly = Polygon::new(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(0.0, 1.0),
            ],
            vec![],
        )
        .unwrap();
        let basic = build_basic_triangulation(poly.as_pslg()).unwrap();
        assert!(basic.triangles.len() >= 2);
        let interior = select_polygon_interior(&basic).unwrap();
        assert_eq!(interior.len(), 2, "both square triangles are interior");
    }

    #[test]
    fn ring_reversal_same_interior() {
        let cw = Polygon::new(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.0, 1.0),
                Point2::new(1.0, 1.0),
                Point2::new(1.0, 0.0),
            ],
            vec![],
        )
        .unwrap();
        let ccw = Polygon::new(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(0.0, 1.0),
            ],
            vec![],
        )
        .unwrap();
        let a = build_basic_triangulation(cw.as_pslg()).unwrap();
        let b = build_basic_triangulation(ccw.as_pslg()).unwrap();
        let ia = select_polygon_interior(&a).unwrap();
        let ib = select_polygon_interior(&b).unwrap();
        assert_eq!(ia.len(), ib.len());
    }

    #[test]
    fn collinear_hull_keeps_each_boundary_edge_and_the_exterior_component() {
        let mut ring = vec![
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(2., 0.),
            Point2::new(2., 2.),
            Point2::new(1., 1.),
            Point2::new(0., 2.),
        ];
        for _ in 0..2 {
            let polygon = Polygon::new(ring.clone(), vec![]).expect("concave polygon");
            let mesh = build_basic_triangulation(polygon.as_pslg()).expect("triangulation");
            let inside = select_polygon_interior(&mesh).expect("interior");
            assert_eq!(inside.len(), 4, "four interior triangles");
            assert_eq!(mesh.infinite_hull.len(), 5, "including both bottom edges");
            let outside = mesh.infinite_hull[0].2;
            for &(ti, side, component) in &mesh.infinite_hull {
                assert_eq!(component, outside, "one connected exterior");
                assert_eq!(mesh.neighbors[ti][side], None, "finite mesh stays open");
                assert_eq!(
                    mesh.constraints[ti][side].is_some(),
                    inside.contains(&ti),
                    "the unconstrained hull side opens into the notch"
                );
            }
            for (ti, &component) in mesh.components.iter().enumerate() {
                assert_eq!(
                    component == Some(outside),
                    !inside.contains(&ti),
                    "triangle {ti} on the wrong side of the hull"
                );
            }
            ring.reverse();
        }
    }

    #[test]
    fn clockwise_hull_edge_keeps_polygon_in_one_component() {
        let poly = Polygon::from_flat(
            &[[0.0, 0.0], [0.0, 3.0], [4.0, 4.0], [6.0, 1.0], [4.0, 0.0]],
            &[0],
        )
        .unwrap();
        let basic = build_basic_triangulation(poly.as_pslg()).unwrap();
        let interior = select_polygon_interior(&basic).unwrap();
        assert_eq!(interior.len(), 3);
        let component = basic.components[interior[0]];
        for &ti in &interior {
            assert_eq!(basic.components[ti], component);
        }
    }

    #[test]
    fn coincident_ring_vertices_preserve_all_constraints() {
        let poly = Polygon::from_flat(
            &[
                [0.0, 0.0],
                [6.0, 0.0],
                [6.0, 6.0],
                [0.0, 6.0],
                [0.0, 3.0],
                [1.0, 2.0],
                [2.0, 3.0],
                [1.0, 4.0],
                [0.0, 3.0],
            ],
            &[0, 5],
        )
        .unwrap();
        let basic = build_basic_triangulation(poly.as_pslg()).unwrap();
        let mut present = vec![false; poly.edges().len()];
        for &edge in basic.constraints.iter().flatten().flatten() {
            present[crate::index(edge)] = true;
        }
        assert!(present.iter().all(|&found| found), "{present:?}");
        let interior = select_polygon_interior(&basic).unwrap();
        let component = basic.components[interior[0]];
        assert!(interior.iter().all(|&ti| basic.components[ti] == component));
    }
}
