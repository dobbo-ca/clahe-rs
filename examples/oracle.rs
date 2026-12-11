//! The Rust side of the parity test (docs/parity.md): runs CLAHE on every `<name>.case` file of
//! IN and writes OUT/<name>.out (the pixels) or OUT/<name>.err (an error token), as the C oracle
//! tests/parity/c/oracle.c does with clahe.c.
//!
//! cargo run --release --example oracle -- IN OUT [THREADS]   (THREADS 0 or absent: the default)

use clahe::{Error, Limits, Params};
use std::sync::atomic::AtomicBool;
use std::{env, fs, process};

fn token(e: Error) -> &'static str {
    match e {
        Error::TooManyRegions => "too-many-regions",
        Error::NotMultiple => "not-multiple",
        Error::InvalidRange => "invalid-range",
        Error::TooFewRegions => "too-few-regions",
        Error::ClipStall => "clip-stall",
        Error::OutOfMemory => "out-of-memory",
        _ => "other",
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: oracle IN OUT [THREADS]");
        process::exit(2);
    }
    let (input, output) = (&args[1], &args[2]);
    let mut limits = Limits::default();
    if let Some(t) = args
        .get(3)
        .and_then(|t| t.parse().ok())
        .filter(|&t: &usize| t > 0)
    {
        limits.max_threads = t;
    }
    let mut names: Vec<String> = fs::read_dir(input)
        .expect("read input dir")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".case"))
        .collect();
    names.sort();
    for name in &names {
        let data = fs::read(format!("{input}/{name}")).expect("read case");
        let nl = data.iter().position(|&b| b == b'\n').expect("header line");
        let h: Vec<u32> = std::str::from_utf8(&data[..nl])
            .expect("header text")
            .split_whitespace()
            .map(|v| v.parse().expect("header number"))
            .collect();
        let (bits, w, ht) = (h[0], h[1] as usize, h[2] as usize);
        let p = Params {
            min: h[3] as u16,
            max: h[4] as u16,
            regions_x: h[5],
            regions_y: h[6],
            bins: h[7],
            clip_limit: f32::from_bits(h[8]),
        };
        let pixels = &data[nl + 1..];
        let cancel = AtomicBool::new(false);
        let (result, out) = if bits == 8 {
            let mut img = pixels.to_vec();
            let r = clahe::clahe_u8(&mut img, w, ht, &p, &limits, &cancel);
            (r, img)
        } else {
            let mut img: Vec<u16> = pixels
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            let r = clahe::clahe_u16(&mut img, w, ht, &p, &limits, &cancel);
            (r, img.iter().flat_map(|v| v.to_le_bytes()).collect())
        };
        let stem = name.trim_end_matches(".case");
        match result {
            Ok(()) => fs::write(format!("{output}/{stem}.out"), out),
            Err(e) => fs::write(format!("{output}/{stem}.err"), token(e)),
        }
        .expect("write result");
    }
    println!("{} cases", names.len());
}
