# Benchmarks

`.github/workflows/bench.yml` (push to `main` and `workflow_dispatch`) runs `clahe.c` (gcc -O2)
and `examples/bench.rs` in one container on the same images (`tests/parity/bench.sh`): best of 7,
in ms, Rust with 1 thread and with the default thread count. Runner: GitHub-hosted
`ubuntu-24.04`; the job summary names the CPU.

## Results

Filled in from the bench run on `main`.
