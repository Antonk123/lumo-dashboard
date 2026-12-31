# syntax=docker/dockerfile:1
FROM --platform=$BUILDPLATFORM rust:1-alpine AS tools
RUN apk add --no-cache musl-dev ca-certificates perl make
RUN rustup target add wasm32-unknown-unknown
WORKDIR /work
COPY native/Cargo.lock native/install-bindgen.sh native/
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-cli,target=/cli \
    CARGO_TARGET_DIR=/cli sh native/install-bindgen.sh

FROM tools AS web
COPY native/Cargo.toml native/build.sh native/index.html native/
COPY native/core native/core
COPY native/ui native/ui
# Cargo reads the server member when loading the workspace.
COPY native/server/Cargo.toml native/server/build.rs native/server/
COPY native/server/src/main.rs native/server/src/
COPY public public
COPY src src
# BuildKit may restore sources with older mtimes than a shared Cargo cache.
# Refresh workspace entry points inside the locked build, keeping dependencies cached.
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-build,target=/target,sharing=locked \
    touch native/core/src/lib.rs native/ui/build.rs native/ui/src/lib.rs && \
    CARGO_TARGET_DIR=/target CARGO_BUILD_JOBS=4 sh native/build.sh --web-only

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev ca-certificates perl make
WORKDIR /work
COPY native native
COPY --from=web /work/native/web native/web
WORKDIR /work/native
ARG TARGETARCH
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-server-${TARGETARCH},target=/target,sharing=locked \
    touch core/src/lib.rs ui/build.rs ui/src/lib.rs server/build.rs server/src/main.rs && \
    CARGO_TARGET_DIR=/target CARGO_BUILD_JOBS=4 cargo build --locked --release -p lumo-server && \
    cp /target/release/lumo /lumo

# CI runs the Rust suites with the same assets and toolchain as the release.
FROM build AS unit
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-server-${TARGETARCH},target=/target,sharing=locked \
    touch core/src/lib.rs ui/build.rs ui/src/lib.rs server/build.rs server/src/main.rs && \
    CARGO_TARGET_DIR=/target CARGO_BUILD_JOBS=4 cargo test --locked --workspace --release

FROM alpine:3.25
WORKDIR /app
RUN mkdir data && chown 1000:1000 data
COPY --from=build /lumo /lumo
COPY native/licenses /app/licenses
ARG REVISION=local
LABEL org.opencontainers.image.revision=$REVISION
ENV REVISION=$REVISION HOST=0.0.0.0 DATA_DIR=/app/data
USER 1000:1000
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=4s --start-period=5s --retries=3 CMD wget -q -O /dev/null http://127.0.0.1:8080/healthz || exit 1
CMD ["/lumo","serve"]
