use std::f64::consts::TAU;
use surfer2::Point2 as P;

type Ring = Vec<P>;

pub(crate) fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Ring {
    vec![
        P::new(x, y),
        P::new(x + w, y),
        P::new(x + w, y + h),
        P::new(x, y + h),
    ]
}

pub(crate) fn comb(n: u32, width: f64, delta: f64) -> Ring {
    let right = (2. + delta) * f64::from(n - 1) + width;
    let mut ring = vec![P::new(0., 0.), P::new(right, 0.)];
    for i in (0..n).rev() {
        let x = 2. * f64::from(i);
        let w = width + delta * f64::from(i);
        if i + 1 < n {
            ring.extend([P::new(x + 2., 2.), P::new(x + w, 2.)]);
        }
        ring.extend([P::new(x + w, 5.), P::new(x, 5.)]);
    }
    ring
}

pub(crate) fn holes(n: u32, gap: f64) -> (Ring, Vec<Ring>) {
    let row = (0..n)
        .map(|i| rectangle(2. + f64::from(i) * (2. + gap), 2., 2., 3.))
        .collect();
    (
        rectangle(0., 0., 4. + f64::from(n) * (2. + gap) - gap, 7.),
        row,
    )
}

pub(crate) fn regular(n: u32, radius: f64) -> Ring {
    (0..n)
        .map(|i| {
            // Rotate a single quadrant so the axis vertices are exact.
            let quadrant = n / 4;
            let angle = TAU * f64::from(i % quadrant) / f64::from(n);
            let (x, y) = (radius * angle.cos(), radius * angle.sin());
            match i / quadrant {
                0 => P::new(x, y),
                1 => P::new(-y, x),
                2 => P::new(-x, -y),
                _ => P::new(y, -x),
            }
        })
        .collect()
}

pub(crate) fn star(n: u32, phase: i32) -> Ring {
    let mut star = regular(n * 2, 1.);
    for (i, p) in (0..).zip(&mut star) {
        let r = if i % 2 == 0 {
            10.
        } else {
            1. + f64::from((i * 53 + phase) % 29) / 5.
        };
        p.x *= r;
        p.y *= r;
    }
    star
}
