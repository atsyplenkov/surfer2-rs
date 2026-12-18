# GIS conformance fixtures

The input geometries and frozen C++ OBJ oracles are vendored here. Tests use
this directory by default; set `SURFER2_GIS_DATA` to override it.

- `lake9706-cpp-double.obj`: Surfer2 `c42f9a7`, `NT_USE_DOUBLE=ON`, interior
  component (`--component=1`); 4372 finite non-zero segments, 4344 unique XY
  nodes, total length 342587.19566660019.
- `lake10623-cpp-exact.obj`: Surfer2 `c42f9a7`, exact kernel, interior component
  (`--component=r`, equivalent to `--component=1`); 31330 finite non-zero
  segments, 31130 unique XY nodes, total length 1007737.3828873356.

The exact oracle is used for lake10623 because the historical C++ double build
completed propagation but crashed while constructing the final DCEL and wrote
an empty OBJ. Oracle OBJ output was written with stream precision 17.

## Projected basins (issue #1)

`pl_basins-1.json` and `pl_basins-2.json` are features 1 and 2 of
`pl_basins.gpkg` (EPSG:32637). Each array is one ring of unsigned IEEE-754
binary64 `[x_bits, y_bits]` pairs. Only exact consecutive repeats and
redundant closure were removed. The first feature has 2,900 + 4 + 4
vertices, including one shared exterior vertex per hole. The second has
3,358 vertices in one ring. Run `cargo test --release --locked --test gis basins`.

Source SHA-256: ba2731ab17579290ecf9108c34dc31e8b0e8973eab651e00ddd94a7e3c8e02a6
Feature 1 SHA-256: 486185b932322440f0a773496b67c80bc238e453c83253ae9a20d2e91631bf77
Feature 2 SHA-256: 1923b3261f191ba581bfca71d9a244dcc08dd769143a2bbce2506743cdb4e77a

The 12-vertex test retains source vertices 594–603, 1143 and 3151
(zero-based); three closing connectors are synthetic. Its split and stop
times are from the independent interval solves in issue #10, using original
binary64 coordinates and enclosing the support lengths with integer square
roots. The nine-vertex test is the reduction in issue #1, comment 6873800700.

On `e666d42` the nine-vertex graph had two components and both original
basins failed bounded-face validation. The speed cutoff stopped a finite
intersection moving at about 19.8 million metres per unit time. Removing
only the cutoff recovered the 51 m ridge but missed its stop by 0.82 m.
Replacing all velocities with normal solves also changed weighted and
unbounded cases. The repair uses direct motion for ill-conditioned pairs
and bounded unit-speed sectors, and predicts collapses using differences
relative to the common support. A small spoke need not vanish: its endpoints
can pass one another. Rounding them separately or treating nearly equal
side times as simultaneous can erase the intervening branch.

For the nine-vertex and closing-tip references, solve the three equations
`n_i dot (x - p_i) = t * length(n_i)` with inward edge normals, using
the exact binary64 inputs converted to high-precision decimal. In basin 2
the lines of edges 3300/3302/3303 meet at t=25.45933729972428798,
before 3299/3300/3302 at t=25.45933729972429329. The surviving ridge
therefore belongs to 3300/3303. Connectivity alone missed this distinction.

For a shared event, use the slower incident trajectory to reduce loss from
`origin + time * velocity`. Even then, rounding two trajectories separately
can put an event on the wrong side of an input corner's trace. The validated
face identifies the interior side while that corner is active. If rounding
reverses this orientation, use an adjacent binary64 coordinate only when
it restores the strict sign and does not coincide with another node. This
changes neither incidence nor stored traces. The tests check for proper
crossings between exported arcs as well as against the polygon boundary.

The original features returned 5,813 and 6,713 positive-length arcs,
respectively, in debug and release. Separating the two interior sectors at
each contact gives a tree for feature 1; identifying the shared time-zero
coordinates gives cycle rank two. Feature 2 is a tree. The tests compare
the transformed graphs after checking exact endpoint connectivity in each.

Local full Criterion comparison: `cargo bench --locked --bench magadan`,
pinned to one CPU, with both run orders. Times below are `e666d42` vs
the repair including the DCEL optimizations.

                    Baseline first       Repair first
unit_square (us)     8.68 vs 8.07          9.44 vs 9.72
lake9706 (ms)       18.15 vs 11.48        18.46 vs 13.26
lake10623 (ms)     489.42 vs 101.70      492.54 vs 116.91

The square varied with run order. In 16 additional pairs with alternating
order (100 samples, one second per measurement), the median paired change
was -1.2% (95% bootstrap interval -3.2% to +2.4%). The lake gains came
primarily from avoiding repeated scans for face seeds and predecessors.
Full skeleton dumps matched before and after the optimizations on both
lakes, both basins and the river.

## Additional projected basins

`pl_basins-{4,5,6,8,9,10,11,12,13}.json` use the same GeoPackage, one-based
source row numbers, ring order and binary64 encoding as features 1 and 2.
These nine had disconnected finite skeletons on d35698f. Run
`cargo test --release --locked --test gis basins` to check the original
geometries and the small reductions. Each hole in these inputs touches
the exterior at one vertex. The graph must be connected without relying
on the contacts, and identifying each contact adds one independent cycle.

    Row     Vertices    Contacts
      4         2262           1
      5        13070           1
      6         1348           3
      8         6108           3
      9         2444           0
     10         2008           0
     11         3600           1
     12         1856           0
     13         7216           3

The reductions in tests/gis/basins.rs use zero-based source indices.
For reference times, solve the moving-line equations above with 60-digit
decimal arithmetic. In the feature 6 reduction, the area of the triangle
of moving corners 7, 4 and 9 vanishes at 92.75443451278251. Subtracting
nearly equal terms in the quadratic formula gave 92.75443451268421,
putting a flip before the collapse of edge 6 at 92.75443451276136.
In feature 8 the runaway cutoff removed 35 traces after propagation
went wrong. The tests require all stored segments to survive that filter.

In the feature 9 reduction, the intersection of edges 6 and 9 passes
close to corner 3. Treating their spoke as collapsed left the child on
edges 3 and 6 as a ray. In feature 10, triples (1, 7, 8) and (1, 4, 7)
meet at 139.11294237571294256 and 139.11294237571294895. The first is a
split; collapsing edge 4 first would invert the neighboring triangle.
The times round to one double, but the two nodes have distinct positions.

## Indigirka river (issue #2)

`indi_pol-1.json` contains the single ring of `indi_pol.gpkg`, layer `indi_pol`
(EPSG:32655), as pairs of unsigned IEEE-754 binary64 bit patterns. Only the
exact consecutive repeat and redundant closing point were removed, leaving
25,963 vertices in source order. The tests reconstruct the graph from exact
exported coordinates, as a GIS client does, without a C++ oracle.

Source SHA-256: aec36ed3026c3b53ff447927e08373ee6e4f579c83d71f04accc2015167ba928
Extract SHA-256: 7a03ea26d3709a8d7fde2c44d53dba472245900651b117a26fafc2df3c0f49e0

## Rebuilding the C++ oracle binaries

Set `SURFER2_CPP_SOURCE` to a checkout of cgalab/surfer2 at revision
`c42f9a7f969cd661d060481cd3b8bac2bdfb8dfa`:

```bash
cmake -S "$SURFER2_CPP_SOURCE" -B /tmp/surfer2-build-double \
  -DCMAKE_BUILD_TYPE=Release -DNT_USE_DOUBLE=ON -DDEBUG_OUTPUT=OFF
cmake --build /tmp/surfer2-build-double --target surfer

cmake -S "$SURFER2_CPP_SOURCE" -B /tmp/surfer2-build-exact \
  -DCMAKE_BUILD_TYPE=Release -DNT_USE_DOUBLE=OFF -DDEBUG_OUTPUT=OFF
cmake --build /tmp/surfer2-build-exact --target surfer
```

The historical CGAL 6 build disabled the Qt GUI subdirectory and needed minor
CGAL compatibility patches; those local build patches are not part of this
repository. The C++ executable consumes GraphML, so regenerate equivalent
GraphML from the vendored JSON before replacing an oracle. Preserve 17-digit
OBJ precision.

Optional differential tests discover binaries through `SURFER2_DOUBLE_BIN` and
`SURFER2_EXACT_BIN`.

## Producing C++ offset oracles

No C++ offset oracles are vendored today. Offset gates in `tests/gis.rs` are
named property / API-contract smokes only; broader C++ offset conformance is
**blocked-on-oracle-generation** until artifacts from this procedure land.

Rebuild the double (and optionally exact) binaries as in “Rebuilding the C++
oracle binaries” above — same Surfer2 revision
`c42f9a7f969cd661d060481cd3b8bac2bdfb8dfa`, `NT_USE_DOUBLE=ON` (or OFF for
exact), `DEBUG_OUTPUT=OFF`.

Offsets are drawn into the IPE `offsets` layer. Plain OBJ output is skeleton
faces only and does **not** embed offset polylines, so use `--ipe`:

```bash
# Prefer vendored GraphML under fixtures/graphml/. For bits-only fixtures,
# emit GraphML when regenerating (17-digit coords); do not keep a dormant
# serializer in-tree until that workflow is automated.

/tmp/surfer2-build-double/cc/surfer \
  --component=-1 \
  --sk-offset='0.1+0.2' \
  --ipe \
  fixtures/graphml/convex03.graphml \
  /tmp/convex03-offsets.ipe
```

`--sk-offset` grammar (from the binary help): comma-separated blocks,
`+`-joined times within a block, optional `cnt*time` repeats — e.g.
`0.01 + 3*0.025, 0.15` or `10 * 0.025`.

Vendor the resulting IPE (or a parsed polyline extract) under
`fixtures/oracle/offset/` using names that encode geometry, kernel, and
offset-spec (e.g. `convex03-double-t0.1.ipe`). Preserve full stream
precision (match the 17-digit OBJ practice when controlling formatting).
After vendoring, add an always-on comparison gate in the same change and
narrow the README Status “blocked-on-oracle-generation” note accordingly.
