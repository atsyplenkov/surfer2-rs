# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- `offset()` now includes each ridge collapsing at the requested time as a separate open two-point polyline. Use `closed` to select polygon rings.
- `interior_straight_skeleton()` now preserves the final ridge around a hole when opposing wavefronts collapse simultaneously. A square with a centered square hole now returns all 12 finite segments ([#12](https://github.com/atsyplenkov/surfer2-rs/issues/12)).
- Fixed repeated flips, disconnected junctions and incomplete faces in rotated polygons with right angles.
- Fixed a spurious split that could leave a hole cycle open when a corner reached an endpoint created at the same instant.

## [0.2.0] - 2026-12-20

### Breaking changes

- `Polygon::as_pslg()` now returns `&Pslg` instead of `Result<Pslg, InputError>`. Remove `?` and pass the result directly to `straight_skeleton`. Clone the graph only if it must outlive the polygon.
- `Propagator` fields are private. Use `current_time()`, `stats()`, `next_event()` and `has_unbounded_hull()` to inspect propagation. Per-event invariant checks follow the build's debug assertions.
- The `event` and `triangulation` modules are private. Import `CollapseType`, `BasicTriangulation` and `build_basic_triangulation` from `surfer2` directly.
- `InputError` and `TriangulationError` are non-exhaustive. Add a fallback arm to exhaustive matches. Malformed weight counts, invalid ring offsets and coincident constraints now have distinct errors.

### Fixed

- `Propagator::finish()` processes all remaining events. Failed priority updates retain pending work.
- Offset contours preserve disconnected pieces of a face, recover polygon boundaries at time zero and use the post-event front at exact event times.
- Offset contours stay closed when two crossings round to the same point just before an edge collapses.
- Exterior rays use the traced vertex's velocity on both halfedges.
- Triangulation rejects edges that would overwrite one another after coincident vertices merge.
- Initial triangulation skips flips that would create a flat triangle, preventing propagation from cycling at time zero on polygons with collinear vertices.
- Fixed a spurious time-zero edge collapse that sent a skeleton arc outside a concave corner when endpoint velocities differed only by roundoff ([#11](https://github.com/atsyplenkov/surfer2-rs/issues/11)).

### Performance

- Polygon propagation borrows its validated graph. Crossing validation now filters candidate edge pairs by overlapping bounds before testing orientation.

## [0.1.1] - 2026-12-18

### Fixed

- Fixed overflow and incomplete face cycles on large projected polygons, including holes that touch the exterior at a vertex ([#1](https://github.com/atsyplenkov/surfer2-rs/issues/1)).
- `finite_segments()` now uses shared node coordinates for incident arcs, preventing gaps in exported river skeletons ([#2](https://github.com/atsyplenkov/surfer2-rs/issues/2)).
- Preserved short ridges when fast-moving corners pass close to one another or distinct events round to the same time.

### Performance

- Reduced repeated searches when constructing skeleton faces on large polygons.

## [0.1.0] - 2026-08-25

### Added

- Headless straight-skeleton engine ported from [cgalab/surfer2](https://github.com/cgalab/surfer2) (revision `c42f9a7f969cd661d060481cd3b8bac2bdfb8dfa`): kinetic triangulation and wavefront propagation. 
- `interior_straight_skeleton(polygon)` and `straight_skeleton(pslg, options)` entry points, plus `offset(skeleton, time)` for offset contours at any
  wavefront time.
- Polygons with holes (`Polygon`) and general planar straight-line graphs   (`Pslg`) as input, with multiplicative edge weights and per-component propagation modes.
- Frozen C++ oracle conformance gates (`tests/gis.rs`) covering the Magadan lake fixtures and the upstream corpus.
- Criterion benchmarks (`benches/magadan.rs`).
