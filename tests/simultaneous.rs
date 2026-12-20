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

// Reduced from the Salzburg polygon database (Eder et al., CC BY 4.0,
// https://doi.org/10.5281/zenodo.3784789).
#[test]
fn square_remnant_closes_at_a_single_stop() {
    let points = [
        [405.363, 366.822],
        [403.393, 369.37],
        [403.393, 370.056],
        [401.573, 370.056],
        [401.573, 368.236],
        [402.704, 368.236],
    ];
    check(&points, &[0, points.len()], 8);
}

#[test]
fn symmetric_spokes_leave_a_connected_wavefront() {
    let points = [
        [204.444_444, 377.357_531],
        [197.962_963, 388.583_787],
        [204.444_444, 399.810_042],
        [191.481_481, 399.810_042],
        [185.0, 411.036_297],
        [178.518_519, 399.810_042],
        [165.555_556, 399.810_042],
        [172.037_037, 388.583_787],
        [165.555_556, 377.357_531],
        [22.962_963, 310.0],
    ];
    check(&points, &[0, points.len()], 15);
}

#[test]
fn spoke_meeting_a_tip_keeps_the_tip_connected() {
    let points = [
        [347.037_037, 265.094_979],
        [217.407_407, 377.357_531],
        [204.444_444, 377.357_531],
        [178.518_519, 399.810_042],
        [165.555_556, 377.357_531],
        [152.592_593, 377.357_531],
        [22.962_963, 310.0],
    ];
    check(&points, &[0, points.len()], 10);
}

#[test]
fn growing_constraint_does_not_flip_at_zero() {
    let points = [
        [66.17284, 205.221_618],
        [61.851_852, 205.221_618],
        [64.012_346, 201.479_533],
        [251.975_309, 310.0],
        [249.814_815, 313.742_085],
        [247.654_321, 310.0],
        [243.333_333, 310.0],
        [241.17284, 313.742_085],
    ];
    check(&points, &[0, points.len()], 13);
}

#[test]
fn opposing_supports_traverse_the_last_ridge() {
    let points = [
        [354.238_683, 165.306_044],
        [74.814_815, 332.45251],
        [74.09465, 333.699_872],
        [74.814_815, 334.947_234],
        [72.654_321, 336.194_596],
        [69.773_663, 341.184_042],
        [63.292_181, 337.441_957],
        [64.012_346, 336.194_596],
        [63.292_181, 334.947_234],
        [11.440_329, 310.0],
    ];
    check(&points, &[0, points.len()], 17);
}

#[test]
fn zero_length_trace_joins_distinct_event_times() {
    let points = [
        [321.111_111, 175.284_937],
        [133.148_148, 366.131_276],
        [130.987_654, 362.389_191],
        [126.666_667, 362.389_191],
        [128.82716, 358.647_106],
        [126.666_667, 354.905_021],
        [130.987_654, 354.905_021],
        [130.987_654, 332.45251],
    ];
    check(&points, &[0, points.len()], 12);
}

#[test]
fn rounded_node_coordinates_do_not_cut_a_trace() {
    let points = [
        [74.09465, 333.699_872],
        [73.374_486, 334.947_234],
        [72.654_321, 336.194_596],
        [73.374_486, 337.441_957],
        [71.934_156, 339.936_681],
        [70.493_827, 339.936_681],
        [69.773_663, 341.184_042],
        [66.893_004, 341.184_042],
        [66.17284, 339.936_681],
        [61.851_852, 339.936_681],
        [63.292_181, 337.441_957],
        [64.012_346, 336.194_596],
        [63.292_181, 334.947_234],
        [11.440_329, 310.0],
    ];
    check(&points, &[0, points.len()], 23);
}

#[test]
fn split_does_not_repeat_on_a_vanished_edge() {
    let points = [
        [308.148_148, 197.737_448],
        [178.518_519, 399.810_042],
        [174.197_531, 399.810_042],
        [172.037_037, 403.552_127],
        [169.876_543, 399.810_042],
        [165.555_556, 399.810_042],
        [167.716_049, 396.067_957],
        [165.555_556, 392.325_872],
        [169.876_543, 392.325_872],
        [172.037_037, 388.583_787],
    ];
    check(&points, &[0, points.len()], 16);
}

#[test]
fn fast_split_child_finishes_on_the_wavefront() {
    let points = [
        [55.37037, 231.416_213],
        [48.888_889, 107.927_406],
        [55.37037, 96.701_151],
        [48.888_889, 85.474_895],
        [74.814_815, 85.474_895],
        [87.777_778, 85.474_895],
        [81.296_296, 96.701_151],
        [87.777_778, 107.927_406],
    ];
    check(&points, &[0, points.len()], 13);
}

#[test]
fn mirrored_flanks_close_before_the_next_spoke() {
    let points = [
        [14.320_988, 122.064_172],
        [10.240_055, 108.343_193],
        [360.0, 310.0],
        [205.884_774, 377.357_531],
        [205.404_664, 377.357_531],
        [205.164_609, 377.773_319],
        [204.924_554, 377.357_531],
        [204.444_444, 377.357_531],
        [204.20439, 377.773_319],
        [203.004_115, 380.683_829],
        [202.524_005, 380.683_829],
        [202.283_951, 381.099_616],
        [199.883_402, 390.246_936],
        [167.956_104, 385.673_276],
        [167.716_049, 381.099_616],
        [167.475_995, 380.683_829],
        [166.995_885, 380.683_829],
        [165.79561, 377.773_319],
        [165.555_556, 377.357_531],
        [160.994_513, 377.773_319],
        [41.927_298, 312.910_511],
        [41.687_243, 312.494_723],
        [41.207_133, 312.494_723],
        [40.967_078, 312.910_511],
        [12.160_494, 311.247_362],
        [10.720_165, 310.415_787],
    ];
    check(&points, &[0, points.len()], 47);
}

#[test]
fn parallel_flanks_survive_a_nearly_simultaneous_tip_collapse() {
    let points = [
        [124.746_228, 107.095_831],
        [124.906_264, 107.095_831],
        [124.986_283, 106.957_236],
        [125.066_301, 107.095_831],
        [125.226_337, 107.095_831],
        [125.146_319, 107.234_427],
        [125.226_337, 107.373_023],
        [125.066_301, 107.373_023],
        [124.986_283, 107.511_619],
        [63.452_218, 340.768_255],
    ];
    check(&points, &[0, points.len()], 16);
}

#[test]
fn narrow_koch_triangle_flips_only_when_flat() {
    let points = [
        [269.259_259, 107.927_406],
        [282.222_222, 107.927_406],
        [288.703_704, 96.701_151],
        [314.62963, 96.701_151],
        [321.111_111, 107.927_406],
        [334.074_074, 107.927_406],
        [340.555_556, 186.511_192],
        [334.074_074, 175.284_937],
        [321.111_111, 175.284_937],
        [314.62963, 186.511_192],
        [22.962_963, 310.0],
    ];
    check(&points, &[0, points.len()], 18);
}

#[test]
fn parallel_fronts_meet_across_two_free_triangles() {
    let points = [
        [128.916, 118.99],
        [128.916, 120.273],
        [127.387, 120.273],
        [127.387, 121.338],
        [123.852, 121.441],
        [123.852, 120.273],
        [123.021, 120.273],
        [123.021, 117.759],
        [127.056, 117.759],
        [127.695, 113.714],
    ];
    check(&points, &[0, points.len()], 17);
}

#[test]
fn parallel_fronts_continue_after_a_flip() {
    let points = [
        [1032.968, 1388.207],
        [1030.814, 1388.207],
        [1030.814, 1384.16],
        [1032.427, 1384.16],
        [1032.72, 1381.205],
        [1035.95, 1378.059],
        [1042.369, 1377.761],
        [1042.369, 1379.803],
        [1044.248, 1379.803],
        [1045.726, 1385.848],
        [1044.074, 1385.848],
        [1044.074, 1387.038],
        [1032.097, 1405.733],
    ];
    check(&points, &[0, points.len()], 23);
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
