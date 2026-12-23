//! Safe skeleton DCEL built from authoritative arc records.
//!
//! Upstream: `surf/src/SkeletonDCEL.*` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.
//!
//! Unlike upstream's late pointer walk, halfedges are emitted from arc
//! records and validated before return.

mod cycles;
mod endpoints;

use rustc_hash::{FxBuildHasher, FxHashMap as HashMap};

use crate::error::SkeletonError;
use crate::geometry::{Point2, Ray2, Segment2};
use crate::triangulation::KineticTriangulation;
use crate::wavefront::vertex::VertexId;

use cycles::{connect_face_cycles, validate_bounded_face_cycles};
use endpoints::{arc_keys, ensure_node, expand_arcs, EndKey, EndpointUf};

/// Fast non-crypto map for integer/EndKey sewing tables (no `SipHash` tax).
#[inline]
pub(super) fn sewing_map<K, V>(capacity: usize) -> HashMap<K, V> {
    HashMap::with_capacity_and_hasher(capacity, FxBuildHasher)
}

/// Fast non-crypto set twin of [`sewing_map`].
#[inline]
pub(super) fn sewing_set<K>(capacity: usize) -> rustc_hash::FxHashSet<K> {
    rustc_hash::FxHashSet::with_capacity_and_hasher(capacity, FxBuildHasher)
}

/// Index into the skeleton's node array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);
/// Index into the skeleton's directed halfedges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HalfEdgeId(pub u32);
/// Index into the skeleton's face array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FaceId(pub u32);

/// A junction of skeleton arcs or an endpoint at infinity.
#[derive(Debug, Clone)]
pub struct Node {
    /// Location in the input plane, absent at infinity.
    pub point: Option<Point2>,
    /// Wavefront time at the junction.
    pub time: f64,
    /// Whether this node represents infinity.
    pub is_infinite: bool,
}

/// A directed boundary arc in the skeleton subdivision.
#[derive(Debug, Clone)]
pub struct HalfEdge {
    /// Oppositely directed halfedge on the other side.
    pub twin: HalfEdgeId,
    /// Following halfedge around the incident face.
    pub next: HalfEdgeId,
    /// Preceding halfedge around the incident face.
    pub prev: HalfEdgeId,
    /// Face bounded on this side of the arc.
    pub face: FaceId,
    /// Starting node; the twin starts at the destination.
    pub origin: NodeId,
    /// Geometric support of this boundary.
    pub geometry: ArcGeometry,
    /// Whether the arc belongs to the original input.
    pub is_input: bool,
}

/// Geometric representation of a skeleton halfedge.
#[derive(Debug, Clone)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum ArcGeometry {
    /// A bounded skeleton ridge.
    Segment(Segment2),
    /// A ridge extending to infinity.
    Ray(Ray2),
    /// Topological closure where C++ skips the infinite vertex.
    InfinityChord,
    /// Input edge at time 0.
    Input(Segment2),
}

/// Region swept out by a wavefront edge.
#[derive(Debug, Clone)]
pub struct Face {
    /// Original constraint index, if this face has one.
    pub source_input_edge: Option<u32>,
    /// Whether a bevel generated this face.
    pub is_beveling: bool,
    /// Planar component containing this face.
    pub component: usize,
    /// Entry point for walking the boundary, if present.
    pub halfedge: Option<HalfEdgeId>,
}

const MIN_SEGMENT_LENGTH: f64 = 1e-15;

/// Finite skeleton segment for public iteration (non-input arcs once each).
/// [`Skeleton::finite_segments`] uses the same coordinates for a shared node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkeletonSegment {
    /// Position at the start node.
    pub start: Point2,
    /// Position at the end node.
    pub end: Point2,
    /// Wavefront time at the start.
    pub start_time: f64,
    /// Wavefront time at the end.
    pub end_time: f64,
    /// Planar component of the ridge.
    pub component: usize,
    /// Face index to the left of the directed segment.
    pub left_face: usize,
    /// Face index to the right of the directed segment.
    pub right_face: usize,
    start_node: NodeId,
    end_node: NodeId,
}

impl SkeletonSegment {
    /// Returns the junction where this segment begins.
    pub fn start_node(self) -> NodeId {
        self.start_node
    }

    /// Returns the junction where this segment ends.
    pub fn end_node(self) -> NodeId {
        self.end_node
    }
}

/// Straight skeleton represented as a doubly connected edge list.
#[derive(Debug, Clone)]
pub struct Skeleton {
    /// Junctions indexed by [`NodeId`].
    pub nodes: Vec<Node>,
    /// Directed arcs indexed by [`HalfEdgeId`].
    pub halfedges: Vec<HalfEdge>,
    /// Swept regions indexed by [`FaceId`].
    pub faces: Vec<Face>,
    segments: Vec<SkeletonSegment>,
    /// Input-footprint bbox diagonal (original PSLG vertices at t=0).
    footprint_extent: f64,
}

impl Skeleton {
    /// Returns all junctions, including nodes at infinity.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    /// Returns both orientations of each boundary arc.
    pub fn halfedges(&self) -> &[HalfEdge] {
        &self.halfedges
    }
    /// Returns the faces in identifier order.
    pub fn faces(&self) -> &[Face] {
        &self.faces
    }

    /// Finite skeleton segments after the documented runaway cutoff.
    ///
    /// Emission stores every finite-looking arc ([`Self::stored_segments`]).
    /// This iterator uses shared-node coordinates, then applies the filter.
    /// It is the view used by [`Self::segment_count`], [`Self::node_count`],
    /// and [`Self::total_finite_length`].
    ///
    /// A segment is kept when its endpoints and times are finite,
    /// `end_time >= start_time >= 0`, and its length `ℓ` satisfies
    /// `1e-15 < ℓ ≤ 2 · D`. `D` is the axis-aligned bounding-box diagonal of
    /// the input footprint (original PSLG vertices at t=0), the same extent
    /// used for junction epsilon, scene gap, and endpoint-union tolerance.
    /// An empty or degenerate footprint floors `D` at 1 on that multiplier.
    pub fn finite_segments(&self) -> impl Iterator<Item = SkeletonSegment> + '_ {
        let max_len = self.footprint_extent.max(1.0) * 2.0;
        self.segments
            .iter()
            .copied()
            .map(|mut s| {
                s.start = self.nodes[crate::index(s.start_node.0)]
                    .point
                    .unwrap_or(s.start);
                s.end = self.nodes[crate::index(s.end_node.0)]
                    .point
                    .unwrap_or(s.end);
                s
            })
            .filter(move |s| {
                if !(s.start.is_finite()
                    && s.end.is_finite()
                    && s.start_time.is_finite()
                    && s.end_time.is_finite()
                    && s.end_time >= s.start_time
                    && s.start_time >= 0.0)
                {
                    return false;
                }
                let len = s.start.distance_to(s.end);
                len > MIN_SEGMENT_LENGTH && len <= max_len
            })
    }

    /// Unfiltered kinetic traces before shared-node coordinate canonicalization,
    /// including any the finite view would drop as zero-length, runaway or
    /// non-finite.
    pub fn stored_segments(&self) -> &[SkeletonSegment] {
        &self.segments
    }

    /// Counts distinct endpoints of the filtered finite segments.
    pub fn node_count(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        for s in self.finite_segments() {
            seen.insert(s.start_node.0);
            seen.insert(s.end_node.0);
        }
        seen.len()
    }

    /// Counts segments passing the finite geometry filter.
    pub fn segment_count(&self) -> usize {
        self.finite_segments().count()
    }

    /// Sums the lengths of the filtered finite segments.
    #[must_use]
    pub fn total_finite_length(&self) -> f64 {
        self.finite_segments()
            .map(|s| s.start.distance_to(s.end))
            .sum()
    }

    /// Offset contours at `time`, including open two-point ridges at their
    /// exact collapse time. Filter on `closed` for polygon rings only.
    ///
    /// # Errors
    /// Returns an error for invalid time, an unclosed face cycle or unpaired crossings.
    pub fn offset(
        &self,
        time: f64,
    ) -> Result<Vec<crate::offset::OffsetPolyline>, crate::error::SkeletonError> {
        crate::offset::offset(self, time)
    }
}

/// Build a Skeleton that satisfies the production DCEL contract.
///
/// This is the only constructor from a finished kinetic triangulation.
/// Face-walk failures are retained in `IncompleteFaceCycle` diagnostics when
/// coverage cannot be completed; they are never discarded behind an unchecked
/// `Ok` return.
///
/// ```compile_fail
/// // Unchecked emission without bounded-face validation is not public.
/// use surfer2::dcel::emit_skeleton;
/// ```
pub(crate) fn build_dcel(kt: &KineticTriangulation) -> Result<Skeleton, SkeletonError> {
    let (mut sk, walk_failures) = emit_skeleton_with_diagnostics(kt)?;
    let unbounded = FaceId(crate::mesh_id(sk.faces.len().saturating_sub(1)));
    match validate_bounded_face_cycles(&sk.halfedges, &sk.faces, unbounded) {
        // Non-empty walk_failures here mean repair resolved them; validation passed.
        Ok(()) => {
            if kt.bounded_unit_speed() {
                endpoints::round_face_events(&mut sk.nodes, &mut sk.halfedges, unbounded);
            }
            Ok(sk)
        }
        Err(SkeletonError::IncompleteFaceCycle { mut detail }) => {
            append_face_walk_failures(&mut detail, &walk_failures);
            Err(SkeletonError::IncompleteFaceCycle { detail })
        }
        Err(error) => Err(error),
    }
}

fn append_face_walk_failures(detail: &mut String, walk_failures: &[String]) {
    if walk_failures.is_empty() {
        return;
    }
    detail.push_str("; face-walk failures: ");
    detail.push_str(&walk_failures.join("; "));
}

fn emit_skeleton_with_diagnostics(
    kt: &KineticTriangulation,
) -> Result<(Skeleton, Vec<String>), SkeletonError> {
    let mut uf = EndpointUf::from_links(kt);
    let n_vert = kt.vertices.len();
    let n_arcs = kt.arcs.len();
    let mut root_node = sewing_map(n_vert.saturating_mul(2));
    let (faces, unbounded) = initial_faces(kt);
    let mut skeleton = Skeleton {
        nodes: Vec::with_capacity(n_vert.saturating_mul(2)),
        halfedges: Vec::with_capacity(
            crate::index(unbounded.0)
                .saturating_mul(2)
                .saturating_add(n_arcs.saturating_mul(2)),
        ),
        faces,
        segments: Vec::with_capacity(n_arcs),
        footprint_extent: kt.footprint_extent(),
    };
    let face_base = skeleton.emit_inputs(kt, unbounded, &mut uf, &mut root_node);
    let mut vertex_left_he = sewing_map(n_vert);
    let mut ridge_pieces = sewing_map(n_vert);
    skeleton.emit_arcs(
        kt,
        unbounded,
        &mut uf,
        &mut root_node,
        &mut vertex_left_he,
        &mut ridge_pieces,
    )?;
    let Skeleton {
        nodes,
        halfedges,
        faces,
        ..
    } = &mut skeleton;
    let walk_failures = connect_face_cycles(
        kt,
        halfedges,
        faces,
        &vertex_left_he,
        &face_base,
        &ridge_pieces,
        nodes,
        unbounded,
    )?;

    for (i, he) in halfedges.iter().enumerate() {
        let twin = crate::index(he.twin.0);
        if twin >= halfedges.len() || halfedges[twin].twin.0 != crate::mesh_id(i) {
            let mut detail = format!("twin reciprocity failed at halfedge {i}");
            append_face_walk_failures(&mut detail, &walk_failures);
            return Err(SkeletonError::NonManifoldTopology { detail });
        }
    }

    Ok((skeleton, walk_failures))
}

fn initial_faces(kt: &KineticTriangulation) -> (Vec<Face>, FaceId) {
    let mut faces: Vec<Face> = kt
        .faces
        .iter()
        .map(|f| Face {
            source_input_edge: f.source_input_edge,
            is_beveling: f.is_beveling,
            component: usize::try_from(f.component).unwrap_or_default(),
            halfedge: None,
        })
        .collect();
    if faces.is_empty() {
        faces.push(Face {
            source_input_edge: None,
            is_beveling: false,
            component: 0,
            halfedge: None,
        });
    }
    // Opposite of an emanating input halfedge is not on the skeleton face
    // (C++: only the emanating side sits on the face CCB).
    let unbounded = FaceId(crate::mesh_id(faces.len()));
    faces.push(Face {
        source_input_edge: None,
        is_beveling: false,
        component: 0,
        halfedge: None,
    });
    (faces, unbounded)
}

impl Skeleton {
    fn append_pair(
        &mut self,
        origins: [NodeId; 2],
        faces: [FaceId; 2],
        geometry: [ArcGeometry; 2],
    ) -> u32 {
        let he = crate::mesh_id(self.halfedges.len());
        let [forward, reverse] = geometry;
        let twin = he + 1;
        self.halfedges.push(HalfEdge {
            twin: HalfEdgeId(twin),
            next: HalfEdgeId(he),
            prev: HalfEdgeId(he),
            face: faces[0],
            origin: origins[0],
            is_input: matches!(forward, ArcGeometry::Input(_)),
            geometry: forward,
        });
        self.halfedges.push(HalfEdge {
            twin: HalfEdgeId(he),
            next: HalfEdgeId(twin),
            prev: HalfEdgeId(twin),
            face: faces[1],
            origin: origins[1],
            is_input: matches!(reverse, ArcGeometry::Input(_)),
            geometry: reverse,
        });
        he
    }

    fn emit_inputs(
        &mut self,
        kt: &KineticTriangulation,
        unbounded: FaceId,
        uf: &mut EndpointUf,
        root_node: &mut HashMap<EndKey, u32>,
    ) -> HashMap<u32, u32> {
        let mut face_base = sewing_map(kt.faces.len());
        // One emanating input HE per input face, from the two *initial*
        // kinetic vertices of that edge. Current WavefrontEdge::endpoints are
        // rewritten by splits/collapses and must not be used as t=0 corners.
        let mut face_ends: HashMap<u32, [Option<VertexId>; 2]> = sewing_map(kt.faces.len());
        for (id, v) in &kt.vertices {
            if !v.is_initial || v.source_input_vertex.is_some() {
                continue;
            }
            if kt.infinite_vertex == Some(id) {
                continue;
            }
            for (side, &edge) in v.incident_edges.iter().enumerate() {
                let Some(eid) = edge else {
                    continue;
                };
                let Some(e) = kt.edges.get(eid) else {
                    continue;
                };
                if e.is_beveling {
                    continue;
                }
                let slot = face_ends.entry(e.skeleton_face).or_insert([None, None]);
                let idx = 1 - side; // side 1 = origin, side 0 = dest
                if slot[idx].is_none() {
                    slot[idx] = Some(id);
                }
            }
        }
        let mut face_ids: Vec<u32> = face_ends.keys().copied().collect();
        face_ids.sort_unstable();
        for face_id in face_ids {
            let ends = face_ends[&face_id];
            let (Some(va), Some(vb)) = (ends[0], ends[1]) else {
                continue;
            };
            let p0 = kt.vertices[va].pos_start;
            let p1 = kt.vertices[vb].pos_start;
            let n0 = ensure_node(uf, &mut self.nodes, root_node, EndKey::start(va), p0, 0.0);
            let n1 = ensure_node(uf, &mut self.nodes, root_node, EndKey::start(vb), p1, 0.0);
            let face = FaceId(face_id);
            let he = self.append_pair(
                [n0, n1],
                [face, unbounded],
                [
                    ArcGeometry::Input(Segment2::new(p0, p1)),
                    ArcGeometry::Input(Segment2::new(p1, p0)),
                ],
            );
            if let Some(record) = self.faces.get_mut(crate::index(face.0)) {
                record.halfedge.get_or_insert(HalfEdgeId(he));
            }
            face_base.entry(face.0).or_insert(he);
        }
        face_base
    }

    fn append_infinite_node(&mut self) -> NodeId {
        let id = NodeId(crate::mesh_id(self.nodes.len()));
        self.nodes.push(Node {
            point: None,
            time: f64::INFINITY,
            is_infinite: true,
        });
        id
    }

    fn emit_arcs(
        &mut self,
        kt: &KineticTriangulation,
        unbounded: FaceId,
        uf: &mut EndpointUf,
        root_node: &mut HashMap<EndKey, u32>,
        vertex_left_he: &mut HashMap<VertexId, u32>,
        ridge_pieces: &mut HashMap<VertexId, Vec<(u64, u32)>>,
    ) -> Result<(), SkeletonError> {
        let emit_face = |f: u32| {
            if f < unbounded.0 {
                FaceId(f)
            } else {
                unbounded
            }
        };

        let mut infinite_node = None;
        let (expanded, identity_unions) = expand_arcs(&kt.arcs);
        for (a, b) in identity_unions {
            uf.union(a, b);
        }
        for arc in &expanded {
            if arc.from_input_edge {
                continue;
            }
            let left = emit_face(arc.left_face);
            let right = emit_face(arc.right_face);

            let he = if let (Some(end), Some(et)) = (arc.end, arc.end_time) {
                if !(arc.start.distance_to(end) > 0.0) {
                    continue;
                }
                let (k0, k1) = arc_keys(arc);
                let n0 = ensure_node(
                    uf,
                    &mut self.nodes,
                    root_node,
                    k0,
                    arc.start,
                    arc.start_time,
                );
                let n1 = ensure_node(uf, &mut self.nodes, root_node, k1, end, et);
                // Kinetic trajectories evaluate a shared event independently.
                // Export the node's representative on every incident arc so
                // consumers can reconstruct topology from coordinates alone.
                let node_start = self.nodes[crate::index(n0.0)]
                    .point
                    .expect("finite segments have finite endpoint nodes");
                let node_end = self.nodes[crate::index(n1.0)]
                    .point
                    .expect("finite segments have finite endpoint nodes");
                let he = self.append_pair(
                    [n0, n1],
                    [left, right],
                    [
                        ArcGeometry::Segment(Segment2::new(node_start, node_end)),
                        ArcGeometry::Segment(Segment2::new(node_end, node_start)),
                    ],
                );
                self.segments.push(SkeletonSegment {
                    start: arc.start,
                    end,
                    start_time: arc.start_time,
                    end_time: et,
                    component: usize::try_from(arc.component).unwrap_or_default(),
                    left_face: crate::index(left.0),
                    right_face: crate::index(right.0),
                    start_node: n0,
                    end_node: n1,
                });
                he
            } else {
                let n0 = ensure_node(
                    uf,
                    &mut self.nodes,
                    root_node,
                    arc_keys(arc).0,
                    arc.start,
                    arc.start_time,
                );
                let inf_id = *infinite_node.get_or_insert_with(|| self.append_infinite_node());
                let vertex = arc
                    .traced_vertex()
                    .and_then(|v| kt.vertices.get(v))
                    .ok_or_else(|| SkeletonError::NonManifoldTopology {
                        detail: format!("missing trajectory for ray at {:?}", arc.start),
                    })?;

                let ray = Ray2 {
                    origin: arc.start,
                    direction: vertex.velocity,
                };
                self.append_pair(
                    [n0, inf_id],
                    [left, right],
                    [ArcGeometry::Ray(ray), ArcGeometry::Ray(ray)],
                )
            };
            if let Some(v) = arc.traced_vertex() {
                ridge_pieces
                    .entry(v)
                    .or_default()
                    .push((arc.start_time.to_bits(), he));
                if arc.ridge_origin_vertex() == Some(v) {
                    vertex_left_he.entry(v).or_insert(he);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{append_face_walk_failures, build_dcel};
    use crate::input::Polygon;
    use crate::propagator::Propagator;

    fn finished_square() -> Propagator {
        let poly =
            Polygon::from_flat(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]], &[0]).unwrap();
        let mut prop = Propagator::from_polygon(&poly).unwrap();
        while prop.step().unwrap() {}
        prop
    }

    #[test]
    fn build_dcel_returns_validated_skeleton_for_finished_propagation() {
        let prop = finished_square();
        let sk = build_dcel(&prop.kt).expect("validated skeleton");
        assert_eq!(sk.segment_count(), 4);
        assert_eq!(sk.node_count(), 5);
        let unbounded = sk.faces().len().saturating_sub(1);
        for (fi, face) in sk.faces().iter().enumerate() {
            if fi == unbounded {
                continue;
            }
            let Some(start) = face.halfedge else {
                panic!("bounded face {fi} has no root");
            };
            let mut he = crate::index(start.0);
            let mut closed = false;
            for _ in 0..=sk.halfedges().len() {
                assert_eq!(crate::index(sk.halfedges()[he].face.0), fi);
                he = crate::index(sk.halfedges()[he].next.0);
                if he == crate::index(start.0) {
                    closed = true;
                    break;
                }
            }
            assert!(closed, "bounded face {fi} cycle did not close");
        }
    }

    #[test]
    fn face_walk_failures_are_retained_on_incomplete_cycle_detail() {
        let mut detail =
            "stage=bounded-validation face=3 halfedge=9: not reachable from face root".to_string();
        append_face_walk_failures(
            &mut detail,
            &["stage=face-walk face=3 endpoint=VertexId(7) side=left: stuck".to_string()],
        );
        assert!(detail.contains("stage=bounded-validation"), "{detail}");
        assert!(detail.contains("face-walk failures:"), "{detail}");
        assert!(detail.contains("endpoint=VertexId(7)"), "{detail}");
        let mut empty = "stage=bounded-validation face=0: has no root".to_string();
        append_face_walk_failures(&mut empty, &[]);
        assert_eq!(empty, "stage=bounded-validation face=0: has no root");
    }
}
