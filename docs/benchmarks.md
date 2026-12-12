# Benchmarks

`.github/workflows/bench.yml` (push to `main` and `workflow_dispatch`) runs `clahe.c` (gcc -O2)
and `examples/bench.rs` in one container on the same images (`tests/parity/bench.sh`): best of 7,
in ms, Rust with 1 thread and with the default thread count. Runner: GitHub-hosted
`ubuntu-24.04`; the job summary names the CPU.

## Results

Run 48901922939 (2026-12-11), Intel Xeon 6975P-C, 2 vCPUs:

| Image | C ms | Rust 1 thread ms | Rust/C | Rust 2 threads ms |
|---|---:|---:|---:|---:|
| u8 2048×2048, 8×8 regions, 256 bins | 8.95 | 9.77 | 1.09x | 9.40 |
| u8 4096×4096, 16×16 regions, 128 bins | 40.02 | 39.18 | 0.98x | 37.02 |
| u12 2048×2048, 8×8 regions, 4096 bins | 10.53 | 11.38 | 1.08x | 11.17 |
| u12 4096×4096, 16×16 regions, 1024 bins | 52.02 | 39.77 | 0.76x | 38.39 |

The hosted runner has 2 vCPUs, so the second thread gains little here. All four images have
power-of-two cells, where `clahe.c` and this crate both shift instead of dividing.
