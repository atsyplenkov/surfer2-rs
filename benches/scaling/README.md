# Straight skeleton scaling

## Reproduce

From the checkout root on Linux with Rust, Python 3.9+, `/proc` and util-linux:

```sh
python3 -B -m unittest discover benches/scaling
taskset -c 3 python3 benches/scaling/scaling.py
```

Choose an available CPU in place of 3 if necessary. The first command checks a
small case and the report calculations. The second builds the [worker](worker.rs)
with `cargo bench --locked --bench scaling --no-run`, replaces `target/scaling.csv`
one row at a time and prints the Markdown table. To regenerate the table from
the [published measurements](results.csv) without rerunning the benchmark:

```sh
cd benches/scaling
python3 -B -c 'from pathlib import Path; import scaling; scaling.report(Path("results.csv"))'
```

The published run used benchmark `e63b3c0` (engine `f67b8bf`) on an Intel Core i7-10875H
(8 cores, 16 logical CPUs, 31 GiB RAM), CPU 3, Linux 7.3.10-6-omarchy,
rustc 1.95.0 (`x86_64-unknown-linux-gnu`, LLVM 22.1.2), the locked dependencies
and Cargo's optimized bench profile (thin LTO, one codegen unit).
The six `error` rows come from rerunning those cases at `e19e341` to capture
peak RSS on error exits. All six reproduced the original error.

## Inputs

The [generators](../../tests/support/shapes.rs) also supply the adversarial
tests. Each target `n` uses two shapes (`variant` 0 and 1) per family.
No downloads or stored million-point files are needed.

* **shore**: a synthetic irregular ring with equally spaced angles. The worker
  perturbs each radius from `n` to `n + 32` with a 32-bit linear congruential
  generator seeded by the variant. This keeps local roughness comparable as
  the circumference increases.
* **comb**: `n/4` teeth at spacing 2, all of width 0.75 or 1.25.
* **holes**: a rectangle enclosing a row of `n/4 − 1` rectangular holes of
  size 2 by 3 with gaps of 0.5 or 1.5.
* **star**: `n/2` spikes of radius 10. At odd index `i` the radius is
  `1 + ((53i + variant) mod 29)/5`.

The worker counts vertices and holes from the generated open rings. It counts
right turns on the counterclockwise shell and left turns on counterclockwise
holes as reflex corners, using robust orientation.

## Measurement and checks

Each measurement runs in a fresh process. `input_ns` times `Polygon::from_flat`;
`skeleton_ns` times `interior_straight_skeleton` and the finite segment count
on that polygon. After dropping both results, `total_ns` times a fresh call
to both operations together. All three are wall times, excluding generation,
destruction of the returned objects and checks. The fixed order can favor the
last measurement through allocator and cache reuse.

`rss_kib` is Linux `VmHWM` through the timed work, including process startup,
generation and input buffers. It excludes the later topology check and flip
count so their auxiliary allocations cannot inflate construction memory.
The process baseline dominates small cases.
For timeouts before that reading, the parent samples the high-water mark
immediately before killing the worker. Blank fields mean unavailable.
On a returned error the worker reports its peak through the point of failure.

Both construction passes must agree on segment count. On the second output,
the worker checks the Salzburg invariants: one distinct time-zero start node
per input vertex by count, a connected finite graph, and cycle rank equal to
the hole count. These checks cannot establish exact positions or rule out
crossings. A separate propagation counts `VertexMovesOverSpoke` events as
flips, following the adversarial tests.

`prlimit` caps virtual address space at 6 GiB per worker. The wall budget
includes all passes and checks: 120 seconds for shore and 10 seconds for
each adversarial case. The shorter budget bounds the cost of repeating the
stress sweep. A timeout applies to the whole case; `stage` identifies the
last operation started. The runner records allocation failures as `memory`
and other nonzero exits as `error`, with diagnostics in `detail`.

## Results

Both million-vertex shorelines passed. End-to-end times were 34.92 and
32.95 seconds, with peak RSS around 3.59 GiB each. Normalized end-to-end
time rose from 706 ns at 10,000 vertices to 993 ns at 100,000 and 1,703 ns
at one million. Construction accounted for most of this increase; normalized
validation cost fell slightly. The measured runtime grew faster than a
constant multiple of `n log₂ n` over those sizes, while RSS per vertex fell
from 5,864 to 3,852 bytes. This sample cannot establish an asymptotic bound.

Of 40 cases, 24 passed, 10 timed out and six returned a propagation error.
None reported an allocation failure under the 6 GiB address-space limit.
Only shore completed beyond 49,152 vertices. The different time budgets
limit comparisons across families.

* **Comb and holes:** normalized construction cost rose sharply from 100 to
  1,000 vertices. Both variants of both families timed out in construction
  at 10,000 and returned `kinetic vertex fan did not terminate` at 100,000.
  At one million, both combs timed out in construction and both hole rows
  returned the same error.
* **Star:** at 10,000 vertices validation took roughly half the end-to-end
  time. Both variants timed out during validation at 100,000 and one million.

Each timing column gives the median of nanoseconds divided by `n log₂ n`
using actual vertex counts. The last column gives median peak resident bytes
per vertex. Only `ok` rows contribute. With two successes the median is
their midpoint. These are observations across shapes, with no repeated
trials to estimate timing variance.

| Family | Target | OK | Input | Skeleton | Total | B/vertex |
|---|---:|---:|---:|---:|---:|---:|
| shore | 100 | 2/2 | 36.52 | 1108.27 | 888.65 | 41574.40 |
| comb | 100 | 2/2 | 31.93 | 2077.53 | 1924.55 | 40427.52 |
| holes | 100 | 2/2 | 33.99 | 2784.12 | 2696.16 | 40816.64 |
| star | 100 | 2/2 | 74.32 | 1116.68 | 930.03 | 41881.60 |
| shore | 1,000 | 2/2 | 21.14 | 682.97 | 613.90 | 7692.29 |
| comb | 1,000 | 2/2 | 15.70 | 71794.03 | 74320.63 | 7614.46 |
| holes | 1,000 | 2/2 | 17.37 | 109849.70 | 108073.76 | 7956.48 |
| star | 1,000 | 2/2 | 179.73 | 832.05 | 924.01 | 7911.42 |
| shore | 10,000 | 2/2 | 18.21 | 730.66 | 705.53 | 5863.83 |
| comb | 10,000 | 0/2 | — | — | — | — |
| holes | 10,000 | 0/2 | — | — | — | — |
| star | 10,000 | 2/2 | 1440.12 | 1520.10 | 2926.86 | 5867.52 |
| shore | 100,000 | 2/2 | 16.29 | 1010.63 | 993.21 | 5002.40 |
| comb | 100,000 | 0/2 | — | — | — | — |
| holes | 100,000 | 0/2 | — | — | — | — |
| star | 100,000 | 0/2 | — | — | — | — |
| shore | 1,000,000 | 2/2 | 15.62 | 1682.12 | 1702.57 | 3851.75 |
| comb | 1,000,000 | 0/2 | — | — | — | — |
| holes | 1,000,000 | 0/2 | — | — | — | — |
| star | 1,000,000 | 0/2 | — | — | — | — |
