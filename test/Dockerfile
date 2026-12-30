# Test drivers only. The release executable is mounted read-only by native/check.sh.
FROM node:26-alpine
RUN apk add --no-cache chromium font-noto
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts --no-fund --no-audit
COPY test/*.mjs ./test/
COPY native/contract.mjs ./native/
ENV CHROMIUM=/usr/bin/chromium LUMO_RUST_BIN=/lumo
USER node
