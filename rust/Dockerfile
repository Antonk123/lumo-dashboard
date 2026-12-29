# Use the actual Node image under test to guarantee identical React assets.
ARG WEB_IMAGE=lumo:bench-node
FROM ${WEB_IMAGE} AS web
FROM rust:1-alpine AS build
WORKDIR /work
COPY Cargo.toml Cargo.lock ./
COPY --from=web /app/dist ./dist
COPY src ./src
ENV LUMO_DIST=/work/dist
# include_dir! embeds the web build. Recompile this crate even when only dist changes.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/work/target \
    touch src/main.rs && cargo test --locked --release && \
    cargo build --locked --release && cp target/release/lumo-prototype /lumo

FROM alpine:3.25
RUN mkdir /lab && chown 1000:1000 /lab
COPY --from=build /lumo /lumo
USER 1000:1000
WORKDIR /lab
ENV LUMO_LAB_CONTAINER=1
EXPOSE 8080
CMD ["/lumo"]
