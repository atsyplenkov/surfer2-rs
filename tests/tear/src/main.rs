mod hole;

use serde::{Deserialize, Serialize};
use surfer2::{interior_straight_skeleton, Polygon};
use tear_host::{
    expect_eq, serve_tests, Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World,
};

struct Split;

#[derive(Serialize, Deserialize)]
enum Action {
    Rotate,
    Reverse,
    Slice,
    Shear,
    Subdivide,
    RotatedSlice,
}

impl Host for Split {
    type App = Vec<[f64; 2]>;
    type Action = Action;
    type Reply = ();
    type Snap = ();

    fn open(&self, _: &HostCtx) -> Result<Self::App, Failure> {
        Ok(vec![
            [0., 0.],
            [14., 0.],
            [14., 8.],
            [9., 8.],
            [9., 2.],
            [5., 2.],
            [5., 8.],
            [0., 8.],
        ])
    }

    fn act(&self, xy: &mut Self::App, action: Action, _: &HostCtx) -> Result<(), Failure> {
        match action {
            Action::Rotate => xy.rotate_left(1),
            Action::Reverse => xy.reverse(),
            Action::Subdivide => {
                let [x, y] = xy[0];
                let [u, v] = xy[1];
                xy.insert(1, [(x + u) / 2., (y + v) / 2.]);
            }
            Action::Shear => {
                for [x, y] in xy {
                    *x += *y;
                }
            }
            Action::Slice | Action::RotatedSlice => {
                let rotated;
                let (ring, scale) = if matches!(action, Action::RotatedSlice) {
                    rotated = xy
                        .iter()
                        .map(|[x, y]| [500_000. + 3. * x - 4. * y, 6_000_000. + 4. * x + 3. * y])
                        .collect::<Vec<_>>();
                    (rotated.as_slice(), 5.)
                } else {
                    (xy.as_slice(), 1.)
                };
                let polygon = Polygon::from_flat(ring, &[0])
                    .map_err(|e| Failure::assert("valid-ring", e.to_string()))?;
                let contours = interior_straight_skeleton(&polygon)
                    .and_then(|sk| sk.offset(scale))
                    .map_err(|e| Failure::assert("split-offset", e.to_string()))?;
                expect_eq!("split-count", contours.len(), 2);
                if contours.iter().any(|c| !c.closed) {
                    return Err(Failure::assert("closed-arms", format!("{contours:?}")));
                }
                // At t=1 each arm spans y=1..7. Its sloping sides move one unit
                // along their normals, reducing horizontal width by twice sec(theta).
                let xmax = xy.iter().map(|p| p[0]).fold(0., f64::max);
                let slope = (xmax - 14.) / 8.;
                let expected = scale * scale * 6. * (5. - 2. * slope.hypot(1.));
                for c in contours {
                    let p = c.points[0];
                    let area = c
                        .points
                        .windows(2)
                        .map(|w| (w[0].x - p.x) * (w[1].y - p.y) - (w[1].x - p.x) * (w[0].y - p.y))
                        .sum::<f64>()
                        .abs()
                        / 2.;
                    if !area.is_finite() || (area - expected).abs() > 1e-5 {
                        return Err(Failure::assert(
                            "arm-area",
                            format!("{area} vs {expected}: {c:?}"),
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Test for Split {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "split".into(),
            description: None,
            max_steps: Some(10),
            bug: None,
            services: None,
            hosts: vec!["ring".into()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("ring", Split)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<Action>> {
        let mut choices = vec![
            Choice::exact(Action::Rotate),
            Choice::exact(Action::Reverse),
            Choice::exact(Action::Slice),
            Choice::exact(Action::Subdivide),
            Choice::exact(Action::RotatedSlice),
        ];
        // Two shears leave the arms 5/sqrt(5) wide, still wider than 2.
        if w.app::<<Self as Host>::App>("ring")
            .iter()
            .all(|p| p[0] <= 22.)
        {
            choices.push(Choice::exact(Action::Shear));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, ()>, action: Action) -> Result<(), Failure> {
        w.send("ring", action);
        Ok(())
    }
}

fn main() {
    serve_tests(vec![Box::new(Split), Box::new(hole::Hole)]).expect("serve Tear models");
}
