# Build from the repository root with docker build -f rust/Dockerfile .
FROM --platform=$BUILDPLATFORM node:26-alpine AS web
WORKDIR /build
COPY package*.json ./
RUN npm ci --ignore-scripts --no-fund --no-audit
COPY index.html tsconfig.json ./
COPY src ./src
COPY public ./public
RUN npm run build:reference

FROM rust:1-alpine AS build
WORKDIR /work
COPY rust/Cargo.toml rust/Cargo.lock ./
COPY --from=web /build/dist ./dist
COPY rust/src ./src
ENV LUMO_DIST=/work/dist
# include_dir! embeds the client. Rebuild the crate even if only dist changed.
RUN --mount=type=cache,id=lumo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=lumo-target,target=/work/target,sharing=locked \
    touch src/main.rs && cargo test --locked --release && \
    cargo build --locked --release && cp target/release/lumo /lumo

# Optional test runner. Production contains neither runtimes nor test drivers from this stage.
FROM node:26-alpine AS test-base
WORKDIR /app
COPY package*.json ./
RUN npm ci --ignore-scripts --no-fund --no-audit
COPY --from=web /build/dist ./dist
COPY server.mjs api.mjs discovery.mjs layout.mjs attention.mjs backup.mjs ./
COPY src ./src
COPY test ./test
COPY rust/parity.mjs ./rust/
ENV LUMO_RUST_BIN=/lumo
USER node

FROM test-base AS contract
COPY --from=build /lumo /lumo
CMD ["sh","-c","npm run test:reference && node --test rust/parity.mjs"]

FROM test-base AS browser-base
USER root
RUN apk add --no-cache chromium font-noto
ENV CHROMIUM=/usr/bin/chromium
USER node

FROM browser-base AS browser
COPY --from=build /lumo /lumo
CMD ["npm","run","ui:driver"]

FROM alpine:3.25
ARG REVISION=local
LABEL org.opencontainers.image.revision=$REVISION
WORKDIR /app
RUN mkdir data && chown 1000:1000 data
COPY --from=build /lumo /lumo
ENV REVISION=$REVISION HOST=0.0.0.0 DATA_DIR=/app/data
USER 1000:1000
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=4s --start-period=5s --retries=3 CMD wget -q -O /dev/null http://127.0.0.1:8080/healthz || exit 1
CMD ["/lumo"]
