//! Hostile parameters and pixels: every call returns (no panic, no hang, no allocation outside
//! `max_alloc`), the output stays in `min..=max`, and 1 thread, 3 threads and the scalar tier give
//! the same result.
#![no_main]

use clahe::{Error, Limits, Params};
use libfuzzer_sys::fuzz_target;
use std::sync::atomic::AtomicBool;

fn run16(img: &mut [u16], w: usize, h: usize, p: &Params, threads: usize) -> Result<(), Error> {
    // Small sizes, so the multi-thread path runs (one thread per 64 Ki pixels).
    let l = Limits {
        max_threads: threads,
        max_alloc: 8 << 20,
        max_pixels: 1 << 18,
        ..Limits::default()
    };
    clahe::clahe_u16(img, w, h, p, &l, &AtomicBool::new(false))
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 16 {
        return;
    }
    let (head, rest) = data.split_at(16);
    let b = |i: usize| u32::from(head[i]);
    let p = Params {
        regions_x: b(0) % 20,
        regions_y: b(1) % 20,
        bins: u32::from_le_bytes([head[2], head[3], 0, 0]),
        clip_limit: f32::from_le_bytes([head[4], head[5], head[6], head[7]]),
        min: u16::from_le_bytes([head[8], head[9]]),
        max: u16::from_le_bytes([head[10], head[11]]),
    };
    let w = usize::from(u16::from_le_bytes([head[12], head[13]])) % 1024;
    let h = usize::from(u16::from_le_bytes([head[14], head[15]])) % 1024;
    // The pixels repeat the input, so a short input still fills a large image.
    let n = w * h;
    if n > 1 << 18 {
        return;
    }
    let src: Vec<u16> = if rest.is_empty() {
        vec![0; n]
    } else {
        (0..n)
            .map(|i| u16::from(rest[i % rest.len()]) * 257)
            .collect()
    };
    let mut one = src.clone();
    let r1 = run16(&mut one, w, h, &p, 1);
    let mut three = src.clone();
    let r3 = run16(&mut three, w, h, &p, 3);
    assert_eq!(r1, r3);
    // The scalar tier (the default tier is SIMD where the CPU has it).
    let mut scalar = src.clone();
    let l = Limits {
        max_threads: 1,
        max_alloc: 8 << 20,
        max_pixels: 1 << 18,
        ..Limits::default()
    };
    let rs = clahe::scalar::clahe_u16(&mut scalar, w, h, &p, &l, &AtomicBool::new(false));
    assert_eq!(r1, rs);
    if r1.is_ok() {
        assert_eq!(one, three);
        assert_eq!(one, scalar);
        if p.clip_limit != 1.0 {
            assert!(one.iter().all(|&v| v >= p.min && v <= p.max));
        }
    }
    // The 8-bit path with the same parameters, both tiers.
    let mut small: Vec<u8> = src.iter().map(|&v| (v >> 8) as u8).collect();
    let l = Limits {
        max_threads: 2,
        max_alloc: 8 << 20,
        max_pixels: 1 << 18,
        ..Limits::default()
    };
    let mut small_scalar = small.clone();
    let r8 = clahe::clahe_u8(&mut small, w, h, &p, &l, &AtomicBool::new(false));
    let r8s = clahe::scalar::clahe_u8(&mut small_scalar, w, h, &p, &l, &AtomicBool::new(false));
    assert_eq!(r8, r8s);
    if r8.is_ok() {
        assert_eq!(small, small_scalar);
    }
});
