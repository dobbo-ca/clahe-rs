# Differences from clahe.c

The output is bit-exact with `clahe.c` for every input on which `clahe.c` is defined. Where
`clahe.c` is undefined or stops working, this crate does the following:

| Input | `clahe.c` | This crate |
|---|---|---|
| clip limit too low for the region (for example 0 < clip < 1) | `ClipHistogram` loops forever | `Error::ClipStall` |
| 8-bit, `bins == 1`, `min == 0`, `max == 255` | the bin size truncates to 0: division by zero | all pixels in one bin |
| 16-bit with `max` ≥ 4096 | -5 (12-bit only) | accepted up to 65535 |
| pixels outside `min..=max` | reads undefined table entries | classified as the nearest bound |
| 0 regions | division by zero | `Error::TooFewRegions` |
| region height 1 (on 64-bit) | `(uiSubY - 1) * uiXRes` wraps in 32-bit `unsigned int` and moves the 64-bit pointer about 4 GB: crash | the result of the 32-bit arithmetic: the empty top border band, then the next rows |
| empty image | undefined float conversion | `Ok`, nothing to do |
| `max_regions_*` | compile-time constants (16) | `Limits` fields (default 16) |
| clip limit so large that `clip * pixels / bins` overflows | undefined float conversion | saturates: no clipping |

`clahe.c` documents that a clip limit below 1 gives plain AHE, but its code does so only for a
limit of 0 or less; this crate follows the code. The AHE limit is `clahe.c`'s fixed 16384 per
bin, kept for parity.

Kept from `clahe.c` on purpose, for parity: `ClipHistogram` does not keep the pixel count of a
region. A bin between `clip - excess / bins` and `clip` is raised to `clip`, but the excess is
reduced by a different amount, so a clipped histogram can hold a few more or fewer pixels than
the region has. The mapping then uses the region's real pixel count.
