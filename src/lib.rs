//! Contrast Limited Adaptive Histogram Equalization (CLAHE) for 8-bit and 16-bit grey images.
//!
//! A clean-room Rust port of the CLAHE routine of Graphics Gems IV (`clahe.c`, Karel Zuiderveld,
//! 1994). The image is cut into `regions_x` × `regions_y` contextual regions. Each region gets a
//! histogram of `bins` bins, clipped at `clip_limit` and equalized into a grey-level mapping; every
//! pixel is then the bilinear interpolation of the mappings of the four nearest regions. The output
//! is bit-exact with `clahe.c` for every input that `clahe.c` accepts (`docs/parity.md`).
//!
//! # Example
//!
//! ```
//! use std::sync::atomic::AtomicBool;
//!
//! let (width, height) = (64, 48);
//! let mut image: Vec<u8> = (0..width * height).map(|i| (i % 97) as u8).collect();
//! let params = clahe::Params { regions_x: 8, regions_y: 8, bins: 128, clip_limit: 3.0, min: 0, max: 255 };
//! // At most one thread (no spawn) and 64 MiB of working memory.
//! let limits = clahe::Limits { max_threads: 1, max_alloc: 64 << 20, ..clahe::Limits::default() };
//! clahe::clahe_u8(&mut image, width, height, &params, &limits, &AtomicBool::new(false))?;
//! # Ok::<(), clahe::Error>(())
//! ```
//!
//! # Resource limits
//!
//! Every entry point takes [`Limits`]:
//!
//! - `max_alloc` (bytes, default 256 MiB): the peak working memory of one call, all threads
//!   together: the region mappings (`regions_x * regions_y * bins * 2` bytes), the table that
//!   holds them (one entry per region row, 32 bytes on 64-bit targets), one histogram per thread
//!   (`bins * 8` bytes) and the grey-level lookup table (128 KiB). It is charged before anything
//!   is allocated. The image itself belongs to the caller and is not charged. Thread stacks and
//!   the small per-thread bookkeeping are not charged.
//! - `max_threads` (default: `std::thread::available_parallelism()`): the most OS threads one call
//!   uses, the calling thread included. `max_threads = 1` spawns no thread.
//! - `max_width`, `max_height` (default 1 << 20) and `max_pixels` (default 1 << 30).
//! - `max_regions_x`, `max_regions_y` (default 16, as in `clahe.c`).
//!
//! A size limit gives [`Error::LimitExceeded`], too many regions [`Error::TooManyRegions`], and a
//! failed allocation [`Error::OutOfMemory`]. Set the `cancel` flag from another thread to stop a
//! call: it returns [`Error::Cancelled`]. The flag is checked about once per region row.

#![deny(
    unsafe_code,
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks
)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented
    )
)]

mod clahe;
#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod simd;

use std::fmt;
use std::sync::atomic::AtomicBool;

/// The CLAHE parameters. They have the meaning of the `clahe.c` arguments of the same name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Number of contextual regions in x (`uiNrX`). At least 2, at most `Limits::max_regions_x`,
    /// and the width must be a multiple of it.
    pub regions_x: u32,
    /// Number of contextual regions in y (`uiNrY`). At least 2, at most `Limits::max_regions_y`,
    /// and the height must be a multiple of it.
    pub regions_y: u32,
    /// Number of histogram bins (`uiNrBins`); 0 means 128.
    pub bins: u32,
    /// Normalized clip limit (`fCliplimit`). Exactly 1.0 leaves the image unchanged; 0 or less does
    /// not clip (plain adaptive histogram equalization, with `clahe.c`'s fixed limit of 16384 per
    /// bin). Between 0 and 1 the limit can be too low to hold the region: see
    /// [`Error::ClipStall`].
    pub clip_limit: f32,
    /// Smallest grey value of the input; also the smallest of the output.
    pub min: u16,
    /// Largest grey value of the input; also the largest of the output. At most 255 for
    /// [`clahe_u8`] and 65535 for [`clahe_u16`].
    pub max: u16,
}

impl Default for Params {
    /// 8 × 8 regions, 128 bins, clip limit 3, grey range 0..=255.
    fn default() -> Self {
        Params {
            regions_x: 8,
            regions_y: 8,
            bins: 128,
            clip_limit: 3.0,
            min: 0,
            max: 255,
        }
    }
}

/// Resource limits of one call. See the crate documentation, "Resource limits".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Peak working memory of one call in bytes, all threads together. Default 256 MiB.
    pub max_alloc: usize,
    /// Most OS threads one call uses, the calling thread included; 1 spawns none (0 counts as 1).
    /// Default: `std::thread::available_parallelism()`.
    pub max_threads: usize,
    /// Largest image width in pixels. Default 1 << 20.
    pub max_width: usize,
    /// Largest image height in pixels. Default 1 << 20.
    pub max_height: usize,
    /// Largest image size (width × height) in pixels. Default 1 << 30.
    pub max_pixels: usize,
    /// Most contextual regions in x. Default 16 (`uiMAX_REG_X` of `clahe.c`).
    pub max_regions_x: u32,
    /// Most contextual regions in y. Default 16 (`uiMAX_REG_Y` of `clahe.c`).
    pub max_regions_y: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_alloc: 256 << 20,
            max_threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            max_width: 1 << 20,
            max_height: 1 << 20,
            max_pixels: 1 << 30,
            max_regions_x: 16,
            max_regions_y: 16,
        }
    }
}

/// Errors of [`clahe_u8`] and [`clahe_u16`]. The `clahe.c` return code of each variant is in
/// `docs/parity.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// More regions than `Limits::max_regions_x` or `max_regions_y` (`clahe.c` -1, -2).
    TooManyRegions,
    /// The width or height is not a multiple of the region count (`clahe.c` -3, -4).
    NotMultiple,
    /// `max` is too large for the pixel type, or `min >= max` (`clahe.c` -5, -6).
    InvalidRange,
    /// Fewer than 2 regions in x or y (`clahe.c` -7).
    TooFewRegions,
    /// The clip limit is too low to hold all the pixels of a region, so the excess cannot be
    /// redistributed (`clahe.c` loops forever here). Use a clip limit of 1 or more, or 0.
    ClipStall,
    /// The image slice length is not width × height.
    BufferSize,
    /// A size in [`Limits`] was exceeded.
    LimitExceeded,
    /// An allocation failed (`clahe.c` -8).
    OutOfMemory,
    /// The cancel flag was set. The image content is then unspecified.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::TooManyRegions => "too many contextual regions",
            Error::NotMultiple => "image size is not a multiple of the region count",
            Error::InvalidRange => "invalid grey range",
            Error::TooFewRegions => "at least 2 regions in x and y are required",
            Error::ClipStall => "clip limit too low to redistribute the excess",
            Error::BufferSize => "image length is not width * height",
            Error::LimitExceeded => "limit exceeded",
            Error::OutOfMemory => "out of memory",
            Error::Cancelled => "cancelled",
        })
    }
}

impl std::error::Error for Error {}

/// CLAHE of an 8-bit image, in place. `image` is row-major, `width * height` pixels.
///
/// Pixels outside `params.min..=params.max` are treated as the nearest bound when they are
/// classified (`clahe.c` leaves them undefined).
///
/// # Errors
///
/// [`Error::BufferSize`] if `image.len() != width * height`; [`Error::LimitExceeded`] for
/// `max_width`, `max_height`, `max_pixels` and `max_alloc`; the parameter errors in the order
/// `clahe.c` checks them ([`Error::TooManyRegions`], [`Error::NotMultiple`],
/// [`Error::InvalidRange`] if `max > 255`, [`Error::TooFewRegions`]); [`Error::ClipStall`];
/// [`Error::OutOfMemory`]; [`Error::Cancelled`]. On any error but `Cancelled` the image is
/// unchanged.
pub fn clahe_u8(
    image: &mut [u8],
    width: usize,
    height: usize,
    params: &Params,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<(), Error> {
    clahe::run(
        image,
        width,
        height,
        params,
        limits,
        cancel,
        simd::enabled(),
    )
}

/// CLAHE of a 16-bit image, in place. As [`clahe_u8`], with `params.max` up to 65535.
///
/// `clahe.c` accepts at most 4095 here (12-bit); larger ranges are an extension of this crate.
///
/// # Errors
///
/// As [`clahe_u8`].
pub fn clahe_u16(
    image: &mut [u16],
    width: usize,
    height: usize,
    params: &Params,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<(), Error> {
    clahe::run(
        image,
        width,
        height,
        params,
        limits,
        cancel,
        simd::enabled(),
    )
}

/// The scalar tier only, for the differential fuzz target (`docs/fuzzing.md`). Not part of the
/// API: it can change in any release.
#[doc(hidden)]
pub mod scalar {
    use super::{AtomicBool, Error, Limits, Params, clahe};

    pub fn clahe_u8(
        image: &mut [u8],
        width: usize,
        height: usize,
        params: &Params,
        limits: &Limits,
        cancel: &AtomicBool,
    ) -> Result<(), Error> {
        clahe::run(image, width, height, params, limits, cancel, false)
    }

    pub fn clahe_u16(
        image: &mut [u16],
        width: usize,
        height: usize,
        params: &Params,
        limits: &Limits,
        cancel: &AtomicBool,
    ) -> Result<(), Error> {
        clahe::run(image, width, height, params, limits, cancel, false)
    }
}

/// No SIMD tier on this target: everything is scalar.
#[cfg(not(target_arch = "x86_64"))]
mod simd {
    use crate::clahe::Cell;

    pub(crate) fn enabled() -> bool {
        false
    }

    pub(crate) fn row_u8(_: &mut [u8], _: &Cell) -> usize {
        0
    }

    pub(crate) fn row_u16(_: &mut [u16], _: &Cell) -> usize {
        0
    }
}
