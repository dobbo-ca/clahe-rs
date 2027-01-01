//! The CLAHE algorithm of Graphics Gems IV `clahe.c` (Zuiderveld, 1994), restated in safe Rust.
//!
//! Two phases. Phase 1 makes one grey-level mapping per contextual region: a histogram of the
//! region (through a lookup table that scales grey values to bins), clipped, then equalized into
//! `min..=max`. Phase 2 replaces each pixel by the bilinear interpolation of the mappings of the
//! four nearest regions. The arithmetic (f32 where `clahe.c` uses float, u64 where it uses
//! unsigned long on LP64) is chosen so the output is bit-exact with `clahe.c`.
//!
//! Threads own disjoint bands of whole region rows. Phase 1 of a region row reads only its own
//! band, so after a barrier each thread can interpolate its own rows in place, with the mappings
//! of the neighbour region rows read from shared `OnceLock`s.

use crate::{Error, Limits, Params};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Barrier, OnceLock, mpsc};

/// The grey value to bin table, for every u16 (and so every u8) value: indexing it with a pixel
/// needs no bounds check and no clamp.
pub(crate) type Lut = [u16; 65536];

/// A grey pixel type.
pub(crate) trait Pixel: Copy + Send + Sync {
    /// Number of grey levels; `max` must be below it (`uiNR_OF_GREY` of `clahe.c`).
    const LEVELS: u32;
    /// The SIMD tier's cell table ([`Cell::quad`]) is indexed by the pixel itself, not by its bin:
    /// the grey value to bin table is applied once, when the cell table is filled.
    const DIRECT: bool;
    fn bin(self, lut: &Lut) -> usize;
    /// Adds the pixels of `rows`, `npix` in all, to their bins in `hist`.
    fn count<'a>(rows: impl Iterator<Item = &'a [Self]>, _npix: u64, lut: &Lut, hist: &mut [u64])
    where
        Self: 'a,
    {
        for row in rows {
            for px in row {
                hist[px.bin(lut)] += 1;
            }
        }
    }
    /// `v` is at most `max`, so it always fits.
    fn from_level(v: u64) -> Self;
    /// The SIMD tier on the start of one cell row: returns how many pixels it did (0 without one).
    fn simd_row(seg: &mut [Self], c: &Cell) -> usize;
}

impl Pixel for u8 {
    const LEVELS: u32 = 256;
    const DIRECT: bool = true;
    fn bin(self, lut: &Lut) -> usize {
        lut[usize::from(self)] as usize
    }
    fn count<'a>(rows: impl Iterator<Item = &'a [u8]>, npix: u64, lut: &Lut, hist: &mut [u64]) {
        // A small region does not repay the set-up of the tables below.
        if npix < 1024 {
            for row in rows {
                for px in row {
                    hist[px.bin(lut)] += 1;
                }
            }
            return;
        }
        // Count the raw values first, so the lookup table is read once per value, not once per
        // pixel; in four tables, so equal neighbours do not wait for each other's store.
        let mut t = [[0u64; 256]; 4];
        for row in rows {
            let (fours, rest) = row.as_chunks::<4>();
            for &[a, b, c, d] in fours {
                t[0][usize::from(a)] += 1;
                t[1][usize::from(b)] += 1;
                t[2][usize::from(c)] += 1;
                t[3][usize::from(d)] += 1;
            }
            for &a in rest {
                t[0][usize::from(a)] += 1;
            }
        }
        for v in 0..=u8::MAX {
            let i = usize::from(v);
            hist[v.bin(lut)] += t[0][i] + t[1][i] + t[2][i] + t[3][i];
        }
    }
    fn from_level(v: u64) -> Self {
        v as u8
    }
    fn simd_row(seg: &mut [Self], c: &Cell) -> usize {
        crate::simd::row_u8(seg, c)
    }
}

impl Pixel for u16 {
    const LEVELS: u32 = 65536;
    const DIRECT: bool = false;
    fn bin(self, lut: &Lut) -> usize {
        lut[usize::from(self)] as usize
    }
    fn from_level(v: u64) -> Self {
        v as u16
    }
    fn simd_row(seg: &mut [Self], c: &Cell) -> usize {
        crate::simd::row_u16(seg, c)
    }
}

/// One row of one interpolation cell, for the SIMD tier. `num * max < 2^31` (checked by the caller).
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub(crate) struct Cell<'a> {
    pub lut: &'a Lut,
    /// Per bin (per grey value if [`Pixel::DIRECT`]), the four mappings of the cell as u16: upper
    /// left, upper right, lower left, lower right, from the low bits up.
    pub quad: &'a [u64],
    pub subx: u32,
    pub yinv: u32,
    pub yc: u32,
    pub num: u32,
}

/// The checked geometry and parameters of one call.
struct Geo {
    width: usize,
    nrx: usize,
    nry: usize,
    /// Region size in pixels.
    xsize: usize,
    ysize: usize,
    bins: usize,
    clip: u64,
    min: u64,
    max: u64,
    /// Pixels per region.
    npix: u64,
}

/// What every worker shares.
struct Ctx<'a> {
    g: &'a Geo,
    lut: &'a Lut,
    /// The mappings of each region row: `nrx * bins` values, region after region. A mapped value
    /// is at most `max`, so u16 holds it.
    maps: &'a [OnceLock<Vec<u16>>],
    cancel: &'a AtomicBool,
    err: &'a OnceLock<Error>,
    /// Use the SIMD tier where it can.
    simd: bool,
}

pub(crate) fn run<P: Pixel>(
    image: &mut [P],
    width: usize,
    height: usize,
    p: &Params,
    limits: &Limits,
    cancel: &AtomicBool,
    simd: bool,
) -> Result<(), Error> {
    if width > limits.max_width || height > limits.max_height {
        return Err(Error::LimitExceeded);
    }
    let pixels = width.checked_mul(height).ok_or(Error::LimitExceeded)?;
    if pixels > limits.max_pixels {
        return Err(Error::LimitExceeded);
    }
    if image.len() != pixels {
        return Err(Error::BufferSize);
    }
    // The order of the clahe.c checks, so the same input gives the same error.
    if p.regions_x > limits.max_regions_x || p.regions_y > limits.max_regions_y {
        return Err(Error::TooManyRegions);
    }
    // clahe.c divides by zero here.
    if p.regions_x == 0 || p.regions_y == 0 {
        return Err(Error::TooFewRegions);
    }
    let (nrx, nry) = (p.regions_x as usize, p.regions_y as usize);
    if !width.is_multiple_of(nrx) || !height.is_multiple_of(nry) {
        return Err(Error::NotMultiple);
    }
    if u32::from(p.max) >= P::LEVELS || p.min >= p.max {
        return Err(Error::InvalidRange);
    }
    if nrx < 2 || nry < 2 {
        return Err(Error::TooFewRegions);
    }
    if p.clip_limit == 1.0 || pixels == 0 {
        return Ok(());
    }
    let bins = if p.bins == 0 { 128 } else { p.bins as usize };

    // Charge the working memory before any allocation: the mappings (u16), the table with one
    // entry per region row that holds them, one u64 histogram per thread, and the lookup table.
    let (min, max) = (u64::from(p.min), u64::from(p.max));
    let fixed = nrx
        .checked_mul(nry)
        .and_then(|n| n.checked_mul(bins))
        .and_then(|n| n.checked_mul(2))
        .and_then(|m| m.checked_add(size_of::<Lut>()))
        .and_then(|m| m.checked_add(nry.checked_mul(size_of::<OnceLock<Vec<u16>>>())?))
        .ok_or(Error::LimitExceeded)?;
    let hist_bytes = bins.checked_mul(8).ok_or(Error::LimitExceeded)?;
    // What one thread needs decides the error; a tighter budget only lowers the thread count,
    // so the result never depends on max_threads.
    let spare = limits
        .max_alloc
        .checked_sub(fixed)
        .filter(|&s| s >= hist_bytes)
        .ok_or(Error::LimitExceeded)?;
    let threads = workers(limits.max_threads, nry, pixels).min(spare / hist_bytes);

    let lut = make_lut(min, max, bins)?;
    let (xsize, ysize) = (width / nrx, height / nry);
    let npix = (xsize * ysize) as u64;
    let clip = if p.clip_limit > 0.0 {
        ((p.clip_limit * npix as f32 / bins as f32) as u64).max(1)
    } else {
        1 << 14
    };
    let g = Geo {
        width,
        nrx,
        nry,
        xsize,
        ysize,
        bins,
        clip,
        min,
        max,
        npix,
    };

    let mut maps = Vec::new();
    maps.try_reserve_exact(nry)
        .map_err(|_| Error::OutOfMemory)?;
    maps.resize_with(nry, OnceLock::new);
    let err = OnceLock::new();
    let ctx = Ctx {
        g: &g,
        lut: &lut,
        maps: &maps,
        cancel,
        err: &err,
        simd,
    };

    if threads == 1 {
        work(image, 0, &ctx, None);
    } else {
        let barrier = OnceLock::new();
        // ponytail: one scope per call, no shared pool; add a pool if the bench shows the spawns.
        std::thread::scope(|s| {
            // Start the workers first: if the OS refuses a thread, the call continues with the
            // ones it has. Each worker waits for its band, so the barrier and the split can count
            // the threads that exist.
            let mut workers = Vec::with_capacity(threads - 1);
            for _ in 1..threads {
                let (tx, rx) = mpsc::channel::<(&mut [P], usize)>();
                let (ctx, barrier) = (&ctx, &barrier);
                let worker = move || {
                    if let Ok((band, k0)) = rx.recv() {
                        work(band, k0, ctx, barrier.get());
                    }
                };
                if std::thread::Builder::new().spawn_scoped(s, worker).is_err() {
                    break;
                }
                workers.push(tx);
            }
            let threads = workers.len() + 1;
            let barrier = barrier.get_or_init(|| Barrier::new(threads));
            // Whole region rows per thread, as even as possible.
            let band_len = ysize * width;
            let (mut rest, mut k0) = (image, 0);
            for (i, tx) in workers.into_iter().enumerate() {
                let rows = nry / threads + usize::from(i < nry % threads);
                let (band, r) = rest.split_at_mut(rows * band_len);
                // The worker is blocked in recv, so the send cannot fail.
                let _ = tx.send((band, k0));
                (rest, k0) = (r, k0 + rows);
            }
            // The last band, for the calling thread.
            work(rest, k0, &ctx, Some(barrier));
        });
    }
    match err.into_inner() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The thread count of one call: at most `max_threads` and one per region row, and fewer for
/// small images (one per 64 Ki pixels), so a small image does not pay for spawns.
fn workers(max_threads: usize, nry: usize, pixels: usize) -> usize {
    max_threads.max(1).min(nry).min((pixels >> 16).max(1))
}

/// Grey value to bin (`MakeLut`). Values below `min` share the bin of `min`, values above `max`
/// the bin of `max`.
fn make_lut(min: u64, max: u64, bins: usize) -> Result<Box<Lut>, Error> {
    let mut lut = Vec::new();
    lut.try_reserve_exact(65536)
        .map_err(|_| Error::OutOfMemory)?;
    // clahe.c truncates this to the pixel type, which divides by zero for 8-bit with one bin and
    // the full 0..=255 range; it never truncates here.
    let bin_size = 1 + (max - min) / bins as u64;
    lut.extend(
        (0..65536)
            .map(|v: u64| (v.clamp(min, max) - min) / bin_size)
            // A bin is at most max - min, so it fits u16.
            .map(|b| b as u16),
    );
    lut.into_boxed_slice()
        .try_into()
        .map_err(|_| Error::OutOfMemory)
}

/// One thread's share: the region rows `k0..` that `band` holds.
fn work<P: Pixel>(band: &mut [P], k0: usize, ctx: &Ctx, barrier: Option<&Barrier>) {
    let g = ctx.g;
    let mut hist = Vec::new();
    if hist.try_reserve_exact(g.bins).is_ok() {
        hist.resize(g.bins, 0);
    } else {
        let _ = ctx.err.set(Error::OutOfMemory);
    }
    for (i, region_row) in band.chunks(g.ysize * g.width).enumerate() {
        if ctx.err.get().is_some() {
            break;
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            let _ = ctx.err.set(Error::Cancelled);
            break;
        }
        match region_row_maps(region_row, g, ctx.lut, &mut hist) {
            Ok(m) => {
                let _ = ctx.maps[k0 + i].set(m);
            }
            Err(e) => {
                let _ = ctx.err.set(e);
                break;
            }
        }
    }
    // Every thread reaches the barrier, also after an error, so none waits forever.
    if let Some(b) = barrier {
        b.wait();
    }
    if ctx.err.get().is_some() {
        return;
    }
    // The histogram is free now: interpolate_band packs the mappings of a 16-bit cell into it.
    if let Err(e) = interpolate_band(band, k0 * g.ysize, ctx, &mut hist) {
        let _ = ctx.err.set(e);
    }
}

/// The mappings of the `nrx` regions of one region row (`ysize` image rows). `hist` is the
/// thread's histogram, `bins` long.
fn region_row_maps<P: Pixel>(
    region_row: &[P],
    g: &Geo,
    lut: &Lut,
    hist: &mut [u64],
) -> Result<Vec<u16>, Error> {
    let mut maps = Vec::new();
    maps.try_reserve_exact(g.nrx * g.bins)
        .map_err(|_| Error::OutOfMemory)?;
    for rx in 0..g.nrx {
        hist.fill(0);
        let rows = region_row
            .chunks_exact(g.width)
            .map(|row| &row[rx * g.xsize..][..g.xsize]);
        P::count(rows, g.npix, lut, hist);
        clip_histogram(hist, g.clip)?;
        map_histogram(hist, g.min, g.max, g.npix);
        // A mapped value is at most max, a u16.
        maps.extend(hist.iter().map(|&m| m as u16));
    }
    Ok(maps)
}

/// Clips every bin at `clip` and gives the excess back to the bins below it (`ClipHistogram`).
fn clip_histogram(hist: &mut [u64], clip: u64) -> Result<(), Error> {
    let n = hist.len() as u64;
    let mut excess: u64 = hist.iter().map(|&b| b.saturating_sub(clip)).sum();
    let incr = excess / n;
    // clahe.c computes this in unsigned arithmetic: it wraps when incr > clip, and then no bin
    // takes the second branch.
    let upper = clip.wrapping_sub(incr);
    for b in hist.iter_mut() {
        if *b > clip {
            *b = clip;
        } else if *b > upper {
            excess = excess.wrapping_sub(*b - upper);
            *b = clip;
        } else {
            excess = excess.wrapping_sub(incr);
            *b += incr;
        }
    }
    // Every unit handed out below uses one unit of room, so too little room is a stall, and it
    // shows before any work. clahe.c loops forever then.
    let room = hist
        .iter()
        .fold(0u64, |room, &b| room.saturating_add(clip.saturating_sub(b)));
    if room < excess {
        return Err(Error::ClipStall);
    }
    // Hand out the rest one by one, in strides over the bins, from every start bin in turn.
    while excess > 0 {
        // The last bin with room. The bins after it are full and stay full, so the passes stop
        // there: a walk over them does nothing, and made a pass cost bins^2 when only low bins
        // had room.
        let Some(mut last) = hist.iter().rposition(|&b| b < clip) else {
            return Err(Error::ClipStall);
        };
        let mut start = 0;
        while excess > 0 && start <= last {
            let step = ((n / excess) as usize).max(1);
            let mut i = start;
            while i <= last && excess > 0 {
                if hist[i] < clip {
                    hist[i] += 1;
                    excess -= 1;
                }
                i += step;
            }
            while last > 0 && hist[last] >= clip {
                last -= 1;
            }
            start += 1;
        }
    }
    Ok(())
}

/// Cumulates the histogram into a mapping onto `min..=max` (`MapHistogram`), in f32 as clahe.c.
fn map_histogram(hist: &mut [u64], min: u64, max: u64, npix: u64) {
    let scale = (max - min) as f32 / npix as f32;
    let mut sum = 0u64;
    for b in hist.iter_mut() {
        sum += *b;
        *b = ((min as f32 + sum as f32 * scale) as u64).min(max);
    }
}

/// Where position `pos` lies on one axis of `n` regions of `size` pixels: the two regions to
/// interpolate between, the offset in the interpolation cell and the cell size. The first and
/// last half regions use one region only (`clahe.c`'s special cases for the border).
fn cell(pos: usize, size: usize, n: usize) -> (usize, usize, usize, usize) {
    let half = size >> 1;
    if pos < half {
        return (0, 0, pos, half);
    }
    let p = pos - half;
    let i = p / size;
    if i >= n - 1 {
        (n - 1, n - 1, p - (n - 1) * size, (size + 1) >> 1)
    } else {
        (i, i + 1, p % size, size)
    }
}

/// Interpolates the rows of one thread's band in place (`Interpolate`), starting at image row
/// `y0`. As clahe.c, cell by cell, so the four mappings of a cell stay in the L1 cache: the
/// band's rows are grouped into runs that share the same two region rows, and each run is done
/// one cell column at a time.
fn interpolate_band<P: Pixel>(
    band: &mut [P],
    y0: usize,
    ctx: &Ctx,
    quad: &mut [u64],
) -> Result<(), Error> {
    let g = ctx.g;
    let b = g.bins;
    let rows = band.len() / g.width;
    // An 8-bit cell table has one entry per grey value, whatever the bin count.
    let mut by_value = [0u64; 256];
    let quad: &mut [u64] = if P::DIRECT { &mut by_value } else { quad };
    let mut r = 0;
    while r < rows {
        if ctx.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let (yu, yb, yc0, suby) = cell(y0 + r, g.ysize, g.nry);
        // Within a run the cell offset grows by one per row, until the cell ends.
        let end = rows.min(r + (suby - yc0));
        // Not reached: every mapping is set before the barrier.
        let (Some(mu), Some(mb)) = (ctx.maps[yu].get(), ctx.maps[yb].get()) else {
            return Err(Error::OutOfMemory);
        };
        let mut x0 = 0;
        for cx in 0..=g.nrx {
            let (xl, xr, subx) = if cx == 0 {
                (0, 0, g.xsize >> 1)
            } else if cx == g.nrx {
                (g.nrx - 1, g.nrx - 1, (g.xsize + 1) >> 1)
            } else {
                (cx - 1, cx, g.xsize)
            };
            let (lu, ru) = (&mu[xl * b..][..b], &mu[xr * b..][..b]);
            let (lb, rb) = (&mb[xl * b..][..b], &mb[xr * b..][..b]);
            let num = (subx * suby) as u64;
            // The SIMD tier computes in 32-bit lanes: every sum is at most num * max. A cell with
            // fewer pixels than the 256 entries of an 8-bit table does not repay filling it.
            let simd = ctx.simd
                && subx >= 8
                && (!P::DIRECT || num >= 256)
                && num.checked_mul(g.max).is_some_and(|s| s < 1 << 31);
            if simd {
                for (k, q) in quad.iter_mut().enumerate() {
                    let v = if P::DIRECT {
                        usize::from(ctx.lut[k])
                    } else {
                        k
                    };
                    *q = u64::from(lu[v])
                        | (u64::from(ru[v]) << 16)
                        | (u64::from(lb[v]) << 32)
                        | (u64::from(rb[v]) << 48);
                }
            }
            for (i, row) in band[r * g.width..end * g.width]
                .chunks_exact_mut(g.width)
                .enumerate()
            {
                let yc = (yc0 + i) as u64;
                let yinv = suby as u64 - yc;
                let seg = &mut row[x0..x0 + subx];
                let done = if simd {
                    let c = Cell {
                        lut: ctx.lut,
                        quad: &*quad,
                        subx: subx as u32,
                        yinv: yinv as u32,
                        yc: yc as u32,
                        num: num as u32,
                    };
                    P::simd_row(seg, &c)
                } else {
                    0
                };
                let mix = |px: P, xc: usize| {
                    let v = px.bin(ctx.lut);
                    let xc = xc as u64;
                    let xinv = subx as u64 - xc;
                    let top = xinv * u64::from(lu[v]) + xc * u64::from(ru[v]);
                    let bottom = xinv * u64::from(lb[v]) + xc * u64::from(rb[v]);
                    yinv * top + yc * bottom
                };
                // As clahe.c: a shift when num is a power of two (the same result, and much
                // faster than a 64-bit division), else a division.
                if num.is_power_of_two() {
                    let shift = num.trailing_zeros();
                    for (xc, px) in seg.iter_mut().enumerate().skip(done) {
                        *px = P::from_level(mix(*px, xc) >> shift);
                    }
                } else {
                    for (xc, px) in seg.iter_mut().enumerate().skip(done) {
                        *px = P::from_level(mix(*px, xc) / num);
                    }
                }
            }
            x0 += subx;
        }
        r = end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_cover_every_position_once() {
        for n in 2..6 {
            for size in 1..9 {
                // Every position maps to a cell, and the cell offsets restart where a cell ends.
                let mut prev: Option<(usize, usize, usize, usize)> = None;
                for pos in 0..n * size {
                    let c = cell(pos, size, n);
                    assert!(
                        c.2 < c.3,
                        "offset inside cell: n={n} size={size} pos={pos} {c:?}"
                    );
                    assert!(c.1 < n && c.1 <= c.0 + 1);
                    if let Some(p) = prev {
                        let same = p.0 == c.0 && p.1 == c.1;
                        assert_eq!(c.2, if same { p.2 + 1 } else { 0 });
                    } else {
                        assert_eq!(c.2, 0);
                    }
                    prev = Some(c);
                }
            }
        }
    }

    /// clahe.c does not keep the pixel count: a bin in (upper, clip] gains `clip - b`, but the
    /// excess loses `b - upper`. So this checks only that the loop ends, and on success that
    /// every bin that was above the limit is exactly at it.
    #[test]
    fn clip_always_ends() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..2000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let bins = (seed % 300) as usize + 1;
            let clip = (seed >> 20) % 50 + 1;
            let mut hist: Vec<u64> = (0..bins).map(|i| (seed >> (i % 40)) % 90).collect();
            let before = hist.clone();
            match clip_histogram(&mut hist, clip) {
                Ok(()) => {
                    for (b, a) in before.iter().zip(&hist) {
                        assert!(*b <= clip || *a == clip);
                    }
                }
                Err(e) => assert_eq!(e, Error::ClipStall),
            }
        }
    }

    #[test]
    fn clip_stall_when_no_room() {
        // 4 bins of at most 1 cannot hold 10 pixels.
        let mut hist = vec![10, 0, 0, 0];
        assert_eq!(clip_histogram(&mut hist, 1), Err(Error::ClipStall));
    }

    /// `clip_histogram` without its two shortcuts: every start bin walks the whole table, and a
    /// stall shows only when no bin has room.
    fn clip_full_walk(hist: &mut [u64], clip: u64) -> Result<(), Error> {
        let n = hist.len() as u64;
        let mut excess: u64 = hist.iter().map(|&b| b.saturating_sub(clip)).sum();
        let incr = excess / n;
        let upper = clip.wrapping_sub(incr);
        for b in hist.iter_mut() {
            if *b > clip {
                *b = clip;
            } else if *b > upper {
                excess = excess.wrapping_sub(*b - upper);
                *b = clip;
            } else {
                excess = excess.wrapping_sub(incr);
                *b += incr;
            }
        }
        while excess > 0 {
            if !hist.iter().any(|&b| b < clip) {
                return Err(Error::ClipStall);
            }
            let mut start = 0;
            while excess > 0 && start < hist.len() {
                let step = ((n / excess) as usize).max(1);
                let mut i = start;
                while i < hist.len() && excess > 0 {
                    if hist[i] < clip {
                        hist[i] += 1;
                        excess -= 1;
                    }
                    i += step;
                }
                start += 1;
            }
        }
        Ok(())
    }

    /// Parity of the shortcuts, with room mostly in the low bins: that is where they skip work.
    #[test]
    fn clip_matches_the_full_walk() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rng = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut ok, mut stall) = (0, 0);
        for _ in 0..20_000 {
            let bins = (rng() % 200) as usize + 1;
            let clip = rng() % 50 + 1;
            let low = rng() as usize % bins + 1;
            let spill = rng() % (clip * low as u64 * 2);
            let mut hist: Vec<u64> = (0..bins)
                .map(|i| if i < low { rng() % (clip + 1) } else { clip })
                .collect();
            hist[rng() as usize % bins] += spill;
            let mut full = hist.clone();
            let r = clip_histogram(&mut hist, clip);
            assert_eq!(r, clip_full_walk(&mut full, clip));
            if r.is_ok() {
                assert_eq!(hist, full);
                ok += 1;
            } else {
                stall += 1;
            }
        }
        assert!(ok > 1000 && stall > 1000, "{ok} {stall}");
    }

    /// The worst case that ends in success: 65536 bins, room in the first 256 only, and an excess
    /// equal to the room. 16 regions of it took over 20 s with the full walk.
    #[test]
    fn clip_with_room_in_low_bins_is_fast() {
        let t = std::time::Instant::now();
        for _ in 0..16 {
            let mut hist = vec![64u64; 65536];
            hist[..256].fill(0);
            hist[65535] += 256 * 64;
            assert_eq!(clip_histogram(&mut hist, 64), Ok(()));
            assert!(hist.iter().all(|&b| b == 64));
        }
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }

    #[test]
    fn workers_respect_max_threads() {
        for max in 0..20 {
            for nry in 2..17 {
                for pixels in [0, 1 << 10, 1 << 16, 1 << 20, 1 << 26] {
                    let w = workers(max, nry, pixels);
                    assert!(w >= 1 && w <= max.max(1) && w <= nry);
                }
            }
        }
        assert_eq!(workers(1, 16, 1 << 26), 1);
    }

    #[test]
    fn lut_is_below_bins() {
        for (min, max, bins) in [
            (0, 255, 1),
            (0, 255, 128),
            (3, 4095, 7),
            (0, 65535, 1),
            (10, 11, 5000),
        ] {
            let lut = make_lut(min, max, bins).unwrap();
            assert!(lut.iter().all(|&v| (v as usize) < bins));
            assert_eq!(lut[min as usize], 0);
        }
    }

    /// Both tiers on the same image: the same result and the same pixels.
    fn tiers_agree<P: Pixel + PartialEq + std::fmt::Debug>(
        img: &[P],
        w: usize,
        h: usize,
        p: &Params,
    ) {
        let l = Limits {
            max_threads: 1,
            ..Limits::default()
        };
        let c = AtomicBool::new(false);
        let mut scalar = img.to_vec();
        let rs = run(&mut scalar, w, h, p, &l, &c, false);
        let mut simd = img.to_vec();
        let rv = run(&mut simd, w, h, p, &l, &c, true);
        assert_eq!(rs, rv, "{w}x{h} {p:?}");
        assert!(scalar == simd, "{w}x{h} {p:?}");
    }

    /// Cross-tier parity: cell widths around the 8-pixel lane count (tails, unaligned starts),
    /// power-of-two and other cell sizes (shift and division), 8-bit and 16-bit, and 16-bit cells
    /// with num * max >= 2^31, which stay scalar.
    #[test]
    fn simd_tier_matches_scalar() {
        #[cfg(target_arch = "x86_64")]
        assert!(std::is_x86_feature_detected!("avx2"));
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rng = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        // The last two have 8-bit cells of 256 pixels and more, which the SIMD tier takes.
        let mut geo = vec![
            (2, 2, 256, 256, 65535),
            (3, 2, 33, 40, 255),
            (2, 3, 24, 32, 255),
        ];
        for _ in 0..300 {
            let (nrx, nry) = (rng() % 5 + 2, rng() % 3 + 2);
            let (xs, ys) = (rng() % 40 + 1, rng() % 12 + 1);
            let max = [255, 4095, 65535, 1 + rng() % 65535][(rng() % 4) as usize];
            geo.push((nrx, nry, xs, ys, max));
        }
        for (nrx, nry, xs, ys, max) in geo {
            let (w, h) = ((nrx * xs) as usize, (nry * ys) as usize);
            let p = Params {
                regions_x: nrx as u32,
                regions_y: nry as u32,
                bins: (rng() % 300 + 1) as u32,
                clip_limit: (rng() % 60) as f32 / 10.0,
                min: 0,
                max: max as u16,
            };
            let img: Vec<u16> = (0..w * h).map(|_| (rng() % (max + 1)) as u16).collect();
            tiers_agree(&img, w, h, &p);
            let p8 = Params {
                max: p.max.min(255),
                ..p
            };
            let img8: Vec<u8> = img.iter().map(|&v| v as u8).collect();
            tiers_agree(&img8, w, h, &p8);
        }
    }
}
