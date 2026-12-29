# Lumo with Rust

The Rust server on this branch serves the existing React application. It runs Axum, bundled SQLite and the backup CLI in one executable. The client still builds with Node. The runtime image has no Node or npm dependency. The Python collector, updater and Hermes worker remain separate processes.

## Try it locally

Run from the repository root with Docker and Compose. Use a disposable project name so the experiment has its own volume.

```sh
docker build -f rust/Dockerfile --build-arg REVISION="$(git rev-parse --short HEAD)" -t lumo:bench-rust .
export LUMO_IMAGE=lumo:bench-rust LUMO_PORT=18080 COMPOSE_PROJECT_NAME=lumo-rust-preview
docker compose up -d --wait
```

Open [the local dashboard](http://127.0.0.1:18080/). Enroll the first administrator with the single-use code in `/app/data/setup-code`. On macOS, copy it privately with `docker compose exec -T lumo cat /app/data/setup-code | pbcopy`. Stop with `docker compose down` in the same shell. The named volume survives that command.

Use a separate test installation and synthetic data for comparisons. Back up any existing installation before trying a different image. The published Node images and the root Dockerfile remain the reference.

## Runtime contract

- `/lumo` serves the embedded client. `DATA_DIR`, `LUMO_LABEL`, `HOST`, `PORT` and `REVISION` control startup. The container runs as UID 1000, with only `/app/data` writable under Compose.
- The SQLite schema, scrypt settings, cookie, session lifetime and setup file follow the Node version. Admin and standard accounts have separate dashboards. Writes update legacy widgets, integration layouts and layout 3 in one transaction. Follow the [rollback instructions](../docs/DELIVERY.md).
- [Discovery](../docs/DISCOVERY.md), [Watchlist](../docs/WIDGETS.md) and [Ask Hermes](../docs/HERMES-HANDOFF.md) use the existing file formats and ownership rules. The ephemeral Hermes preview key changes on restart. Refresh the preview before submitting again.
- For [backup and recovery](../docs/BACKUP.md), replace `node backup.mjs` with `/lumo backup` in the container commands. Commands are `create`, `verify` and `restore`. Keep backups private. Restore stages data for the next start. A restore invalidates sign-ins.

## Verify the port

```sh
bash rust/check.sh
```

The check builds the release executable and runs its Rust tests. A disposable Node container then drives the existing tests against a real Rust listener with `LUMO_RUST_BIN=/lumo`. Three Node-only tests that mock the JavaScript clock or file handles are skipped in this mode. Rust unit tests cover freshness at 300,000 and 300,001 ms and snapshot replacement before publication. The normal `npm run check` continues to run the complete original suite against Node. The browser stage runs the project's Chromium suite. Its standalone Attention component test uses a mock API on both backends.

[Cross-runtime tests](parity.mjs) exercise both directions on disposable data. They compare session continuity, role, layout projections and ETags, labels, telemetry, watchlists and backup round trips. The backup tests also resume an interrupted Node restore in Rust. No test sends a real Hermes request.

For native development on Unix, first run `npm ci --ignore-scripts && npm run build` at the repository root. Then run `LUMO_DIST="$PWD/dist" cargo test --locked --manifest-path rust/Cargo.toml`. Rebuild the executable after changing assets. The Docker build invalidates the embedded client when the frontend changes.

## Compare

```sh
ROUNDS=5 bash rust/compare.sh
```

Docker, Bash, Git and OpenSSL are required. The script builds both images, alternates the order each round and removes all its test containers and anonymous volumes. It leaves `lumo:bench-node` and `lumo:bench-rust` available for retries with `SKIP_BUILD=1`. The two builds must come from the same checkout.

Both servers start with a new volume, create an administrator and a standard member, and restart before login. The [driver](bench.mjs) uses a separate container on the server's loopback interface. The standard member has 64 fictional apps, eight favorites, eight groups and three cards. After 500 warm-up reads, the driver times 1,000 sequential authenticated GETs and drains each response. Eight concurrent loops then make 10,000 GETs total. Finally 100 sequential PUTs alternate the theme using the previous ETag.

RSS and peak RSS are Linux process measurements from `/proc/1/status`. They exclude the load generator and Docker VM. CPU is the change in user and system ticks in `/proc/1/stat` during concurrent reads. Docker's local `.Size` field depends on the image store and does not measure network transfer. The workload excludes asset downloads, browser rendering, proxies and live provider traffic. The original single-user [prototype measurements](prototype-results.csv) are kept separately.
