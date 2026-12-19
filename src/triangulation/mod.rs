//! Static CDT and kinetic triangulation.
//!
//! Upstream: `BasicTriangulation.*`, `KineticTriangle.*`, `KineticTriangulation.*`.

pub(crate) mod around_vertex;
pub(crate) mod basic;
pub(crate) mod collapse;
pub(crate) mod construct;
pub(crate) mod kinetic;
pub(crate) mod refine;

pub(crate) use construct::initialize_kinetic;
pub(crate) use kinetic::{KineticTriangulation, TriangleId};
