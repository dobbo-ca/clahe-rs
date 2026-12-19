# Safety

`#![deny(unsafe_code, unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]`. The only
module with `unsafe` is `src/simd.rs` (x86_64), the AVX2 tier of the interpolation. Non-test code
also denies `clippy::unwrap_used`, `expect_used`, `panic`, `todo` and `unimplemented`.

## The AVX2 tier

`src/simd.rs` interpolates 8 pixels at a time; the scalar loop does the rest of each cell row.
The kernels are safe `#[target_feature(enable = "avx2")]` functions. `unsafe` is in two places:

| Where | What | Why it is sound |
|---|---|---|
| `row_u8`, `row_u16` | call the AVX2 kernels | `is_x86_feature_detected!("avx2")` returned true (cached once) |
| `mem::load8_*`, `mem::store8_*` | 8-pixel loads and stores | the argument is a `&[u8; 8]` / `&[u16; 8]`, from `as_chunks_mut` |
| `mem::gather_lut` | the grey value to bin table | the pixel is masked to 16 bits; the table is read as 32768 u32 words, so the word index is at most 32767 |
| `mem::gather_quad` | the four mappings of a bin | each index is clamped to `len - 1` and to `i32::MAX` before the gather |

The caller checks the arithmetic in safe code before it uses the tier for a cell: the cell is at
least 8 pixels wide and `num * max < 2^31` (`num` = cell width × cell height), so no 32-bit lane
overflows and the f64 division of a non-power-of-two cell is exact. Larger cells (16-bit images
with large regions) stay scalar.

`CLAHE_SIMD=scalar` (read once) turns the tier off. CI runs the whole test suite both ways.

Tests:

- `simd_tier_matches_scalar` (unit test): 301 geometries, 8-bit and 16-bit, both tiers bit-exact,
  including cell widths around 8 and cells that stay scalar. On x86_64 it asserts that the CPU has
  AVX2.
- The parity job runs the AVX2 tier on x86_64 and the scalar tier on arm64 against `clahe.c`.
- The fuzz target compares the default tier with the scalar tier, under AddressSanitizer.

## Hostile input

- Every size is checked against `Limits` with checked arithmetic before anything is allocated.
- Allocations use `Vec::try_reserve_exact`; a failure is `Error::OutOfMemory`.
- Pixels outside `min..=max` are clamped before the lookup table, so no index can go out of
  bounds (in `clahe.c` they read undefined table entries).
- The clip loop, which `clahe.c` can run forever, stops with `Error::ClipStall` (`c-differences.md`).
- The fuzz target (`fuzzing.md`) runs random parameters and pixels under AddressSanitizer.
