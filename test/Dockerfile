# Test drivers only. The release executable is mounted read-only by native/check.sh.
# `api` is enough for the Node test suites; `browser` adds Chromium for the UI suites.
FROM node:26-alpine AS api
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts --no-fund --no-audit
COPY test/*.mjs ./test/
COPY native/contract.mjs ./native/
ENV LUMO_RUST_BIN=/lumo
USER node

FROM api AS browser
USER root
RUN apk add --no-cache chromium font-noto
ENV CHROMIUM=/usr/bin/chromium
USER node
