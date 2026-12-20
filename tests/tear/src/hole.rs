use serde::{Deserialize, Serialize};
use surfer2::{interior_straight_skeleton, Polygon};
use tear_host::{expect_eq, Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};

pub(super) struct Hole;

#[derive(Serialize, Deserialize)]
pub(super) enum Action {
    Left,
    Right,
    Slice { a: f64, b: f64, scale: f64 },
}

impl Host for Hole {
    type App = [[f64; 2]; 8];
    type Action = Action;
    type Reply = ();
    type Snap = ();

    fn open(&self, _: &HostCtx) -> Result<Self::App, Failure> {
        Ok([
            [0., 0.],
            [10., 0.],
            [10., 10.],
            [0., 10.],
            [4., 3.],
            [4., 7.],
            [6., 7.],
            [6., 3.],
        ])
    }

    fn act(&self, xy: &mut Self::App, action: Action, _: &HostCtx) -> Result<(), Failure> {
        match action {
            Action::Left | Action::Right => {
                let dx = if matches!(action, Action::Left) {
                    -1.
                } else {
                    1.
                };
                for p in &mut xy[4..] {
                    p[0] += dx;
                }
            }
            Action::Slice { a, b, scale } => {
                // Pythagorean triples keep both coordinates and twice the event time integral.
                let ring = xy.map(|[x, y]| [a * x - b * y, b * x + a * y]);
                let time = 1.5 * scale;
                let polygon = Polygon::from_flat(&ring, &[0, 4])
                    .map_err(|e| Failure::assert("valid-hole", e.to_string()))?;
                let contours = interior_straight_skeleton(&polygon)
                    .and_then(|sk| sk.offset(time))
                    .map_err(|e| Failure::assert("hole-offset", e.to_string()))?;
                // Both horizontal gaps just closed. Only side gaps wider than 3 survive.
                let expected = usize::from(xy[4][0] > 3.) + usize::from(xy[6][0] < 7.);
                expect_eq!("surviving-sides", contours.len(), expected);
                if contours.iter().any(|c| !c.closed) {
                    return Err(Failure::assert("closed-sides", format!("{contours:?}")));
                }
            }
        }
        Ok(())
    }
}

impl Test for Hole {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "hole".into(),
            description: None,
            max_steps: Some(10),
            bug: None,
            services: None,
            hosts: vec!["polygon".into()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("polygon", Hole)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<Action>> {
        let xy = w.app::<<Self as Host>::App>("polygon");
        let mut choices: Vec<_> = [(1., 0., 1.), (3., 4., 5.), (5., 12., 13.), (8., 15., 17.)]
            .into_iter()
            .map(|(a, b, scale)| Choice::exact(Action::Slice { a, b, scale }))
            .collect();
        if xy[4][0] > 1. {
            choices.push(Choice::exact(Action::Left));
        }
        if xy[6][0] < 9. {
            choices.push(Choice::exact(Action::Right));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, ()>, action: Action) -> Result<(), Failure> {
        w.send("polygon", action);
        Ok(())
    }
}
