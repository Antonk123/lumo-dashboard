FROM node:24-alpine
ARG REVISION
LABEL org.opencontainers.image.revision=$REVISION
WORKDIR /app
RUN mkdir /app/data && chown node:node /app/data && test -n "$REVISION" && printf '%s' "$REVISION" > /app/revision.txt
COPY server.mjs package.json fold.svg ./
ENV HOST=0.0.0.0 DATA_DIR=/app/data
USER node
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=4s --start-period=5s --retries=3 CMD ["node", "-e", "fetch('http://127.0.0.1:8080/healthz').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"]
CMD ["node", "server.mjs"]
