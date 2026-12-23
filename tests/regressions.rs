//! Public API regression cases for propagation, input constraints and offsets.

use surfer2::{
    interior_straight_skeleton, straight_skeleton, ArcGeometry, InputError, Options, Point2,
    Polygon, Propagator, Pslg,
};

const SQUARE: [[f64; 2]; 4] = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];

#[test]
fn skeleton_stays_inside_the_concave_corner() {
    let xy = [
        [500_000., 6_000_000.],
        [500_004., 6_000_000.],
        [500_004., 6_000_002.],
        [500_005.546_511_627_9, 6_000_002.],
        [499_996.267_441_860_46, 5_999_974.],
    ];
    let polygon = Polygon::from_flat(&xy, &[0]).unwrap();
    let sk = interior_straight_skeleton(&polygon).unwrap();
    assert_eq!(sk.segment_count(), 7);
    for s in sk.finite_segments() {
        // Each arc in this skeleton lies entirely below or right of the corner.
        assert!(
            s.start.y.max(s.end.y) <= xy[1][1] || s.start.x.min(s.end.x) >= xy[1][0],
            "arc crosses the concave corner: {s:?}"
        );
        for [a, b] in [[xy[2], xy[3]], [xy[3], xy[4]], [xy[4], xy[0]]] {
            for p in [s.start, s.end] {
                let cross = (b[0] - a[0]) * (p.y - a[1]) - (b[1] - a[1]) * (p.x - a[0]);
                assert!(cross <= 0., "arc outside clockwise boundary: {s:?}");
            }
        }
    }
}

#[test]
fn offset_stays_closed_at_collinear_vertex() {
    let xy = [
        [500_000., 6_000_000.],
        [499_996., 6_000_003.],
        [499_984., 6_000_012.],
        [500_042., 6_000_056.],
    ];
    let polygon = Polygon::from_flat(&xy, &[0]).unwrap();
    let sk = interior_straight_skeleton(&polygon).unwrap();
    for time in [4.99, 5., 5.01] {
        let contours = sk.offset(time).unwrap();
        assert_eq!(contours.len(), 1);
        assert!(contours[0].closed, "open at {time}: {contours:?}");
        let points = &contours[0].points;
        assert_eq!(points.first(), points.last());
        assert!(
            points.windows(2).all(|pair| pair[0] != pair[1]),
            "duplicate point at {time}: {points:?}"
        );
    }
}

#[test]
fn collinear_vertices_do_not_cycle_at_time_zero() {
    let xy = [
        [40., 107.5],
        [39.25, 103.375],
        [38.5, 99.25],
        [37., 91.],
        [31., 58.],
        [19., 42.],
        [42., 56.],
        [58., 144.],
        [43., 124.],
    ];
    let polygon = Polygon::from_flat(&xy, &[0]).unwrap();
    interior_straight_skeleton(&polygon).unwrap();
}

#[test]
fn malformed_arrays_report_the_offending_count_or_offset() {
    assert_eq!(
        Pslg::from_flat(&SQUARE, &[[0, 1]], Some(&[])).unwrap_err(),
        InputError::WeightCountMismatch {
            expected: 1,
            actual: 0
        }
    );
    for (offsets, expected) in [(vec![1], 0), (vec![0, 5], 1), (vec![0, 3, 2], 2)] {
        assert!(
            matches!(Polygon::from_flat(&SQUARE,&offsets),
            Err(InputError::InvalidRingOffset { index, .. }) if index == expected),
            "offsets {offsets:?}"
        );
    }
}

#[test]
fn crossing_sweep_retains_original_edge_indices() {
    let xy = [
        [10., 10.],
        [10., 11.],
        [1., 2.],
        [1., -2.],
        [0., 0.],
        [2., 0.],
    ];
    assert_eq!(
        Pslg::from_flat(&xy, &[[0, 1], [2, 3], [4, 5]], None).unwrap_err(),
        InputError::CrossingConstraints { e0: 1, e1: 2 }
    );
}

#[test]
fn finish_completes_pending_events() {
    let polygon = Polygon::from_flat(&SQUARE, &[0]).unwrap();
    let expected = interior_straight_skeleton(&polygon).unwrap();
    assert_eq!(expected.segment_count(), 4);
    for steps in 0..=1 {
        let mut prop = Propagator::from_polygon(&polygon).unwrap();
        for _ in 0..steps {
            prop.step().unwrap();
        }
        prop.finish().unwrap();
        prop.finish().unwrap();
        assert_eq!(prop.next_event_time().unwrap(), None);
        assert_eq!(
            prop.into_skeleton().unwrap().stored_segments(),
            expected.stored_segments()
        );
    }
}

#[test]
fn offset_keeps_a_collapsing_arm_only_at_its_event_time() {
    let xy = [
        [0., 0.],
        [0.25, 0.],
        [0.25, 0.5],
        [1., 0.5],
        [1., 1.25],
        [0., 1.25],
    ];
    let polygon = Polygon::from_flat(&xy, &[0]).unwrap();
    let sk = interior_straight_skeleton(&polygon).unwrap();
    let t = 0.125_f64;
    for bits in [t.to_bits() - 1, t.to_bits() + 1] {
        let contours = sk.offset(f64::from_bits(bits)).unwrap();
        assert_eq!(contours.len(), 1);
        assert!(contours[0].closed, "unexpected open arm: {contours:?}");
    }
    let contours = sk.offset(t).unwrap();
    assert_eq!(contours.len(), 2, "{contours:?}");
    let arm = contours
        .iter()
        .find(|line| !line.closed)
        .expect("collapsed arm");
    assert_eq!(arm.points.len(), 2);
    for y in [0.125, 0.625] {
        assert!(arm.points.contains(&Point2::new(0.125, y)), "{arm:?}");
    }
    assert!(
        contours.iter().any(|c| c.closed && c.points.len() == 5),
        "{contours:?}"
    );
}

#[test]
fn offset_does_not_bridge_two_continuing_faces() {
    let xy = [
        [0., 0.],
        [5., 0.],
        [5., 3.],
        [10., 3.],
        [10., 8.],
        [3., 8.],
        [3., 4.],
        [0., 4.],
    ];
    let polygon = Polygon::from_flat(&xy, &[0]).unwrap();
    let sk = interior_straight_skeleton(&polygon).unwrap();
    let contours = sk.offset(1.).unwrap();
    assert_eq!(contours.len(), 2, "{contours:?}");
    assert!(contours.iter().all(|c| c.closed), "{contours:?}");
}

#[test]
fn offset_after_split_has_two_disjoint_rectangles() {
    let xy = [
        [0., 0.],
        [14., 0.],
        [14., 8.],
        [9., 8.],
        [9., 2.],
        [5., 2.],
        [5., 8.],
        [0., 8.],
    ];
    let polygon = Polygon::from_flat(&xy, &[0]).unwrap();
    let sk = interior_straight_skeleton(&polygon).unwrap();
    assert_eq!(sk.offset(0.5).unwrap().len(), 1);
    let at_split = sk.offset(1.).unwrap();
    assert_eq!(at_split.iter().filter(|c| c.closed).count(), 2);
    assert_eq!(at_split.len(), 3, "{at_split:?}");
    let bridge = at_split
        .iter()
        .find(|c| !c.closed)
        .expect("collapsed bridge");
    assert_eq!(bridge.points.len(), 2);
    for x in [4., 10.] {
        assert!(bridge.points.contains(&Point2::new(x, 1.)), "{bridge:?}");
    }
    let arms = sk.offset(2.5).unwrap();
    assert_eq!(arms.len(), 2);
    assert!(
        arms.iter().all(|c| !c.closed && c.points.len() == 2),
        "{arms:?}"
    );
    assert!(sk.offset(2.51).unwrap().is_empty(), "collapsed arms remain");
    let contours = sk.offset(1.5).unwrap();
    assert_eq!(contours.len(), 2);
    for x in [1.5, 10.5] {
        assert!(
            contours.iter().any(|c| c.closed
                && c.points.len() == 5
                && [x, x + 2.].iter().all(|&a| [1.5, 6.5]
                    .iter()
                    .all(|&b| c.points.contains(&Point2::new(a, b))))),
            "missing rectangle at x={x}: {contours:?}"
        );
    }
}

#[test]
fn zero_offset_recovers_boundary_cycles() {
    let mut xy = SQUARE.to_vec();
    for rings in [&[0][..], &[0, 4]] {
        let polygon = Polygon::from_flat(&xy, rings).unwrap();
        let sk = interior_straight_skeleton(&polygon).unwrap();
        let contours = sk.offset(0.).unwrap();
        assert_eq!(contours.len(), rings.len());
        for ring in xy.chunks(4) {
            assert!(
                contours.iter().any(|c| c.closed
                    && c.points.len() == 5
                    && ring
                        .iter()
                        .all(|&p| c.points.contains(&Point2::from_array(p)))),
                "missing ring {ring:?}"
            );
        }
        xy.extend([[3., 3.], [7., 3.], [7., 7.], [3., 7.]]);
    }
}

#[test]
fn exterior_rays_follow_corner_velocities() {
    let graph = Pslg::from_flat(&SQUARE, &[[0, 1], [1, 2], [2, 3], [3, 0]], None).unwrap();
    let sk = straight_skeleton(&graph, &Options::default()).unwrap();
    let mut count = 0;
    for h in sk.halfedges() {
        if let ArcGeometry::Ray(ray) = h.geometry {
            count += 1;
            assert_eq!(
                ray.direction,
                Point2::new((ray.origin.x - 5.).signum(), (ray.origin.y - 5.).signum())
            );
        }
    }
    assert_eq!(count, 8);
    let contours = sk.offset(1.).unwrap();
    assert_eq!(contours.len(), 2);
    assert!(
        contours.iter().all(|c| c.closed),
        "open contours: {contours:?}"
    );
}

#[test]
fn coincident_constraints_cannot_overwrite_weights() {
    let xy = [[0., 0.], [10., 0.], [0., 10.], [0., 0.], [10., 0.]];
    let graph = Pslg::from_flat(
        &xy,
        &[[0, 1], [1, 2], [2, 0], [4, 3]],
        Some(&[1., 1., 1., 2.]),
    )
    .unwrap();
    assert_eq!(
        surfer2::build_basic_triangulation(&graph).unwrap_err(),
        surfer2::TriangulationError::CoincidentConstraints {
            first: 0,
            second: 3
        }
    );
}
