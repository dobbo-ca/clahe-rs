//! The AVX2 tier of the interpolation (x86_64 only; `docs/safety.md`).
//!
//! `unsafe` is in two places only: the dispatch (`row_u8`, `row_u16`), next to the CPU check, and
//! `mem`, whose loads, stores and gathers take arguments that prove the bounds. The kernels are
//! safe `#[target_feature]` functions.

use crate::clahe::Cell;
use std::arch::x86_64::*;
use std::sync::OnceLock;

/// The CPU has AVX2. Checked once.
fn avx2() -> bool {
    static AVX2: OnceLock<bool> = OnceLock::new();
    *AVX2.get_or_init(|| is_x86_feature_detected!("avx2"))
}

/// The default tier: AVX2 if the CPU has it, unless `CLAHE_SIMD=scalar`. Read once.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| avx2() && std::env::var("CLAHE_SIMD").as_deref() != Ok("scalar"))
}

/// Interpolates the first `seg.len() / 8 * 8` pixels of one cell row and returns that count (0
/// without AVX2). `seg[0]` is at offset 0 of the cell.
pub(crate) fn row_u8(seg: &mut [u8], c: &Cell) -> usize {
    if !avx2() {
        return 0;
    }
    // SAFETY: avx2() checked that the CPU has AVX2.
    unsafe { row_u8_avx2(seg, c) }
}

/// As [`row_u8`], for 16-bit pixels.
pub(crate) fn row_u16(seg: &mut [u16], c: &Cell) -> usize {
    if !avx2() {
        return 0;
    }
    // SAFETY: avx2() checked that the CPU has AVX2.
    unsafe { row_u16_avx2(seg, c) }
}

#[target_feature(enable = "avx2")]
fn row_u8_avx2(seg: &mut [u8], c: &Cell) -> usize {
    let (chunks, _) = seg.as_chunks_mut::<8>();
    let n = chunks.len();
    for (i, ch) in chunks.iter_mut().enumerate() {
        let out = mix8(_mm256_cvtepu8_epi32(mem::load8_u8(ch)), i * 8, c);
        // Each value is at most max <= 255: pack to u16 (lanes 0-3 and 4-7 to the low 128 bits),
        // then to u8.
        let w = _mm256_permute4x64_epi64::<0b1000>(_mm256_packus_epi32(out, out));
        let w = _mm256_castsi256_si128(w);
        mem::store8_u8(ch, _mm_packus_epi16(w, w));
    }
    n * 8
}

#[target_feature(enable = "avx2")]
fn row_u16_avx2(seg: &mut [u16], c: &Cell) -> usize {
    let (chunks, _) = seg.as_chunks_mut::<8>();
    let n = chunks.len();
    for (i, ch) in chunks.iter_mut().enumerate() {
        let out = mix8(_mm256_cvtepu16_epi32(mem::load8_u16(ch)), i * 8, c);
        let w = _mm256_permute4x64_epi64::<0b1000>(_mm256_packus_epi32(out, out));
        mem::store8_u16(ch, _mm256_castsi256_si128(w));
    }
    n * 8
}

/// The interpolated values of 8 pixels (u32 lanes) at cell offsets `x0..x0 + 8`. The same integer
/// arithmetic as the scalar loop; the caller checked that `num * max < 2^31`, so no lane overflows
/// and the f64 division is exact.
#[target_feature(enable = "avx2")]
fn mix8(px: __m256i, x0: usize, c: &Cell) -> __m256i {
    let v = mem::gather_lut(c.lut, px);
    let q0 = mem::gather_quad(c.quad, _mm256_castsi256_si128(v));
    let q1 = mem::gather_quad(c.quad, _mm256_extracti128_si256::<1>(v));
    // Each u64 is lu | ru << 16 | lb << 32 | rb << 48: the low u32 holds the upper mappings, the
    // high u32 the lower ones. Gather the low halves of all 8 lanes, then the high halves.
    let even_odd = _mm256_setr_epi32(0, 2, 4, 6, 1, 3, 5, 7);
    let a = _mm256_permutevar8x32_epi32(q0, even_odd);
    let b = _mm256_permutevar8x32_epi32(q1, even_odd);
    let up = _mm256_permute2x128_si256::<0x20>(a, b);
    let lo = _mm256_permute2x128_si256::<0x31>(a, b);
    let m16 = _mm256_set1_epi32(0xFFFF);

    let xc = _mm256_add_epi32(
        _mm256_set1_epi32(x0 as i32),
        _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7),
    );
    let xinv = _mm256_sub_epi32(_mm256_set1_epi32(c.subx as i32), xc);
    let top = _mm256_add_epi32(
        _mm256_mullo_epi32(xinv, _mm256_and_si256(up, m16)),
        _mm256_mullo_epi32(xc, _mm256_srli_epi32::<16>(up)),
    );
    let bottom = _mm256_add_epi32(
        _mm256_mullo_epi32(xinv, _mm256_and_si256(lo, m16)),
        _mm256_mullo_epi32(xc, _mm256_srli_epi32::<16>(lo)),
    );
    let sum = _mm256_add_epi32(
        _mm256_mullo_epi32(_mm256_set1_epi32(c.yinv as i32), top),
        _mm256_mullo_epi32(_mm256_set1_epi32(c.yc as i32), bottom),
    );
    if c.num.is_power_of_two() {
        _mm256_srl_epi32(sum, _mm_cvtsi32_si128(c.num.trailing_zeros() as i32))
    } else {
        // sum < 2^31 < 2^53, so the truncated f64 quotient is the integer quotient.
        let d = _mm256_set1_pd(f64::from(c.num));
        let low = _mm256_cvtepi32_pd(_mm256_castsi256_si128(sum));
        let high = _mm256_cvtepi32_pd(_mm256_extracti128_si256::<1>(sum));
        _mm256_set_m128i(
            _mm256_cvttpd_epi32(_mm256_div_pd(high, d)),
            _mm256_cvttpd_epi32(_mm256_div_pd(low, d)),
        )
    }
}

/// Loads, stores and gathers. Each argument type proves that the access is in bounds.
mod mem {
    use crate::clahe::Lut;
    use std::arch::x86_64::*;

    pub(super) fn load8_u8(p: &[u8; 8]) -> __m128i {
        // SAFETY: reads the 8 bytes of `p`; no alignment needed.
        unsafe { _mm_loadl_epi64(p.as_ptr().cast()) }
    }

    pub(super) fn store8_u8(p: &mut [u8; 8], v: __m128i) {
        // SAFETY: writes the 8 bytes of `p`; no alignment needed.
        unsafe { _mm_storel_epi64(p.as_mut_ptr().cast(), v) }
    }

    pub(super) fn load8_u16(p: &[u16; 8]) -> __m128i {
        // SAFETY: reads the 16 bytes of `p`; no alignment needed.
        unsafe { _mm_loadu_si128(p.as_ptr().cast()) }
    }

    pub(super) fn store8_u16(p: &mut [u16; 8], v: __m128i) {
        // SAFETY: writes the 16 bytes of `p`; no alignment needed.
        unsafe { _mm_storeu_si128(p.as_mut_ptr().cast(), v) }
    }

    /// `lut[px & 0xFFFF]` for 8 u32 lanes. The table is read as 32768 u32 words: word `px >> 1`
    /// holds entry `px` in its low half if `px` is even, else in its high half.
    #[target_feature(enable = "avx2")]
    pub(super) fn gather_lut(lut: &Lut, px: __m256i) -> __m256i {
        let px = _mm256_and_si256(px, _mm256_set1_epi32(0xFFFF));
        let word = _mm256_srli_epi32::<1>(px);
        // SAFETY: word <= 32767, so the 4 bytes at 4 * word lie in the 131072-byte table.
        let w = unsafe { _mm256_i32gather_epi32::<4>(lut.as_ptr().cast(), word) };
        let half = _mm256_slli_epi32::<4>(_mm256_and_si256(px, _mm256_set1_epi32(1)));
        _mm256_and_si256(_mm256_srlv_epi32(w, half), _mm256_set1_epi32(0xFFFF))
    }

    /// `quad[idx]` for 4 u32 indices, each clamped to the last entry (0 if `quad` is empty).
    #[target_feature(enable = "avx2")]
    pub(super) fn gather_quad(quad: &[u64], idx: __m128i) -> __m256i {
        let Some(last) = quad.len().checked_sub(1) else {
            return _mm256_setzero_si256();
        };
        let last = last.min(i32::MAX as usize) as i32;
        let idx = _mm_min_epu32(idx, _mm_set1_epi32(last));
        // SAFETY: every index is at most `last`: below quad.len(), and below 2^31, so the gather's
        // sign extension does not make it negative.
        unsafe { _mm256_i32gather_epi64::<8>(quad.as_ptr().cast(), idx) }
    }
}
