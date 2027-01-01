# clahe-rs

Contrast Limited Adaptive Histogram Equalization (CLAHE) for 8-bit and 16-bit grey images, in
safe Rust with no dependencies. It is a clean-room port of the CLAHE routine that Karel Zuiderveld
published in *Graphics Gems IV* (1994): the image is cut into contextual regions, each region's
histogram is clipped and equalized, and every pixel is interpolated between the mappings of its
four nearest regions. The output is bit-exact with the original `clahe.c` (`docs/parity.md`).

```toml
clahe = { git = "https://github.com/dobbo-ca/clahe-rs", rev = "<sha>" }
```

## Quick start

```rust
use std::sync::atomic::AtomicBool;

let (width, height) = (640, 480);
let mut image: Vec<u8> = vec![0; width * height]; // row-major grey pixels
let params = clahe::Params { regions_x: 8, regions_y: 8, bins: 128, clip_limit: 3.0, min: 0, max: 255 };
let limits = clahe::Limits { max_threads: 2, max_alloc: 64 << 20, ..clahe::Limits::default() };
clahe::clahe_u8(&mut image, width, height, &params, &limits, &AtomicBool::new(false))?;
```

`clahe_u16` takes 16-bit pixels with `max` up to 65535. The width and height must be multiples of
`regions_x` and `regions_y`. A clip limit of 0 gives plain adaptive histogram equalization.

## Resource limits

| Field | Default | Meaning |
|---|---|---|
| `max_alloc` | 256 MiB | Peak working memory of one call, all threads together (region mappings, one histogram per thread and lookup table), charged before allocation. The image is the caller's and is not charged. |
| `max_threads` | `available_parallelism()` | Most OS threads per call, the caller's included. `1` spawns no thread. |
| `max_width`, `max_height` | 1 << 20 | Image size in pixels. |
| `max_pixels` | 1 << 30 | Width × height. |
| `max_regions_x`, `max_regions_y` | 16 | Contextual regions per axis, as in `clahe.c`. |

Size and memory limits return `Error::LimitExceeded`, too many regions `Error::TooManyRegions`.
Set the `cancel` flag to stop a call with `Error::Cancelled`; it is checked about once per region row. Each
call uses one `std::thread::scope` and no shared pool. Thread stacks are not charged.

## Docs

- [docs/limits.md](docs/limits.md): every limit and error
- [docs/threading.md](docs/threading.md): how the work is split
- [docs/safety.md](docs/safety.md): the AVX2 tier and its `unsafe`, hostile input
- [docs/parity.md](docs/parity.md): the `clahe.c` oracle and its results
- [docs/c-differences.md](docs/c-differences.md): where this crate differs from `clahe.c`
- [docs/fuzzing.md](docs/fuzzing.md), [docs/benchmarks.md](docs/benchmarks.md)

## Licence

Apache-2.0 (`LICENSE`). The algorithm comes from Graphics Gems IV; credit and the Gems licence
are in `NOTICE`.
