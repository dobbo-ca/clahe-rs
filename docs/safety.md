# Safety

`#![forbid(unsafe_code)]`: the crate has no `unsafe` and no SIMD kernel. Non-test code denies
`clippy::unwrap_used`, `expect_used`, `panic`, `todo` and `unimplemented`.

Hostile input:

- Every size is checked against `Limits` with checked arithmetic before anything is allocated.
- Allocations use `Vec::try_reserve_exact`; a failure is `Error::OutOfMemory`.
- Pixels outside `min..=max` are clamped before the lookup table, so no index can go out of
  bounds (in `clahe.c` they read undefined table entries).
- The clip loop, which `clahe.c` can run forever, stops with `Error::ClipStall` (`c-differences.md`).
- The fuzz target (`fuzzing.md`) runs random parameters and pixels under AddressSanitizer.
