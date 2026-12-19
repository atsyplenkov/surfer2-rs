//! Structured errors for the public API.
//!
//! Translated from Surfer2 assert/exit failure modes into recoverable enums.
//! Upstream: various `assert` / `exit` sites in `surf/src/*`.

use thiserror::Error;

/// Invalid planar straight-line graph or polygon input.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum InputError {
    /// The required input is empty.
    #[error("input is empty")]
    Empty,

    /// The supplied weights do not correspond one-to-one to constraints.
    #[error("expected {expected} edge weights, got {actual}")]
    WeightCountMismatch {
        /// Number of edges.
        expected: usize,
        /// Number of supplied weights.
        actual: usize,
    },

    /// Ring starts must begin at zero, be ordered and fit the coordinate array.
    #[error("invalid ring offset {offset} at index {index} (expected {min}..={max})")]
    InvalidRingOffset {
        /// Position in the offsets array.
        index: usize,
        /// Supplied start.
        offset: usize,
        /// Earliest permitted start.
        min: usize,
        /// Latest permitted start.
        max: usize,
    },

    /// A vertex coordinate is infinite or NaN.
    #[error("non-finite coordinate at vertex {index}")]
    NonFiniteCoordinate {
        /// Offending index.
        index: usize,
    },

    /// An endpoint references a missing vertex.
    #[error("vertex index {index} out of range (vertex count {vertex_count})")]
    VertexIndexOutOfRange {
        /// Offending index.
        index: usize,
        /// Number of available vertices.
        vertex_count: usize,
    },

    /// The endpoints of an edge coincide.
    #[error("edge {edge} is degenerate (zero length) between vertices {v0} and {v1}")]
    ZeroLengthEdge {
        /// Input edge index.
        edge: usize,
        /// First endpoint index.
        v0: usize,
        /// Second endpoint index.
        v1: usize,
    },

    /// An edge speed is invalid.
    #[error("edge {edge} has non-positive weight {weight}")]
    NonPositiveWeight {
        /// Input edge index.
        edge: usize,
        /// Supplied wavefront speed.
        weight: f64,
    },

    /// Adjacent ring vertices coincide.
    #[error("duplicate consecutive vertices in ring {ring} at offset {offset}")]
    DuplicateConsecutiveVertices {
        /// Ring index, starting with the exterior.
        ring: usize,
        /// Position within the ring.
        offset: usize,
    },

    /// Two constraints intersect improperly.
    #[error("self-intersecting or improperly nested rings (edge {e0} vs {e1})")]
    CrossingConstraints {
        /// First constraint index.
        e0: usize,
        /// Second constraint index.
        e1: usize,
    },

    /// A hole is not strictly inside the outer ring.
    #[error("hole {hole} is not strictly inside the exterior")]
    HoleOutsideExterior {
        /// Offending hole index.
        hole: usize,
    },

    /// Two edges connect the same pair of vertices.
    #[error("duplicate input edge between vertices {v0} and {v1}")]
    DuplicateEdge {
        /// First endpoint index.
        v0: usize,
        /// Second endpoint index.
        v1: usize,
    },

    /// A ring has fewer than three distinct vertices.
    #[error("ring {ring} has fewer than 3 distinct vertices")]
    RingTooSmall {
        /// Ring index, starting with the exterior.
        ring: usize,
    },
}

/// Failures during constrained Delaunay construction or region labeling.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum TriangulationError {
    /// Two constraints became identical after merging coincident vertices.
    #[error("input edges {first} and {second} coincide")]
    CoincidentConstraints {
        /// Earlier constraint.
        first: usize,
        /// Conflicting constraint.
        second: usize,
    },

    /// The triangulator rejected a vertex.
    #[error("CDT vertex insertion failed at input vertex {index}")]
    VertexInsertion {
        /// Offending index.
        index: usize,
    },

    /// The triangulation did not preserve an input edge.
    #[error("constraint for input edge {edge} was split or lost during CDT")]
    ConstraintSplitOrLost {
        /// Input edge index.
        edge: usize,
    },

    /// The requested component does not exist.
    #[error("requested component {index} does not exist ({count} components)")]
    ComponentOutOfRange {
        /// Offending index.
        index: usize,
        /// Number of available components.
        count: usize,
    },

    /// The triangulation could not be partitioned into regions.
    #[error("failed to classify planar regions")]
    RegionClassification,
}

/// Failures during kinetic propagation.
#[derive(Debug, Clone, PartialEq, Error)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum PropagationError {
    /// An event disagrees with its triangle's state.
    #[error("inconsistent event for triangle {triangle:?} at time {time}")]
    InconsistentEvent {
        /// Affected triangle identifier.
        triangle: u64,
        /// Wavefront time.
        time: f64,
    },

    /// Repeated events failed to advance the wavefront.
    #[error("non-advancing event loop detected (component {component}, time {time})")]
    NonAdvancingLoop {
        /// Affected region.
        component: usize,
        /// Wavefront time.
        time: f64,
    },

    /// The kinetic mesh violates a connectivity invariant.
    #[error("topology invariant violated: {detail}")]
    TopologyInvariant {
        /// Description of the failure.
        detail: String,
    },
}

/// Failures while building or querying the skeleton DCEL / offsets.
#[derive(Debug, Clone, PartialEq, Error)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum SkeletonError {
    /// Input validation failed.
    #[error(transparent)]
    Input(#[from] InputError),

    /// Construction or labeling of the initial mesh failed.
    #[error(transparent)]
    Triangulation(#[from] TriangulationError),

    /// Wavefront propagation failed.
    #[error(transparent)]
    Propagation(#[from] PropagationError),

    /// The output cannot form a manifold subdivision.
    #[error("non-manifold topology while building DCEL: {detail}")]
    NonManifoldTopology {
        /// Description of the failure.
        detail: String,
    },

    /// A face boundary could not be closed.
    #[error("incomplete DCEL face cycle: {detail}")]
    IncompleteFaceCycle {
        /// Description of the failure.
        detail: String,
    },

    /// A contour could not be extracted at the requested time.
    #[error("offset construction failed at time {time}: {detail}")]
    Offset {
        /// Wavefront time.
        time: f64,
        /// Description of the failure.
        detail: String,
    },
}
