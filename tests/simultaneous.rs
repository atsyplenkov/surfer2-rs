//! Simultaneous wavefront collisions.

use std::collections::HashSet;
use surfer2::{interior_straight_skeleton, Polygon, Skeleton};

fn check(points: &[[f64; 2]], rings: &[usize], expected: usize) -> Skeleton {
    let polygon = Polygon::from_flat(points, rings).expect("valid polygon");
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
#[expect(
    clippy::unreadable_literal,
    reason = "Full precision of the reduced polygon"
)]
fn narrow_spikes_share_the_triangle_collapse_node() {
    let points = [
        [-83.91992782284564, -0.3880871437648331],
        [73.48377298083246, -44.186289619942514],
        [63.21559959487865, -37.990864511434694],
        [67.32946309667372, -40.42876674692038],
        [74.44626853404614, -44.53121938581369],
        [62.68972387364383, -37.46531131958913],
        [70.76363357408442, -42.26172085061699],
        [74.00062523615699, -43.88819615940722],
        [63.02289490715713, -37.34384260101911],
        [72.11877013781414, -42.705805995705866],
        [88.10924604814673, -0.02287222408152135],
    ];
    check(&points, &[0, points.len()], 2 * points.len() - 3);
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

#[test]
fn rotated_l_has_one_shared_stop() {
    let points = [
        [0., 0.],
        [6., 8.],
        [-2., 14.],
        [-5., 10.],
        [-9., 13.],
        [-12., 9.],
    ];
    check(&points, &[0, 6], 8);
}

#[test]
fn rotated_holes_keep_all_corner_traces() {
    let points = [
        [0., 0.],
        [7., 7.],
        [3., 11.],
        [-4., 4.],
        [2., 4.],
        [3., 5.],
        [1., 7.],
        [0., 6.],
        [4., 6.],
        [5., 7.],
        [3., 9.],
        [2., 8.],
    ];
    check(&points, &[0, 4, 8, 12], 21);
}

#[test]
fn parallel_supports_do_not_flip_back_and_forth() {
    let points = [
        [0., 0.],
        [3., 3.],
        [-4., 10.],
        [-7., 7.],
        [-1., 3.],
        [0., 4.],
        [-1., 5.],
        [-2., 4.],
    ];
    check(&points, &[0, 4, 8], 16);
}

#[test]
fn rotated_frame_preserves_the_left_ridge() {
    let points = [
        [0., 0.],
        [8., 8.],
        [1., 15.],
        [-7., 7.],
        [0., 6.],
        [1., 7.],
        [0., 8.],
        [-1., 7.],
    ];
    let sk = check(&points, &[0, 4, 8], 14);
    let a = surfer2::Point2::new(0., 3.);
    let b = surfer2::Point2::new(-4., 7.);
    assert!(
        sk.finite_segments().any(|arc| {
            (arc.start.distance_to(a) < 1e-12 && arc.end.distance_to(b) < 1e-12)
                || (arc.start.distance_to(b) < 1e-12 && arc.end.distance_to(a) < 1e-12)
        }),
        "missing ridge between simultaneous stops"
    );
}

#[test]
fn rotated_frame_has_complete_faces() {
    let points = [
        [0., 0.],
        [21., 28.],
        [9., 37.],
        [-12., 9.],
        [5., 15.],
        [8., 19.],
        [4., 22.],
        [1., 18.],
    ];
    check(&points, &[0, 4, 8], 14);
}

#[test]
fn subthreshold_trace_keeps_its_incident_ridges_connected() {
    let points = [
        [0., 0.],
        [4., 4.],
        [1., 7.],
        [-3., 3.],
        [0., 2.],
        [1., 3.],
        [0., 4.],
        [-1., 3.],
    ];
    check(&points, &[0, 4, 8], 14);
}

#[test]
fn adjacent_event_times_share_the_same_junction() {
    let points = [
        [0., 0.],
        [6., 6.],
        [1., 11.],
        [-5., 5.],
        [0., 2.],
        [1., 3.],
        [-2., 6.],
        [-3., 5.],
        [2., 4.],
        [3., 5.],
        [0., 8.],
        [-1., 7.],
    ];
    check(&points, &[0, 4, 8, 12], 21);
}

#[test]
fn rotated_l_joins_all_four_traces_at_the_final_stop() {
    let points = [
        [0., 0.],
        [4., 6.],
        [-2., 10.],
        [-4., 7.],
        [-7., 9.],
        [-9., 6.],
    ];
    let sk = check(&points, &[0, 6], 8);
    let stop = surfer2::Point2::new(-1., 5.);
    assert_eq!(
        sk.finite_segments()
            .filter(|a| a.end.distance_to(stop) < 1e-12)
            .count(),
        4,
        "all four trajectories should end at the same junction"
    );
}

#[test]
fn rotated_holes_do_not_create_a_microscopic_ridge() {
    let points = [
        [0., 0.],
        [25., 60.],
        [-11., 75.],
        [-36., 15.],
        [-7., 17.],
        [-2., 29.],
        [-14., 34.],
        [-19., 22.],
        [3., 41.],
        [8., 53.],
        [-4., 58.],
        [-9., 46.],
    ];
    check(&points, &[0, 4, 8, 12], 19);
}

#[test]
fn rounded_birth_and_stop_keep_both_hole_cycles() {
    let points = [
        [100., -100.],
        [166., 43.],
        [127., 61.],
        [61., -82.],
        [111., -42.],
        [117., -29.],
        [104., -23.],
        [98., -36.],
        [123., -16.],
        [129., -3.],
        [116., 3.],
        [110., -10.],
    ];
    check(&points, &[0, 4, 8, 12], 23);
}

#[test]
fn translated_holes_keep_the_shared_ridge_connected() {
    for (height, count) in [(1., 23), (2., 21)] {
        let top = height + 2.;
        let points = [
            [0., 0.],
            [11., 0.],
            [11., top],
            [0., top],
            [4., 1.],
            [5., 1.],
            [5., top - 1.],
            [4., top - 1.],
            [6., 1.],
            [7., 1.],
            [7., top - 1.],
            [6., top - 1.],
        ]
        .map(|[x, y]| [100. + 20. * x - 21. * y, -100. + 21. * x + 20. * y]);
        let sk = check(&points, &[0, 4, 8, 12], count);
        let junction = surfer2::Point2::new(199.5, 25.5);
        let mut incident = HashSet::new();
        for arc in sk.finite_segments() {
            if arc.start.distance_to(junction) < 1e-12 {
                incident.insert(arc.start_node());
            }
            if arc.end.distance_to(junction) < 1e-12 {
                incident.insert(arc.end_node());
            }
        }
        assert_eq!(
            incident.len(),
            1,
            "shared ridge should meet a single junction"
        );
    }
}

#[test]
fn long_arm_does_not_erase_a_short_ridge() {
    let width = f64::from_bits(2_f64.to_bits() + 16);
    let points = [
        [0., 0.],
        [width, 0.],
        [width, 2.],
        [1., 2.],
        [1., 500.],
        [0., 500.],
    ];
    let sk = check(&points, &[0, 6], 9);
    assert!(
        sk.finite_segments()
            .any(|a| a.start.distance_to(a.end).to_bits() == (width - 2.).to_bits()),
        "the nearly square base has a ridge across its excess width"
    );
}
