# Limits and errors

Every call takes `&Limits` and a cancel flag. There is no unlimited entry point.

| Check (in this order) | Error | `clahe.c` |
|---|---|---|
| `width > max_width`, `height > max_height`, `width * height > max_pixels` (or overflow) | `LimitExceeded` | none |
| `image.len() != width * height` | `BufferSize` | none |
| `regions_x > max_regions_x` or `regions_y > max_regions_y` | `TooManyRegions` | -1, -2 |
| `regions_x == 0` or `regions_y == 0` | `TooFewRegions` | divides by zero |
| width or height not a multiple of the region count | `NotMultiple` | -3, -4 |
| `max` ≥ 256 (u8) or ≥ 65536 (u16), or `min >= max` | `InvalidRange` | -5, -6 (u16: ≥ 4096) |
| `regions_x < 2` or `regions_y < 2` | `TooFewRegions` | -7 |
| `clip_limit == 1.0`, or an empty image | `Ok`, image unchanged | returns 0 |
| `regions_x * regions_y * bins * 2 + regions_y * row + bins * 8 + 131072 > max_alloc`, `row` = 32 bytes on 64-bit targets (one thread's need; a smaller budget for more threads lowers the thread count instead) | `LimitExceeded` | none |
| an allocation fails | `OutOfMemory` | -8 |
| a region's histogram cannot hold its pixels under the clip limit | `ClipStall` | loops forever |
| the cancel flag is set (checked about once per region row) | `Cancelled` | none |

On every error but `Cancelled`, the image is unchanged: phase 1 (the mappings) does not write it.

`max_alloc` is enforced by charging the whole working set before the first allocation: the
mappings (one `u16` per bin per region), the table that holds them (one entry per region row),
one `u64` histogram per thread and the lookup table (one `u16` for each of the 65536 grey values,
so a pixel needs no clamp or bounds check). Thread stacks and the small per-thread bookkeeping
are not charged; nothing else scales with the input. The tests in `tests/clahe.rs` check the
exact boundary, and `tests/max_alloc.rs` measures the peak.
