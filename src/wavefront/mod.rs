//! Wavefront edges, vertices, and supporting lines.
//!
//! Upstream: `WavefrontEdge.*`, `WavefrontVertex.*`, `WavefrontSupportingLine.h`.

pub(crate) mod edge;
pub(crate) mod split_leftover;
pub(crate) mod supporting_line;
pub(crate) mod vertex;

pub use edge::{EdgeId, WavefrontEdge};
pub use supporting_line::SupportingLine;
pub use vertex::{AngleType, InfiniteSpeedType, VertexId, WavefrontVertex};
