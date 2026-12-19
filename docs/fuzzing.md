# Fuzzing

`tests/fuzz` is a cargo-fuzz crate with one target, `clahe`: random parameters (regions, bins,
clip limit including NaN and infinities, grey range, size up to 1023 × 1023) and pixels. It
checks that every call returns, that the 1-thread, 3-thread and scalar-tier results are equal
(`clahe::scalar`, hidden from the docs, is the scalar tier), and that the
output stays in `min..=max`. It also runs the 8-bit entry point.

`.github/workflows/fuzz.yml` runs it weekly (Thursday 12:23 UTC) and on `workflow_dispatch`, on
x86_64 and arm64, with `-max_total_time` from the dispatch input (default 600 s),
`-rss_limit_mb=2048 -malloc_limit_mb=512`. The corpus is kept in the Actions cache; crashes are
uploaded as artifacts.

```sh
cargo +nightly fuzz run --fuzz-dir tests/fuzz clahe
```
