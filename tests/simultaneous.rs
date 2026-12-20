//! Simultaneous wavefront collisions in orthogonal polygons.

use std::collections::HashSet;
use surfer2::{interior_straight_skeleton, Polygon, Skeleton};

fn check(points: &[[f64; 2]], rings: &[usize], expected: usize) -> Skeleton {
    let polygon = Polygon::from_flat(points, rings).expect("valid orthogonal polygon");
    let sk = interior_straight_skeleton(&polygon).expect("wavefront should collapse");
    assert_eq!(sk.segment_count(), expected, "wrong finite segment count");
    let mut reached = HashSet::new();
    let mut corners = HashSet::new();
    for arc in sk.finite_segments() {
        if arc.start_time == 0. {
            corners.insert(arc.start_node());
        }
    }
    assert_eq!(corners.len(), points.len(), "missing corner trajectories");
    reached.insert(*corners.iter().next().expect("at least one corner"));
    loop {
        let before = reached.len();
        for arc in sk.finite_segments() {
            if reached.contains(&arc.start_node()) || reached.contains(&arc.end_node()) {
                reached.extend([arc.start_node(), arc.end_node()]);
            }
        }
        if before == reached.len() {
            break;
        }
    }
    assert_eq!(reached.len(), sk.node_count(), "disconnected skeleton");
    assert_eq!(
        expected + 1,
        sk.node_count() + rings.len() - 2,
        "expected one cycle per hole"
    );
    sk
}

#[test]
fn square_hole_closes_at_half_time() {
    let points = [
        [0., 0.],
        [3., 0.],
        [3., 3.],
        [0., 3.],
        [1., 1.],
        [2., 1.],
        [2., 2.],
        [1., 2.],
    ];
    let sk = check(&points, &[0, 4, 8], 12);
    assert!(
        sk.finite_segments().any(|a| {
            (a.start_time - 0.5).abs() < 1e-12
                && (a.end_time - 0.5).abs() < 1e-12
                && (a.start.y - 2.5).abs() < 1e-12
                && (a.end.y - 2.5).abs() < 1e-12
                && (a.start.x.min(a.end.x) - 0.5).abs() < 1e-12
                && (a.start.x.max(a.end.x) - 2.5).abs() < 1e-12
        }),
        "missing top ridge"
    );
}

#[test]
fn adjacent_holes_keep_both_cycles() {
    let points = [
        [0., 0.],
        [5., 0.],
        [5., 3.],
        [0., 3.],
        [1., 1.],
        [2., 1.],
        [2., 2.],
        [1., 2.],
        [3., 1.],
        [4., 1.],
        [4., 2.],
        [3., 2.],
    ];
    check(&points, &[0, 4, 8, 12], 19);
}
