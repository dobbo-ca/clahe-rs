//! The OS refuses worker threads. A huge `RUST_MIN_STACK` makes it do so; std reads it once per
//! process, so the test runs itself again in a child.

use clahe::{Limits, Params, clahe_u8};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

#[test]
fn a_refused_thread_does_not_stop_the_call() {
    if std::env::var_os("CLAHE_SPAWN_CHILD").is_some() {
        let (w, h) = (1024, 1024);
        let src: Vec<u8> = (0..w * h).map(|i| (i % 251) as u8).collect();
        let run = |img: &mut [u8], max_threads| {
            let l = Limits {
                max_threads,
                ..Limits::default()
            };
            clahe_u8(img, w, h, &Params::default(), &l, &AtomicBool::new(false))
        };
        let (mut serial, mut threaded) = (src.clone(), src);
        assert_eq!(run(&mut serial, 1), Ok(()));
        assert_eq!(run(&mut threaded, 8), Ok(()));
        assert!(serial == threaded);
        return;
    }
    // 40 TB: some systems give a few such stacks and then refuse. 1 EiB: none gives one.
    for stack in [40u64 * 1000 * 1000 * 1000 * 1000, 1 << 60] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--test-threads=1", "--nocapture"])
            .env("CLAHE_SPAWN_CHILD", "1")
            .env("RUST_MIN_STACK", stack.to_string())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("RUST_MIN_STACK={stack}: the call did not return");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "RUST_MIN_STACK={stack}: {status}");
    }
}
