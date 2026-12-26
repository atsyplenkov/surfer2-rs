//! Input models: general PSLG and polygon-with-holes façade.
//!
//! Upstream: `surf/src/BasicInput.*`, `GraphML` vertex/edge loading in `BGLGraph.*`.
//! Additive edge weights from `GraphML` are intentionally omitted (upstream never
//! applies them to propagation).

use crate::error::InputError;
use crate::geometry::{require_finite_point, Point2};

mod sweep;

/// Undirected input constraint with multiplicative positive weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputEdge {
    /// Endpoint indices in the graph's vertex array.
    pub vertices: [usize; 2],
    /// Multiplicative wavefront speed.
    pub weight: f64,
}

impl InputEdge {
    /// Creates an edge; the graph constructor validates its indices and speed.
    pub fn new(v0: usize, v1: usize, weight: f64) -> Self {
        Self {
            vertices: [v0, v1],
            weight,
        }
    }

    /// Returns the endpoint indices in ascending order.
    #[inline]
    pub fn normalized_endpoints(self) -> (usize, usize) {
        let a = self.vertices[0];
        let b = self.vertices[1];
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    }
}

/// Planar straight-line graph accepted by the general skeleton API.
#[derive(Debug, Clone, PartialEq)]
pub struct Pslg {
    vertices: Vec<Point2>,
    edges: Vec<InputEdge>,
}

impl Pslg {
    /// Validates a graph with explicit edge speeds.
    ///
    /// # Errors
    /// Rejects empty or invalid geometry, invalid indices and invalid weights.
    pub fn new(vertices: Vec<Point2>, edges: Vec<InputEdge>) -> Result<Self, InputError> {
        validate_pslg(&vertices, &edges)?;
        Ok(Self { vertices, edges })
    }

    /// Builds a graph from indexed edges, defaulting omitted weights to one.
    ///
    /// # Errors
    /// Rejects inconsistent array lengths or a graph that fails [`Self::new`].
    pub fn from_flat(
        xy: &[[f64; 2]],
        edge_vertices: &[[usize; 2]],
        weights: Option<&[f64]>,
    ) -> Result<Self, InputError> {
        if xy.is_empty() {
            return Err(InputError::Empty);
        }
        let vertices: Vec<Point2> = xy.iter().copied().map(Point2::from_array).collect();
        let edges = match weights {
            None => edge_vertices
                .iter()
                .map(|e| InputEdge::new(e[0], e[1], 1.0))
                .collect(),
            Some(w) => {
                if w.len() != edge_vertices.len() {
                    return Err(InputError::WeightCountMismatch {
                        expected: edge_vertices.len(),
                        actual: w.len(),
                    });
                }
                edge_vertices
                    .iter()
                    .zip(w.iter())
                    .map(|(e, &weight)| InputEdge::new(e[0], e[1], weight))
                    .collect()
            }
        };
        Self::new(vertices, edges)
    }

    /// Returns vertices in input order.
    #[inline]
    pub fn vertices(&self) -> &[Point2] {
        &self.vertices
    }

    /// Returns constraints in input order.
    #[inline]
    pub fn edges(&self) -> &[InputEdge] {
        &self.edges
    }

    /// Counts graph vertices.
    #[inline]
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Counts graph constraints.
    #[inline]
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }
}

/// Polygon with optional holes. Ring winding is ignored; interior is the
/// odd-parity region of the constraint arrangement.
#[derive(Debug, Clone, PartialEq)]
pub struct Polygon {
    graph: Pslg,
    /// `ring_offsets[i]` = start vertex index of ring i; final sentinel = vertex count.
    ring_offsets: Vec<usize>,
}

impl Polygon {
    /// Validates an exterior ring and its holes and constructs their closing edges.
    ///
    /// # Errors
    /// Rejects invalid rings, intersecting constraints and improperly nested holes.
    pub fn new(exterior: Vec<Point2>, holes: Vec<Vec<Point2>>) -> Result<Self, InputError> {
        let mut rings = Vec::with_capacity(1 + holes.len());
        rings.push(exterior);
        rings.extend(holes);
        from_rings(rings)
    }

    /// Flat coordinates with ring start offsets. `ring_offsets` must include a
    /// trailing sentinel equal to `xy.len()`, or omit it (inferred).
    ///
    /// # Errors
    /// Rejects malformed offsets or invalid polygon rings.
    pub fn from_flat(xy: &[[f64; 2]], ring_offsets: &[usize]) -> Result<Self, InputError> {
        if xy.is_empty() || ring_offsets.is_empty() {
            return Err(InputError::Empty);
        }
        let mut offsets: Vec<usize> = ring_offsets.to_vec();
        if offsets.last() != Some(&xy.len()) {
            offsets.push(xy.len());
        }
        let mut min = 0;
        for (index, &offset) in ring_offsets.iter().enumerate() {
            let max = if index == 0 { 0 } else { xy.len() };
            if !(min..=max).contains(&offset) {
                return Err(InputError::InvalidRingOffset {
                    index,
                    offset,
                    min,
                    max,
                });
            }
            min = offset;
        }
        let mut rings = Vec::with_capacity(offsets.len() - 1);
        for w in offsets.windows(2) {
            let ring: Vec<Point2> = xy[w[0]..w[1]]
                .iter()
                .copied()
                .map(Point2::from_array)
                .collect();
            rings.push(ring);
        }
        from_rings(rings)
    }

    /// Returns the exterior vertices followed by each hole's vertices.
    #[inline]
    pub fn vertices(&self) -> &[Point2] {
        self.graph.vertices()
    }

    /// Returns ring edges including the closing edge of each ring.
    #[inline]
    pub fn edges(&self) -> &[InputEdge] {
        self.graph.edges()
    }

    /// Returns ring starts followed by the total vertex count.
    #[inline]
    pub fn ring_offsets(&self) -> &[usize] {
        &self.ring_offsets
    }

    /// Counts the exterior ring and all holes.
    #[inline]
    pub fn ring_count(&self) -> usize {
        self.ring_offsets.len().saturating_sub(1)
    }

    /// Counts interior rings only.
    #[inline]
    pub fn hole_count(&self) -> usize {
        self.ring_count().saturating_sub(1)
    }

    /// Borrows the validated ring graph with unit edge weights.
    #[must_use]
    pub fn as_pslg(&self) -> &Pslg {
        &self.graph
    }
}

fn from_rings(mut rings: Vec<Vec<Point2>>) -> Result<Polygon, InputError> {
    if rings.is_empty() {
        return Err(InputError::Empty);
    }
    for (ri, ring) in rings.iter_mut().enumerate() {
        strip_closing_duplicate(ring);
        if ring.len() < 3 {
            return Err(InputError::RingTooSmall { ring: ri });
        }
        for (i, p) in ring.iter().enumerate() {
            require_finite_point(*p, i)?;
        }
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            if ring[i] == ring[j] {
                return Err(InputError::DuplicateConsecutiveVertices {
                    ring: ri,
                    offset: i,
                });
            }
        }
    }

    let mut vertices = Vec::new();
    let mut edges = Vec::new();
    let mut ring_offsets = Vec::with_capacity(rings.len() + 1);
    ring_offsets.push(0);

    for ring in &rings {
        let base = vertices.len();
        let n = ring.len();
        vertices.extend_from_slice(ring);
        for i in 0..n {
            let v0 = base + i;
            let v1 = base + ((i + 1) % n);
            edges.push(InputEdge::new(v0, v1, 1.0));
        }
        ring_offsets.push(vertices.len());
    }

    let graph = Pslg::new(vertices, edges)?;
    // At a point contact the shared corner is on both boundaries. Probe
    // off the contact regardless of where either ring starts.
    if rings.len() > 1 {
        let exterior = &rings[0];
        for (hi, hole) in rings.iter().enumerate().skip(1) {
            let inside = hole.iter().find(|p| !exterior.contains(p));
            let outside = exterior.iter().find(|p| !hole.contains(p));
            if !inside.is_some_and(|&p| point_in_ring_odd_even(p, exterior))
                || !outside.is_some_and(|&p| !point_in_ring_odd_even(p, hole))
            {
                return Err(InputError::HoleOutsideExterior { hole: hi - 1 });
            }
        }
    }

    Ok(Polygon {
        graph,
        ring_offsets,
    })
}

fn strip_closing_duplicate(ring: &mut Vec<Point2>) {
    if ring.len() >= 2 {
        let first = ring[0];
        let last = *ring.last().expect("ring length was checked");
        if first == last {
            ring.pop();
        }
    }
}

fn validate_pslg(vertices: &[Point2], edges: &[InputEdge]) -> Result<(), InputError> {
    if vertices.is_empty() {
        return Err(InputError::Empty);
    }
    for (i, p) in vertices.iter().enumerate() {
        require_finite_point(*p, i)?;
    }
    let n = vertices.len();
    let mut seen = std::collections::BTreeSet::new();
    for (ei, e) in edges.iter().enumerate() {
        let v0 = e.vertices[0];
        let v1 = e.vertices[1];
        if v0 >= n || v1 >= n {
            return Err(InputError::VertexIndexOutOfRange {
                index: v0.max(v1),
                vertex_count: n,
            });
        }
        if v0 == v1 || vertices[v0] == vertices[v1] {
            return Err(InputError::ZeroLengthEdge { edge: ei, v0, v1 });
        }
        if !(e.weight.is_finite() && e.weight > 0.0) {
            return Err(InputError::NonPositiveWeight {
                edge: ei,
                weight: e.weight,
            });
        }
        let key = e.normalized_endpoints();
        if !seen.insert(key) {
            return Err(InputError::DuplicateEdge {
                v0: key.0,
                v1: key.1,
            });
        }
    }

    sweep::check_crossings(vertices, edges)
}

/// Odd-even fill rule; boundary counts as outside for hole nesting probes.
fn point_in_ring_odd_even(p: Point2, ring: &[Point2]) -> bool {
    let mut inside = false;
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let pi = ring[i];
        let pj = ring[j];
        let intersect = ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_square_polygon() {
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
        assert_eq!(poly.as_pslg().vertex_count(), 4);
        assert_eq!(poly.edges().len(), 4);
        assert_eq!(poly.hole_count(), 0);
    }

    #[test]
    fn closing_duplicate_stripped() {
        let poly = Polygon::from_flat(
            &[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0], [0.0, 0.0]],
            &[0],
        )
        .unwrap();
        assert_eq!(poly.vertices().len(), 4);
    }

    #[test]
    fn rejects_zero_weight() {
        let err = Pslg::from_flat(&[[0.0, 0.0], [1.0, 0.0]], &[[0, 1]], Some(&[0.0])).unwrap_err();
        assert!(matches!(err, InputError::NonPositiveWeight { .. }));
    }

    #[test]
    fn rejects_crossing() {
        let err = Pslg::from_flat(
            &[[0.0, 0.0], [1.0, 1.0], [0.0, 1.0], [1.0, 0.0]],
            &[[0, 1], [2, 3]],
            None,
        )
        .unwrap_err();
        assert!(matches!(err, InputError::CrossingConstraints { .. }));
    }

    #[test]
    fn crossing_sweep_matches_open_segments_on_a_grid() {
        let points: Vec<_> = (0..9)
            .map(|i| Point2::new(f64::from(i % 3), f64::from(i / 3)))
            .collect();
        let edges: Vec<_> = (0..9)
            .flat_map(|i| (0..i).map(move |j| InputEdge::new(i, j, 1.)))
            .collect();
        let crosses = |a: InputEdge, b: InputEdge| {
            let [p, q] = a.vertices.map(|i| points[i]);
            let [r, s] = b.vertices.map(|i| points[i]);
            crate::geometry::segments_properly_intersect(p, q, r, s)
        };
        for (i, &a) in edges.iter().enumerate() {
            for (j, &b) in edges[..i].iter().enumerate() {
                for &c in &edges[..j] {
                    let expected = crosses(a, b) || crosses(a, c) || crosses(b, c);
                    let result = Pslg::new(points.clone(), vec![a, b, c]);
                    assert_eq!(
                        matches!(result, Err(InputError::CrossingConstraints { .. })),
                        expected,
                        "edges {a:?}, {b:?}, {c:?}"
                    );
                    if !expected {
                        result.expect(
                            "shared endpoints, T contacts and collinear overlaps are legal",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn crossing_at_a_shared_endpoint_of_other_edges() {
        let points = [
            [-2., 0.],
            [2., 0.],
            [-0., -2.],
            [0., 2.],
            [-1., -1.],
            [0., 0.],
            [1., 1.],
        ];
        let edges = [[4, 5], [5, 6], [1, 0], [3, 2]];
        assert_eq!(
            Pslg::from_flat(&points, &edges, None).expect_err("horizontal crosses vertical"),
            InputError::CrossingConstraints { e0: 2, e1: 3 },
            "the two contacts must not hide a proper crossing"
        );
    }

    #[test]
    fn hole_inside_square() {
        let poly = Polygon::new(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(3.0, 0.0),
                Point2::new(3.0, 3.0),
                Point2::new(0.0, 3.0),
            ],
            vec![vec![
                Point2::new(1.0, 1.0),
                Point2::new(2.0, 1.0),
                Point2::new(2.0, 2.0),
                Point2::new(1.0, 2.0),
            ]],
        )
        .unwrap();
        assert_eq!(poly.hole_count(), 1);
        assert_eq!(poly.edges().len(), 8);
    }
}
