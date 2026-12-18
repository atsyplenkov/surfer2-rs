//! f64 polynomials for collapse-time computation.
//!
//! Upstream: `surf/src/cgaltools.*` / `compute_determinant`.

mod polynomial;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootFormula {
    Direct,
    Stable,
}

pub(crate) use polynomial::{determinant_poly_f64, Poly2};
