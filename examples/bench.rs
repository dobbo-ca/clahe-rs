//! The Rust side of the bench (docs/benchmarks.md): the same images and parameters as
//! `oracle -bench` in tests/parity/c/oracle.c, best of 7 runs, in ms.
//!
//! cargo run --release --example bench -- [THREADS]   (prints "<name> <ms>" per image; no THREADS:
//! the default of `Limits`)

use clahe::{Limits, Params};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn image(w: usize, h: usize, max: u64) -> Vec<u16> {
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    (0..w * h)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let (x, y) = ((i % w) as u64, (i / w) as u64);
            let (w, h) = (w as u64, h as u64);
            ((x * (max + 1) / w / 2 + y * (max + 1) / h / 4 + s % (max / 4 + 1)) % (max + 1)) as u16
        })
        .collect()
}

fn best_of_7(mut run: impl FnMut() -> f64) -> f64 {
    (0..7).map(|_| run()).fold(f64::MAX, f64::min)
}

fn main() {
    let default = Limits::default().max_threads;
    let threads: usize = std::env::args()
        .nth(1)
        .and_then(|t| t.parse().ok())
        .unwrap_or(default);
    let limits = Limits {
        max_threads: threads,
        ..Limits::default()
    };
    let cancel = AtomicBool::new(false);
    let cases: [(&str, usize, u16, u32, u32, f32); 4] = [
        ("u8-2048x2048-8x8", 2048, 255, 8, 256, 2.0),
        ("u8-4096x4096-16x16", 4096, 255, 16, 128, 3.0),
        ("u12-2048x2048-8x8", 2048, 4095, 8, 4096, 2.0),
        ("u12-4096x4096-16x16", 4096, 4095, 16, 1024, 3.0),
    ];
    for (name, size, max, nr, bins, clip) in cases {
        let p = Params {
            regions_x: nr,
            regions_y: nr,
            bins,
            clip_limit: clip,
            min: 0,
            max,
        };
        let src = image(size, size, u64::from(max));
        let ms = if max <= 255 {
            let src: Vec<u8> = src.iter().map(|&v| v as u8).collect();
            best_of_7(|| {
                let mut img = src.clone();
                let t = Instant::now();
                clahe::clahe_u8(&mut img, size, size, &p, &limits, &cancel).unwrap();
                t.elapsed().as_secs_f64() * 1e3
            })
        } else {
            best_of_7(|| {
                let mut img = src.clone();
                let t = Instant::now();
                clahe::clahe_u16(&mut img, size, size, &p, &limits, &cancel).unwrap();
                t.elapsed().as_secs_f64() * 1e3
            })
        };
        println!("{name} {ms:.3}");
    }
}
