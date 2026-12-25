# Scaling pilot on the Rust port

The [original authors' experiments](scaling.md) suggest roughly `n log n`
time and linear memory on many inputs. Their primary implementation used
exact arithmetic; this port uses `f64`. Compare trends by input family.

The [Magadan benchmarks](magadan.rs) give two real-world reference points, but
[both vertex and hole counts change](../README.md#magadan-lake-polygons).
I tested the interior skeleton of unweighted, hole-free polygons at six sizes
on commit `9ee0066` (release, rustc 1.95.0, Intel i7-10875H, Linux).

| Vertices | Ellipse ms | Rough ms | Ellipse peak MiB | Rough peak MiB |
|---:|---:|---:|---:|---:|
| 256 | 1.58 | 1.72 | 4.4 | 4.4 |
| 512 | 3.84 | 3.56 | 5.3 | 5.5 |
| 1,024 | 10.11 | 7.46 | 7.2 | 7.4 |
| 2,048 | 30.32 | 15.59 | 11.0 | 11.3 |
| 4,096 | 101.78 | 33.44 | 18.7 | 19.1 |
| 8,192 | 380.65 | 76.65 | 33.9 | 35.1 |

Each cell is the median of one run per successful seed (1–5), with each
case in a fresh process and case order shuffled. Timing covered
`interior_straight_skeleton(&polygon)?.segment_count()` on a validated polygon.
Peak memory is the approximate Linux [VmHWM](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html)
immediately afterwards. It includes startup, input generation, validation,
working storage and output. **59/60 succeeded**. Rough, 8,192, seed 2 failed
repeatedly with `IncompleteFaceCycle` (face 2997, 23 halfedges, no root).
The last rough row therefore covers four successes. These are exploratory
measurements; there were no repeated timing trials per seed.

A separate check at **16,384 vertices** used the same five seeds in order.
All five ellipses succeeded (median 1,504 ms, 64.4 MiB). All five rough
polygons passed input validation and failed with `IncompleteFaceCycle`
during skeleton construction. There is no successful timing estimate for
that group. Keep it as a correctness test even if timing stops earlier.

To reproduce the inputs, initialize a wrapping unsigned 64-bit state to the
seed. Each draw updates `state = 6364136223846793005 * state + 1` modulo
2^64 and returns `(state >> 11) / 2^53` in floating point. For each
`i = 0, …, n−1`, draw `u`, set `a = 2π(i + 0.4u)/n`, and use
`(100r cos(a), 70r sin(a))`. Set `r = 1` for the ellipse; for rough inputs
draw another value `v` and use `r = 0.8 + 0.2v`. Pass the open coordinate
array to `Polygon::from_flat` with offsets `[0]`. Roughness amplitude stays
fixed while angular spacing shrinks, producing increasingly narrow features.

### Why the rough cases failed

For the 16,384-vertex rough polygon with seed 1, validation and propagation
completed. Face 930 had nine halfedges but no closed boundary. At two
triangle collapses the endpoints had identical times within each event but
were separated by 8.71e-14 and 6.07e-13 coordinate units, respectively.
The [triangle meeting check](../src/propagator.rs#L375) accepted the three
supporting lines but rejected the independently evaluated vertex positions.
The fallback `same_stop` tolerance was 1e-15. The resulting unlinked stops
remained separate [during endpoint assembly](../src/dcel/endpoints.rs#L196).

To reproduce the same symptom on 11 vertices, generate the full seed 1
ring above, then retain only zero-based indices
`[8209, 14533, 14534, 14535, 14540, 14541, 14542, 14551, 14552, 14553, 16383]`
in that order. The reduced polygon fails on face 8.

In an isolated diagnostic build, raising only the trajectory check multiplier
from 16 to 4096 let all six failing inputs pass bounded-face validation.
Raising only the supporting-line multiplier left all six failing. This
isolates the rejection but does not establish a safe replacement tolerance.
Distinct events can [share a rounded time and bound a real short ridge](../tests/gis/basins.rs#L307).

### Where the time went

Separate median timings in ms, using the same seeds. The static mesh column
is a separate call to [`build_basic_triangulation`](../src/triangulation/basic.rs),
which is also part of [initialization](../src/propagator.rs). Do not add it
to initialization. Mesh timings include all five seeds.

| Family | n | Validate | Initialize | Static mesh alone | Propagate | Assemble, count and drop | Events |
|---|---:|---:|---:|---:|---:|---:|---:|
| Ellipse | 4,096 | 0.64 | 86.54 | 83.13 | 4.59 | 12.43 | 4,094 |
| Ellipse | 8,192 | 1.34 | 343.39 | 333.82 | 9.52 | 28.76 | 8,190 |
| Rough | 4,096 | 5.20 | 11.65 | 8.18 | 7.96 | 14.16 | 5,749 |
| Rough | 8,192 | 20.05 | 25.55 | 18.67 | 16.67 | 34.26 | 11,397 |

The ellipse slowdown is already visible in static triangulation and region
labeling. Rough inputs show a different issue: validation time nearly
quadrupled in the last doubling. Both deserve separate measurements.
The [event counter](../src/stats.rs) covers propagation only.

Even the starting vertex mattered. For seed 1 at 4,096 vertices, cyclically
shifting the same ring by multiples of 512 gave static mesh times of
69–97 ms on the ellipse and 7.96–8.16 ms on the rough polygon (three trials
per shift, range of medians). Preserve ring order for reproducibility and
test cyclic shifts as a separate sensitivity check.

## Recommended experiment

1. Double total vertices across all rings from 256 to 32,768, excluding
   duplicated closing points. Use 10 independent seeds per randomized family
   and size initially. Keep coordinate scale, weights and component mode fixed.
   Record actual vertex count, reflex count (interior angle above 180° in
   the polygon domain), holes, seed and output segment count.
2. Keep the two pilot families. Add irregular polygons from the
   [Salzburg database](https://sbgdb.cs.sbg.ac.at/classes/), including
   [perturbed polygons with holes](https://sbgdb.cs.sbg.ac.at/generators/fpg-triangulation-perturbation/).
   Test holes separately at fixed total n, e.g. 0, 4 and 16 disjoint
   eight-vertex holes, subtracting 8 vertices per hole from the shell.
   Track the resulting change in reflex count. Keep symmetric regular polygons
   and combs in a separate stress suite. Check both lake fixtures for relevance.
3. Generate and validate inputs outside skeleton timing. Reuse the three
   Magadan timing boundaries. For diagnostics, time `Propagator::from_polygon`,
   `finish` and `into_skeleton` separately; read `stats().events_processed`
   after `finish`. Repeat timings in three randomized blocks on a fixed CPU.
   Save failures and timeouts with their inputs; publish success rates by size.
4. Measure heap separately from timing. Start [dhat](https://docs.rs/dhat/latest/dhat/#heap-usage-testing)
   after validation, record `max_bytes` for peak live heap and `curr_bytes`
   while retaining the returned skeleton. Peak includes output; subtracting
   final output size does not recover the workspace peak. Keep process RSS
   as a separate deployment metric.
5. Summarize repeats per input, then report medians and interquartile ranges
   across seeds. Plot time and memory separately by family. Inspect
   `T/n`, `T/(n log₂ n)`, `T/n²`, peak bytes per vertex and events per vertex.
   Compare predictions on held-out larger sizes. [Doubling ratios](https://algs4.cs.princeton.edu/14analysis/)
   help identify trends but [cannot reliably resolve logarithmic factors](https://algs4.cs.princeton.edu/lectures/keynote/14AnalysisOfAlgorithms-2x2.pdf).
   Report empirical scaling over the tested range; worst-case bounds require analysis.
