FROM --platform=$BUILDPLATFORM node:26-alpine AS web
WORKDIR /build
COPY package*.json ./
RUN npm ci --ignore-scripts --no-fund --no-audit
COPY index.html tsconfig.json ./
COPY src ./src
COPY public ./public
RUN npm run build:reference

FROM --platform=$BUILDPLATFORM node:26-alpine AS runtime-deps
WORKDIR /build
COPY package*.json ./
# Pure JS runtime dependencies only; SQLite is built into the target Node image.
RUN npm ci --omit=dev --ignore-scripts --no-fund --no-audit && ! find node_modules -name '*.node' | grep -q .

FROM node:26-alpine
ARG REVISION
LABEL org.opencontainers.image.revision=$REVISION
WORKDIR /app
RUN mkdir /app/data && chown node:node /app/data && test -n "$REVISION" && printf '%s' "$REVISION" > /app/revision.txt
COPY server.mjs api.mjs discovery.mjs layout.mjs attention.mjs backup.mjs package.json ./
COPY src/storage.mjs ./src/
COPY --from=web /build/dist ./dist
COPY --from=runtime-deps /build/node_modules ./node_modules
ENV UV_THREADPOOL_SIZE=2 HOST=0.0.0.0 DATA_DIR=/app/data
USER node
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=4s --start-period=5s --retries=3 CMD ["node", "-e", "fetch('http://127.0.0.1:8080/healthz').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"]
CMD ["node", "server.mjs"]