//! Kinetic wavefront vertices.
//!
//! Upstream: `surf/src/WavefrontVertex.*` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.

use slotmap::new_key_type;

use super::edge::EdgeId;
use super::supporting_line::SupportingLine;
use crate::geometry::Point2;

new_key_type! { #[doc = "Stable arena handle for a vertex."] pub struct VertexId; }

/// Cause of instantaneous motion at a wavefront junction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum InfiniteSpeedType {
    /// The vertex has ordinary finite motion.
    None,
    /// The two incident fronts oppose each other.
    Opposing,
    /// Parallel fronts have unequal speeds.
    Weighted,
}

/// Interior angle between incident wavefront edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "Existing callers can exhaustively match this public enum"
)]
pub enum AngleType {
    /// Less than a quarter turn.
    Acute,
    /// Exactly a quarter turn.
    Right,
    /// Between a quarter and half a turn.
    Obtuse,
    /// Exactly half a turn.
    Straight,
    /// Greater than half a turn.
    Reflex,
}

/// A junction tracing a trajectory between wavefront events.
#[derive(Debug, Clone)]
pub struct WavefrontVertex {
    /// Trajectory extrapolated to time zero.
    pub pos_zero: Point2,
    /// Collapse / birth location; DCEL start. May differ from `pos_zero + t * vel`.
    pub pos_start: Point2,
    /// Displacement per unit of wavefront time.
    pub velocity: Point2,
    /// Classification of instantaneous motion.
    pub infinite_speed: InfiniteSpeedType,
    /// Incident wavefront edges [left, right] in wavefront orientation.
    pub incident_edges: [Option<EdgeId>; 2],
    /// Time at which the vertex was created.
    pub time_start: f64,
    /// Time of the stopping event, if any.
    pub time_stop: Option<f64>,
    /// Recorded position at the stopping event.
    pub pos_stop: Option<Point2>,
    /// Ancestry links for DCEL emission: `next_vertex`\[side\].
    pub next_vertex: [Option<VertexId>; 2],
    /// Predecessors along the two incident fronts.
    pub prev_vertex: [Option<VertexId>; 2],
    /// Classification of the interior angle.
    pub angle: AngleType,
    /// Whether the vertex belongs to the initial front.
    pub is_initial: bool,
    /// Whether the junction is geometrically degenerate.
    pub is_degenerate: bool,
    /// Whether the vertex has left the active front.
    pub dead: bool,
    /// Source input vertex index when this is an initial kinetic vertex.
    pub source_input_vertex: Option<u32>,
}

impl WavefrontVertex {
    /// Initializes a trajectory from a birth event and incident edges.
    pub fn new_kinetic(
        pos_zero: Point2,
        velocity: Point2,
        time_start: f64,
        infinite_speed: InfiniteSpeedType,
    ) -> Self {
        Self {
            pos_zero,
            pos_start: pos_zero,
            velocity,
            infinite_speed,
            incident_edges: [None, None],
            time_start,
            time_stop: None,
            pos_stop: None,
            next_vertex: [None, None],
            prev_vertex: [None, None],
            angle: AngleType::Acute,
            is_initial: false,
            is_degenerate: false,
            dead: false,
            source_input_vertex: None,
        }
    }

    /// Evaluates the trajectory at wavefront time `t`.
    pub fn position_at(&self, t: f64) -> Point2 {
        if let (Some(ts), Some(p)) = (self.time_stop, self.pos_stop) {
            if t >= ts {
                return p;
            }
        }
        Point2::new(
            self.pos_zero.x + t * self.velocity.x,
            self.pos_zero.y + t * self.velocity.y,
        )
    }

    pub(crate) fn speed_bound(&self) -> f64 {
        self.velocity.x.abs().max(self.velocity.y.abs())
    }

    /// Compare moving corners before rounding their world coordinates.
    pub(crate) fn relative_position(&self, other: &Self, t: f64) -> Point2 {
        Point2::new(
            (self.velocity.x - other.velocity.x).mul_add(t, self.pos_zero.x - other.pos_zero.x),
            (self.velocity.y - other.velocity.y).mul_add(t, self.pos_zero.y - other.pos_zero.y),
        )
    }

    /// Scale the roundoff of each relative-position component by its own
    /// displacement and velocity terms. A large gap normal to a fast ridge
    /// says nothing about the separation along it.
    pub(crate) fn relative_error(&self, other: &Self, t: f64) -> Point2 {
        let scale = |p: f64, q: f64, u: f64, v: f64| {
            2.0 * f64::EPSILON * ((p - q).abs() + t * (u.abs() + v.abs()))
        };
        Point2::new(
            scale(
                self.pos_zero.x,
                other.pos_zero.x,
                self.velocity.x,
                other.velocity.x,
            ),
            scale(
                self.pos_zero.y,
                other.pos_zero.y,
                self.velocity.y,
                other.velocity.y,
            ),
        )
    }

    /// Records a terminal time and position.
    pub fn stop(&mut self, t: f64, p: Point2) {
        self.time_stop = Some(t);
        self.pos_stop = Some(p);
    }

    /// Whether the trajectory has a recorded stop.
    pub fn is_stopped(&self) -> bool {
        self.time_stop.is_some()
    }

    /// Whether the interior angle is at most half a turn.
    #[inline]
    pub fn is_convex_or_straight(&self) -> bool {
        self.angle != AngleType::Reflex
    }

    /// Whether the interior angle is at least half a turn.
    #[inline]
    pub fn is_reflex_or_straight(&self) -> bool {
        matches!(self.angle, AngleType::Reflex | AngleType::Straight)
    }
}

/// Classify infinite speed at a straight sector between two supporting normals.
pub(crate) fn infinite_speed_type(
    normal_a: Point2,
    normal_b: Point2,
    weight_a: f64,
    weight_b: f64,
    angle: AngleType,
) -> InfiniteSpeedType {
    if angle != AngleType::Straight {
        return InfiniteSpeedType::None;
    }
    // Opposing if normals point roughly opposite
    let dot = normal_a.x * normal_b.x + normal_a.y * normal_b.y;
    if dot < 0.0 {
        InfiniteSpeedType::Opposing
    } else if (weight_a - weight_b).abs() > 0.0 {
        InfiniteSpeedType::Weighted
    } else {
        InfiniteSpeedType::None
    }
}

/// C++ `WavefrontVertex`: orientation of `a.direction` then `b.direction`.
/// `LEFT_TURN` → convex, COLLINEAR → straight, `RIGHT_TURN` → reflex.
pub(crate) fn vertex_angle_from_lines(a: SupportingLine, b: SupportingLine) -> AngleType {
    let d0 = a.direction;
    let d1 = b.direction;
    let cross = d0.x * d1.y - d0.y * d1.x;
    if cross == 0.0 {
        return AngleType::Straight;
    }
    if cross > 0.0 {
        let dot = d0.x * d1.x + d0.y * d1.y;
        if dot < 0.0 {
            AngleType::Obtuse
        } else {
            AngleType::Acute
        }
    } else {
        AngleType::Reflex
    }
}
