# Parity with clahe.c

The oracle is the unchanged `clahe.c` of Graphics Gems IV (`tests/parity/c/upstream/`, from
github.com/erich666/GraphicsGems at aed3c42de96bb34c6ed5d517040a86c93ff9e5f1), compiled in CI
only. The crate itself has no C and no build script.

- `tests/parity/c/oracle.c` includes `clahe.c` and is built twice: `-DBYTE_IMAGE` (8-bit) and
  without (16-bit pixels, 12-bit range). Both use `-O2 -ffp-contract=off`, so the f32 mapping
  has no fused multiply-add on any target.
- `oracle -gen` writes the inputs: 7 fixed cases (512 × 512 and 640 × 480 images, one-pixel-wide
  regions, AHE where the fixed limit of 16384 still clips) and 793 random ones (8 and 16 bit,
  1 to 20 regions per axis, region widths 1 to 72 and heights 2 to 72 (height 1 crashes
  `clahe.c` on 64-bit: `c-differences.md`), random grey ranges including `min >= max`,
  12 bin counts, 17 clip limits from -1 to 1e6, five pixel patterns, some sizes that are not a
  multiple of the region count).
- `oracle IN OUT` runs each case in a child process and writes the pixels (`.out`) or an error
  token (`.err`). A child that runs for more than 2 s is `clip-stall`: `clahe.c` loops forever
  there, and this crate returns `Error::ClipStall`.
- `examples/oracle.rs` does the same with this crate. `tests/parity/compare.sh` requires the
  same file names and bytes (`diff -r`), once with 1 thread and once with the default.

The `parity` job runs this on x86_64 and `parity-arm64` on a native arm64 runner (`clahe.c` and
the crate both built for aarch64).

Error tokens: `too-many-regions` (-1, -2), `not-multiple` (-3, -4), `invalid-range` (-5, -6),
`too-few-regions` (-7), `out-of-memory` (-8), `clip-stall` (no return).

## Results

CI run 48901926148 (2026-12-11), on x86_64 (`parity`) and arm64 (`parity-arm64`), each with 1
thread and with the default thread count:

| | Cases | `.out` | `.err` |
|---|---:|---:|---:|
| clahe.c | 800 | 595 | 205 |
| this crate | 800 | 595 | 205 |

All 800 results are byte-identical. Errors: 72 `too-many-regions`, 51 `clip-stall`, 33
`too-few-regions`, 30 `not-multiple`, 19 `invalid-range`.
