# Rust and React reference build

For the default Rust and WebAssembly build see [native](../native/README.md). This comparison server serves the existing React application. It runs Axum, bundled SQLite and the backup CLI in one executable. The client still builds with Node. The runtime image has no Node or npm dependency. The Python collector, updater and Hermes worker remain separate processes.

## Try it locally

Run from the repository root with Docker and Compose. Use a disposable project name so the experiment has its own volume.

```sh
docker build -f rust/Dockerfile --build-arg REVISION="$(git rev-parse --short HEAD)" -t lumo:bench-rust .
export LUMO_IMAGE=lumo:bench-rust LUMO_PORT=18080 COMPOSE_PROJECT_NAME=lumo-rust-preview
docker compose up -d --wait
```

Open [the local dashboard](http://127.0.0.1:18080/). Enroll the first administrator with the single-use code in `/app/data/setup-code`. On macOS, copy it privately with `docker compose exec -T lumo cat /app/data/setup-code | pbcopy`. Stop with `docker compose down` in the same shell. The named volume survives that command.

Use a separate test installation and synthetic data for comparisons. Back up any existing installation before trying a different image. The [Node reference image](node.Dockerfile) is the baseline for this comparison.

## Runtime contract

- `/lumo` serves the embedded client. `DATA_DIR`, `LUMO_LABEL`, `HOST`, `PORT` and `REVISION` control startup. The container runs as UID 1000, with only `/app/data` writable under Compose.
- The SQLite schema, scrypt settings, cookie, session lifetime and setup file follow the Node version. Admin and standard accounts have separate dashboards. Writes update legacy widgets, integration layouts and layout 3 in one transaction. Follow the [rollback instructions](../docs/DELIVERY.md).
- [Discovery](../docs/DISCOVERY.md), [Watchlist](../docs/WIDGETS.md) and [Ask Hermes](../docs/HERMES-HANDOFF.md) use the existing file formats and ownership rules. The ephemeral Hermes preview key changes on restart. Refresh the preview before submitting again.
- Follow [backup and recovery](../docs/BACKUP.md) with `/lumo backup`. Commands are `create`, `verify` and `restore`. Keep backups private. Restore stages data for the next start. A restore invalidates sign-ins.

## Verify the port

```sh
bash rust/check.sh
```

The check builds the release executable and runs its Rust tests. A disposable Node container then drives the existing tests against a real Rust listener with `LUMO_RUST_BIN=/lumo`. Three Node-only tests that mock the JavaScript clock or file handles are skipped in this mode. Rust unit tests cover freshness at 300,000 and 300,001 ms and snapshot replacement before publication. The reference check `npm run check:reference` continues to run the complete original suite against Node. The browser stage runs the project's Chromium suite. Its standalone Attention component test uses a mock API on both backends.

[Cross-runtime tests](parity.mjs) exercise both directions on disposable data. They compare session continuity, role, layout projections and ETags, labels, telemetry, watchlists and backup round trips. The backup tests also resume an interrupted Node restore in Rust. No test sends a real Hermes request.

For native development on Unix, first run `npm ci --ignore-scripts && npm run build:reference` at the repository root. Then run `LUMO_DIST="$PWD/dist" cargo test --locked --manifest-path rust/Cargo.toml`. Rebuild the executable after changing assets. The Docker build invalidates the embedded client when the frontend changes.

## Compare

```sh
ROUNDS=5 bash rust/compare.sh
```

Docker, Bash, Git and OpenSSL are required. The script builds both images, alternates the order each round and removes all its test containers and anonymous volumes. It leaves `lumo:bench-node` and `lumo:bench-rust` available for retries with `SKIP_BUILD=1`. The two builds must come from the same checkout.

Both servers start with a new volume, create an administrator and a standard member, and restart before login. The [driver](bench.mjs) uses a separate container on the server's loopback interface. The standard member has 64 fictional apps, eight favorites, eight groups and three cards. After 500 warm-up reads, the driver times 1,000 sequential authenticated GETs and drains each response. Eight concurrent loops then make 10,000 GETs total. Finally 100 sequential PUTs alternate the theme using the previous ETag.

RSS and peak RSS are Linux process measurements from `/proc/1/status`. They exclude the load generator and Docker VM. CPU is the change in user and system ticks in `/proc/1/stat` during concurrent reads. Docker's local `.Size` field depends on the image store and does not measure network transfer. The workload excludes asset downloads, browser rendering, proxies and live provider traffic. The original single-user [prototype measurements](prototype-results.csv) are kept separately.

## Full backend results

Both images were built from `5747ba6` for Linux/arm64 with Node 26.15.1 and Rust 1.101.0 (release). The Node runtime, its production Dockerfile and React sources are unchanged from `525b3ca`. The table shows medians of [five paired runs](results.csv). Each p50 and p95 is calculated within a run before taking the median across runs. Image sizes are decimal MB. The Rust executable with the client embedded measured 7.69 MB.

| Measurement | Node | Rust |
| --- | ---: | ---: |
| Local Docker image, MB | 276.98 | 26.30 |
| Server RSS after restart, MiB | 90.62 | 4.76 |
| RSS after warm-up, MiB | 109.63 | 4.97 |
| Peak RSS including login, MiB | 122.48 | 36.65 |
| Login, ms | 264.8 | 266.3 |
| Dashboard GET p50, ms | 0.301 | 0.403 |
| Dashboard GET p95, ms | 0.636 | 0.567 |
| Dashboard GET/s, eight clients | 3,813 | 3,375 |
| Server CPU ms per 1,000 concurrent reads | 190 | 304 |
| Dashboard PUT p50, ms | 5.87 | 5.97 |

Warm RSS fell by about 95% and peak RSS by 70%. Both versions use the same scrypt cost parameters. Allow headroom above the observed peak for concurrent logins.

The single-user prototype served one stored JSON document. The complete implementation reads and reconciles multiple projections and calculates the same ETag as Node. In this workload the median Rust read took an extra 0.102 ms, throughput fell by 11% and CPU per 1,000 reads rose by 60%. Login and save times were similar. Tail timings varied across runs. These results describe the two builds on one machine. They do not measure perceived page speed.

The main runs match the prototype harness, with no explicit Docker CPU, memory or PID limits. In [five more rounds](limited-results.csv), the server container received the Compose limits and restrictions. To reproduce them add `--memory=192m --pids-limit=80 --cap-drop=ALL --security-opt=no-new-privileges:true` to the server's `docker run -d` in [compare.sh](compare.sh). The load generator was unchanged. Node and Rust reached 3,719 and 3,357 reads/s, respectively. Median reads took 0.299 and 0.402 ms, while warm RSS reached 99.13 and 4.95 MiB. The benchmark exercises a member dashboard. It does not time the admin features, backup or collector.

### Trade-offs and verification

The same React build was served by both images. All 16 outputs matched after decoding with identity, gzip and Brotli negotiation. Both images passed the Compose first-run, replacement and recovery exercise. The interoperability tests use synthetic data. Live providers and the external Hermes worker were not involved.

Use `bash rust/check.sh` to test this reference explicitly. The Rust JSON parser rejects lone UTF-16 surrogates, out-of-range numbers and excessive nesting. A malformed value in an otherwise usable discovery file can cause the whole feed to be marked invalid. Use the supported collector format.

A separate [two-round trial](allocator-trial.csv) used `mimalloc` 0.1.52 (default features disabled) as the Rust global allocator on musl, with no other source changes. The executable served 4,873–4,969 reads/s but warm RSS reached 51.2 MiB and peak RSS reached 69.4 MiB. This trial was too short to draw general conclusions. The branch retains the system allocator for the smaller memory footprint.
