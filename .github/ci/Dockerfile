# CI image: every check runs in a stage of this file, built by BuildKit on the GitHub-hosted runner.
# The crate has no dependencies, so there is no `cargo fetch` layer.
# Every tool is installed in a stage before `COPY . .`, so a new commit does not install it again.
FROM rust:1.100.1-bookworm AS toolchain
# Docker Hub has no rust:1.101 image yet, so rustup installs the compiler.
RUN rustup toolchain install 1.101.0 --profile minimal -c rustfmt,clippy && rustup default 1.101.0
RUN rustup component add rustfmt clippy && rustup target add aarch64-unknown-linux-gnu
WORKDIR /src

FROM toolchain AS src
COPY . .

# The checks run in the build, so a red check fails the build; a rerun of the same source is a
# BuildKit cache hit. The target dir is a cache mount, so it persists across builds.
FROM src AS ci
RUN cargo fmt --check
RUN --mount=type=cache,id=clahe-target,target=/src/target \
    cargo clippy --locked --all-targets -- -D warnings \
    && cargo clippy --locked --all-targets --target aarch64-unknown-linux-gnu -- -D warnings
RUN --mount=type=cache,id=clahe-target,target=/src/target \
    cargo test --locked && CLAHE_SIMD=scalar cargo test --locked \
    && cargo test --locked --release
RUN --mount=type=cache,id=clahe-target,target=/src/target \
    cargo build --locked --release --target aarch64-unknown-linux-gnu

# The arm64 job builds this stage on a native arm64 runner: the whole suite.
FROM src AS arm64
RUN --mount=type=cache,id=clahe-target,target=/src/target \
    cargo test --locked && cargo test --locked --release

# The C oracle: the unchanged clahe.c in a small driver, built for 8-bit (-DBYTE_IMAGE) and 16-bit
# pixels. -ffp-contract=off: no fused multiply-add, so the f32 mapping is the same on every target.
# It copies only tests/parity/c, so the inputs and the C results below are cached until it changes.
FROM debian:bookworm AS c-oracle
RUN apt-get update && apt-get install -y --no-install-recommends gcc libc6-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY tests/parity/c tests/parity/c
RUN cd tests/parity/c && mkdir /out \
    && gcc -O2 -ffp-contract=off -DBYTE_IMAGE -o /out/oracle8 oracle.c \
    && gcc -O2 -ffp-contract=off -o /out/oracle16 oracle.c

# The parity inputs and the C results, as two tars in /c-res.
FROM c-oracle AS c-run
RUN mkdir /in /c-out /c-res \
    && /out/oracle8 -gen /in \
    && /out/oracle8 /in /c-out && /out/oracle16 /in /c-out \
    && tar -cf /c-res/in.tar -C /in . && tar -cf /c-res/c-out.tar -C /c-out . \
    && du -sh /c-res && rm -rf /in /c-out

# Parity: the Rust oracle example on the same inputs, with 1 thread and with the default, against
# the C results (docs/parity.md). /c-res is a rw bind mount, not a COPY after `COPY . .`.
# The parity-arm64 job builds this stage on a native arm64 runner, with the C oracle built there.
FROM src AS parity
RUN --mount=type=cache,id=clahe-target,target=/src/target \
    --mount=type=bind,from=c-run,source=/c-res,target=/c-res,rw \
    mkdir /tmp/in /tmp/c /tmp/rs1 /tmp/rsn \
    && tar -xf /c-res/in.tar -C /tmp/in && tar -xf /c-res/c-out.tar -C /tmp/c \
    && cargo run --locked --release --example oracle -- /tmp/in /tmp/rs1 1 \
    && sh tests/parity/compare.sh /tmp/c /tmp/rs1 \
    && cargo run --locked --release --example oracle -- /tmp/in /tmp/rsn \
    && sh tests/parity/compare.sh /tmp/c /tmp/rsn \
    && rm -rf /tmp/in /tmp/c /tmp/rs1 /tmp/rsn

# Fuzzing (fuzz.yml): nightly and cargo-fuzz, with the targets built into the image. The
# workflow runs it with `docker run`, so a BuildKit cache hit cannot skip the fuzzing.
FROM toolchain AS fuzz-tools
RUN rustup toolchain install nightly --profile minimal \
    && cargo install cargo-fuzz --locked --version 0.13.1

FROM fuzz-tools AS fuzz
COPY . .
RUN cargo +nightly fuzz build --fuzz-dir tests/fuzz

# Benchmark (bench.yml): the C oracle and the Rust bench example in one image.
FROM src AS bench
COPY --from=c-oracle /out/oracle8 /out/oracle16 /usr/local/bin/
RUN --mount=type=cache,id=clahe-target,target=/src/target \
    cargo build --locked --release --example bench && cp target/release/examples/bench /usr/local/bin/bench
