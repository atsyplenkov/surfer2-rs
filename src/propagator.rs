//! Wavefront propagation driver.
//!
//! Upstream: `surf/src/SkeletonStructure.*` (rev c42f9a7).
//! Copyright 2018, 2019 Peter Palfrader — GPL-3.0-or-later.

use crate::dcel::{build_dcel, Skeleton};
use crate::error::{SkeletonError, TriangulationError};
use crate::event::{CollapseSpec, CollapseType, EventQueue};
use crate::geometry::Point2;
use crate::input::{Polygon, Pslg};
use crate::stats::Stats;
use crate::triangulation::around_vertex::{collect_fan, step_around, Corner};
use crate::triangulation::basic::{build_basic_triangulation, select_polygon_interior};
use crate::triangulation::collapse::{compute_collapse, nearer_flank};
use crate::triangulation::kinetic::event_side;
use crate::triangulation::refine::{
    apply_event_refinement, do_flip, mark_modified, raw_flip, QueueEnd,
};
use crate::triangulation::{initialize_kinetic, KineticTriangulation, TriangleId};
use crate::wavefront::edge::{EdgeId, WavefrontEdge};
use crate::wavefront::split_leftover::{
    classify_successor_motion, leftover_resolve, leftover_schedule, LeftoverSchedule,
    SuccessorMotion,
};
use crate::wavefront::supporting_line::{wavefront_vertex_motion, SupportingLine};
use crate::wavefront::vertex::{
    infinite_speed_type, vertex_angle_from_lines, InfiniteSpeedType, VertexId, WavefrontVertex,
};
use crate::{ComponentMode, Options};

mod stops;
use stops::StopIndex;

/// UTM / metre-valued inputs: 5 mm snap. Unit `GraphML` uses near-exact
/// equality so C++ double's ~1e-11 hub chords are not merged.
const JUNCTION_EPS_METRE: f64 = 5e-3;
const JUNCTION_EPS_UNIT: f64 = 1e-15;
const JUNCTION_METRE_SCALE: f64 = 1e3;

#[derive(Clone, Copy)]
enum VertexLink {
    HeadToTail,
    HeadToHead,
}

/// Incremental propagator with step/finish.
#[derive(Debug)]
pub struct Propagator {
    /// Moving mesh and the traces accumulated so far.
    pub(crate) kt: KineticTriangulation,
    /// Scheduled triangle collapses and deferred updates.
    queue: EventQueue,
    /// Scratch path for validating a surviving fan before rewriting its corners.
    fan: Vec<Corner>,
    /// Current component's wavefront time.
    time: f64,
    /// Cumulative event counters.
    stats: Stats,
    /// Whether propagation has reached its terminal state.
    finalized: bool,
    simultaneous_streak: u32,
    last_event_time: f64,
    /// C++ `last_event_component`: time may reset when the component increases.
    last_event_component: i32,
    /// Scale-aware stand-in for C++ exact `pos_stop` equality.
    junction_eps: f64,
    stops: StopIndex,
}

impl Propagator {
    /// Initializes the selected graph components and seeds their events.
    ///
    /// # Errors
    /// Returns an error if triangulation, component selection or event initialization fails.
    pub fn from_pslg(input: &Pslg, options: &Options) -> Result<Self, SkeletonError> {
        let basic = build_basic_triangulation(input)?;
        let restrict = match options.components {
            ComponentMode::Index(i) => {
                let max = crate::index(basic.max_component.unwrap_or(0));
                i32::try_from(i).ok().filter(|_| i <= max).ok_or(
                    TriangulationError::ComponentOutOfRange {
                        index: i,
                        count: max + 1,
                    },
                )?
            }
            ComponentMode::AllSequential => -1,
            ComponentMode::AllSimultaneous => -2,
        };
        let mut kt = initialize_kinetic(&basic, input, restrict, None)?;
        let mut queue = EventQueue::with_capacity(crate::index(kt.next_tidx));
        seed_queue(&mut kt, &mut queue, 0.0)?;
        let junction_eps = junction_eps_from_extent(kt.footprint_extent());
        Ok(Self {
            kt,
            queue,
            fan: Vec::new(),
            time: 0.0,
            stats: Stats::default(),
            finalized: false,
            simultaneous_streak: 0,
            last_event_time: f64::NEG_INFINITY,
            last_event_component: -1,
            junction_eps,
            stops: StopIndex::default(),
        })
    }

    /// Initializes propagation inside the exterior ring and outside the holes.
    ///
    /// # Errors
    /// Returns an error if triangulation, component selection or event initialization fails.
    pub fn from_polygon(polygon: &Polygon) -> Result<Self, SkeletonError> {
        let pslg = polygon.as_pslg();
        let basic = build_basic_triangulation(pslg)?;
        let interior = select_polygon_interior(&basic)?;
        // Component of interior faces — restrict to that component id (usually 0 or 1).
        let comp = basic.components[interior[0]].unwrap_or(0);
        let mut kt = initialize_kinetic(
            &basic,
            pslg,
            i32::try_from(comp).map_err(|_| TriangulationError::RegionClassification)?,
            Some(&interior),
        )?;
        let mut queue = EventQueue::with_capacity(crate::index(kt.next_tidx));
        seed_queue(&mut kt, &mut queue, 0.0)?;
        let junction_eps = junction_eps_from_extent(kt.footprint_extent());
        Ok(Self {
            kt,
            queue,
            fan: Vec::new(),
            time: 0.0,
            stats: Stats::default(),
            finalized: false,
            simultaneous_streak: 0,
            last_event_time: f64::NEG_INFINITY,
            last_event_component: -1,
            junction_eps,
            stops: StopIndex::default(),
        })
    }

    fn stop_tolerance(&self) -> f64 {
        if self.kt.bounded_unit_speed() {
            self.junction_eps
                .max(crate::geometry::unit_speed_roundoff(self.time))
        } else {
            self.junction_eps
        }
    }

    fn same_stop(&self, a: Point2, b: Point2) -> bool {
        a.distance_to(b) <= self.stop_tolerance()
    }

    /// Returns the current wavefront time, which can reset between components.
    #[must_use]
    pub fn current_time(&self) -> f64 {
        self.time
    }

    /// Returns the next scheduled time, or `None` after the last event.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub fn next_event_time(&self) -> Result<Option<f64>, SkeletonError> {
        Ok(self.next_event()?.map(|(time, _)| time))
    }

    /// Returns the time and kind of the next event without advancing the front.
    ///
    /// # Errors
    /// Returns an error if updates or removals are pending.
    pub fn next_event(&self) -> Result<Option<(f64, CollapseType)>, SkeletonError> {
        if self.finalized {
            return Ok(None);
        }
        match self.queue.peak()? {
            Some(s) if s.type_ != CollapseType::Never => Ok(Some((s.time, s.type_))),
            _ => Ok(None),
        }
    }

    /// Whether the mesh includes triangles on the unbounded side of the hull.
    #[must_use]
    pub fn has_unbounded_hull(&self) -> bool {
        self.kt.infinite_vertex.is_some() && self.kt.triangles.values().any(|t| t.is_unbounded)
    }

    /// Borrows the accumulated propagation statistics.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// Process a single event. Returns false when finished.
    ///
    /// # Errors
    /// Returns an error if an event is inconsistent or the mesh loses connectivity.
    pub fn step(&mut self) -> Result<bool, SkeletonError> {
        if self.finalized {
            return Ok(false);
        }
        let (tidx, spec) = match self.queue.peak_event()? {
            Some((t, s)) if s.type_ != CollapseType::Never => (t, s),
            _ => {
                self.finalize();
                return Ok(false);
            }
        };

        // Watchdog for non-advancing fast kernel. C++ allows time to restart
        // when `next_event.component > current_component` (AllSequential).
        if spec.component > self.last_event_component {
            self.simultaneous_streak = 0;
            self.last_event_time = f64::NEG_INFINITY;
            self.last_event_component = spec.component;
        }
        if spec.time <= self.last_event_time {
            self.simultaneous_streak += 1;
            if self.simultaneous_streak > 10_000 {
                return Err(crate::error::PropagationError::NonAdvancingLoop {
                    component: usize::try_from(spec.component).unwrap_or(usize::MAX),
                    time: spec.time,
                }
                .into());
            }
        } else {
            self.simultaneous_streak = 0;
            self.last_event_time = spec.time;
            // New kinetic time: drop prior-time stop candidates. Keep the list
            // across same-time events so seal still sees co-timed stops.
            self.kt.seal_candidates.clear();
            self.stops.clear();
        }

        self.time = spec.time;
        self.stats.events_processed += 1;

        // Absolute safety bound (independent of time advance).
        if self.stats.events_processed > 5_000_000 {
            return Err(crate::error::PropagationError::NonAdvancingLoop {
                component: usize::try_from(spec.component).unwrap_or(usize::MAX),
                time: spec.time,
            }
            .into());
        }
        self.handle_event(tidx, spec)?;
        self.seal_stops(spec.time);

        let kt = &self.kt;
        self.queue
            .process_pending_updates(|tidx| recompute_collapse(kt, tidx, self.time))?;

        // M3/M4: optional topology invariants after every event.
        if cfg!(debug_assertions) {
            self.kt.check_invariants(self.time)?;
        }

        if self.queue.is_empty() || self.queue.peak_is_never()? {
            self.finalize();
            return Ok(false);
        }
        Ok(true)
    }

    /// Processes events until propagation terminates.
    ///
    /// # Errors
    /// Returns an error if an event is inconsistent or the mesh loses connectivity.
    pub fn finish(&mut self) -> Result<(), SkeletonError> {
        while self.step()? {}
        Ok(())
    }

    fn finalize(&mut self) {
        let mut used = std::collections::HashSet::new();
        for t in self.kt.triangles.values() {
            for v in t.vertices.into_iter().flatten() {
                used.insert(v);
            }
        }
        // Stop remaining free vertices as rays
        let ids: Vec<_> = self.kt.vertices.keys().collect();
        for vid in ids {
            let stopped = self.kt.vertices[vid].is_stopped();
            let is_inf = self.kt.infinite_vertex == Some(vid);
            let dummy = self.kt.vertices[vid].source_input_vertex.is_some() && !used.contains(&vid);
            if dummy {
                if let Some(vv) = self.kt.vertices.get_mut(vid) {
                    vv.time_stop = Some(f64::INFINITY);
                }
                continue;
            }
            if !stopped && !is_inf {
                let v = &self.kt.vertices[vid];
                let start = v.position_at(v.time_start);
                let time_start = v.time_start;
                let faces = [
                    v.incident_edges[0]
                        .and_then(|e| self.kt.edges.get(e).map(|ed| ed.skeleton_face))
                        .unwrap_or(crate::triangulation::kinetic::UNBOUNDED_FACE),
                    v.incident_edges[1]
                        .and_then(|e| self.kt.edges.get(e).map(|ed| ed.skeleton_face))
                        .unwrap_or(crate::triangulation::kinetic::UNBOUNDED_FACE),
                ];
                let component = self.kt.vertex_component(vid);
                self.kt
                    .arcs
                    .push(crate::triangulation::kinetic::ArcRecord::traced(
                        vid, start, None, time_start, None, faces[0], faces[1], component,
                    ));
                if let Some(vv) = self.kt.vertices.get_mut(vid) {
                    vv.time_stop = Some(f64::INFINITY);
                }
            }
        }
        self.fill_missing_next();
        debug_assert!(
            self.unlinked_stops() == 0,
            "C++ stop invariant: {} vertices stopped with a missing next_vertex",
            self.unlinked_stops()
        );
        self.finalized = true;
    }

    fn unlinked_stops(&self) -> usize {
        self.kt
            .vertices
            .iter()
            .filter(|(id, v)| {
                self.kt.infinite_vertex != Some(*id)
                    && v.time_stop.is_some_and(f64::is_finite)
                    && v.pos_stop.is_some()
                    && (v.next_vertex[0].is_none() || v.next_vertex[1].is_none())
            })
            .count()
    }

    /// Completes propagation and assembles the skeleton subdivision.
    ///
    /// # Errors
    /// Reports propagation failures or inconsistent skeleton topology.
    pub fn into_skeleton(mut self) -> Result<Skeleton, SkeletonError> {
        self.finish()?;
        build_dcel(&self.kt)
    }

    fn handle_event(&mut self, tidx: u32, spec: CollapseSpec) -> Result<(), SkeletonError> {
        let tid = self.kt.triangle_by_tidx(tidx).ok_or({
            crate::error::PropagationError::InconsistentEvent {
                triangle: u64::from(tidx),
                time: spec.time,
            }
        })?;
        debug_assert!(
            self.kt.check_refinement.is_empty(),
            "C++ handle_event: check_refinement empty at event start"
        );

        match spec.type_ {
            CollapseType::TriangleCollapse => self.handle_triangle_collapse(tid, spec)?,
            CollapseType::ConstraintCollapse => self.handle_constraint_collapse(tid, spec)?,
            CollapseType::SpokeCollapse => self.handle_spoke_collapse(tid, spec)?,
            CollapseType::SplitOrFlipRefine => self.handle_split_or_flip(tid, spec)?,
            CollapseType::VertexMovesOverSpoke => self.handle_flip(tid, spec)?,
            CollapseType::FaceHasInfinitelyFastVertexOpposing => {
                self.handle_inf_opposing(tid, spec)?;
            }
            CollapseType::FaceHasInfinitelyFastVertexWeighted => {
                self.handle_inf_weighted(tid, spec)?;
            }
            CollapseType::CcwVertexLeavesCh => self.handle_ccw_leaves(tid, spec)?,
            CollapseType::InvalidEvent | CollapseType::Undefined | CollapseType::Never => {
                return Err(crate::error::PropagationError::InconsistentEvent {
                    triangle: u64::from(tidx),
                    time: spec.time,
                }
                .into());
            }
        }
        apply_event_refinement(&mut self.kt, Some(&mut self.queue), spec.type_, spec.time)?;
        Ok(())
    }

    // A fast successor can lose low bits evaluating p0 + t*v, even for
    // a correctly rounded event time. Check the slowest trajectory against
    // the moving supports before using it as a common incidence.
    fn triangle_meeting(&self, tid: TriangleId, time: f64) -> Option<VertexId> {
        let tr = &self.kt.triangles[tid];
        if tr.wavefronts.iter().flatten().count() < 2 {
            return None;
        }
        let verts = tr.vertices.map(Option::unwrap);
        let speed = |id: VertexId| self.kt.vertices[id].speed_bound();
        let slow = *verts
            .iter()
            .min_by(|&&i, &&j| speed(i).total_cmp(&speed(j)))?;
        let point = self.kt.vertices[slow].position_at(time);
        let support_roundoff = self.support_roundoff(&tr.wavefronts, point, time)?;
        for id in verts {
            let vertex = &self.kt.vertices[id];
            let scale = vertex.pos_zero.x.abs() + vertex.pos_zero.y.abs() + time * speed(id);
            // For unit-speed fronts a support residual is a time error.
            // A sharp corner travels much farther than its fronts in that time.
            let mut tolerance = 16.0 * f64::EPSILON * scale;
            if self.kt.bounded_unit_speed() {
                tolerance += support_roundoff * vertex.velocity.x.hypot(vertex.velocity.y);
            }
            if vertex.is_stopped()
                || vertex.infinite_speed != InfiniteSpeedType::None
                || vertex.position_at(time).distance_to(point) > tolerance
            {
                return None;
            }
        }
        Some(slow)
    }

    fn support_roundoff(&self, edges: &[Option<EdgeId>], point: Point2, time: f64) -> Option<f64> {
        let mut roundoff = 0.0_f64;
        for &id in edges.iter().flatten() {
            let line = self.kt.edges[id].supporting_line;
            let distance = line.orientation_point(point) / line.direction.x.hypot(line.direction.y);
            let offset = time * line.weight;
            let scale =
                point.x.abs() + point.y.abs() + line.point.x.abs() + line.point.y.abs() + offset;
            let tolerance = 16.0 * f64::EPSILON * scale;
            if (distance - offset).abs() > tolerance {
                return None;
            }
            roundoff = roundoff.max(tolerance);
        }
        Some(roundoff)
    }

    fn handle_triangle_collapse(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        let time = spec.time;
        let triangle = &self.kt.triangles[tid];
        let verts = triangle.vertices.map(Option::unwrap);
        // A triangle bounded by its three original input edges shrinks to
        // one point. Independent trajectory evaluations can round differently.
        // A later leftover face need not have three consistent stop positions.
        let input_triangle = verts.iter().all(|&v| self.kt.vertices[v].is_initial)
            && triangle
                .wavefronts
                .iter()
                .all(|edge| edge.is_some_and(|id| self.kt.edges[id].source_input_edge.is_some()));
        let meeting = if !input_triangle && self.kt.infinite_vertex.is_none() {
            self.triangle_meeting(tid, time)
        } else {
            None
        };
        if let Some(tr) = self.kt.triangles.get_mut(tid) {
            tr.set_dying();
        }
        // The first trace supplies the node coordinate. Keep every raw
        // kinetic stop for stored_segments().
        for v in meeting
            .into_iter()
            .chain(verts.into_iter().filter(|v| Some(*v) != meeting))
        {
            self.kt.stop_vertex(v, time)?;
        }

        // Per side: constraint dies (C++ head-to-head next), or spoke → part2.
        for i in 0..3 {
            let (is_const, nb, eid) = {
                let t = &self.kt.triangles[tid];
                (t.wavefronts[i].is_some(), t.neighbors[i], t.wavefronts[i])
            };
            if is_const {
                let a = verts[cw(i)];
                let b = verts[ccw(i)];
                let pa = self.kt.vertices[a]
                    .pos_stop
                    .unwrap_or_else(|| self.kt.vertices[a].position_at(time));
                let pb = self.kt.vertices[b]
                    .pos_stop
                    .unwrap_or_else(|| self.kt.vertices[b].position_at(time));
                if input_triangle || meeting.is_some() || self.same_stop(pa, pb) {
                    self.set_next_vertex(a, 0, b, VertexLink::HeadToHead);
                } else {
                    self.spawn_child_to_neighbor(a, time);
                    self.spawn_child_to_neighbor(b, time);
                }
                if let Some(e) = eid {
                    if let Some(edge) = self.kt.edges.get_mut(e) {
                        edge.dead = true;
                    }
                }
            } else if let Some(nid) = nb {
                let idx_in_n = self.kt.neighbor_side(nid, tid).ok_or_else(|| {
                    crate::error::PropagationError::TopologyInvariant {
                        detail: "triangle collapse: neighbor missing backref".into(),
                    }
                })?;
                if let Some(tr) = self.kt.triangles.get_mut(tid) {
                    tr.neighbors[i] = None;
                }
                if let Some(n) = self.kt.triangles.get_mut(nid) {
                    n.neighbors[idx_in_n] = None;
                    n.invalidate_collapse();
                }
                self.spoke_collapse_part2(nid, idx_in_n, time)?;
            }
        }

        self.retire_face(tid)?;
        Ok(())
    }

    fn handle_constraint_collapse(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};
        let edge_idx = spec.side();
        let (va, vb) = {
            let t = &self.kt.triangles[tid];
            (t.vertex(ccw(edge_idx)), t.vertex(cw(edge_idx)))
        };
        self.stop_collapse_pair(va, vb, spec.time)?;
        self.collapse_side(tid, edge_idx, spec.time)
    }

    fn handle_spoke_collapse(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};
        let edge_idx = spec.side();
        let (va, vb, nb) = {
            let t = &self.kt.triangles[tid];
            (
                t.vertex(ccw(edge_idx)),
                t.vertex(cw(edge_idx)),
                t.neighbors[edge_idx],
            )
        };
        // The two sides of a spoke have separate successors. Linking the
        // stops here would preempt the links made by those successors.
        self.kt.stop_vertex(va, spec.time)?;
        self.kt.stop_vertex(vb, spec.time)?;

        let Some(nid) = nb else {
            // No neighbor on the spoke: same collapse-side sequence (move is a
            // no-op on that side; other constrained sides still transfer).
            return self.collapse_side(tid, edge_idx, spec.time);
        };

        let idx_in_n = self.kt.neighbor_side(nid, tid).ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "spoke collapse: neighbor missing backref".into(),
            }
        })?;

        // Disconnect across the spoke.
        if let Some(tr) = self.kt.triangles.get_mut(tid) {
            tr.neighbors[edge_idx] = None;
        }
        if let Some(n) = self.kt.triangles.get_mut(nid) {
            n.neighbors[idx_in_n] = None;
            n.invalidate_collapse();
        }

        self.spoke_collapse_part2(tid, edge_idx, spec.time)?;
        self.spoke_collapse_part2(nid, idx_in_n, spec.time)?;
        Ok(())
    }

    /// Upstream `do_spoke_collapse_part2`.
    fn spoke_collapse_part2(
        &mut self,
        tid: TriangleId,
        edge_idx: usize,
        time: f64,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        if !self.kt.triangles[tid].live() && !self.kt.triangles[tid].is_dying {
            // already dead
            if self.kt.triangles[tid].is_dead {
                return Ok(());
            }
        }

        let (v_opp, va) = {
            let t = &self.kt.triangles[tid];
            (t.vertex(edge_idx), t.vertex(ccw(edge_idx)))
        };

        // If opposite vertex also meets collapse point, whole triangle dies.
        let posa = self.kt.vertices[va]
            .pos_stop
            .unwrap_or_else(|| self.kt.vertices[va].position_at(time));
        let opposite = &self.kt.vertices[v_opp];
        let opp_pos = opposite.position_at(time);
        let opp_meets = !opposite.is_stopped()
            && (opp_pos.x - posa.x).abs() <= 1e-12
            && (opp_pos.y - posa.y).abs() <= 1e-12;
        // A sharp reflex corner travels much farther than its supports.
        // Resolve a common stop before rewriting the fan: extrapolation
        // of a new successor can otherwise invert the next spoke.
        let reflex_meeting = !opposite.is_stopped()
            && self.kt.bounded_unit_speed()
            && opposite.is_initial
            && opposite.is_reflex_or_straight()
            && opposite.incident_edges.iter().all(Option::is_some)
            && self
                .support_roundoff(&opposite.incident_edges, posa, time)
                .is_some_and(|error| opp_pos.distance_to(posa) <= error * opposite.speed_bound());

        // With only two constraints left, no neighbor can schedule the
        // last ridge. A nearly opposing finite tip can miss its stop by
        // its speed times the time roundoff. Require both spoke ends to
        // confirm the junction independently before linking its raw trace.
        let triangle = &self.kt.triangles[tid];
        let terminal = !opposite.is_stopped()
            && triangle.neighbors.iter().all(Option::is_none)
            && triangle.wavefronts[cw(edge_idx)].is_some()
            && triangle.wavefronts[ccw(edge_idx)].is_some();
        let opposing = terminal && opposite.infinite_speed == InfiniteSpeedType::Opposing;
        let finite_meeting = terminal
            && self.kt.bounded_unit_speed()
            && !opposite.is_initial
            && self
                .support_roundoff(&triangle.wavefronts, posa, time)
                .is_some_and(|roundoff| {
                    opp_pos.distance_to(posa) <= roundoff * opposite.speed_bound()
                        && self.kt.vertices[triangle.vertex(cw(edge_idx))]
                            .pos_stop
                            .is_some_and(|p| p.distance_to(posa) <= roundoff)
                });
        if opp_meets || reflex_meeting || opposing || finite_meeting {
            if let Some(tr) = self.kt.triangles.get_mut(tid) {
                tr.set_dying();
            }
            if opposing || reflex_meeting {
                self.kt.stop_vertex_at(v_opp, time, posa)?;
            } else {
                self.kt.stop_vertex(v_opp, time)?;
            }
            for i in 1..=2 {
                let edge = (edge_idx + i) % 3;
                let nb = self.kt.triangles[tid].neighbors[edge];
                if let Some(nid) = nb {
                    let idx_in_n = self.kt.neighbor_side(nid, tid).ok_or_else(|| {
                        crate::error::PropagationError::TopologyInvariant {
                            detail: "spoke part2 complete: backref".into(),
                        }
                    })?;
                    if let Some(tr) = self.kt.triangles.get_mut(tid) {
                        tr.neighbors[edge] = None;
                    }
                    if let Some(n) = self.kt.triangles.get_mut(nid) {
                        n.neighbors[idx_in_n] = None;
                        n.invalidate_collapse();
                    }
                    self.spoke_collapse_part2(nid, idx_in_n, time)?;
                } else if let Some(eid) = self.kt.triangles[tid].wavefronts[edge] {
                    let (a, b) = {
                        let t = &self.kt.triangles[tid];
                        (t.vertex(ccw(edge)), t.vertex(cw(edge)))
                    };
                    self.set_next_vertex(a, 1, b, VertexLink::HeadToHead);
                    if let Some(e) = self.kt.edges.get_mut(eid) {
                        e.dead = true;
                    }
                }
            }
            self.retire_face(tid)?;
            return Ok(());
        }

        self.collapse_side(tid, edge_idx, time)
    }

    /// Collapse this side of this triangle: snapshot supports before moving constraints.
    fn collapse_side(
        &mut self,
        tid: TriangleId,
        edge_idx: usize,
        time: f64,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};
        let (left_sl, right_sl) = {
            let t = &self.kt.triangles[tid];
            let left_sl = t.wavefronts[cw(edge_idx)].map(|e| self.kt.edges[e].supporting_line);
            let right_sl = t.wavefronts[ccw(edge_idx)].map(|e| self.kt.edges[e].supporting_line);
            (left_sl, right_sl)
        };
        if let Some(tr) = self.kt.triangles.get_mut(tid) {
            tr.set_dying();
        }
        let receivers = move_constraints_to_neighbor(&mut self.kt, tid, edge_idx)?;
        for ntid in receivers {
            if self.kt.triangles[ntid].live() {
                self.queue.needs_update(self.kt.triangles[ntid].tidx);
            }
        }
        self.constraint_collapse_part2(tid, edge_idx, time, left_sl, right_sl)
    }

    /// Upstream `do_constraint_collapse_part2`: spawn successor, rewire fans, drop t.
    fn constraint_collapse_part2(
        &mut self,
        tid: TriangleId,
        edge_idx: usize,
        time: f64,
        left_sl: Option<SupportingLine>,
        right_sl: Option<SupportingLine>,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        let (va, vb, neighbor_a, neighbor_b, collapsing_eid) = {
            let t = &self.kt.triangles[tid];
            let va = t.vertex(ccw(edge_idx));
            let vb = t.vertex(cw(edge_idx));
            let collapsing_eid = t.wavefronts[edge_idx];
            (
                va,
                vb,
                t.neighbors[cw(edge_idx)],
                t.neighbors[ccw(edge_idx)],
                collapsing_eid,
            )
        };

        if collapsing_eid.is_some() {
            self.stop_collapse_pair(va, vb, time)?;
        }
        let pos = self.kt.vertices[va]
            .pos_stop
            .unwrap_or_else(|| self.kt.vertices[va].position_at(time));

        // C++: ea = va.incident(0), eb = vb.incident(1). Fall back to the
        // other slot if that one is the collapsing edge.
        let remaining = |vid: VertexId, prefer: usize| {
            let inc = self.kt.vertices[vid].incident_edges;
            [inc[prefer], inc[1 - prefer]]
                .into_iter()
                .flatten()
                .find(|&eid| Some(eid) != collapsing_eid && !self.kt.edges[eid].dead)
        };
        let incoming_edge = remaining(va, 0);
        let outgoing_edge = remaining(vb, 1);
        let sl_pair = match (incoming_edge, outgoing_edge) {
            (Some(a), Some(b)) if a != b => Some((
                self.kt.edges[a].supporting_line,
                self.kt.edges[b].supporting_line,
            )),
            _ => match (left_sl, right_sl) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            },
        };
        let ang = match sl_pair {
            Some((a, b)) => self.successor_angle(a, b),
            _ => crate::wavefront::vertex::AngleType::Acute,
        };
        let inf = match sl_pair {
            Some((a, b)) => infinite_speed_type(a.normal, b.normal, a.weight, b.weight, ang),
            None => InfiniteSpeedType::None,
        };
        let (pos_zero, velocity) = if inf == InfiniteSpeedType::None {
            match sl_pair {
                Some((a, b)) => wavefront_vertex_motion(a, b, pos, time, self.kt.domain()),
                None => (pos, Point2::new(0.0, 0.0)),
            }
        } else {
            (pos, Point2::new(0.0, 0.0))
        };
        let mut nv = WavefrontVertex::new_kinetic(pos_zero, velocity, time, inf);
        nv.pos_start = pos;
        nv.angle = ang;
        nv.incident_edges = [incoming_edge, outgoing_edge];
        let nvid = self.kt.vertices.insert(nv);
        // Far ends before the fan walk (C++: v is ea.vertex(1) and eb.vertex(0)).
        let incoming_start = incoming_edge.map(|e| self.kt.edges[e].endpoints[0]);
        let outgoing_end = outgoing_edge.map(|e| self.kt.edges[e].endpoints[1]);
        if let Some(vv) = self.kt.vertices.get_mut(va) {
            vv.next_vertex[0] = Some(nvid);
        }
        if let Some(vv) = self.kt.vertices.get_mut(vb) {
            vv.next_vertex[1] = Some(nvid);
        }
        if let Some(nv) = self.kt.vertices.get_mut(nvid) {
            nv.prev_vertex[0] = Some(va);
            nv.prev_vertex[1] = Some(vb);
        }

        self.rewrite_star_side(tid, ccw(edge_idx), ccw, nvid)?;
        self.rewrite_star_side(tid, cw(edge_idx), cw, nvid)?;
        // set_vertex may have written nvid into the wrong endpoint slot.
        if let (Some(eid), Some(far)) = (incoming_edge, incoming_start) {
            if let Some(e) = self.kt.edges.get_mut(eid) {
                e.endpoints = [far, nvid];
            }
        }
        if let (Some(eid), Some(far)) = (outgoing_edge, outgoing_end) {
            if let Some(e) = self.kt.edges.get_mut(eid) {
                e.endpoints = [nvid, far];
            }
        }

        self.reconnect_neighbors(tid, neighbor_a, neighbor_b);
        if let Some(eid) = collapsing_eid {
            if let Some(e) = self.kt.edges.get_mut(eid) {
                e.dead = true;
            }
        }

        self.retire_face(tid)?;
        Ok(())
    }

    fn reconnect_neighbors(
        &mut self,
        tid: TriangleId,
        neighbor_a: Option<TriangleId>,
        neighbor_b: Option<TriangleId>,
    ) {
        // Link neighbors across the dying triangle (excluding collapsed side).
        if let (Some(na), Some(nb)) = (neighbor_a, neighbor_b) {
            let idx_a = self.kt.neighbor_side(na, tid);
            let idx_b = self.kt.neighbor_side(nb, tid);
            if let (Some(ia), Some(ib)) = (idx_a, idx_b) {
                self.kt.set_neighbor(na, ia, Some(nb), ib);
            }
        } else if let Some(na) = neighbor_a.or(neighbor_b) {
            if let Some(ia) = self.kt.neighbor_side(na, tid) {
                if let Some(tr) = self.kt.triangles.get_mut(na) {
                    tr.neighbors[ia] = None;
                    tr.invalidate_collapse();
                }
                if self.kt.triangles[na].live() {
                    self.queue.needs_update(self.kt.triangles[na].tidx);
                }
            }
        }
    }

    fn handle_split_or_flip(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        let edge_idx = spec.side();
        let time = spec.time;
        if self.kt.triangles[tid].is_unbounded
            || self.kt.triangles[tid]
                .vertices
                .contains(&self.kt.infinite_vertex)
        {
            return self.handle_ccw_leaves(tid, spec);
        }
        let (v, va, vb) = {
            let t = &self.kt.triangles[tid];
            (
                t.vertex(edge_idx),
                t.vertex(ccw(edge_idx)),
                t.vertex(cw(edge_idx)),
            )
        };
        let (da, db, ab) = crate::triangulation::collapse::split_offsets(
            &self.kt,
            &self.kt.vertices[v],
            &self.kt.vertices[va],
            &self.kt.vertices[vb],
            time,
        );
        let distance_a = da.x.hypot(da.y);
        let distance_b = db.x.hypot(db.y);
        // An edge that vanished during refinement cannot be split again.
        if self.kt.bounded_unit_speed()
            && ab.x == 0.
            && ab.y == 0.
            && distance_a > 0.
            && distance_b > 0.
        {
            return self.handle_constraint_collapse(tid, spec);
        }

        if distance_a == 0.0 {
            let refined = CollapseSpec::with_edge(
                spec.component,
                crate::event::CollapseType::SpokeCollapse,
                time,
                event_side(cw(edge_idx)),
            );
            if let Some(t) = self.kt.triangles.get_mut(tid) {
                t.collapse_cache = Some(refined);
            }
            self.queue.needs_update(self.kt.triangles[tid].tidx);
            // Force immediate recompute by seeding
            self.queue.seed(self.kt.triangles[tid].tidx, refined);
            return Ok(());
        }
        if distance_b == 0.0 {
            let refined = CollapseSpec::with_edge(
                spec.component,
                crate::event::CollapseType::SpokeCollapse,
                time,
                event_side(ccw(edge_idx)),
            );
            if let Some(t) = self.kt.triangles.get_mut(tid) {
                t.collapse_cache = Some(refined);
            }
            self.queue.seed(self.kt.triangles[tid].tidx, refined);
            return Ok(());
        }

        if da.x * ab.x + da.y * ab.y < 0.0 || db.x * ab.x + db.y * ab.y > 0.0 {
            let flip_edge = if distance_a > distance_b {
                cw(edge_idx)
            } else {
                ccw(edge_idx)
            };
            let longest = distance_a.max(distance_b);
            let refined = CollapseSpec::with_edge_secondary(
                spec.component,
                crate::event::CollapseType::VertexMovesOverSpoke,
                time,
                event_side(flip_edge),
                longest * longest,
            );
            if let Some(t) = self.kt.triangles.get_mut(tid) {
                t.collapse_cache = Some(refined);
            }
            self.queue.seed(self.kt.triangles[tid].tidx, refined);
            return Ok(());
        }

        self.handle_split_event(tid, edge_idx, time)
    }

    fn handle_split_event(
        &mut self,
        tid: TriangleId,
        edge_idx: usize,
        time: f64,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        let (v, eid, neighbor_a, neighbor_b) = {
            let t = &self.kt.triangles[tid];
            (
                t.vertex(edge_idx),
                t.wavefronts[edge_idx].ok_or_else(|| {
                    crate::error::PropagationError::TopologyInvariant {
                        detail: "split: missing constraint".into(),
                    }
                })?,
                t.neighbors[cw(edge_idx)],
                t.neighbors[ccw(edge_idx)],
            )
        };
        let eb = self.kt.vertices[v].incident_edges[0];
        let ea = self.kt.vertices[v].incident_edges[1];
        self.kt.stop_vertex(v, time)?;
        let pos = self.kt.vertices[v]
            .pos_stop
            .unwrap_or_else(|| self.kt.vertices[v].position_at(time));
        let base_sl = self.kt.edges[eid].supporting_line;
        let face = self.kt.edges[eid].skeleton_face;
        let source = self.kt.edges[eid].source_input_edge;
        let bevel = self.kt.edges[eid].is_beveling;
        let ep0 = self.kt.edges[eid].endpoints[0];
        let ep1 = self.kt.edges[eid].endpoints[1];

        if let Some(e) = self.kt.edges.get_mut(eid) {
            e.dead = true;
        }
        // C++ WavefrontEdge::split: nea=(ep0, null), neb=(null, ep1)
        let nea = self
            .kt
            .edges
            .insert(WavefrontEdge::new([ep0, v], base_sl, face, source, bevel));
        let neb = self
            .kt
            .edges
            .insert(WavefrontEdge::new([v, ep1], base_sl, face, source, bevel));

        let (first_successor, first_motion) = self.make_split_successor(pos, time, Some(nea), ea);
        let (second_successor, second_motion) = self.make_split_successor(pos, time, eb, Some(neb));

        if let Some(e0) = self.kt.vertices.get_mut(ep0) {
            e0.incident_edges[1] = Some(nea);
        }
        if let Some(e) = self.kt.edges.get_mut(nea) {
            e.endpoints[1] = first_successor;
        }
        if let Some(e) = self.kt.edges.get_mut(neb) {
            e.endpoints[0] = second_successor;
        }
        if let Some(e1) = self.kt.vertices.get_mut(ep1) {
            e1.incident_edges[0] = Some(neb);
        }

        if let Some(vv) = self.kt.vertices.get_mut(v) {
            vv.next_vertex[0] = Some(second_successor);
            vv.next_vertex[1] = Some(first_successor);
        }
        if let Some(nva) = self.kt.vertices.get_mut(first_successor) {
            nva.prev_vertex[0] = Some(second_successor);
        }
        if let Some(nvb) = self.kt.vertices.get_mut(second_successor) {
            nvb.prev_vertex[1] = Some(first_successor);
        }

        if let Some(tr) = self.kt.triangles.get_mut(tid) {
            tr.set_dying();
        }

        self.rewrite_star_side(tid, edge_idx, cw, first_successor)?;
        self.rewrite_star_side(tid, edge_idx, ccw, second_successor)?;

        if let Some(na) = neighbor_a {
            if let Some(i) = self.kt.neighbor_side(na, tid) {
                self.kt.set_wavefront(na, i, nea);
                self.schedule_leftover_collapse(na, i, first_successor, first_motion, pos, time)?;
                if self.kt.triangles[na].live() {
                    self.queue.needs_update(self.kt.triangles[na].tidx);
                }
            }
        }
        if let Some(nb) = neighbor_b {
            if let Some(i) = self.kt.neighbor_side(nb, tid) {
                self.kt.set_wavefront(nb, i, neb);
                self.schedule_leftover_collapse(nb, i, second_successor, second_motion, pos, time)?;
                if self.kt.triangles[nb].live() {
                    self.queue.needs_update(self.kt.triangles[nb].tidx);
                }
            }
        }

        self.retire_face(tid)?;
        Ok(())
    }

    fn successor_angle(
        &self,
        a: SupportingLine,
        b: SupportingLine,
    ) -> crate::wavefront::vertex::AngleType {
        if self.kt.bounded_unit_speed() && a.parallel_within_roundoff(b) {
            crate::wavefront::vertex::AngleType::Straight
        } else {
            vertex_angle_from_lines(a, b)
        }
    }

    fn make_split_successor(
        &mut self,
        pos: Point2,
        time: f64,
        a: Option<crate::wavefront::edge::EdgeId>,
        b: Option<crate::wavefront::edge::EdgeId>,
    ) -> (VertexId, SuccessorMotion) {
        let mut vel = Point2::new(0.0, 0.0);
        let mut pos_zero = pos;
        let mut ang = crate::wavefront::vertex::AngleType::Acute;
        let mut inf = InfiniteSpeedType::None;
        let mut motion = SuccessorMotion::Finite;
        if let (Some(ea), Some(eb)) = (a, b) {
            let sla = self.kt.edges[ea].supporting_line;
            let slb = self.kt.edges[eb].supporting_line;
            ang = self.successor_angle(sla, slb);
            inf = infinite_speed_type(sla.normal, slb.normal, sla.weight, slb.weight, ang);
            if inf == InfiniteSpeedType::None {
                let (p0, v) = wavefront_vertex_motion(sla, slb, pos, time, self.kt.domain());
                pos_zero = p0;
                vel = v;
                motion = classify_successor_motion(sla, slb);
            }
        }
        let mut nv = WavefrontVertex::new_kinetic(pos_zero, vel, time, inf);
        nv.pos_start = pos;
        nv.angle = ang;
        nv.incident_edges = [a, b];
        (self.kt.vertices.insert(nv), motion)
    }

    /// C++'s second same-time event after a split: the leftover face dies now.
    fn schedule_leftover_collapse(
        &mut self,
        tid: TriangleId,
        side: usize,
        child: VertexId,
        motion: SuccessorMotion,
        pos: Point2,
        time: f64,
    ) -> Result<(), SkeletonError> {
        let (nconst, component) = {
            let tr = self.kt.triangles.get(tid).ok_or_else(|| {
                crate::error::PropagationError::TopologyInvariant {
                    detail: format!("leftover collapse: missing face {tid:?}"),
                }
            })?;
            if self.kt.vertices.get(child).is_none() {
                return Err(crate::error::PropagationError::TopologyInvariant {
                    detail: format!("leftover collapse: missing split child {child:?}"),
                }
                .into());
            }
            if !tr.live() {
                return Ok(());
            }
            let nconst = tr.wavefronts.iter().filter(|w| w.is_some()).count();
            (nconst, tr.component)
        };
        match leftover_schedule(nconst, motion) {
            LeftoverSchedule::LeaveNatural | LeftoverSchedule::Unsupported => {
                if nconst == 3 && motion == SuccessorMotion::NonIntersecting {
                    // Face stays natural (3-const CollapseNow ate the
                    // far endpoint's outgoing ridge). Still emit the
                    // leftover spoke C++ walks off the stuck child.
                    self.emit_leftover_spoke(tid, side, child, time)?;
                }
                return Ok(());
            }
            LeftoverSchedule::CollapseNow => {}
            LeftoverSchedule::ComputeNatural => {
                let tr = self.kt.triangles.get(tid).ok_or_else(|| {
                    crate::error::PropagationError::TopologyInvariant {
                        detail: format!("leftover collapse: missing face {tid:?}"),
                    }
                })?;
                let natural = compute_collapse(&self.kt, tr, time)?;
                if leftover_resolve(nconst, motion, natural.type_) != LeftoverSchedule::CollapseNow
                {
                    return Ok(());
                }
            }
        }
        // A neighboring event can invalidate this same-time collapse.
        // Keep the finite trajectory for the replacement event even if
        // its two moving supports are nearly parallel.
        let keep_motion = self.kt.bounded_unit_speed() && motion == SuccessorMotion::Degenerate;
        let v = self.kt.vertices.get_mut(child).ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: format!("leftover collapse: missing split child {child:?}"),
            }
        })?;
        if !keep_motion {
            v.pos_zero = pos;
            v.velocity = Point2::new(0.0, 0.0);
        }
        let tr = self.kt.triangles.get_mut(tid).ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: format!("leftover collapse: missing face {tid:?} after decide"),
            }
        })?;
        tr.collapse_cache = Some(CollapseSpec::with_edge(
            component,
            CollapseType::ConstraintCollapse,
            time,
            event_side(side),
        ));
        Ok(())
    }

    /// Output-only spoke from a stuck 3-const leftover child to the far
    /// leftover endpoint. Does not insert kinetic vertices.
    fn emit_leftover_spoke(
        &mut self,
        tid: TriangleId,
        side: usize,
        child: VertexId,
        time: f64,
    ) -> Result<(), SkeletonError> {
        let Some(eid) = self.kt.triangles.get(tid).and_then(|t| t.wavefronts[side]) else {
            return Ok(());
        };
        let e = &self.kt.edges[eid];
        let far = if e.endpoints[0] == child {
            e.endpoints[1]
        } else if e.endpoints[1] == child {
            e.endpoints[0]
        } else {
            return Ok(());
        };
        // The leftover wavefront edge's face is one side of the spoke; the
        // child's other incident edge supplies the opposite bounded face.
        // Orientation: traveling child→far, put the leftover face on the
        // right so the directed HE child→far lies on the opposite face and
        // can close that face's free end at the child.
        let right_face = e.skeleton_face;
        let left_face = {
            let child_v = &self.kt.vertices[child];
            let mut other = crate::triangulation::kinetic::UNBOUNDED_FACE;
            for &oid in child_v.incident_edges.iter().flatten() {
                if oid == eid {
                    continue;
                }
                if let Some(oe) = self.kt.edges.get(oid) {
                    other = oe.skeleton_face;
                    break;
                }
            }
            other
        };
        self.kt
            .emit_spoke(child, far, time, self.junction_eps, left_face, right_face)
            .map_err(SkeletonError::from)
    }

    fn scene_gap(&self) -> f64 {
        self.kt.footprint_extent() * 1e-4
    }

    /// C++ `assert(!has_stopped() ^ !!next_vertex[i])` on both sides.
    fn fill_missing_next(&mut self) {
        let ids: Vec<_> = self.kt.vertices.keys().collect();
        for vid in ids {
            if self.kt.infinite_vertex == Some(vid) {
                continue;
            }
            let (tstop, pstop, next) = {
                let v = &self.kt.vertices[vid];
                if !v.time_stop.is_some_and(f64::is_finite) || v.pos_stop.is_none() {
                    continue;
                }
                (
                    v.time_stop.expect("a stopped vertex has a stop time"),
                    v.pos_stop.expect("a stopped vertex has a position"),
                    v.next_vertex,
                )
            };
            match next {
                [Some(a), None] => {
                    if let Some(v) = self.kt.vertices.get_mut(vid) {
                        v.next_vertex[1] = Some(a);
                    }
                }
                [None, Some(b)] => {
                    if let Some(v) = self.kt.vertices.get_mut(vid) {
                        v.next_vertex[0] = Some(b);
                    }
                }
                [None, None] => {
                    let mut nv = WavefrontVertex::new_kinetic(
                        pstop,
                        Point2::new(0.0, 0.0),
                        tstop,
                        InfiniteSpeedType::None,
                    );
                    nv.pos_start = pstop;
                    let child = self.kt.vertices.insert(nv);
                    let _ = self.kt.stop_vertex_at(child, tstop, pstop);
                    if let Some(v) = self.kt.vertices.get_mut(vid) {
                        v.next_vertex = [Some(child), Some(child)];
                    }
                    if let Some(c) = self.kt.vertices.get_mut(child) {
                        c.prev_vertex = [Some(vid), Some(vid)];
                        c.next_vertex = [Some(vid), Some(vid)];
                    }
                }
                _ => {}
            }
        }
    }

    /// C++ `make_vertex` after a reflex stop: child is born at the parent
    /// stop and dies at the same-time split neighbour (the 0.40 m ridge).
    fn spawn_child_to_neighbor(&mut self, vid: VertexId, time: f64) {
        let (pstop, inc) = {
            let v = &self.kt.vertices[vid];
            if v.next_vertex != [None, None] {
                return;
            }
            let Some(pstop) = v.pos_stop else { return };
            (pstop, v.incident_edges)
        };
        for eid in inc.into_iter().flatten() {
            let e = &self.kt.edges[eid];
            let other = if e.endpoints[0] == vid {
                e.endpoints[1]
            } else if e.endpoints[1] == vid {
                e.endpoints[0]
            } else {
                continue;
            };
            let (w_init, w_t0, w_start) = {
                let w = &self.kt.vertices[other];
                (w.is_initial, w.time_start, w.pos_start)
            };
            if w_init {
                continue;
            }
            if (w_t0 - time).abs() > 1e-9 * (1.0 + time.abs()) {
                continue;
            }
            let d = pstop.distance_to(w_start);
            if d <= 1e-9 || d > self.scene_gap() {
                continue;
            }
            let ang = self.kt.vertices[vid].angle;
            let mut nv = WavefrontVertex::new_kinetic(
                pstop,
                Point2::new(0.0, 0.0),
                time,
                InfiniteSpeedType::None,
            );
            nv.pos_start = pstop;
            nv.angle = ang;
            nv.incident_edges = inc;
            let child = self.kt.vertices.insert(nv);
            let _ = self.kt.stop_vertex_at(child, time, w_start);
            self.set_next_vertex(vid, 0, child, VertexLink::HeadToTail);
            self.set_next_vertex(child, 0, other, VertexLink::HeadToTail);
            break;
        }
    }

    /// C++ `WavefrontVertex::set_next_vertex`.
    fn set_next_vertex(&mut self, v: VertexId, side: usize, next: VertexId, link: VertexLink) {
        if let Some(vv) = self.kt.vertices.get_mut(v) {
            if vv.next_vertex[side].is_none() {
                vv.next_vertex[side] = Some(next);
            }
        }
        if matches!(link, VertexLink::HeadToTail) {
            if let Some(n) = self.kt.vertices.get_mut(next) {
                if n.prev_vertex[side].is_none() {
                    n.prev_vertex[side] = Some(v);
                }
            }
        } else if let Some(n) = self.kt.vertices.get_mut(next) {
            if n.next_vertex[1 - side].is_none() {
                n.next_vertex[1 - side] = Some(v);
            }
        }
    }

    /// C++ `va.pos_stop == vb.pos_stop`. A degenerate newborn otherwise
    /// dies in place and drops the ridge to its partner (lake 31.7 m).
    fn stop_collapse_pair(
        &mut self,
        va: VertexId,
        vb: VertexId,
        time: f64,
    ) -> Result<(), SkeletonError> {
        // Prefer the slower trace unless it runs backwards from birth.
        // Emission order selects the junction without changing either trace.
        let mut order = [va, vb];
        if let Some((i, _)) = self.newborn_meeting(order, time) {
            order.swap(0, i);
        } else if self.kt.bounded_unit_speed()
            && self.kt.vertices[va].speed_bound() > self.kt.vertices[vb].speed_bound()
        {
            order.swap(0, 1);
        }
        for id in order {
            self.kt.stop_vertex(id, time)?;
        }
        let (pa, pb, a_deg, b_deg) = {
            let a = &self.kt.vertices[va];
            let b = &self.kt.vertices[vb];
            let pa = a.pos_stop.unwrap_or_else(|| a.position_at(time));
            let pb = b.pos_stop.unwrap_or_else(|| b.position_at(time));
            (
                pa,
                pb,
                a.pos_stop
                    .is_some_and(|p| p.distance_to(a.pos_start) <= 1e-3),
                b.pos_stop
                    .is_some_and(|p| p.distance_to(b.pos_start) <= 1e-3),
            )
        };
        if self.same_stop(pa, pb) {
            // Constraint collapses pre-link va→vb on side 1. Weighted inf-fast
            // may already have linked the pair on a different side; do not add
            // a second ancestry edge.
            let already = {
                let a = &self.kt.vertices[va];
                let b = &self.kt.vertices[vb];
                a.next_vertex[0] == Some(vb)
                    || a.next_vertex[1] == Some(vb)
                    || b.next_vertex[0] == Some(va)
                    || b.next_vertex[1] == Some(va)
            };
            if !already {
                self.set_next_vertex(va, 1, vb, VertexLink::HeadToHead);
            }
            return Ok(());
        }
        if a_deg && !b_deg {
            self.kt.stop_vertex_at(va, time, pb)?;
            self.set_next_vertex(va, 1, vb, VertexLink::HeadToHead);
        } else if b_deg && !a_deg {
            self.kt.stop_vertex_at(vb, time, pa)?;
            self.set_next_vertex(vb, 1, va, VertexLink::HeadToHead);
        }
        Ok(())
    }

    fn rewrite_star_side(
        &mut self,
        start: TriangleId,
        v_idx: usize,
        turn: impl Fn(usize) -> usize + Copy,
        new_v: VertexId,
    ) -> Result<(), SkeletonError> {
        // The dying face may already have transferred its constraint to
        // the first neighbor. Only the surviving part of the fan is live.
        let t = &self.kt.triangles[start];
        if t.neighbors[turn(v_idx)].is_none() || t.vertices[v_idx] == self.kt.infinite_vertex {
            return Ok(());
        }
        let first = step_around(&self.kt, (start, v_idx), turn)?;
        collect_fan(&self.kt, first, turn, &mut self.fan)?;
        for &(id, idx) in &self.fan {
            self.kt.set_vertex(id, idx, new_v);
            mark_modified(&mut self.kt, Some(&mut self.queue), id, QueueEnd::Back);
        }
        Ok(())
    }

    fn handle_flip(&mut self, tid: TriangleId, spec: CollapseSpec) -> Result<(), SkeletonError> {
        let side = spec.side();
        let Some(ntid) = self.kt.triangles[tid].neighbors[side] else {
            // Nothing to flip — degrade to kill if degenerate
            self.retire_face(tid)?;
            return Ok(());
        };
        do_flip(&mut self.kt, Some(&mut self.queue), tid, side)?;
        self.mark_adjacent_update(tid);
        self.mark_adjacent_update(ntid);
        Ok(())
    }

    // Re-evaluating a newborn from time zero can put its stop behind its
    // birth. Use the independent input corner for that junction. A fast
    // child can travel a real distance in one time ulp, so land on the
    // birth itself only when the corner confirms it within roundoff.
    fn newborn_meeting<const N: usize>(
        &self,
        verts: [VertexId; N],
        time: f64,
    ) -> Option<(usize, Point2)> {
        if !self.kt.bounded_unit_speed() {
            return None;
        }
        let vertices = verts.map(|v| &self.kt.vertices[v]);
        let child = vertices.iter().find(|v| {
            v.infinite_speed == InfiniteSpeedType::None
                && !v.is_initial
                && (time - v.time_start).abs() <= crate::geometry::unit_speed_roundoff(time)
        })?;
        let start = child.pos_start;
        let velocity = child.velocity;
        let along = |p: Point2| (p.x - start.x) * velocity.x + (p.y - start.y) * velocity.y;
        if !(along(child.position_at(time)) < 0.) {
            return None;
        }
        let i = vertices
            .iter()
            .position(|v| v.is_initial && v.infinite_speed == InfiniteSpeedType::None)?;
        let corner = vertices[i].position_at(time);
        let tolerance = JUNCTION_EPS_UNIT.max(crate::geometry::unit_speed_roundoff(time));
        if corner.distance_to(start) <= tolerance {
            Some((i, start))
        } else {
            (along(corner) > 0.).then_some((i, corner))
        }
    }

    fn handle_inf_opposing(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        let time = spec.time;
        let n_const = self.kt.triangles[tid]
            .wavefronts
            .iter()
            .filter(|w| w.is_some())
            .count();

        if n_const == 3 {
            let mut verts = [0, 1, 2].map(|i| self.kt.triangles[tid].vertex(i));
            let mut p = None;
            if let Some((i, point)) = self.newborn_meeting(verts, time) {
                // Emit the representative first without rewriting either finite trace.
                verts.swap(0, i);
                p = Some(point);
            }
            for v in verts {
                if self.kt.vertices[v].infinite_speed == InfiniteSpeedType::None {
                    self.kt.stop_vertex(v, time)?;
                    if p.is_none() {
                        p = self.kt.vertices[v].pos_stop;
                    }
                }
            }
            if let Some(pos) = p {
                for v in verts {
                    if self.kt.vertices[v].infinite_speed != InfiniteSpeedType::None {
                        self.kt.stop_vertex_at(v, time, pos)?;
                    }
                }
            }
            for s in 0..3 {
                let (a, b) = {
                    let t = &self.kt.triangles[tid];
                    (t.vertex(s), t.vertex(cw(s)))
                };
                self.set_next_vertex(a, 0, b, VertexLink::HeadToHead);
                if let Some(eid) = self.kt.triangles[tid].wavefronts[s] {
                    if let Some(e) = self.kt.edges.get_mut(eid) {
                        e.dead = true;
                    }
                }
            }
            self.retire_face(tid)?;
            return Ok(());
        }

        let Some(fast_idx) = (0..3).find(|&i| {
            self.kt.triangles[tid].vertices[i]
                .and_then(|v| self.kt.vertices.get(v))
                .is_some_and(|v| v.infinite_speed != InfiniteSpeedType::None)
        }) else {
            return self.retire_face(tid);
        };

        let v_fast = self.kt.triangles[tid].vertex(fast_idx);
        if self.kt.infinite_vertex == Some(v_fast) {
            return self.retire_face(tid);
        }
        let mut fan = Vec::new();
        collect_fan(&self.kt, (tid, fast_idx), cw, &mut fan)?;
        let &(anchor, i) = fan.last().expect("fan includes its starting corner");
        let far = collect_fan(&self.kt, (anchor, i), ccw, &mut fan)?;
        // A flip across ccw(i) keeps corner i in the anchor and replaces
        // the neighbor's fast corner. The next spoke moves onto the anchor.
        for &(next, _) in &fan[1..] {
            if self.kt.triangles[anchor].neighbors[ccw(i)] != Some(next) {
                return Err(crate::error::PropagationError::TopologyInvariant {
                    detail: format!("opposing fan at {anchor:?}: expected neighbor {next:?}"),
                }
                .into());
            }
            self.flip_fast_spoke(anchor, i, next, v_fast)?;
        }
        if self.kt.triangles[anchor].wavefronts[ccw(i)] != Some(far) {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: format!("opposing fan at {anchor:?}: missing far constraint"),
            }
            .into());
        }
        self.collapse_opposing_fan(anchor, i, time)
    }

    fn flip_fast_spoke(
        &mut self,
        tid: TriangleId,
        i: usize,
        next: TriangleId,
        fast: VertexId,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::ccw;
        raw_flip(&mut self.kt, tid, ccw(i), next)?;
        if self.kt.triangles[tid].vertices[i] != Some(fast)
            || self.kt.triangles[next].vertices.contains(&Some(fast))
        {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: format!("flip at {tid:?} and {next:?} did not remove a spoke of {fast:?}"),
            }
            .into());
        }
        // C++ inf-fast: do_raw_flip then modified(n) only.
        mark_modified(&mut self.kt, Some(&mut self.queue), next, QueueEnd::Back);
        Ok(())
    }

    fn collapse_opposing_fan(
        &mut self,
        tid: TriangleId,
        vidx: usize,
        time: f64,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};
        let v = self.kt.triangles[tid].vertex(vidx);
        let v_cw = self.kt.triangles[tid].vertex(cw(vidx));
        let counterclockwise = self.kt.triangles[tid].vertex(ccw(vidx));
        let pos = self.kt.vertices[v].position_at(time);
        let pcw = self.kt.vertices[v_cw].position_at(time);
        let counter_position = self.kt.vertices[counterclockwise].position_at(time);
        let d_cw = pos.distance_to(pcw);
        let counter_distance = pos.distance_to(counter_position);

        // Stopping both flanks would also stop the last tip across
        // the spoke. Resolve short ridges before rounding the distances.
        let first = self.kt.triangles[tid].neighbors[vidx].and_then(|id| {
            let t = &self.kt.triangles[id];
            let a = &self.kt.vertices[counterclockwise];
            let b = &self.kt.vertices[v_cw];
            if self.kt.bounded_unit_speed()
                && a.is_initial
                && b.is_initial
                && t.wavefronts.iter().flatten().count() == 2
                && t.vertices
                    .iter()
                    .flatten()
                    .any(|&v| self.kt.vertices[v].is_fast())
            {
                nearer_flank(a, b, vidx, time, pos)
            } else {
                None
            }
        });
        let (collapse, o) = if self.kt.vertices[v_cw].infinite_speed != InfiniteSpeedType::None {
            (cw(vidx), counterclockwise)
        } else if self.kt.vertices[counterclockwise].infinite_speed != InfiniteSpeedType::None {
            (ccw(vidx), v_cw)
        } else if let Some(first) = first {
            (
                first,
                if first == ccw(vidx) {
                    v_cw
                } else {
                    counterclockwise
                },
            )
        } else if (d_cw - counter_distance).abs() <= 1e-12 * (1.0 + d_cw) {
            // Equal spokes: stop both, spoke-collapse the remaining neighbor.
            self.kt.stop_vertex(v_cw, time)?;
            self.kt.stop_vertex(counterclockwise, time)?;
            let p = self.kt.vertices[v_cw].pos_stop.unwrap_or(pcw);
            self.kt.stop_vertex_at(v, time, p)?;
            self.set_next_vertex(v, 0, v_cw, VertexLink::HeadToHead);
            self.set_next_vertex(v, 1, counterclockwise, VertexLink::HeadToHead);
            for s in [cw(vidx), ccw(vidx)] {
                if let Some(eid) = self.kt.triangles[tid].wavefronts[s] {
                    if let Some(e) = self.kt.edges.get_mut(eid) {
                        e.dead = true;
                    }
                }
            }
            if let Some(nid) = self.kt.triangles[tid].neighbors[vidx] {
                let idx_in_n = self.kt.neighbor_side(nid, tid).ok_or_else(|| {
                    crate::error::PropagationError::TopologyInvariant {
                        detail: "opposing spoke: backref".into(),
                    }
                })?;
                if let Some(tr) = self.kt.triangles.get_mut(tid) {
                    tr.neighbors[vidx] = None;
                }
                if let Some(n) = self.kt.triangles.get_mut(nid) {
                    n.neighbors[idx_in_n] = None;
                }
                self.spoke_collapse_part2(nid, idx_in_n, time)?;
            }
            self.retire_face(tid)?;
            return Ok(());
        } else if d_cw < counter_distance {
            (ccw(vidx), v_cw)
        } else {
            (cw(vidx), counterclockwise)
        };

        self.kt.stop_vertex(o, time)?;
        let p = self.kt.vertices[o]
            .pos_stop
            .unwrap_or_else(|| self.kt.vertices[o].position_at(time));
        self.kt.stop_vertex_at(v, time, p)?;
        self.set_next_vertex(
            v,
            usize::from(o == counterclockwise),
            o,
            VertexLink::HeadToHead,
        );
        self.collapse_side(tid, collapse, time)
    }

    /// Upstream `handle_face_with_infintely_fast_weighted_vertex`.
    fn handle_inf_weighted(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};

        let time = spec.time;
        let edge_idx = spec.side();
        if edge_idx >= 3 {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: bad relevant_edge".into(),
            }
            .into());
        }

        let winning_eid = self.kt.triangles[tid].wavefronts[edge_idx].ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: missing winning edge".into(),
            }
        })?;
        let counterclockwise = self.kt.triangles[tid].vertices[ccw(edge_idx)].ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: missing ccw vertex".into(),
            }
        })?;
        let clockwise = self.kt.triangles[tid].vertices[cw(edge_idx)].ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: missing cw vertex".into(),
            }
        })?;

        let (v_fast, winning_edge_idx_in_v, most_cw, idx_fast) =
            if self.kt.vertices[counterclockwise].infinite_speed == InfiniteSpeedType::Weighted {
                (counterclockwise, 1usize, tid, ccw(edge_idx))
            } else {
                let v_fast = clockwise;
                if self.kt.vertices[v_fast].incident_edges[0] != Some(winning_eid) {
                    return Err(crate::error::PropagationError::TopologyInvariant {
                        detail: "weighted inf-fast: winning not left edge of right vertex".into(),
                    }
                    .into());
                }
                let other_eid = self.kt.vertices[v_fast].incident_edges[1].ok_or_else(|| {
                    crate::error::PropagationError::TopologyInvariant {
                        detail: "weighted inf-fast: missing other incident edge".into(),
                    }
                })?;
                let most_cw = self.kt.edges[other_eid].incident_triangle.ok_or_else(|| {
                    crate::error::PropagationError::TopologyInvariant {
                        detail: "weighted inf-fast: other edge has no incident triangle".into(),
                    }
                })?;
                let idx_fast = (0..3)
                    .find(|&i| self.kt.triangles[most_cw].vertices[i] == Some(v_fast))
                    .ok_or_else(|| crate::error::PropagationError::TopologyInvariant {
                        detail: "weighted inf-fast: v_fast missing in most-cw triangle".into(),
                    })?;
                (v_fast, 0usize, most_cw, idx_fast)
            };

        let unbounded = self.kt.triangles[tid].vertices[edge_idx] == self.kt.infinite_vertex
            && self.kt.infinite_vertex.is_some();

        if unbounded {
            let nidx = ccw(idx_fast);
            let nid = self.kt.triangles[most_cw].neighbors[nidx].ok_or_else(|| {
                crate::error::PropagationError::TopologyInvariant {
                    detail: "weighted inf-fast unbounded: missing neighbor".into(),
                }
            })?;
            raw_flip(&mut self.kt, most_cw, nidx, nid)?;
            mark_modified(&mut self.kt, Some(&mut self.queue), nid, QueueEnd::Back);
        } else {
            self.flip_weighted_fan(most_cw, idx_fast, v_fast, time)?;
        }

        if self.kt.vertices[v_fast].incident_edges[winning_edge_idx_in_v] != Some(winning_eid) {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: winning edge slot mismatch".into(),
            }
            .into());
        }
        let losing_eid = self.kt.vertices[v_fast].incident_edges[1 - winning_edge_idx_in_v]
            .ok_or_else(|| crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: missing losing edge".into(),
            })?;
        if self.kt.edges[losing_eid].endpoints[winning_edge_idx_in_v] != v_fast {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: losing edge endpoint".into(),
            }
            .into());
        }
        let o = self.kt.edges[losing_eid].endpoints[1 - winning_edge_idx_in_v];

        if self.kt.vertices[o].infinite_speed == InfiniteSpeedType::None {
            self.kt.stop_vertex(o, time)?;
        } else {
            let pos_start = self.kt.vertices[o].pos_start;
            self.kt.stop_vertex_at(o, time, pos_start)?;
        }
        let p = self.kt.vertices[o]
            .pos_stop
            .unwrap_or_else(|| self.kt.vertices[o].position_at(time));
        self.kt.stop_vertex_at(v_fast, time, p)?;
        self.set_next_vertex(v_fast, 1 - winning_edge_idx_in_v, o, VertexLink::HeadToHead);

        let collapse = (0..3)
            .find(|&i| self.kt.triangles[most_cw].wavefronts[i] == Some(losing_eid))
            .ok_or_else(|| crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast: losing edge not on most-cw".into(),
            })?;
        self.collapse_side(most_cw, collapse, time)
    }

    fn spoke_positions(
        &self,
        flip_t: TriangleId,
        flip_v: usize,
        time: f64,
    ) -> Result<(Point2, Point2), SkeletonError> {
        use crate::triangulation::kinetic::{ccw, cw};
        let t = &self.kt.triangles[flip_t];
        let v0 = t.vertices[ccw(flip_v)].ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast flip: missing ccw".into(),
            }
        })?;
        let v1 = t.vertices[cw(flip_v)].ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "weighted inf-fast flip: missing cw".into(),
            }
        })?;
        Ok((
            self.kt.vertices[v0].position_at(time),
            self.kt.vertices[v1].position_at(time),
        ))
    }

    fn opposite_position(
        &self,
        tid: TriangleId,
        neighbor: TriangleId,
        time: f64,
        missing_side: &str,
        missing_vertex: &str,
    ) -> Result<Point2, SkeletonError> {
        let side = self.kt.neighbor_side(neighbor, tid).ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: missing_side.into(),
            }
        })?;
        let vertex = self.kt.triangles[neighbor].vertices[side].ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: missing_vertex.into(),
            }
        })?;
        Ok(self.kt.vertices[vertex].position_at(time))
    }

    fn flip_weighted_fan(
        &mut self,
        most_cw: TriangleId,
        idx_fast: usize,
        v_fast: VertexId,
        time: f64,
    ) -> Result<(), SkeletonError> {
        use crate::geometry::orientation_sign;
        use crate::triangulation::kinetic::{ccw, cw};
        // C++ delays some flips when orientation(pos_v0,pos_v1,pos_v2) is a
        // RIGHT_TURN. Under f64 that delay can walk onto the far constraint
        // (null neighbor). Peek before delaying: if the ccw neighbor already
        // has the constraint on its ccw(v_fast) side, flip now instead.
        let nidx_in_most_cw = ccw(idx_fast);
        let mut flip_t = most_cw;
        let mut flip_v = idx_fast;
        let mut fan = Vec::new();
        let far = collect_fan(&self.kt, (most_cw, idx_fast), ccw, &mut fan)?;
        let mut remaining = fan.len();
        let mut visits = 0;
        while remaining > 1 {
            // Between flips the mesh and orientation tests are fixed. Returning
            // to a corner repeats the same decision, even after backtracking.
            visits += 1;
            if visits > remaining {
                return Err(crate::error::PropagationError::TopologyInvariant {
                    detail: format!(
                        "weighted fan at {most_cw:?}: no progress in {remaining} corners"
                    ),
                }
                .into());
            }
            if self.kt.triangles[most_cw].vertices[idx_fast] != Some(v_fast) {
                return Err(crate::error::PropagationError::TopologyInvariant {
                    detail: "weighted inf-fast: most-cw lost v_fast".into(),
                }
                .into());
            }
            if self.kt.triangles[flip_t].vertices[flip_v] != Some(v_fast) {
                flip_v = (0..3)
                    .find(|&i| self.kt.triangles[flip_t].vertices[i] == Some(v_fast))
                    .ok_or_else(|| crate::error::PropagationError::TopologyInvariant {
                        detail: "weighted inf-fast: flip_t lost v_fast".into(),
                    })?;
            }

            let (pos_v0, pos_v1) = self.spoke_positions(flip_t, flip_v, time)?;
            if flip_t != most_cw {
                let nidx = cw(flip_v);
                if let Some(nid) = self.kt.triangles[flip_t].neighbors[nidx] {
                    let pos_v2 = self.opposite_position(
                        flip_t,
                        nid,
                        time,
                        "weighted inf-fast: go-back backref",
                        "weighted inf-fast: go-back vertex",
                    )?;
                    if orientation_sign(pos_v2, pos_v0, pos_v1) >= 0 {
                        (flip_t, flip_v) = step_around(&self.kt, (flip_t, flip_v), cw)?;
                        continue;
                    }
                }
            }

            let nidx = ccw(flip_v);
            let Some(nid) = self.kt.triangles[flip_t].neighbors[nidx] else {
                return Err(crate::error::PropagationError::TopologyInvariant {
                    detail: "weighted inf-fast: flip neighbor".into(),
                }
                .into());
            };
            let pos_v2 = self.opposite_position(
                flip_t,
                nid,
                time,
                "weighted inf-fast: flip backref",
                "weighted inf-fast: flip opp vertex",
            )?;
            let delay = orientation_sign(pos_v0, pos_v1, pos_v2) < 0;
            let delay_hits_constraint = delay && {
                let v_in_n = (0..3).find(|&i| self.kt.triangles[nid].vertices[i] == Some(v_fast));
                v_in_n.is_some_and(|i| self.kt.triangles[nid].wavefronts[ccw(i)].is_some())
            };
            if delay && !delay_hits_constraint {
                (flip_t, flip_v) = step_around(&self.kt, (flip_t, flip_v), ccw)?;
            } else {
                // Flip now: either orientation allows it, or delaying would
                // land on the far constraint (f64 vs C++ exact positions).
                self.flip_fast_spoke(flip_t, flip_v, nid, v_fast)?;
                remaining -= 1;
                visits = 0;
                // Constraint may now sit on flip_t rather than most_cw; restart
                // at most_cw so the exit check sees the migrated edge.
                flip_t = most_cw;
                flip_v = idx_fast;
            }
        }
        if self.kt.triangles[most_cw].wavefronts[nidx_in_most_cw] != Some(far) {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: format!("weighted fan at {most_cw:?}: missing far constraint"),
            }
            .into());
        }
        Ok(())
    }

    fn handle_ccw_leaves(
        &mut self,
        tid: TriangleId,
        spec: CollapseSpec,
    ) -> Result<(), SkeletonError> {
        use crate::triangulation::kinetic::cw;
        // C++: flip the CW CH spoke, not relevant_edge (the infinite-vertex side).
        let side = cw(spec.side());
        let Some(ntid) = self.kt.triangles[tid].neighbors[side] else {
            return Ok(());
        };
        do_flip(&mut self.kt, Some(&mut self.queue), tid, side)?;
        self.mark_adjacent_update(tid);
        self.mark_adjacent_update(ntid);
        Ok(())
    }

    /// Dying → drop from queue → dead → clear neighbour back-pointers.
    fn retire_face(&mut self, tid: TriangleId) -> Result<(), SkeletonError> {
        let tidx = {
            let t = self.kt.triangles.get_mut(tid).ok_or_else(|| {
                crate::error::PropagationError::TopologyInvariant {
                    detail: "retire missing triangle".into(),
                }
            })?;
            t.set_dying();
            t.tidx
        };
        self.queue.needs_dropping(tidx);
        // A shrinking mesh is making progress even when thousands of
        // independent collapses have the same wavefront time.
        self.simultaneous_streak = 0;
        if let Some(t) = self.kt.triangles.get_mut(tid) {
            t.set_dead();
        }
        let neighbors: Vec<_> = self.kt.triangles[tid]
            .neighbors
            .iter()
            .copied()
            .flatten()
            .collect();
        for nb in neighbors {
            if let Some(s) = self.kt.neighbor_side(nb, tid) {
                if let Some(n) = self.kt.triangles.get_mut(nb) {
                    n.neighbors[s] = None;
                    n.invalidate_collapse();
                    if n.live() {
                        self.queue.needs_update(n.tidx);
                    }
                }
            }
        }
        Ok(())
    }

    fn mark_adjacent_update(&mut self, tid: TriangleId) {
        let t = &self.kt.triangles[tid];
        for &nb in t.neighbors.iter().flatten() {
            if let Some(n) = self.kt.triangles.get(nb) {
                if n.live() {
                    self.queue.needs_update(n.tidx);
                }
            }
        }
        if t.live() {
            self.queue.needs_update(t.tidx);
        }
    }
}

/// f64 stand-in for C++ exact `pos_stop` equality.
///
/// Based on bounding-box diagonal so a translated unit polygon keeps the
/// near-exact snap. Metre-scale scenes (diagonal ≥ 1 km) use 5 mm.
fn junction_eps_from_extent(extent: f64) -> f64 {
    if extent.is_finite() && extent >= JUNCTION_METRE_SCALE {
        JUNCTION_EPS_METRE
    } else {
        JUNCTION_EPS_UNIT
    }
}

#[cfg(test)]
fn junction_eps_from_coords(pts: impl Iterator<Item = Point2>) -> f64 {
    junction_eps_from_extent(crate::geometry::scene_extent(pts))
}

fn recompute_collapse(
    kt: &KineticTriangulation,
    tidx: u32,
    now: f64,
) -> Result<CollapseSpec, crate::error::PropagationError> {
    let tid = kt.triangle_by_tidx(tidx).ok_or({
        crate::error::PropagationError::InconsistentEvent {
            triangle: u64::from(tidx),
            time: now,
        }
    })?;
    let t = kt
        .triangles
        .get(tid)
        .ok_or(crate::error::PropagationError::InconsistentEvent {
            triangle: u64::from(tidx),
            time: now,
        })?;
    if !t.live() {
        return Ok(CollapseSpec::never(t.component));
    }
    compute_collapse(kt, t, now)
}

fn seed_queue(
    kt: &mut KineticTriangulation,
    queue: &mut EventQueue,
    now: f64,
) -> Result<(), SkeletonError> {
    let tidxs: Vec<(u32, TriangleId)> = kt
        .triangles
        .iter()
        .filter(|(_, t)| t.live())
        .map(|(id, t)| (t.tidx, id))
        .collect();
    for (tidx, tid) in tidxs {
        let spec = compute_collapse(kt, &kt.triangles[tid], now)?;
        queue.seed(tidx, spec);
    }
    Ok(())
}

/// Upstream `move_constraints_to_neighbor`: transfer non-collapsing constraints
/// from dying triangle `tid` (collapsing side `edge_idx`) onto neighbors.
fn move_constraints_to_neighbor(
    kt: &mut KineticTriangulation,
    tid: TriangleId,
    edge_idx: usize,
) -> Result<Vec<TriangleId>, SkeletonError> {
    use crate::triangulation::kinetic::{ccw, cw};

    let mut receivers = Vec::new();
    // for i in {1,2}: if constrained(edge_idx+i), move to neighbor(edge_idx+3-i)
    for i in 1..=2usize {
        let src_side = (edge_idx + i) % 3;
        let nb_side_of_t = (edge_idx + 3 - i) % 3;
        let (wf, nb) = {
            let t = &kt.triangles[tid];
            (t.wavefronts[src_side], t.neighbors[nb_side_of_t])
        };
        let Some(eid) = wf else { continue };
        let Some(nid) = nb else { continue };

        let nidx = kt.neighbor_side(nid, tid).ok_or_else(|| {
            crate::error::PropagationError::TopologyInvariant {
                detail: "move_constraint: neighbor missing backref".into(),
            }
        })?;

        // n must not already be constrained on nidx
        if kt.triangles[nid].wavefronts[nidx].is_some() {
            return Err(crate::error::PropagationError::TopologyInvariant {
                detail: "move_constraint onto constrained side".into(),
            }
            .into());
        }

        // Transfer wavefront: set on neighbor, clear on source, fix endpoints to n's side verts
        {
            let n = &kt.triangles[nid];
            let v0 = n.vertex(ccw(nidx));
            let v1 = n.vertex(cw(nidx));
            if let Some(e) = kt.edges.get_mut(eid) {
                e.endpoints = [v0, v1];
                e.incident_triangle = Some(nid);
            }
        }
        {
            let n = &mut kt.triangles[nid];
            n.wavefronts[nidx] = Some(eid);
            // C++ move_constraint_from keeps the neighbor pointer to dying t
            // so the later star walk can still step across this side.
            n.invalidate_collapse();
        }
        {
            let t = &mut kt.triangles[tid];
            t.wavefronts[src_side] = None;
            t.invalidate_collapse();
        }
        receivers.push(nid);
    }
    Ok(receivers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::PropagationError;
    use crate::triangulation::kinetic::{ccw, cw};

    // Subdividing just the opposite side forces every triangle to share the apex.
    fn fan_polygon(n: u32) -> Polygon {
        let apex = Point2::new(0., 0.);
        let mut shell = vec![apex];
        shell.extend((0..=n).map(|i| Point2::new(1., f64::from(i) / f64::from(n) - 1.)));
        Polygon::new(shell, vec![]).expect("subdivided triangle")
    }

    fn fan(n: u32) -> (Propagator, VertexId) {
        let polygon = fan_polygon(n);
        let apex = polygon.vertices()[0];
        let prop = Propagator::from_polygon(&polygon).expect("initialize fan");
        let v = prop
            .kt
            .vertices
            .iter()
            .find_map(|(id, v)| {
                (v.pos_zero == apex && v.source_input_vertex.is_none()).then_some(id)
            })
            .expect("kinetic apex");
        assert_eq!(prop.kt.triangles.len(), crate::index(n));
        for t in prop.kt.triangles.values() {
            assert!(
                t.vertices.contains(&Some(v)),
                "unassigned corner in {}",
                t.tidx
            );
        }
        (prop, v)
    }

    fn stop_batch() -> (Propagator, [VertexId; 4]) {
        let (mut prop, _) = fan(2);
        prop.time = 1.;
        let ids = [(); 4].map(|()| {
            prop.kt.vertices.insert(WavefrontVertex::new_kinetic(
                Point2::default(),
                Point2::default(),
                0.,
                InfiniteSpeedType::None,
            ))
        });
        (prop, ids)
    }

    #[test]
    fn simultaneous_stops_link_in_stop_order_across_events() {
        let (mut prop, [a, b, c, d]) = stop_batch();
        let first = Point2::new(0., 1.);
        let second = Point2::new(-prop.junction_eps / 2., 1.);
        for id in [c, a] {
            prop.kt
                .stop_vertex_at(id, prop.time, first)
                .expect("first pair");
        }
        prop.seal_stops(prop.time);
        for id in [d, b] {
            prop.kt
                .stop_vertex_at(id, prop.time, second)
                .expect("second pair");
        }
        prop.seal_stops(prop.time);
        let links = [c, a, d, b].map(|id| prop.kt.vertices[id].next_vertex);
        assert_eq!(
            links,
            [
                [None, Some(a)],
                [Some(c), Some(d)],
                [Some(c), Some(b)],
                [Some(c), None]
            ],
            "each side keeps its first matching stop"
        );
    }

    #[test]
    fn amended_stop_keeps_its_place_and_leaves_the_old_junction() {
        let (mut prop, [a, b, c, d]) = stop_batch();
        let old = Point2::default();
        let new = Point2::new(2., 3.);
        prop.kt
            .stop_vertex_at(a, prop.time, old)
            .expect("short trace");
        prop.kt
            .stop_vertex_at(b, prop.time, new)
            .expect("other junction");
        prop.seal_stops(prop.time);
        prop.kt
            .stop_vertex_at(a, prop.time, new)
            .expect("amended trace");
        prop.kt
            .stop_vertex_at(c, prop.time, new)
            .expect("later arrival");
        prop.kt
            .stop_vertex_at(d, prop.time, old)
            .expect("old junction");
        prop.seal_stops(prop.time);
        let links = [a, b, c, d].map(|id| prop.kt.vertices[id].next_vertex);
        assert_eq!(
            links,
            [
                [None, Some(b)],
                [Some(a), Some(c)],
                [Some(a), None],
                [None, None]
            ],
            "a moved stop participates at its amended position"
        );
    }

    #[test]
    fn degree_one_fan_assigns_both_bevel_vertices() {
        let polygon = fan_polygon(10_002);
        let input = Pslg::new(polygon.vertices().to_vec(), polygon.edges()[1..].to_vec())
            .expect("open chain");
        let prop = Propagator::from_pslg(
            &input,
            &Options {
                components: ComponentMode::Index(0),
            },
        )
        .expect("initialize bevels");
        let mut apex = std::collections::HashSet::new();
        for t in prop.kt.triangles.values() {
            for &v in t.vertices.iter().flatten() {
                if prop.kt.vertices[v].pos_zero == polygon.vertices()[0] {
                    assert_eq!(
                        prop.kt.vertices[v].source_input_vertex, None,
                        "unassigned tip"
                    );
                    apex.insert(v);
                }
            }
        }
        assert_eq!(apex.len(), 2, "one vertex per side of the bevel");
    }

    #[test]
    fn opposing_fan_removes_every_spoke() {
        let (mut prop, v) = fan(1_002);
        prop.kt.vertices[v].infinite_speed = InfiniteSpeedType::Opposing;
        let t = prop.kt.triangles.values().next().expect("fan triangle");
        prop.queue.seed(
            t.tidx,
            CollapseSpec::new(
                t.component,
                CollapseType::FaceHasInfinitelyFastVertexOpposing,
                0.,
            ),
        );
        prop.step().expect("opposing event");
        assert_eq!(prop.kt.vertices[v].pos_stop, Some(Point2::new(1., 0.)));
        assert_eq!(
            prop.kt
                .triangles
                .values()
                .filter(|t| t.live() && t.vertices.contains(&Some(v)))
                .count(),
            0,
            "live triangles left at the stopped vertex"
        );
        prop.kt.check_invariants(0.).expect("reciprocal mesh");
    }

    fn fan_ends(prop: &Propagator, v: VertexId) -> [(TriangleId, usize); 2] {
        prop.kt.vertices[v].incident_edges.map(|edge| {
            let id = prop.kt.edges[edge.expect("boundary")]
                .incident_triangle
                .expect("end");
            let i = prop.kt.triangles[id]
                .vertices
                .iter()
                .position(|&x| x == Some(v))
                .expect("apex");
            (id, i)
        })
    }

    #[test]
    fn opposing_fan_requires_a_terminal_constraint() {
        let (mut prop, v) = fan(3);
        let [(end, i), (start, _)] = fan_ends(&prop, v);
        prop.kt.vertices[v].infinite_speed = InfiniteSpeedType::Opposing;
        prop.kt.triangles[end].wavefronts[ccw(i)] = None;
        let spec = CollapseSpec::new(0, CollapseType::FaceHasInfinitelyFastVertexOpposing, 0.);
        assert!(
            matches!(
                prop.handle_inf_opposing(start, spec),
                Err(SkeletonError::Propagation(
                    PropagationError::TopologyInvariant { .. }
                ))
            ),
            "a missing constraint must not trigger collapse"
        );
        assert!(!prop.kt.vertices[v].is_stopped(), "premature stop");
    }

    #[test]
    fn fan_rejects_cycles_and_broken_back_links() {
        let (mut prop, v) = fan(3);
        let [(start, i), (end, j)] = fan_ends(&prop, v);
        prop.kt.set_neighbor(end, cw(j), Some(start), ccw(i));
        let mut path = Vec::new();
        assert!(
            matches!(collect_fan(&prop.kt, (start, i), cw, &mut path),
            Err(PropagationError::TopologyInvariant { detail }) if detail.contains("cycle")),
            "closed fan"
        );
        prop.kt.triangles[start].neighbors[ccw(i)] = None;
        assert!(
            matches!(collect_fan(&prop.kt, (start, i), cw, &mut path),
            Err(PropagationError::TopologyInvariant { detail }) if detail.contains("reciprocal")),
            "missing back link"
        );
    }

    #[test]
    fn constraint_collapse_rewrites_the_entire_fan() {
        let (mut prop, v) = fan(10_002);
        let [_, (start, i)] = fan_ends(&prop, v);
        let t = &prop.kt.triangles[start];
        prop.queue.seed(
            t.tidx,
            CollapseSpec::with_edge(
                t.component,
                CollapseType::ConstraintCollapse,
                0.,
                event_side(cw(i)),
            ),
        );
        prop.step().expect("collapse at the apex");
        let successor = prop.kt.vertices[v].next_vertex[0].expect("successor");
        for t in prop.kt.triangles.values().filter(|t| t.live()) {
            assert!(
                t.vertices.contains(&Some(successor)),
                "missed triangle {}",
                t.tidx
            );
        }
    }

    #[test]
    fn weighted_fan_reaches_the_losing_edge() {
        let (mut prop, v) = fan(10_002);
        let [_, (start, i)] = fan_ends(&prop, v);
        prop.kt.vertices[v].infinite_speed = InfiniteSpeedType::Weighted;
        let t = &prop.kt.triangles[start];
        prop.queue.seed(
            t.tidx,
            CollapseSpec::with_edge_secondary(
                t.component,
                CollapseType::FaceHasInfinitelyFastVertexWeighted,
                0.,
                event_side(cw(i)),
                1.,
            ),
        );
        prop.step().expect("weighted event");
        assert_eq!(prop.kt.vertices[v].pos_stop, Some(Point2::new(1., 0.)));
        prop.kt.check_invariants(0.).expect("reciprocal mesh");
    }

    #[test]
    fn junction_eps_uses_extent_not_origin() {
        let unit = [Point2::new(-1.5, -0.95), Point2::new(0.2, 0.4)];
        let shifted = [
            Point2::new(-1.5 + 1000.0, -0.95 + 1000.0),
            Point2::new(0.2 + 1000.0, 0.4 + 1000.0),
        ];
        assert_eq!(
            junction_eps_from_coords(unit.into_iter()).to_bits(),
            JUNCTION_EPS_UNIT.to_bits()
        );
        assert_eq!(
            junction_eps_from_coords(shifted.into_iter()).to_bits(),
            JUNCTION_EPS_UNIT.to_bits()
        );
        let utm = [
            Point2::new(535_525.0, 7_023_032.0),
            Point2::new(549_793.0, 7_050_954.0),
        ];
        assert_eq!(
            junction_eps_from_coords(utm.into_iter()).to_bits(),
            JUNCTION_EPS_METRE.to_bits()
        );
    }
}
