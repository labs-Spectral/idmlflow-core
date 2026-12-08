# Cargo includes the compiler host in build-script and proc-macro identities,
# which also affect their wasm32 dependants. build-wasm.mjs selects linux/amd64.
FROM rust:1.93.1-slim-bookworm@sha256:5b9332190bb3b9ece73b810cd1f1e9f06343b294ce184bcb067f0747d7d333ea AS compiler
WORKDIR /idmlflow/rust
COPY rust-toolchain.toml ./
RUN rustup show active-toolchain && rustup target list --installed | grep -Fx wasm32-unknown-unknown
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo fetch --locked
ENV RUSTFLAGS="--remap-path-prefix=/idmlflow=/idmlflow --remap-path-prefix=/usr/local/cargo=/cargo"
RUN --network=none cargo build --locked --offline --release --target wasm32-unknown-unknown -p idmlflow-wasm

FROM scratch
COPY --from=compiler /idmlflow/rust/target/wasm32-unknown-unknown/release/idmlflow_wasm.wasm /
