# Tear models

Run `just test-tear` from the repository root with Cargo and `npx` installed.
The `split` model edits a U-shaped ring and checks the two arms at the split.
The `hole` model moves a rectangular hole and checks which side gaps survive.
Both use the polygon coordinates directly and keep no separate model state.

The longer search that found both failures:

```sh
just test-tear --test split --runs 300 --max-steps 40 --seeds 3..4 --keep-going
```

## Regression replays

Both commands should pass. The descriptions record the original failures.

`closed-arms`: after changing the ring order and inserting three collinear
vertices, the first contour starts and ends at `(499999, 6000007)` at time
5 but reported `closed: false`.

```sh
just test-tear --test split --replay tpbt1_VFBCVAEBUpUGVFfHezAGAAAGAAAAAAABBgAAAAAAAwYAAAAAAAMGAAAAAAADBgAAAAAABAYAAAAAcQnsEA --twice
```

`split-offset`: after subdividing and shearing the ring, propagation reported
a non-advancing event loop at time `-0` on component 0.

```sh
just test-tear --test split --replay tpbt1_VFBCVAEBkvAXo2tg4QgLAAAGAAAAAAAABgAAAAAAAAYAAAAAAAMGAAAAAAADBgAAAAAAAAYAAAAAAAMGAAAAAAADBgAAAAAABQYAAAAAAAUGAAAAAAAEBQAAAADBVR-w --twice
```
