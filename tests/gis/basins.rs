use super::*;
use std::collections::{HashMap, HashSet};
use surfer2::SkeletonSegment;

// On these projected fixtures the largest absolute trajectory term t*v
// is about 5e10 m. Allow two rounding errors at that scale for geometry
// comparisons between runs, never for connecting endpoints within a run.
const PROJECTED_ERROR: f64 = 2.0 * 5e10 * f64::EPSILON;

fn basin(name: &str) -> (Vec<[f64; 2]>, Vec<usize>) {
    let data = std::fs::read(gis_root().join(name)).expect("basin fixture is readable");
    let rings: Vec<Vec<[u64; 2]>> =
        serde_json::from_slice(&data).expect("fixture stores coordinate bits by ring");
    let mut xy = Vec::new();
    let mut offsets = Vec::new();
    for ring in rings {
        offsets.push(xy.len());
        xy.extend(ring.into_iter().map(|p| p.map(f64::from_bits)));
    }
    (xy, offsets)
}

fn supports(sk: &Skeleton, s: SkeletonSegment) -> [usize; 2] {
    let mut edges = [s.left_face, s.right_face].map(|f| {
        crate::support::index(
            sk.faces()[f]
                .source_input_edge
                .expect("bounded fixture faces have a source edge"),
        )
    });
    edges.sort_unstable();
    edges
}

#[expect(
    clippy::float_cmp,
    reason = "The exported segment must carry its node’s exact event time"
)]
fn check_basin(xy: &[[f64; 2]], offsets: &[usize]) -> Skeleton {
    let polygon = Polygon::from_flat(xy, offsets).expect("valid polygon rings");
    let sk = skeleton_graph(&polygon);
    assert_dcel_contract(&sk);
    let graph = connected_graph(&sk, xy);
    let mut corners = HashMap::new();
    for p in xy {
        *corners.entry(p.map(f64::to_bits)).or_insert(0) += 1;
    }
    for (p, n) in &corners {
        assert_eq!(graph[p].len(), *n, "unexpected degree at {p:?}");
        if *n == 2 {
            // Each sector pairs an exterior edge with a hole edge.
            let mut used = HashSet::new();
            for s in sk.finite_segments().filter(|s| s.start.to_bits() == *p) {
                let [outer, inner] = supports(&sk, s);
                assert!(
                    outer < offsets[1] && inner >= offsets[1],
                    "bridge must connect different rings"
                );
                assert!(
                    used.insert(outer) && used.insert(inner),
                    "bridge endpoints must be unique"
                );
            }
            assert_eq!(used.len(), 4, "two bridges need four endpoints");
        }
    }
    // At a shared exterior/hole vertex each interior sector starts a
    // separate trace. Check connectivity *without* using the contacts as
    // bridges, then account for the identified time-zero leaves.
    let mut interior = HashSet::new();
    let mut stack = vec![sk
        .finite_segments()
        .next()
        .expect("basin has finite ridges")
        .end
        .to_bits()];
    while let Some(p) = stack.pop() {
        if !corners.contains_key(&p) && interior.insert(p) {
            stack.extend(&graph[&p]);
        }
    }
    assert_eq!(
        interior.len() + corners.len(),
        graph.len(),
        "junction count"
    );
    assert_eq!(
        sk.segment_count() + 1,
        interior.len() + xy.len(),
        "tree edge count"
    );
    // These inputs have no simultaneous four-support meetings. A
    // four-way node can hide a lost branch even in a connected tree.
    for p in interior {
        assert_eq!(
            graph[&p].len(),
            3,
            "junction at {:?}",
            p.map(f64::from_bits)
        );
    }

    assert_basin_halfedges(&sk, xy.len());
    assert_no_crossings(&sk);
    for s in sk.finite_segments() {
        assert_inside(&polygon, s.start, s.end);
        for (p, node, time) in [
            (s.start, s.start_node(), s.start_time),
            (s.end, s.end_node(), s.end_time),
        ] {
            let n = &sk.nodes()[crate::support::index(node.0)];
            assert_eq!(n.point, Some(p), "node position for {node:?}");
            assert_eq!(n.time, time, "node time for {node:?}");
            for i in supports(&sk, s) {
                let [a, b] = polygon.edges()[i].vertices.map(|i| polygon.vertices()[i]);
                let dist = ((p.x - a.x) * (b.y - a.y) - (p.y - a.y) * (b.x - a.x)).abs()
                    / a.distance_to(b);
                assert!(
                    (dist - time).abs() < PROJECTED_ERROR,
                    "support {i}: {dist} at {time} {s:?}"
                );
            }
        }
    }
    sk
}

// An exact-coordinate tree can still cross itself when a split rounds
// across a neighboring trace. Only compare overlapping bounding boxes.
fn assert_basin_halfedges(sk: &Skeleton, input_count: usize) {
    let mut inputs = HashSet::new();
    for he in sk.halfedges() {
        if crate::support::index(he.face.0) == sk.faces().len() - 1 {
            continue;
        }
        assert!(
            !matches!(
                he.geometry,
                surfer2::ArcGeometry::InfinityChord | surfer2::ArcGeometry::Ray(_)
            ),
            "unexpected bounded arc: {he:?}"
        );
        if he.is_input {
            inputs.insert(
                sk.faces()[crate::support::index(he.face.0)]
                    .source_input_edge
                    .expect("bounded fixture faces have a source edge"),
            );
        } else if let surfer2::ArcGeometry::Segment(s) = he.geometry {
            let dest = sk.halfedges()[crate::support::index(he.twin.0)].origin;
            assert_eq!(
                sk.nodes()[crate::support::index(he.origin.0)].point,
                Some(s.start),
                "incorrect start for {s:?}"
            );
            assert_eq!(
                sk.nodes()[crate::support::index(dest.0)].point,
                Some(s.end),
                "incorrect end for {s:?}"
            );
        }
    }
    assert_eq!(inputs.len(), input_count, "input edge coverage");
}

fn assert_no_crossings(sk: &Skeleton) {
    let mut segments: Vec<_> = sk.finite_segments().collect();
    segments.sort_by(|a, b| a.start.x.min(a.end.x).total_cmp(&b.start.x.min(b.end.x)));
    for (i, s) in segments.iter().enumerate() {
        for t in &segments[i + 1..] {
            if t.start.x.min(t.end.x) > s.start.x.max(s.end.x) {
                break;
            }
            if t.start.y.min(t.end.y) > s.start.y.max(s.end.y)
                || t.start.y.max(t.end.y) < s.start.y.min(s.end.y)
            {
                continue;
            }
            assert!(
                !surfer2::geometry::segments_properly_intersect(s.start, s.end, t.start, t.end),
                "crossing: {s:?}, {t:?}"
            );
        }
    }
}

// A segment must stay in the filled region, including at the two sectors
// of a point contact. Test the open segment for boundary crossings and
// the midpoint by parity over all rings.
fn assert_inside(polygon: &Polygon, p: Point2, q: Point2) {
    let midpoint = Point2::new((p.x + q.x) / 2., (p.y + q.y) / 2.);
    let mut inside = false;
    for edge in polygon.edges() {
        let [a, b] = edge.vertices.map(|i| polygon.vertices()[i]);
        if (a.y > midpoint.y) != (b.y > midpoint.y)
            && (surfer2::geometry::orient2d(a, b, midpoint) > 0.) == (b.y > a.y)
        {
            inside = !inside;
        }
        if a.y.max(b.y) < p.y.min(q.y) || a.y.min(b.y) > p.y.max(q.y) {
            continue;
        }
        assert!(
            !surfer2::geometry::segments_properly_intersect(p, q, a, b),
            "ridge {p:?} to {q:?} crosses {a:?} to {b:?}"
        );
    }
    assert!(inside, "outside: {p:?} to {q:?}");
}

fn check_equivalent(sk: &Skeleton, xy: &[[f64; 2]], offsets: &[usize]) {
    let mut other = xy.to_vec();
    let [x, y] = xy[0];
    for p in &mut other {
        p[0] -= x;
        p[1] -= y;
    }
    for (i, &start) in offsets.iter().enumerate() {
        let end = offsets.get(i + 1).copied().unwrap_or(xy.len());
        let ring = &mut other[start..end];
        ring.reverse();
        if i == 0 {
            ring.rotate_left(2);
        }
    }
    let transformed = check_basin(&other, offsets);
    let (a, ea) = rust_graph(sk);
    let (mut b, eb) = rust_graph(&transformed);
    for p in &mut b {
        p.x += x;
        p.y += y;
    }
    let report = match_indexed_graphs(&a, &ea, &b, &eb, PROJECTED_ERROR);
    assert!(report.ok, "{}", report.detail);
}

#[test]
fn basin_1_point_contacts() {
    let (xy, offsets) = basin("pl_basins-1.json");
    assert_eq!(xy.len(), 2908);
    assert_eq!(offsets, [0, 2900, 2904]);
    let sk = check_basin(&xy, &offsets);
    check_equivalent(&sk, &xy, &offsets);
}

#[test]
fn basin_2_tree() {
    let (xy, offsets) = basin("pl_basins-2.json");
    assert_eq!(xy.len(), 3358);
    assert_eq!(offsets, [0]);
    let sk = check_basin(&xy, &offsets);
    check_equivalent(&sk, &xy, &offsets);
    // At the closing tip, triples (3300,3302,3303) and (3299,3300,3302)
    // meet just 5.31e-15 apart. The first removes 3302, not 3300.
    let flank = sk
        .finite_segments()
        .find(|s| s.start == Point2::from_array(xy[3303]))
        .unwrap();
    assert!((flank.end_time - 25.459_337_299_724_29).abs() < 1e-12);
    let ridge = sk
        .finite_segments()
        .find(|s| s.start_node() == flank.end_node())
        .unwrap();
    assert_eq!(supports(&sk, ridge), [3300, 3303]);
}

#[test]
fn projected_basins_full_resolution() {
    for row in [4, 5, 6, 8, 9, 10, 11, 12, 13] {
        eprintln!("pl_basins feature {row}");
        let (xy, offsets) = basin(&format!("pl_basins-{row}.json"));
        let sk = check_basin(&xy, &offsets);
        assert_eq!(sk.stored_segments().len(), sk.segment_count());
    }
}

#[test]
fn basin_6_fast_collapse_precedes_flip() {
    let (ring, _) = basin("pl_basins-6.json");
    let xy = [303, 419, 420, 421, 422, 423, 424, 425, 426, 427, 428, 673].map(|i| ring[i]);
    let sk = check_basin(&xy, &[0]);
    // The flip of corners 7, 4 and 9 would occur at 92.75443451278251.
    // Edge 6 disappears first, leaving a growing piece of edge 4.
    let child = sk
        .finite_segments()
        .find(|&s| supports(&sk, s) == [4, 7])
        .unwrap();
    assert!((child.start_time - 92.754_434_512_761_36).abs() < 1e-12);
    assert!((child.end_time - 139.130_800_479_747_3).abs() < 1e-11);
}

#[test]
fn basin_9_split_child_survives_a_close_pass() {
    let (ring, _) = basin("pl_basins-9.json");
    let xy = [
        1850, 2089, 2090, 2091, 2092, 2099, 2100, 2101, 2102, 2103, 2104,
    ]
    .map(|i| ring[i]);
    let sk = check_basin(&xy, &[0]);
    // Triples (3, 5, 6) and (3, 6, 9). The spoke between corner 3 and
    // the intersection of 6 and 9 does not collapse.
    let child = sk
        .finite_segments()
        .find(|&s| supports(&sk, s) == [3, 6])
        .unwrap();
    assert!((child.start_time - 278.268_238_494_353_5).abs() < 1e-11);
    assert!((child.end_time - 278.273_033_186_393_9).abs() < 1e-11);
}

#[test]
fn basin_10_distinct_events_at_one_rounded_time() {
    let (ring, _) = basin("pl_basins-10.json");
    let xy = [847, 852, 853, 854, 859, 860, 861, 862, 863, 864, 865, 866].map(|i| ring[i]);
    let sk = check_basin(&xy, &[0]);
    // Corner 8 splits edge 1 just 6.39e-15 before edge 4 collapses.
    // Both times round to the same double but the ridge spans three x ulps.
    let ridge = sk
        .finite_segments()
        .find(|&s| supports(&sk, s) == [1, 7])
        .unwrap();
    assert!((ridge.start_time - 139.112_942_375_712_95).abs() < 1e-12);
    assert!(ridge.start.x > ridge.end.x);
    assert_eq!(
        ridge.start_node(),
        sk.finite_segments()
            .find(|s| s.start == Point2::from_array(xy[8]))
            .unwrap()
            .end_node()
    );
}

#[test]
fn basin_2_short_lived_split() {
    let (ring, _) = basin("pl_basins-2.json");
    let xy = [594, 595, 596, 597, 598, 599, 600, 601, 602, 603, 1143, 3151].map(|i| ring[i]);
    let sk = check_basin(&xy, &[0]);
    check_equivalent(&sk, &xy, &[0]);
    // Independent moving-line solves, issue #10 (original supports
    // 597/601 and 595/601). The first ridge lasts only 1.318e-9.
    for (corner, birth, stop) in [
        (3, 371.029_172_961_810_96, 371.029_172_963_128_7),
        (1, 649.305_287_331_312_9, 649.305_413_663_288_4),
    ] {
        let parent = sk
            .finite_segments()
            .find(|s| s.start == Point2::from_array(xy[corner]))
            .unwrap();
        assert!((parent.end_time - birth).abs() < 1e-11);
        let child = sk
            .finite_segments()
            .find(|s| s.start_node() == parent.end_node() && (s.end_time - stop).abs() < 1e-11)
            .unwrap();
        assert_eq!(supports(&sk, child), [corner, 7]);
        assert_eq!(
            sk.finite_segments()
                .filter(|s| s.start_node() == parent.end_node())
                .count(),
            2
        );
        assert!(child.end_time > child.start_time);
        assert_eq!(
            sk.finite_segments()
                .filter(|s| s.end_node() == child.end_node())
                .count(),
            3
        );
    }
}

#[test]
fn basin_polygon_does_not_overflow_endpoint_bins() {
    let (ring, _) = basin("pl_basins-1.json");
    let xy = [1955, 1956, 1957, 2750, 2766, 2767, 2775, 2776, 2777, 2799].map(|i| ring[i]);
    check_basin(&xy, &[0]);
}

#[test]
fn basin_polygon_has_complete_face_cycles() {
    let (ring, _) = basin("pl_basins-2.json");
    let xy = [1279, 1320, 1326, 1334, 3267, 3268, 3269, 3278, 3279].map(|i| ring[i]);
    check_basin(&xy, &[0]);
}

#[test]
fn basin_spoke_collapse_keeps_leftover_ridge() {
    let (ring, _) = basin("pl_basins-2.json");
    let xy = [1273, 1274, 1279, 1320, 1321, 1322, 1323, 1324, 1325].map(|i| ring[i]);
    let sk = check_basin(&xy, &[0]);
    check_equivalent(&sk, &xy, &[0]);
    let stop = |i: usize| {
        sk.finite_segments()
            .find(|s| s.start == Point2::from_array(xy[i]))
            .unwrap()
            .end
    };
    let (a, b) = (stop(4), stop(5));
    assert_eq!(b, stop(6));
    // The nearly simultaneous split and short side collapse are
    // distinct. Reference points solve triples of unit offset lines
    // (3,4,6), (4,5,6), (3,6,7), with edge i starting at xy[i].
    assert!(a.distance_to(Point2::new(455_708.384_871_293_5, 6_248_233.678_842_418)) < 1e-8);
    assert!(b.distance_to(Point2::new(455_656.919_884_044_3, 6_248_234.216_151_811)) < 1e-6);
    assert!(stop(7).distance_to(Point2::new(455_708.385_146_725_4, 6_248_233.678_561_176)) < 1e-6);
    let ridge = sk
        .finite_segments()
        .find(|s| s.start == a && s.end == b)
        .unwrap();
    assert_eq!(supports(&sk, ridge), [4, 6]);
    let raw = sk
        .stored_segments()
        .iter()
        .find(|s| s.start_node() == ridge.start_node() && s.end_node() == ridge.end_node())
        .unwrap();
    assert!(raw.start.distance_to(a) < 1e-6 && raw.end.distance_to(b) < 1e-6);
    assert!(sk
        .finite_segments()
        .any(|s| s.start == a && s.end == stop(7)));
}

#[test]
#[expect(
    clippy::float_cmp,
    reason = "The fixture distinguishes simultaneous events from arbitrarily short ridges"
)]
fn finite_fast_ridge_and_parallel_limit() {
    use surfer2::{straight_skeleton, ComponentMode, Options, Pslg};
    for (rise, speed) in [(1e-7, 1.), (1e-14, 1.), (0., 1.), (1e-7, 2.)] {
        let xy = [[0., 0.], [10., 0.], [10., 2. + rise], [0., 2.]];
        let sk = if speed == 1. {
            check_basin(&xy, &[0])
        } else {
            let edges = [[0, 1], [1, 2], [2, 3], [3, 0]];
            let pslg = Pslg::from_flat(&xy, &edges, Some(&[1., 1., speed, 1.])).unwrap();
            let sk = straight_skeleton(
                &pslg,
                &Options {
                    components: ComponentMode::Index(0),
                },
            )
            .unwrap();
            assert_dcel_contract(&sk);
            assert_eq!(connected_graph(&sk, &xy).len(), 6);
            sk
        };
        let ridge = sk.finite_segments().find(|s| s.start_time > 0.).unwrap();
        assert_eq!(ridge.start_time == ridge.end_time, rise == 0.);
        // Bottom y=t intersects the offset top y=2+mx-speed*t*sqrt(1+m²)
        // at x=t on the left and x=10-t on the right.
        let m: f64 = rise / 10.;
        let k = 1. + speed * m.hypot(1.);
        let left = 2. / (k - m);
        let right = (2. + rise) / (k + m);
        let (a, b) = if ridge.start.x < ridge.end.x {
            (ridge.start, ridge.end)
        } else {
            (ridge.end, ridge.start)
        };
        assert!(a.distance_to(Point2::new(left, left)) < 1e-12);
        assert!(b.distance_to(Point2::new(10. - right, right)) < 1e-12);
    }
}

#[test]
fn almost_straight_split_has_two_moving_children() {
    let xy = [[0., 0.], [5., 1e-6], [10., 0.], [10., 4.], [0., 4.]];
    let sk = check_basin(&xy, &[0]);
    let parent = sk
        .finite_segments()
        .find(|s| s.start == Point2::from_array(xy[1]))
        .unwrap();
    let children: Vec<_> = sk
        .finite_segments()
        .filter(|s| s.start_node() == parent.end_node())
        .collect();
    assert_eq!(children.len(), 2);
    for child in children {
        assert!(child.end_time > child.start_time);
        assert!(((child.end.x - 5.).abs() - 3.000_000_2).abs() < 1e-12);
    }
}

#[test]
fn point_contact_keeps_both_sectors() {
    let xy = [
        [0., 0.],
        [2., 0.],
        [4., 0.],
        [4., 4.],
        [0., 4.],
        [2., 0.],
        [1., 1.],
        [2., 2.],
        [3., 1.],
    ];
    let sk = check_basin(&xy, &[0, 5]);
    // At the left stop x=y=t and x+y=2-sqrt(2)t. The other
    // sector is its reflection in x=2.
    let t = 2. - 2f64.sqrt();
    for x in [t, 4. - t] {
        assert!(sk.finite_segments().any(
            |s| s.start == Point2::new(2., 0.) && s.end.distance_to(Point2::new(x, t)) < 1e-12
        ));
    }
}
