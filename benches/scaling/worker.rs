//! One isolated scaling measurement. Run via scaling.py.

#[path = "../../tests/support/shapes.rs"]
mod shapes;

use rustc_hash::{FxHashMap, FxHashSet};
use std::io::{self, Write};
use std::time::Instant;
use surfer2::geometry::orient2d;
use surfer2::{interior_straight_skeleton, CollapseType, Polygon, Propagator, Skeleton};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn shore(n: u32, seed: i32) -> Vec<surfer2::Point2> {
    let mut ring = shapes::regular(n, 1.);
    let mut state = seed.unsigned_abs();
    for p in &mut ring {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let radius = f64::from(n) + 32. * f64::from(state) / f64::from(u32::MAX);
        p.x *= radius;
        p.y *= radius;
    }
    ring
}

fn generate(family: &str, n: u32, variant: i32) -> Result<(Vec<[f64; 2]>, Vec<usize>)> {
    let (shell, holes) = match family {
        "comb" => (
            shapes::comb(n / 4, 0.75 + 0.5 * f64::from(variant), 0.),
            vec![],
        ),
        "holes" => shapes::holes(n / 4 - 1, 0.5 + f64::from(variant)),
        "star" => (shapes::star(n / 2, variant), vec![]),
        "shore" => (shore(n, variant), vec![]),
        _ => return Err("unknown family".into()),
    };
    let mut xy = Vec::new();
    let mut offsets = vec![0];
    let mut reflex = 0;
    // All generated rings are counterclockwise; hole interiors are excluded.
    for (index, ring) in std::iter::once(shell).chain(holes).enumerate() {
        let m = ring.len();
        for (i, &p) in ring.iter().enumerate() {
            let turn = orient2d(ring[(i + m - 1) % m], p, ring[(i + 1) % m]);
            reflex += usize::from(if index == 0 { turn < 0. } else { turn > 0. });
            xy.push([p.x, p.y]);
        }
        offsets.push(xy.len());
    }
    writeln!(
        io::stdout(),
        "vertices={} reflex={reflex} holes={}",
        xy.len(),
        offsets.len() - 2
    )?;
    Ok((xy, offsets))
}

fn check(sk: &Skeleton, polygon: &Polygon, segments: usize) -> Result<usize> {
    let mut graph = FxHashMap::<_, Vec<_>>::default();
    let mut corners = FxHashSet::default();
    for arc in sk.finite_segments() {
        let (a, b) = (arc.start_node(), arc.end_node());
        graph.entry(a).or_default().push(b);
        graph.entry(b).or_default().push(a);
        if arc.start_time == 0. {
            corners.insert(a);
        }
    }
    if corners.len() != polygon.vertices().len() {
        return Err("missing corners".into());
    }
    let nodes = graph.len();
    let mut stack = vec![*corners.iter().next().ok_or("empty skeleton")?];
    while let Some(node) = stack.pop() {
        if let Some(neighbors) = graph.remove(&node) {
            stack.extend(neighbors);
        }
    }
    if !graph.is_empty() || segments + 1 != nodes + polygon.hole_count() {
        return Err("connectivity or cycle rank mismatch".into());
    }
    Ok(nodes)
}

fn record_peak() -> Result<()> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let rss = status
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))
        .and_then(|s| s.split_whitespace().next())
        .ok_or("missing peak RSS")?;
    writeln!(io::stdout(), "rss_kib={rss}")?;
    Ok(())
}

fn main() -> Result<()> {
    let result = measure();
    if result.is_err() {
        record_peak()?;
    }
    result
}

fn measure() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(family) = args.next().filter(|s| s != "--bench") else {
        return Ok(());
    };
    let n = args.next().ok_or("missing size")?.parse()?;
    let variant = args.next().ok_or("missing variant")?.parse()?;
    let (xy, offsets) = generate(&family, n, variant)?;
    let mut out = io::stdout();
    writeln!(out, "stage=input")?;
    let start = Instant::now();
    let polygon = Polygon::from_flat(&xy, &offsets)?;
    writeln!(
        out,
        "input_ns={} stage=skeleton",
        start.elapsed().as_nanos()
    )?;
    let start = Instant::now();
    let sk = interior_straight_skeleton(&polygon)?;
    let segments = sk.segment_count();
    writeln!(
        out,
        "skeleton_ns={} segments={segments}",
        start.elapsed().as_nanos()
    )?;
    drop(sk);
    drop(polygon);

    writeln!(out, "stage=total")?;
    let start = Instant::now();
    let polygon = Polygon::from_flat(&xy, &offsets)?;
    let sk = interior_straight_skeleton(&polygon)?;
    let count = sk.segment_count();
    writeln!(out, "total_ns={} stage=check", start.elapsed().as_nanos())?;
    record_peak()?;
    if count != segments {
        return Err("segment counts disagree".into());
    }
    let nodes = check(&sk, &polygon, segments)?;
    drop(sk);
    writeln!(out, "nodes={nodes} stage=flips")?;
    let mut prop = Propagator::from_polygon(&polygon)?;
    let mut flips = 0_u64;
    while let Some((_, kind)) = prop.next_event()? {
        prop.step()?;
        flips += u64::from(kind == CollapseType::VertexMovesOverSpoke);
    }
    writeln!(out, "flips={flips} stage=done")?;
    Ok(())
}
