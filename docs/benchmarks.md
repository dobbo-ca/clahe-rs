# Benchmarks

`.github/workflows/bench.yml` (push to `main` and `workflow_dispatch`) runs `clahe.c` (gcc -O2)
and `examples/bench.rs` in one container on the same images (`tests/parity/bench.sh`). Three
rounds, C and Rust in turn; each number is the best of 7 runs in each of the 3 rounds, in ms. Rust
runs with 1 thread and with the default thread count. Runners are GitHub-hosted `ubuntu-24.04`
with 2 vCPUs, and the CPU model changes from run to run: compare the ratio, not the times.

## Results (2026-12-11)

Run 48905553116, Intel Xeon Platinum 8573C:

| Image | C ms | Rust 1 thread ms | Rust/C | Rust 2 threads ms |
|---|---:|---:|---:|---:|
| u8 2048×2048, 8×8 regions, 256 bins | 9.62 | 10.53 | 1.09x | 10.46 |
| u8 4096×4096, 16×16 regions, 128 bins | 38.33 | 41.01 | 1.07x | 40.80 |
| u12 2048×2048, 8×8 regions, 4096 bins | 11.04 | 11.62 | 1.05x | 11.18 |
| u12 4096×4096, 16×16 regions, 1024 bins | 42.43 | 42.73 | 1.01x | 41.10 |

Run 48905564496, Intel Xeon 6975P-C:

| Image | C ms | Rust 1 thread ms | Rust/C | Rust 2 threads ms |
|---|---:|---:|---:|---:|
| u8 2048×2048, 8×8 regions, 256 bins | 8.96 | 9.27 | 1.03x | 8.95 |
| u8 4096×4096, 16×16 regions, 128 bins | 35.75 | 36.38 | 1.02x | 35.62 |
| u12 2048×2048, 8×8 regions, 4096 bins | 10.23 | 10.12 | 0.99x | 9.77 |
| u12 4096×4096, 16×16 regions, 1024 bins | 47.37 | 40.25 | 0.85x | 37.13 |

With 2 vCPUs (one core, two hyper-threads) the second thread gains little.

## AVX2 tier (2026-12-19)

Run 50460241124, AMD EPYC 7763 (Zen 3), 4 threads. "Rust 1 thread" is the default tier (AVX2);
the scalar column is the same binary with `CLAHE_SIMD=scalar`, in the same rounds.

| Image | C ms | Rust 1 thread ms | Rust/C | Rust 4 threads ms | Rust scalar 1 thread ms | AVX2/scalar |
|---|---:|---:|---:|---:|---:|---:|
| u8 2048×2048, 8×8 regions, 256 bins | 13.98 | 13.49 | 0.97x | 5.58 | 16.52 | 0.82x |
| u8 4096×4096, 16×16 regions, 128 bins | 55.64 | 52.36 | 0.94x | 21.07 | 64.42 | 0.81x |
| u12 2048×2048, 8×8 regions, 4096 bins | 16.78 | 15.16 | 0.90x | 6.41 | 18.11 | 0.84x |
| u12 4096×4096, 16×16 regions, 1024 bins | 58.80 | 55.99 | 0.95x | 22.35 | 68.56 | 0.82x |

The tier does only the interpolation (phase 2); the histograms (phase 1) stay scalar. Design
and limits: `safety.md`.

## What made it fast

The first version took 1.15x to 1.62x of the C time. In order:

1. A shift instead of a 64-bit division when the cell size is a power of two, as `clahe.c` does
   (all four images): 0.76x to 1.09x.
2. Interpolation cell by cell inside each thread's band, as `clahe.c`, so the four mappings of a
   cell stay in L1 (row by row, one image row touched the mappings of every region).
3. Mappings stored as u16 (a mapped value is at most `max`) and a u16 lookup table over all
   65536 grey values, which needs no clamp and no bounds check.

Tried and dropped: clamping the bin index with `min` to remove the bounds checks on the four
mappings (no gain).
