//! Linear and quadratic polynomials over kernel scalars.
//!
//! Upstream: `Polynomial_1` usage in `cgaltools.*` / `KineticTriangle::get_generic_collapse_time`.

use super::RootFormula;

/// Dense polynomial a0 + a1 t + a2 t^2 (degree ≤ 2) with f64 coefficients (fast kernel).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Poly2 {
    pub c: [f64; 3],
}

impl Poly2 {
    pub(crate) fn quadratic(a0: f64, a1: f64, a2: f64) -> Self {
        Self { c: [a0, a1, a2] }
    }

    pub(crate) fn degree(self) -> u8 {
        if self.c[2] == 0.0 {
            u8::from(self.c[1] != 0.0)
        } else {
            2
        }
    }

    /// First root at or after `now`. Degree 2 prefers x1 when the leading
    /// coefficient is negative, otherwise x0, then falls back to the later root.
    pub(crate) fn next_root_from(self, now: f64) -> Option<f64> {
        match self.degree() {
            0 => {
                if self.c[0] == 0.0 {
                    Some(now)
                } else {
                    None
                }
            }
            1 => {
                if self.c[1] == 0.0 {
                    None
                } else {
                    let tc = -self.c[0] / self.c[1];
                    if tc >= now {
                        Some(tc)
                    } else {
                        None
                    }
                }
            }
            2 => {
                let roots =
                    solve_quadratic_f64(self.c[2], self.c[1], self.c[0], RootFormula::Direct);
                if roots.count == 0 {
                    return None;
                }
                let cand = if self.c[2] < 0.0 { roots.x1 } else { roots.x0 };
                if cand >= now {
                    Some(cand)
                } else if roots.count == 2 && roots.x1 >= now {
                    Some(roots.x1)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// C++ `KineticTriangle::get_generic_collapse_time`: leading-sign rules for
    /// which root is a collapse (reject area-zero-and-increasing at `now`).
    #[expect(
        clippy::float_cmp,
        reason = "Only roots exactly at the current time need the leading-sign test"
    )]
    pub(crate) fn generic_collapse_time(self, now: f64, formula: RootFormula) -> Option<f64> {
        match self.degree() {
            0 => {
                if self.c[0] == 0.0 {
                    Some(now)
                } else {
                    None
                }
            }
            1 => {
                let lead = self.c[1];
                if lead == 0.0 {
                    return None;
                }
                let tc = -self.c[0] / lead;
                if tc == now {
                    // Zero now: only if decreasing (leading sign negative).
                    if lead < 0.0 {
                        Some(tc)
                    } else {
                        None
                    }
                } else if tc > now {
                    Some(tc)
                } else {
                    None
                }
            }
            2 => {
                let roots = solve_quadratic_f64(self.c[2], self.c[1], self.c[0], formula);
                if roots.count == 0 {
                    return None;
                }
                let lead = self.c[2];
                if lead < 0.0 {
                    // Prefer second root; must not be in the past.
                    if roots.x1 >= now {
                        Some(roots.x1)
                    } else {
                        None
                    }
                } else if roots.x0 >= now {
                    Some(roots.x0)
                } else {
                    // Lead > 0 and first root past: C++ rejects (no fallthrough to x1).
                    None
                }
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct QuadraticRoots {
    pub count: u8,
    /// Ordered roots x0 ≤ x1 when count ≥ 1; repeated root when count==1 and `is_square`.
    pub x0: f64,
    pub x1: f64,
    pub is_square: bool,
}

/// Upstream `solve_quadratic`: radicand b²−4ac; ordered roots.
pub(super) fn solve_quadratic_f64(a: f64, b: f64, c: f64, formula: RootFormula) -> QuadraticRoots {
    // Expect degree 2: a != 0
    let rad = b * b - 4.0 * a * c;
    if rad < 0.0 {
        return QuadraticRoots {
            count: 0,
            x0: 0.0,
            x1: 0.0,
            is_square: false,
        };
    }
    let sqrt_rad = rad.sqrt();
    // A nearly linear area polynomial can lose the entire small root
    // to cancellation, putting a flip before a constraint collapse. Use
    // the product of the roots for bounded unit-speed spoke events only;
    // other events retain the upstream double evaluation order.
    let (mut r0, mut r1) = if formula == RootFormula::Stable && rad > 0.0 {
        let q = -0.5 * (b + sqrt_rad.copysign(b));
        (q / a, c / q)
    } else {
        ((-b - sqrt_rad) / (2.0 * a), (-b + sqrt_rad) / (2.0 * a))
    };
    if r0 > r1 {
        std::mem::swap(&mut r0, &mut r1);
    }
    if rad == 0.0 {
        QuadraticRoots {
            count: 1,
            x0: r0,
            x1: r0,
            is_square: true,
        }
    } else {
        QuadraticRoots {
            count: 2,
            x0: r0,
            x1: r1,
            is_square: false,
        }
    }
}

/// Determinant polynomial of three kinetic vertices with linear motions:
/// `pos_i(t)` = `p_i` + t * `v_i`.
///
/// Upstream `compute_determinant` on coordinate polynomials.
pub(crate) fn determinant_poly_f64(
    p0: [f64; 2],
    v0: [f64; 2],
    p1: [f64; 2],
    v1: [f64; 2],
    p2: [f64; 2],
    v2: [f64; 2],
) -> Poly2 {
    // Subtract the first motion before taking the determinant. Expanding
    // absolute projected coordinates cancels large products and can turn a
    // nonzero triangle area into zero, changing the predicted event.
    let (x1, y1) = (p1[0] - p0[0], p1[1] - p0[1]);
    let (x2, y2) = (p2[0] - p0[0], p2[1] - p0[1]);
    let (u1, w1) = (v1[0] - v0[0], v1[1] - v0[1]);
    let (u2, w2) = (v2[0] - v0[0], v2[1] - v0[1]);

    let c0 = x1 * y2 - y1 * x2;
    let c1 = u1 * y2 + x1 * w2 - w1 * x2 - y1 * u2;
    let c2 = u1 * w2 - w1 * u2;

    Poly2::quadratic(c0, c1, c2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_triangle_det_constant() {
        let p = determinant_poly_f64(
            [0.0, 0.0],
            [0.0, 0.0],
            [1.0, 0.0],
            [0.0, 0.0],
            [0.0, 1.0],
            [0.0, 0.0],
        );
        assert_eq!(p.degree(), 0);
        assert!((p.c[0] - 1.0).abs() < 1e-15);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "Translation must preserve every coefficient exactly"
    )]
    fn translated_small_triangle_keeps_determinant_coefficients() {
        let origin = [524_288.0, 8_388_608.0];
        let points = [[0.0, 0.0], [0.015_625, 0.0], [0.0, 0.015_625]];
        let velocities = [[0.5, 0.25], [-0.25, 0.5], [0.25, -0.5]];
        let translated = points.map(|p| [p[0] + origin[0], p[1] + origin[1]]);
        let local = determinant_poly_f64(
            points[0],
            velocities[0],
            points[1],
            velocities[1],
            points[2],
            velocities[2],
        );
        let global = determinant_poly_f64(
            translated[0],
            velocities[0],
            translated[1],
            velocities[1],
            translated[2],
            velocities[2],
        );
        assert_eq!(global.c, local.c);
    }

    #[test]
    fn quadratic_roots_simple() {
        // t^2 - 1 = 0 → -1, 1
        let r = solve_quadratic_f64(1.0, 0.0, -1.0, RootFormula::Direct);
        assert_eq!(r.count, 2);
        assert!((r.x0 + 1.0).abs() < 1e-14);
        assert!((r.x1 - 1.0).abs() < 1e-14);
    }
}
