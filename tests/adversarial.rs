//! Deterministic wavefront and triangulation stress cases.

#![cfg(test)]

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use surfer2::geometry::{orient2d, segments_properly_intersect};
use surfer2::{
    interior_straight_skeleton, CollapseType, Point2 as P, Polygon, Propagator, Skeleton,
};

type Ring = Vec<P>;

#[path = "support/shapes.rs"]
mod shapes;
use shapes::{comb, holes, rectangle, regular, star};

fn check_fan_initialization(shell: Ring, holes: Vec<Ring>) {
    let polygon = Polygon::new(shell, holes).expect("valid generator output");
    let prop = Propagator::from_polygon(&polygon)
        .unwrap_or_else(|err| panic!("{} vertices: {err}", polygon.vertices().len()));
    assert!(
        prop.next_event().expect("seeded queue").is_some(),
        "no event for {} vertices",
        polygon.vertices().len()
    );
}

#[test]
fn long_comb_fan() {
    for n in [39_996, 40_000] {
        check_fan_initialization(comb(n / 4, 0.75, 0.), vec![]);
    }
}

#[test]
fn long_hole_row_fan() {
    for n in [39_992, 39_996] {
        let (shell, row) = holes(n / 4 - 1, 0.5);
        check_fan_initialization(shell, row);
    }
}

#[test]
#[ignore = "large initialization stress check"]
fn long_fans_at_100k() {
    check_fan_initialization(comb(25_000, 0.75, 0.), vec![]);
    let (shell, row) = holes(24_999, 0.5);
    check_fan_initialization(shell, row);
}

#[test]
#[ignore = "large simultaneous wavefronts; run in release"]
fn long_simultaneous_collapses_finish() {
    for (shell, holes) in [(comb(10_000, 0.75, 0.), vec![]), holes(9_999, 0.5)] {
        let polygon = Polygon::new(shell, holes).expect("valid generator output");
        let sk = interior_straight_skeleton(&polygon).expect("all simultaneous events processed");
        check_topology(&polygon, &sk);
    }
}

// Offset both sides of a square spiral. A half turn supplies the other arm.
fn spiral(turns: u32, width: f64) -> Ring {
    let arm = |d: f64| {
        let mut points = Vec::new();
        let (mut x, mut y) = (2., 0.);
        for i in 0..turns {
            let (dx, dy) = match i % 4 {
                0 => (0., 1.),
                1 => (-1., 0.),
                2 => (0., -1.),
                _ => (1., 0.),
            };
            points.push(P::new(x + d * (dx - dy), y + d * (dx + dy)));
            let length = 4. * f64::from(i + 1);
            x += dx * length;
            y += dy * length;
            if i + 1 == turns {
                points.push(P::new(x - d * dy, y + d * dx));
            }
        }
        points
    };
    let mut ring = arm(-width / 2.);
    ring.extend(arm(width / 2.).into_iter().rev());
    for i in 0..ring.len() {
        ring.push(P::new(-ring[i].x, -ring[i].y));
    }
    ring
}

fn nested(n: u32, gap: f64) -> (Ring, Vec<Ring>) {
    let size = 4. + 2. * f64::from(n) * (1. + gap);
    let holes = (0..n)
        .map(|i| {
            let a = gap + f64::from(i) * (1. + gap);
            let b = size - a;
            vec![
                P::new(a, a),
                P::new(b, a),
                P::new(b, b),
                P::new(b - 1., b),
                P::new(b - 1., a + 1.),
                P::new(a + 1., a + 1.),
                P::new(a + 1., b),
                P::new(a, b),
            ]
        })
        .collect();
    (rectangle(0., 0., size, size), holes)
}

fn inside(p: P, ring: &[P]) -> bool {
    let mut odd = false;
    let mut a = ring[ring.len() - 1];
    for &b in ring {
        if (a.y > p.y) != (b.y > p.y) && (orient2d(a, b, p) > 0.) == (b.y > a.y) {
            odd = !odd;
        }
        a = b;
    }
    odd
}

fn on_open_segment(p: P, a: P, b: P) -> bool {
    p != a
        && p != b
        && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
        && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
        && orient2d(a, b, p) == 0.
}

fn check(shell: Ring, holes: Vec<Ring>) -> (Polygon, Skeleton) {
    let polygon = Polygon::new(shell, holes).expect("valid generator output");
    let vertices = polygon.vertices();
    let rings: Vec<_> = polygon
        .ring_offsets()
        .windows(2)
        .map(|r| &vertices[r[0]..r[1]])
        .collect();
    for (i, ring) in rings.iter().enumerate().skip(1) {
        for (j, other) in rings.iter().enumerate() {
            if i != j {
                assert_eq!(inside(ring[0], other), j == 0, "ring {i} in {j}");
            }
        }
    }
    let boundary: Vec<_> = polygon
        .edges()
        .iter()
        .map(|e| e.vertices.map(|i| vertices[i]))
        .collect();
    for (i, &p) in vertices.iter().enumerate() {
        assert!(!vertices[..i].contains(&p), "duplicate corner {p:?}");
        for &[a, b] in &boundary {
            assert!(!on_open_segment(p, a, b), "contact at {p:?}");
        }
    }

    let sk = interior_straight_skeleton(&polygon).expect("interior skeleton");
    let mut corners = Vec::new();
    let mut lines = boundary;
    for s in sk.finite_segments() {
        let (p, q) = (s.start, s.end);
        assert_ne!(p, q, "empty ridge {s:?}");
        let mid = P::new((p.x + q.x) / 2., (p.y + q.y) / 2.);
        assert!(
            inside(mid, rings[0]) && !rings[1..].iter().any(|r| inside(mid, r)),
            "outside {s:?}"
        );
        for &[a, b] in &lines {
            assert!(
                !segments_properly_intersect(p, q, a, b)
                    && !on_open_segment(p, a, b)
                    && !on_open_segment(q, a, b)
                    && !on_open_segment(a, p, q)
                    && !on_open_segment(b, p, q)
                    && [p, q] != [a, b]
                    && [p, q] != [b, a],
                "intersection {p:?}-{q:?} with {a:?}-{b:?}"
            );
        }
        lines.push([p, q]);
        if s.start_time == 0. {
            corners.push(p);
        }
    }
    assert_eq!(corners.len(), vertices.len(), "corner count");
    for p in vertices {
        assert!(corners.contains(p), "missing corner {p:?}");
    }
    check_topology(&polygon, &sk);
    (polygon, sk)
}

fn check_topology(polygon: &Polygon, sk: &Skeleton) {
    let vertices = polygon.vertices();
    let mut graph = HashMap::<_, Vec<_>>::new();
    let mut corners = HashSet::new();
    for s in sk.finite_segments() {
        graph.entry(s.start_node()).or_default().push(s.end_node());
        graph.entry(s.end_node()).or_default().push(s.start_node());
        if s.start_time == 0. {
            corners.insert(s.start_node());
        }
    }
    assert_eq!(corners.len(), vertices.len(), "corner count");
    let mut stack = vec![*graph.keys().next().expect("nonempty")];
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if seen.insert(node) {
            stack.extend(&graph[&node]);
        }
    }
    assert_eq!(seen.len(), sk.node_count(), "disconnected skeleton");
    assert_eq!(
        sk.segment_count() + 1,
        sk.node_count() + polygon.hole_count(),
        "cycle rank"
    );
}

fn branch(sk: &Skeleton, corner: P, stop: P, time: f64) -> f64 {
    let s = sk
        .finite_segments()
        .find(|s| s.start == corner)
        .expect("corner trajectory");
    assert!(
        s.end.distance_to(stop) < 1e-10 && (s.end_time - time).abs() < 1e-10,
        "expected {stop:?} at {time}, got {s:?}"
    );
    s.end_time
}

fn corridor(n: u32, gap: f64, delta: f64) {
    let length = 100. * f64::from(n);
    let mut ring = rectangle(0., 0., length, gap);
    ring[2].y += delta;
    let (polygon, sk) = check(ring, vec![]);
    // At y=t the offset top is y=gap+m*x-t*sqrt(1+m²).
    // Substitute the two offset end walls x=t and x=length-t.
    let m = delta / length;
    let scale = 1. + m.hypot(1.);
    let left = gap / (scale - m);
    let right = (gap + delta) / (scale + m);
    let corners = polygon.vertices();
    let a = branch(&sk, corners[0], P::new(left, left), left);
    branch(&sk, corners[3], P::new(left, left), left);
    let b = branch(&sk, corners[1], P::new(length - right, right), right);
    branch(&sk, corners[2], P::new(length - right, right), right);
    assert_eq!(sk.segment_count(), 5, "four branches and one ridge");
    assert_eq!(
        a.total_cmp(&b),
        left.total_cmp(&right),
        "end collapse order"
    );
}

fn annulus(n: u32, gap: f64) {
    let (polygon, sk) = check(regular(n, 8.), vec![regular(n, 8. - gap)]);
    // The fronts meet halfway between corresponding apothems.
    let time = gap * (TAU / (2. * f64::from(n))).cos() / 2.;
    for (corner, stop) in polygon
        .vertices()
        .iter()
        .zip(regular(n, 8. - gap / 2.).into_iter().cycle())
    {
        branch(&sk, *corner, stop, time);
    }
}

fn cases(n: u32, gap: f64) {
    for delta in [0., 1. / 65536.] {
        eprintln!("comb n={n} gap={gap} delta={delta}");
        let (_, sk) = check(comb(n, gap, delta), vec![]);
        // Each tooth closes at half its width, before the base collapses.
        for i in 0..n {
            let x = 2. * f64::from(i);
            let time = (gap + delta * f64::from(i)) / 2.;
            let stop = P::new(x + time, 5. - time);
            branch(&sk, P::new(x, 5.), stop, time);
            branch(&sk, P::new(x + 2. * time, 5.), stop, time);
        }
        eprintln!("corridor n={n} gap={gap} delta={delta}");
        corridor(n, gap, delta);
    }
    eprintln!("spiral n={n} gap={gap}");
    check(spiral(n, gap), vec![]);
    eprintln!("nested n={n} gap={gap}");
    let (outer, inner) = nested(n, gap);
    check(outer, inner);
    eprintln!("holes n={n} gap={gap}");
    let (outer, inner) = holes(n, gap);
    check(outer, inner);
    eprintln!("regular n={n} gap={gap}");
    annulus(n, gap);
}

#[test]
fn rounded_squares() {
    let rounded = |r: f64| -> Ring {
        (0..4)
            .map(|i| {
                let angle = TAU * f64::from(i) / 4.;
                P::new(r * angle.cos(), r * angle.sin())
            })
            .collect()
    };
    let mut hole = regular(4, 7.5);
    // The residual from 7.5 * sin(PI) alone reproduces the crossing.
    hole[2].y = 9.184_850_993_605_15e-16;
    for (mut shell, hole) in [(regular(4, 8.), hole), (rounded(8.), rounded(7.5))] {
        for _ in 0..4 {
            let (_, sk) = check(shell.clone(), vec![hole.clone()]);
            assert_eq!(sk.segment_count(), 12, "eight corners and four ridges");
            let left = sk
                .finite_segments()
                .find(|s| s.start == hole[2])
                .expect("left hole corner")
                .end_node();
            assert!(
                sk.stored_segments().iter().any(|s| {
                    s.start_node() == left && s.end_node() == left && s.start != s.end
                }),
                "the split child's raw trace should survive at the shared junction"
            );
            shell.rotate_left(1);
        }
    }
}

fn check_one_hole(shell: Ring, hole: Ring) -> Skeleton {
    let (_, sk) = check(shell, vec![hole]);
    let mut times: Vec<_> = sk
        .nodes
        .iter()
        .map(|n| n.time)
        .filter(|t| t.is_finite() && *t > 0.)
        .collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let before = surfer2::offset(&sk, times[0] / 2.).expect("offset before first event");
    assert_eq!(before.len(), 2, "shell and hole must both survive");
    assert!(
        before.iter().all(|c| c.closed),
        "open contour before first event"
    );
    for &time in &times {
        surfer2::offset(&sk, time).expect("post-event offset");
    }
    let after =
        surfer2::offset(&sk, 1.1 * times[times.len() - 1]).expect("offset after last event");
    assert!(after.is_empty(), "wavefront survived the last event");
    sk
}

#[test]
fn perturbed_squares_keep_the_hole_cycle() {
    let d = 32. * f64::EPSILON;
    for (radius, i, j, dx, dy) in [
        (7.5, 1, 0, 0., d / 2.),
        (7.5, 3, 2, 0., -d / 2.),
        (7.5, 0, 2, 0., -d),
        (7.5, 1, 0, 0., -d),
        (7.5, 1, 3, d, 0.),
        (7.5, 2, 0, 0., -d),
        (7.5, 2, 0, 0., d),
        (7.5, 3, 1, -d, 0.),
        (7.5, 0, 0, -2. * d, 0.),
        (7.5, 2, 2, 2. * d, 0.),
        (7.5, 0, 1, d / 4., d / 4.),
        // Growing edges can already touch at birth.
        (6., 1, 0, 0., d),
        (6., 3, 1, d, 0.),
        (6., 1, 3, -d, 0.),
        (2., 0, 1, 0., -d / 4.),
    ] {
        let mut shell = regular(4, 8.);
        let mut hole = regular(4, radius);
        shell[i].x += dx;
        shell[i].y += dy;
        hole[j].x += dy;
        hole[j].y += dx;
        let sk = check_one_hole(shell, hole);
        assert_eq!(
            sk.finite_segments()
                .filter(|s| s.start_time > 0. && s.start.distance_to(s.end) > 1.)
                .count(),
            4,
            "expected all four sides of the ridge around the hole"
        );
    }
}

#[test]
fn scaled_square_ridges_do_not_cross() {
    let mut shell = regular(4, 256.);
    shell[1].y -= 1024. * f64::EPSILON;
    let mut hole = regular(4, 240.);
    hole[0].x -= 1024. * f64::EPSILON;
    for _ in 0..4 {
        for _ in 0..4 {
            let sk = check_one_hole(shell.clone(), hole.clone());
            let stop = |x| {
                sk.finite_segments()
                    .find(|s| s.start == P::new(x, 0.))
                    .expect("left corner trajectory")
                    .end_node()
            };
            let (inner, outer) = (stop(-240.), stop(-256.));
            assert!(
                sk.finite_segments().any(|s| s.start_node() == inner
                    && s.end_node() == outer
                    && s.end.y < s.start.y),
                "the upper ridge reaches the hole before the shell"
            );
            hole.rotate_left(1);
        }
        shell.rotate_left(1);
    }
}

#[test]
fn shifted_gable_keeps_the_hole_cycle() {
    let d = 16. * f64::EPSILON;
    let gap = 2. * 2_f64.sqrt();
    let mut shell = rectangle(-8., -16., 16., 8.);
    shell.insert(3, P::new(0., 0.));
    let mut hole = rectangle(-6., -14., 12., 8. - gap);
    hole.insert(3, P::new(-d, -gap + d));
    check_one_hole(shell, hole);
}

#[test]
fn tapered_hole_keeps_its_cycle() {
    // At the shallowest slopes the moving tip can cross the entire
    // taper in less than one time ulp.
    for (y, power, shift) in [(0., 16, 1.), (0., 40, 1.), (0., 50, 8.), (2., 53, 2.)] {
        let mut hole = rectangle(-6., y - 14., 12., 12.);
        hole[2].y = y - 2. - 2_f64.powi(-power) + shift * f64::EPSILON;
        hole[3].y += shift * f64::EPSILON;
        hole.insert(3, P::new(0., hole[3].y));
        check_one_hole(rectangle(-8., y - 16., 16., 16.), hole);
    }
}

// Offset the sloping edges by two units, then shift the hole's peak.
// The two peak trajectories must end at opposite ends of a short ridge.
fn peak_ridge(y: f64, slope: f64, dx: f64, rise: f64) -> surfer2::SkeletonSegment {
    let gap = 2. * slope.hypot(1.);
    let mut shell = rectangle(-8., y - 16., 16., 16. - 8. * slope);
    let peak = P::new(0., y);
    shell.insert(3, peak);
    let mut hole = rectangle(-6., y - 14., 12., 12.);
    hole[2].y = y - gap - 6. * slope;
    hole[3].y = hole[2].y;
    let tip = P::new(dx, y - gap + rise);
    hole.insert(3, tip);
    let sk = check_one_hole(shell, hole);
    let stop = |point| {
        sk.finite_segments()
            .find(|s| s.start == point)
            .expect("peak trajectory")
            .end_node()
    };
    let (a, b) = (stop(tip), stop(peak));
    let ridge = sk
        .finite_segments()
        .find(|s| s.start_node() == a && s.end_node() == b)
        .expect("ridge between the two peak trajectories");
    assert!(
        ridge.start.x * dx > 0. && ridge.end.x.abs() < 1e-15,
        "expected ridge from the shifted peak to x=0, got {ridge:?}"
    );
    ridge
}

#[test]
fn shallow_peaks_keep_both_sloping_ridges() {
    for y in [1., 2.] {
        peak_ridge(y, 1. / 256., 512. * f64::EPSILON, 0.);
        let slope = 2_f64.powi(-24);
        peak_ridge(y, slope, f64::EPSILON / slope, f64::EPSILON);
    }
}

#[test]
fn fast_split_child_keeps_its_ridge_at_one_rounded_time() {
    // Mirroring the shift changes which trace is emitted first.
    for (y, shift) in [(0., 256.), (-2., -1024.), (-2., 1024.)] {
        let ridge = peak_ridge(y, 1. / 256., shift * f64::EPSILON, f64::EPSILON);
        assert_eq!(
            ridge.start_time.to_bits(),
            ridge.end_time.to_bits(),
            "expected equal rounded times for {ridge:?}"
        );
    }
}

#[test]
fn small_adversarial_polygons() {
    for n in [4, 8] {
        for gap in [0.5, 1. / 1024.] {
            cases(n, gap);
        }
    }
}

#[test]
#[ignore = "larger size and clearance sweep"]
fn stress() {
    flips(256);
    for n in [16, 32, 64] {
        for gap in [0.5, 1. / 1024.] {
            cases(n, gap);
        }
    }
}

#[test]
fn nearly_simultaneous_spoke_collapses_keep_the_star_connected() {
    let points = star(50_000, 0);
    let indices = [
        49849, 95374, 95375, 95380, 95381, 95382, 95432, 95433, 95434, 95438, 95439, 95440, 95490,
        95491, 95492, 95496, 95497, 95498, 95554, 95555, 95556, 95611, 95612, 95613, 95614, 99962,
    ];
    check(indices.map(|i| points[i]).to_vec(), vec![]);
}

#[test]
fn flip_heavy_stars() {
    for n in [32, 64] {
        flips(n);
    }
}

fn flips(n: u32) {
    eprintln!("star n={n}");
    let star = star(n, 0);
    let (polygon, _) = check(star, vec![]);
    let mut prop = Propagator::from_polygon(&polygon).expect("star triangulation");
    let mut count = 0;
    while let Some((_, kind)) = prop.next_event().expect("next event") {
        prop.step().expect("process event");
        count += u32::from(kind == CollapseType::VertexMovesOverSpoke);
    }
    eprintln!("flips {count}");
    assert!(count >= n / 3, "only {count} flip events for {n} spikes");
}
