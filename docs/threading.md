# Threading

One `std::thread::scope` per call; safe Rust only.

- The image is split into bands of whole region rows, one band per thread, as even as possible.
- Phase 1: each thread makes the mappings of its region rows. These read only its own band. Each
  region row's mappings go into a `OnceLock`.
- A `Barrier`. Every thread reaches it, also after an error or a cancel, so none waits forever.
- Phase 2: each thread interpolates its own rows in place. A row needs the mappings of at most
  the region row above and below, which it reads from the `OnceLock`s.

Thread count: `min(max_threads, regions_y, pixels / 65536)`, at least 1. `max_threads = 1` (or
an image under 128 Ki pixels) runs on the calling thread and spawns nothing. If the OS refuses a
thread, the call continues with the threads it has. The output is
identical for every thread count: `tests/clahe.rs` checks 1, 2, 3, 5, 8 and 16 threads, the
parity job runs the C inputs with 1 thread and with the default, and the fuzz target compares 1
and 3 threads.

There is no shared thread pool: the bench decides if the spawn cost matters.
