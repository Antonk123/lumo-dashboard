# syntax=docker/dockerfile:1
FROM rust:1-alpine AS tools
RUN apk add --no-cache musl-dev ca-certificates perl make
RUN rustup target add wasm32-unknown-unknown
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-cli,target=/cli \
    CARGO_TARGET_DIR=/cli cargo install wasm-bindgen-cli --version 0.2.131 --locked --bin wasm-bindgen -j 4
WORKDIR /work
FROM tools AS build
COPY native native
COPY rust/src rust/src
COPY public public
COPY src src
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-build,target=/target,sharing=locked \
    CARGO_TARGET_DIR=/target CARGO_BUILD_JOBS=4 sh native/build.sh --release && cp /target/release/lumo /lumo

# CI runs the Rust suites with the same assets and toolchain as the release.
FROM build AS unit
RUN --mount=type=cache,id=lumo-native-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-native-build,target=/target,sharing=locked \
    cd native && CARGO_TARGET_DIR=/target CARGO_BUILD_JOBS=4 cargo test --locked --workspace --release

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
