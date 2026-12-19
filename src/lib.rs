//! Headless straight-skeleton engine: Rust port of cgalab/surfer2
//! (revision c42f9a7f969cd661d060481cd3b8bac2bdfb8dfa).
//!
//! License: GPL-3.0-or-later. See `LICENSE` and `COPYRIGHT`.
//!
//! This crate translates Surfer2's kinetic triangulation / wavefront
//! propagation semantics. GUI, CLI, GraphML/OBJ serializers, Boost, and CGAL
//! are out of scope.

pub mod dcel;
pub mod error;
mod event;
pub mod geometry;
pub mod input;
pub(crate) mod numeric;
pub(crate) mod offset;
pub(crate) mod propagator;
pub(crate) mod stats;
mod triangulation;
pub(crate) mod wavefront;

pub use dcel::{
    ArcGeometry, Face, FaceId, HalfEdge, HalfEdgeId, Node, NodeId, Skeleton, SkeletonSegment,
};
pub use error::{InputError, PropagationError, SkeletonError, TriangulationError};
pub use event::CollapseType;
pub use geometry::{Point2, Ray2, Segment2};
pub use input::{InputEdge, Polygon, Pslg};
pub use offset::{offset, OffsetPolyline};
pub use propagator::Propagator;
pub use stats::Stats;
pub use triangulation::basic::{build_basic_triangulation, BasicTriangulation};

pub(crate) fn index(id: u32) -> usize {
    usize::try_from(id).expect("mesh IDs fit in a platform index")
}

pub(crate) fn mesh_id(index: usize) -> u32 {
    u32::try_from(index).expect("mesh indices fit in the 32-bit ID space")
}

/// Which planar component(s) to propagate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum ComponentMode {
    /// Single component index (0 = left of first input edge, 1 = right, …).
    /// Only finite triangles are propagated. A purely unbounded component
    /// produces an empty skeleton; use an all-components mode for hull rays.
    Index(usize),
    /// All components on separate time axes (upstream `-1`).
    #[default]
    AllSequential,
    /// All components sharing one time axis (upstream `-2`).
    AllSimultaneous,
}

/// Propagation options. Additive `GraphML` `edge-weight-additive` is not a
/// field: upstream parses that attribute and never applies it. Only
/// multiplicative `InputEdge::weight` (`edge-weight`) affects speed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Options {
    /// Selects the regions to propagate and how their clocks advance.
    pub components: ComponentMode,
}

/// One-shot straight skeleton of a PSLG.
///
/// # Errors
/// Reports failures in component selection, triangulation, propagation or face assembly.
pub fn straight_skeleton(input: &Pslg, options: &Options) -> Result<Skeleton, SkeletonError> {
    let prop = Propagator::from_pslg(input, options)?;
    prop.into_skeleton()
}

/// Interior straight skeleton of a polygon with holes.
///
/// # Errors
/// Reports failures in interior classification, propagation or face assembly.
pub fn interior_straight_skeleton(polygon: &Polygon) -> Result<Skeleton, SkeletonError> {
    let prop = Propagator::from_polygon(polygon)?;
    prop.into_skeleton()
}
