# syntax=docker/dockerfile:1

# Cache mounts have one id per stage: BuildKit runs the client and service stages in parallel,
# and two stages sharing one cargo registry or target cache corrupt it ("failed to unpack package").

# Stage 1: the browser client (client/dist), built with wasm-pack and binaryen via client/build.sh.
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS client
# binaryen is pinned (not apt): Debian's v111 breaks the wasm-bindgen externref table, see
# client/install-binaryen.sh.
RUN apt-get update && apt-get install -y --no-install-recommends brotli zstd \
    && rm -rf /var/lib/apt/lists/*
COPY client/install-binaryen.sh /usr/local/bin/install-binaryen.sh
RUN install-binaryen.sh /opt/binaryen
ENV PATH=/opt/binaryen/bin:$PATH
RUN rustup target add wasm32-unknown-unknown
RUN --mount=type=cache,id=client-registry,target=/usr/local/cargo/registry \
    cargo install wasm-pack --version 0.15.2 --locked
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY client ./client
RUN --mount=type=cache,id=client-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=client-target,target=/src/target \
    ./client/build.sh

# Stage 2: the service binary.
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS service
# The release version written into record lines (`rel`). Unset (a local build), the crate version is used.
ARG DETOMATE_RELEASE
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,id=service-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=service-target,target=/src/target \
    cargo build --release --locked -p detomate-service \
    && cp target/release/detomate-service /detomate-service

# Stage 3: network data (iptoasn, DB-IP, RIR files, PeeringDB, AWS/GCP/Azure/Oracle/DigitalOcean/Linode/GitHub Actions/Cloudflare ranges).
# The vpn directory holds the Apple Private Relay and Firefox VPN ranges. No X4BNet lists: they carry
# no licence. The empty list file is for fetch.sh's closing `wc`, which fails under pipefail when
# vpn/*.txt matches nothing.
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS netdata
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates jq \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app/net
COPY demo/data/fetch.sh ./fetch.sh
# Set by release builds: a missing provider list fails the build instead of shipping without it.
ARG FETCH_STRICT
RUN --mount=type=secret,id=github_token,env=GITHUB_TOKEN \
    --mount=type=secret,id=peeringdb_key,env=PEERINGDB_API_KEY \
    mkdir -p vpn && : > vpn/empty.txt && ./fetch.sh && rm fetch.sh
# /data is created here so the nonroot user owns it when a named volume is first mounted over it.
RUN mkdir -p /data/record

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=service /detomate-service /app/detomate-service
COPY --from=client /src/client/dist /app/client/dist
COPY --from=netdata /app/net /app/net
COPY deploy/detomate.prod.toml /app/detomate.toml
COPY deploy/detomate.guard.toml /app/detomate.guard.toml
COPY deploy/detomate.shadow.toml /app/detomate.shadow.toml
COPY --from=netdata --chown=65532:65532 /data /data
USER nonroot:nonroot
EXPOSE 8787
VOLUME ["/data"]
# The runtime image has no shell or curl, so the binary probes itself.
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 CMD ["/app/detomate-service", "healthcheck", "--config", "/app/detomate.toml"]
ENTRYPOINT ["/app/detomate-service"]
CMD ["--config", "/app/detomate.toml"]
