<h1 align="center"><code>surfer2</code></h1>

<p align="center">
    <a href="https://github.com/atsyplenkov/surfer2-rs/actions/workflows/rust-ci.yml">
        <img src="https://img.shields.io/github/actions/workflow/status/atsyplenkov/surfer2-rs/rust-ci.yml?style=flat&labelColor=1C2C2E&color=dea584&logo=GitHub%20Actions&logoColor=white"></a>
    <a href="https://github.com/atsyplenkov/surfer2-rs/actions/workflows/rust-cd.yml">
        <img src="https://img.shields.io/github/actions/workflow/status/atsyplenkov/surfer2-rs/rust-cd.yml?style=flat&labelColor=1C2C2E&color=dea584&logo=GitHub%20Actions&logoColor=white&label=deploy"></a>
    <a href="https://crates.io/crates/surfer2/">
        <img src="https://img.shields.io/crates/v/surfer2?style=flat&labelColor=1C2C2E&color=dea584&logo=Rust&logoColor=white"></a>
    <a href="https://codecov.io/gh/atsyplenkov/surfer2-rs">
        <img src="https://img.shields.io/codecov/c/gh/atsyplenkov/surfer2-rs?style=flat&labelColor=1C2C2E&color=dea584&logo=Codecov&logoColor=white"></a>
    <a href="https://docs.rs/surfer2/">
        <img src="https://img.shields.io/docsrs/surfer2?style=flat&labelColor=1C2C2E&color=dea584&logo=Rust&logoColor=white"></a>
</p>

This is a Rust implementation of **Surfer2**, the straight-skeleton engine ([cgalab/surfer2](https://github.com/cgalab/surfer2)). The crate is a source-derived Rust port of the original C++/CGAL implementation (revision `c42f9a7f969cd661d060481cd3b8bac2bdfb8dfa`). Only headless computational engine using `f64` arithmetic analogous to the C++ `NT_USE_DOUBLE` build is implemented. The GUI, CLI, GraphML/OBJ serializers, Boost adapters, and CGAL itself are intentionally out of scope.

> The straight skeleton of a polygon is the trace of its shrinking "wavefront", where every edge moves inward at a constant speed until the shape collapses — the triangulation-based algorithm of Aichholzer and Aurenhammer. Straight skeletons drive offsetting, centerline extraction, and polygon generalisation in GIS and computational geometry.

Offsetting large lake polygons with Surfer2 previously meant building the C++ toolchain against CGAL and shelling out to its CLI. Porting the headless engine to Rust makes the algorithm available as an ordinary library dependency — fast enough for batch processing of real-world water bodies (huge lake polygons used in the benchmarks) and safe to embed in larger applications.

## Features

* Interior straight skeletons of polygons with holes ([`Polygon`](https://docs.rs/surfer2/latest/surfer2/input/struct.Polygon.html)) and straight skeletons of general planar straight-line graphs (`Pslg`);
* Offset polylines at any non-negative finite wavefront time, using the post-event front at an exact event time;
* Multiplicative edge weights (upstream's `edge-weight` attribute);
* Component selection: a single component (finite triangles only), all components sequentially, or all simultaneously. Use an all-components mode to include exterior rays;
* Pure safe Rust — zero `unsafe` blocks, dependency-light (`slotmap`, `spade`, `robust`, `thiserror`, `rustc-hash`);

## Example usage

```rust
use surfer2::{interior_straight_skeleton, offset, Polygon};

// Unit square as one closed ring: flat coordinates plus ring offsets
let xy = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
let polygon = Polygon::from_flat(&xy, &[0])?;

// Interior straight skeleton of the polygon
let sk = interior_straight_skeleton(&polygon)?;

// Skeleton arcs as finite segments with wavefront times
for seg in sk.finite_segments() {
    println!("{:?} -> {:?}", seg.start, seg.end);
}

// Offset contours at wavefront time t = 0.25
let contours = offset(&sk, 0.25)?;
for c in &contours {
    println!("face {}: {} points, closed = {}", c.face, c.points.len(), c.closed);
}
```

## Status

Work in progress toward source-level behavioral compatibility with the upstream kinetic triangulation / wavefront propagation engine. The two lake fixtures match frozen C++ oracles (counts, topology), and the wider exact-conformance gates live in [`tests/gis.rs`](tests/gis.rs). Frozen-oracle provenance and known parity gaps are documented in [`fixtures/gis/README.txt`](fixtures/gis/README.txt).

## Performance

| Polygon geometry (number of segments) | This crate (Rust) | Upstream Surfer2 (Cpp) | [lizelive/straight-skeleton](https://github.com/lizelive/straight-skeleton) (Rust) |
|---|---|---|---:|
| lake9706 (4372 segs) | **11.4 ms** | ~81 ms (full process: GraphML in, OBJ out) | ~35.6 ms |
| lake10623 (31330 segs) | **118 ms** | crashes while building the DCEL | ~1675 ms |

Criterion measured this crate's skeleton construction from validated polygons on an Intel Core i7-10875H on 2026-12-18. The other implementations' timings are from 2026-08-23 on the same host. The `input/` benchmarks measure `Polygon::from_flat`, and `end_to_end/` includes both input validation and skeleton construction. All Rust benchmarks exclude file I/O. To repeat the Rust measurements on Linux:

```bash
taskset -c 3 cargo bench --locked --bench magadan -- --sample-size 20 --measurement-time 3 --warm-up-time 1
```

## License and Attribution

GPL-3.0-or-later, matching upstream Surfer2. See [`LICENSE`](LICENSE) and [`COPYRIGHT`](COPYRIGHT). Translated modules carry notices pointing at the corresponding Surfer2 sources under `surf/src/`. Numeric and topological semantics follow that codebase; serialization, logging, and pointer identity do not.

## Acknowledgements

`surfer2-rs` builds on the original Surfer2 engine by Günther Eder, Martin Held, and Peter Palfrader and the method description published in Eder et al. ([2021](https://doi.org/10.1016/j.comgeo.2021.101760)).

This project has made heavy use of AI-assisted pair programming (both GPT-5.6-Sol and Grok-4.5/4.6 via Pi as of Aug 2026). It is highly doubtful that we would be able to put this together without AI help.

## See also

* [cgalab/surfer2](https://github.com/cgalab/surfer2) — the original C++/CGAL implementation;
* [CGAL 2D Straight Skeletons](https://doc.cgal.org/latest/Straight_skeleton_2/index.html) — the production CGAL package for straight skeletons and offsets.
