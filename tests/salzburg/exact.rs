use std::collections::HashMap;
use std::fs;
use std::path::Path;

use surfer2::{interior_straight_skeleton, Point2, Polygon, Skeleton};

use super::support::graph_match::{differential_tol, match_graphs, match_indexed_graphs};
use super::support::oracle::ObjSkeleton;
use super::{inputs, Result};

#[test]
fn rejects_displaced_junction_and_wrong_time_with_unchanged_incidence() -> Result<()> {
    let polygon = Polygon::from_flat(&[[0., 0.], [2., 0.], [2., 2.], [0., 2.]], &[0])?;
    let sk = interior_straight_skeleton(&polygon)?;
    let mut obj = ObjSkeleton::parse(
        "v 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nv 1 1 1\nf 1 2 5\nf 2 3 5\nf 3 4 5\nf 4 1 5",
    )?;
    let tol = differential_tol(polygon.vertices());
    compare_skeleton(&sk, &obj, tol)?;
    obj.vertices[4][0] += 1e-5;
    if compare_skeleton(&sk, &obj, tol).is_ok() {
        return Err("displaced junction accepted".into());
    }
    obj.vertices[4] = [1., 1., 1.01];
    if compare_skeleton(&sk, &obj, tol).is_ok() {
        return Err("wrong event time accepted".into());
    }
    Ok(())
}

#[test]
#[ignore = "local only: compare all Salzburg polygons with frozen C++ output"]
fn cpp_exact() {
    let mut failures = Vec::new();
    let mut timeouts = Vec::new();
    for (fixture, polygon) in inputs() {
        let path = Path::new("benches/data/salzburg/exact")
            .join(&fixture.file)
            .with_extension("obj.xz");
        if polygon.is_ok() && fixture.family == "koch" && !path.exists() {
            timeouts.push(fixture.file);
            continue;
        }
        let result = polygon.and_then(|poly| {
            let mut bytes = Vec::new();
            lzma_rs::xz_decompress(&mut fs::read(path)?.as_slice(), &mut bytes)?;
            compare(&poly, std::str::from_utf8(&bytes)?)
        });
        if let Err(error) = result {
            failures.push(format!("{}: {error}", fixture.file));
        }
    }
    assert!(
        failures.is_empty() && timeouts.is_empty(),
        "{} of 50 matched; {} reference timeouts (240 s): {}\n{} failures:\n{}",
        50 - failures.len() - timeouts.len(),
        timeouts.len(),
        timeouts.join(", "),
        failures.len(),
        failures.join("\n")
    );
}

fn compare(poly: &Polygon, text: &str) -> Result<()> {
    let sk = interior_straight_skeleton(poly)?;
    let obj = ObjSkeleton::parse(text)?;
    let tol = differential_tol(poly.vertices());
    let mut errors = Vec::new();
    if let Err(error) = compare_skeleton(&sk, &obj, tol) {
        errors.push(error.to_string());
    }
    for time in [0.03125, 0.125] {
        if let Err(error) = compare_offset(&sk, text, time, tol) {
            errors.push(error.to_string());
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("; ").into());
    }
    Ok(())
}

fn compare_skeleton(sk: &Skeleton, obj: &ObjSkeleton, tol: f64) -> Result<()> {
    let mut ids = HashMap::new();
    let mut points = Vec::new();
    let mut times = Vec::new();
    let mut index = |id, point, time| {
        *ids.entry(id).or_insert_with(|| {
            points.push(point);
            times.push(time);
            points.len() - 1
        })
    };
    let edges: Vec<_> = sk
        .finite_segments()
        .map(|s| {
            (
                index(s.start_node(), s.start, s.start_time),
                index(s.end_node(), s.end, s.end_time),
            )
        })
        .collect();

    let reference: Vec<_> = obj
        .vertices
        .iter()
        .map(|&[x, y, _]| Point2::new(x, y))
        .collect();
    let mut arcs = Vec::new();
    for face in &obj.faces {
        // Each interior edge occurs in opposite directions on its two faces.
        for (&i, &j) in face.iter().zip(face.iter().cycle().skip(1)) {
            if i < j && (obj.vertices[i][2] > 0. || obj.vertices[j][2] > 0.) {
                arcs.push((i, j));
            }
        }
    }
    let expected_length: f64 = arcs
        .iter()
        .map(|&(i, j)| reference[i].distance_to(reference[j]))
        .sum();
    let actual = sk.total_finite_length();
    let report = match_indexed_graphs(&points, &edges, &reference, &arcs, tol);
    if !report.ok {
        return Err(format!(
            "{}; total length {actual} vs {expected_length}",
            report.detail
        )
        .into());
    }
    for (i, &j) in report.mapping.iter().enumerate() {
        let expected = obj.vertices[j][2];
        if !times[i].is_finite() || (times[i] - expected).abs() > tol {
            return Err(format!("OBJ vertex {}: time {} vs {expected}", j + 1, times[i]).into());
        }
    }
    if (actual - expected_length).abs() > tol.max(expected_length * 1e-10) {
        return Err(format!("total length {actual} vs {expected_length}").into());
    }
    Ok(())
}

fn compare_offset(sk: &Skeleton, text: &str, time: f64, tol: f64) -> Result<()> {
    let prefix = format!("# offset {time} ");
    let mut expected = Vec::new();
    for line in text.lines().filter_map(|s| s.strip_prefix(&prefix)) {
        let xy = line
            .split_whitespace()
            .map(str::parse::<f64>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let &[x, y, u, v] = xy.as_slice() else {
            return Err("invalid offset record".into());
        };
        expected.push((Point2::new(x, y), Point2::new(u, v)));
    }
    if expected.is_empty() {
        return Err(format!("missing offset at {time}").into());
    }
    let mut actual = Vec::new();
    for line in sk.offset(time)? {
        if !line.closed {
            let ridge = sk.finite_segments().any(|s| {
                s.start_time.to_bits() == time.to_bits()
                    && s.end_time.to_bits() == time.to_bits()
                    && (line.points == [s.start, s.end] || line.points == [s.end, s.start])
            });
            if !ridge {
                return Err(format!("unexpected open offset at {time}").into());
            }
        }
        actual.extend(line.points.windows(2).map(|p| (p[0], p[1])));
    }
    let report = match_graphs(&actual, &expected, tol);
    if !report.ok {
        return Err(format!("offset {time}: {}", report.detail).into());
    }
    Ok(())
}
