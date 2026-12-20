# Run cargo clippy and cargo fmt
lint:
  cargo clippy \
    --all-targets \
    --all-features \
    --locked \
    -- \
    -D warnings \
    -D clippy::dbg_macro

  cargo fmt

# Run the full test suite in release (lake10623 is ~2 min in debug)
test:
  cargo test --release --locked -- --test-threads=2

test-tear *args='--runs 200':
  npx -y @anomaly/tear@0.3.1 test --host 'cargo run --quiet --locked --manifest-path tests/tear/Cargo.toml' {{args}}

# Download and verify the Salzburg scaling inputs (Python 3 and curl)
salzburg:
  python3 benches/download_salzburg.py

# Run the magadan Criterion benchmarks (see README for per-target filters)
bench:
  cargo bench --bench magadan

# Apply fixes reported by `just lint`
lint-fix:
  cargo clippy \
    --all-targets \
    --all-features \
    --locked \
    --fix --allow-dirty

  cargo fmt
