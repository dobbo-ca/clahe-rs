use clahe::{Error, Limits, Params, clahe_u8, clahe_u16};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn image_u8(w: usize, h: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    // A gradient with noise, so regions differ.
    (0..w * h)
        .map(|i| ((i % w) as u64 * 2 + rng(&mut s) % 40).min(255) as u8)
        .collect()
}

/// One entry of the table of region rows, charged to `max_alloc`.
const ROW: usize = size_of::<OnceLock<Vec<u16>>>();

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn one_thread() -> Limits {
    Limits {
        max_threads: 1,
        ..Limits::default()
    }
}

#[test]
fn clip_limit_one_leaves_the_image() {
    let mut img = image_u8(32, 32, 1);
    let before = img.clone();
    let p = Params {
        clip_limit: 1.0,
        regions_x: 4,
        regions_y: 4,
        ..Params::default()
    };
    clahe_u8(&mut img[..], 32, 32, &p, &one_thread(), &no_cancel()).unwrap();
    assert_eq!(img, before);
}

#[test]
fn errors_in_clahe_c_order() {
    let l = one_thread();
    let c = no_cancel();
    let mut img = vec![0u8; 34 * 32];
    let run = |p: Params, img: &mut [u8], w: usize, h: usize| clahe_u8(img, w, h, &p, &l, &c);
    let base = Params {
        regions_x: 4,
        regions_y: 4,
        ..Params::default()
    };
    // Too many regions wins over the size not being a multiple.
    assert_eq!(
        run(
            Params {
                regions_x: 17,
                ..base
            },
            &mut img[..],
            34,
            32
        ),
        Err(Error::TooManyRegions)
    );
    assert_eq!(
        run(
            Params {
                regions_y: 17,
                ..base
            },
            &mut img[..],
            34,
            32
        ),
        Err(Error::TooManyRegions)
    );
    assert_eq!(run(base, &mut img[..], 34, 32), Err(Error::NotMultiple));
    let mut img = vec![0u8; 32 * 32];
    assert_eq!(
        run(Params { max: 256, ..base }, &mut img[..], 32, 32),
        Err(Error::InvalidRange)
    );
    assert_eq!(
        run(
            Params {
                min: 9,
                max: 9,
                ..base
            },
            &mut img[..],
            32,
            32
        ),
        Err(Error::InvalidRange)
    );
    assert_eq!(
        run(
            Params {
                regions_x: 1,
                ..base
            },
            &mut img[..],
            32,
            32
        ),
        Err(Error::TooFewRegions)
    );
    assert_eq!(
        run(
            Params {
                regions_y: 0,
                ..base
            },
            &mut img[..],
            32,
            32
        ),
        Err(Error::TooFewRegions)
    );
    assert_eq!(run(base, &mut img[..], 32, 31), Err(Error::BufferSize));
}

#[test]
fn limits_are_enforced() {
    let c = no_cancel();
    let p = Params {
        regions_x: 4,
        regions_y: 4,
        ..Params::default()
    };
    let mut img = image_u8(64, 64, 2);
    let before = img.clone();
    // The 128 KiB table alone is more than 16 KiB.
    let small = Limits {
        max_alloc: 16 << 10,
        ..one_thread()
    };
    assert_eq!(
        clahe_u8(&mut img[..], 64, 64, &p, &small, &c),
        Err(Error::LimitExceeded)
    );
    let narrow = Limits {
        max_width: 63,
        ..one_thread()
    };
    assert_eq!(
        clahe_u8(&mut img[..], 64, 64, &p, &narrow, &c),
        Err(Error::LimitExceeded)
    );
    let few = Limits {
        max_pixels: 4095,
        ..one_thread()
    };
    assert_eq!(
        clahe_u8(&mut img[..], 64, 64, &p, &few, &c),
        Err(Error::LimitExceeded)
    );
    let regions = Limits {
        max_regions_x: 3,
        ..one_thread()
    };
    assert_eq!(
        clahe_u8(&mut img[..], 64, 64, &p, &regions, &c),
        Err(Error::TooManyRegions)
    );
    assert_eq!(img, before);
    // u16 mappings, their table (4 region rows), one u64 histogram (one thread) and the
    // 65536-entry u16 table.
    let need = 4 * 4 * 128 * 2 + 4 * ROW + 128 * 8 + 65536 * 2;
    let short = Limits {
        max_alloc: need - 1,
        ..one_thread()
    };
    assert_eq!(
        clahe_u8(&mut img[..], 64, 64, &p, &short, &c),
        Err(Error::LimitExceeded)
    );
    assert_eq!(img, before);
    let enough = Limits {
        max_alloc: need,
        ..one_thread()
    };
    clahe_u8(&mut img[..], 64, 64, &p, &enough, &c).unwrap();
}

#[test]
fn cancel_stops_the_call() {
    let p = Params {
        regions_x: 4,
        regions_y: 4,
        ..Params::default()
    };
    for threads in [1, 4] {
        let mut img = image_u8(512, 512, 3);
        let l = Limits {
            max_threads: threads,
            ..Limits::default()
        };
        assert_eq!(
            clahe_u8(&mut img[..], 512, 512, &p, &l, &AtomicBool::new(true)),
            Err(Error::Cancelled)
        );
    }
}

#[test]
fn clip_stall_is_an_error_and_keeps_the_image() {
    // Clip 0.5: each 16-pixel bin limit holds half a region.
    let mut img = image_u8(64, 64, 4);
    let before = img.clone();
    let p = Params {
        regions_x: 2,
        regions_y: 2,
        bins: 4,
        clip_limit: 0.5,
        ..Params::default()
    };
    assert_eq!(
        clahe_u8(&mut img[..], 64, 64, &p, &one_thread(), &no_cancel()),
        Err(Error::ClipStall)
    );
    assert_eq!(img, before);
}

/// 2 x 2 regions of 4080 x 257; each holds every grey value 1..=65535 sixteen times and no 0, so
/// only bin 0 has room at the end. The redistribution took about bins^2 / 2 steps per unit there.
#[test]
fn clip_redistribution_is_not_quadratic_in_bins() {
    let (rw, rh) = (4080, 257); // rw * rh == 16 * 65535
    let (w, h) = (2 * rw, 2 * rh);
    let mut img: Vec<u16> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w % rw, i / w % rh);
            ((y * rw + x) % 65535 + 1) as u16
        })
        .collect();
    let p = Params {
        regions_x: 2,
        regions_y: 2,
        bins: 65536,
        clip_limit: 0.94,
        min: 0,
        max: 65535,
    };
    let t = Instant::now();
    let r = clahe_u16(&mut img, w, h, &p, &one_thread(), &no_cancel());
    assert_eq!(r, Err(Error::ClipStall));
    // Milliseconds now; many seconds before.
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

#[test]
fn output_stays_in_range_and_threads_agree() {
    let mut seed = 77u64;
    for case in 0..200 {
        let nrx = (rng(&mut seed) % 15 + 2) as usize;
        let nry = (rng(&mut seed) % 15 + 2) as usize;
        let (xs, ys) = (
            (rng(&mut seed) % 40 + 1) as usize,
            (rng(&mut seed) % 40 + 1) as usize,
        );
        let (w, h) = (nrx * xs, nry * ys);
        let min = (rng(&mut seed) % 60) as u16;
        let max = min + 1 + (rng(&mut seed) % (255 - u64::from(min))) as u16;
        let bins = [0, 1, 2, 16, 128, 256, 1000][(rng(&mut seed) % 7) as usize];
        let clip = [0.0, 1.5, 2.0, 4.0, 100.0][(rng(&mut seed) % 5) as usize];
        let p = Params {
            regions_x: nrx as u32,
            regions_y: nry as u32,
            bins,
            clip_limit: clip,
            min,
            max,
        };
        let span = u64::from(max - min) + 1;
        let img: Vec<u8> = (0..w * h)
            .map(|_| (u64::from(min) + rng(&mut seed) % span) as u8)
            .collect();
        let mut serial = img.clone();
        let r = clahe_u8(&mut serial, w, h, &p, &one_thread(), &no_cancel());
        if r == Err(Error::ClipStall) {
            continue;
        }
        r.unwrap();
        assert!(
            serial.iter().all(|&v| v >= min as u8 && v <= max as u8),
            "case {case}"
        );
        for threads in [2, 3, 8] {
            let mut par = img.clone();
            // max_pixels is large, so only max_threads and the region rows bound the threads.
            let l = Limits {
                max_threads: threads,
                ..Limits::default()
            };
            clahe_u8(&mut par, w, h, &p, &l, &no_cancel()).unwrap();
            assert_eq!(par, serial, "case {case}, {threads} threads");
        }
    }
}

#[test]
fn threads_agree_on_a_large_image() {
    let (w, h) = (1024, 768);
    let img = image_u8(w, h, 5);
    let p = Params {
        regions_x: 8,
        regions_y: 8,
        ..Params::default()
    };
    let mut serial = img.clone();
    clahe_u8(&mut serial, w, h, &p, &one_thread(), &no_cancel()).unwrap();
    assert_ne!(serial, img);
    for threads in [2, 5, 8, 16] {
        let mut par = img.clone();
        let l = Limits {
            max_threads: threads,
            ..Limits::default()
        };
        clahe_u8(&mut par, w, h, &p, &l, &no_cancel()).unwrap();
        assert_eq!(par, serial, "{threads} threads");
    }
}

#[test]
fn sixteen_bit_full_range() {
    let (w, h) = (256, 256);
    let mut s = 9u64;
    let mut img: Vec<u16> = (0..w * h)
        .map(|i| ((i % w) as u64 * 200 + rng(&mut s) % 9000) as u16)
        .collect();
    let p = Params {
        regions_x: 4,
        regions_y: 4,
        bins: 4096,
        clip_limit: 2.0,
        min: 0,
        max: 65535,
    };
    clahe_u16(&mut img, w, h, &p, &one_thread(), &no_cancel()).unwrap();
    let spread = img.iter().max().unwrap() - img.iter().min().unwrap();
    assert!(spread > 30000, "equalization spreads the values: {spread}");
}

#[test]
fn pixels_outside_the_range_are_clamped_for_classification() {
    let (w, h) = (32, 32);
    let mut img = image_u8(w, h, 6);
    let p = Params {
        regions_x: 2,
        regions_y: 2,
        min: 50,
        max: 100,
        ..Params::default()
    };
    clahe_u8(&mut img, w, h, &p, &one_thread(), &no_cancel()).unwrap();
    assert!(img.iter().all(|&v| (50..=100).contains(&v)));
}

#[test]
fn one_pixel_regions_and_empty_images() {
    let p = Params {
        regions_x: 3,
        regions_y: 2,
        clip_limit: 2.0,
        ..Params::default()
    };
    let mut img = [10u8, 200, 30, 40, 250, 0];
    clahe_u8(&mut img[..], 3, 2, &p, &one_thread(), &no_cancel()).unwrap();
    let mut empty: Vec<u8> = Vec::new();
    clahe_u8(&mut empty, 0, 0, &p, &one_thread(), &no_cancel()).unwrap();
}

#[test]
fn a_tight_budget_lowers_the_threads_not_the_result() {
    let (w, h) = (1024, 768);
    let img = image_u8(w, h, 8);
    let p = Params {
        regions_x: 8,
        regions_y: 8,
        ..Params::default()
    };
    // Exactly one thread's need: 8 * 8 * 128 u16 mappings, their table (8 region rows), one
    // histogram, the lookup table.
    let need = 8 * 8 * 128 * 2 + 8 * ROW + 128 * 8 + 65536 * 2;
    let mut serial = img.clone();
    clahe_u8(&mut serial, w, h, &p, &one_thread(), &no_cancel()).unwrap();
    let mut tight = img.clone();
    let l = Limits {
        max_threads: 8,
        max_alloc: need,
        ..Limits::default()
    };
    clahe_u8(&mut tight, w, h, &p, &l, &no_cancel()).unwrap();
    assert_eq!(tight, serial);
}
