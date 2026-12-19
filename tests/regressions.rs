//! Public API regression cases for propagation, input constraints and offsets.

use surfer2::{interior_straight_skeleton, Polygon, Propagator};

const SQUARE: [[f64; 2]; 4] = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];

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
