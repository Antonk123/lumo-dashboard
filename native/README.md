# Lumo in Rust

The default Lumo build contains the web server, the rendered UI, static assets and separate operator commands in one executable.

## Try it locally

[Build the local Compose project](../README.md#run-this-checkout) from the repository root. Back up before switching versions. Run one web server per volume.

## Design

- **core** defines the initial session and screen data shared by both compilation targets.
- **server** uses Axum and Tokio. SQLx manages sessions, scrypt authentication and dashboard transactions on SQLite. The app has one dashboard model. Each save also maintains the two legacy projections required for rollback. A bounded cache keeps serialized responses by user and view. A dedicated SQLite reader checks `data_version` before reuse, including after writes by an older version.
- **ui** renders the same Rust views on the server and in the browser. Leptos handles server rendering, hydration and reactive state. Maud produces escaped markup and a small DOM reconciler updates controls in place. The interactive dashboard requires WebAssembly and JavaScript for the generated wasm-bindgen loader. The existing offline service worker, CSS, fonts, artwork and icons preserve the original design.
- The web process has no provider credentials. It reads snapshots published by a separate operator. An authenticated admin event stream announces changes with a refresh signal. Periodic reads and visible-tab refresh also work when streaming is unavailable.
- [Server modules](server/src) implement HTTP policy, backup, discovery snapshot validation and Watchlist logic. Test the [rollback procedure](../docs/DELIVERY.md) on a copy before upgrading.

## Commands

The default is `lumo serve`. The usual `DATA_DIR`, `HOST`, `PORT`, `LUMO_LABEL` and `REVISION` apply. Run `lumo doctor` to check storage, the embedded client and SQLite. Use `lumo backup > backup.gz`, `lumo backup verify < backup.gz` and `lumo restore backup.gz` with private files. Restore stages data for the next start. The [backup contract](../docs/BACKUP.md) also works with `/lumo backup create|verify|restore` in the container.

Run `lumo collect CONFIG DIRECTORY [--interval SECONDS]` outside the web container with the [provider configuration](../docs/DISCOVERY.md) and a writable snapshot directory. Run `lumo hermes` separately to see the required spool, journal and worker arguments. Follow [the handoff protocol](../docs/HERMES-HANDOFF.md). The worker is optional. Update the optional Python [delivery updater](../docs/DELIVERY.md) before switching from the Node image.

## Shortcut logos

The shortcut picker and Discover use local assets. Names ignore punctuation, spaces and case. A matching existing shortcut with the globe or its legacy placeholder (network for Speedtest, film for Tautulli or graph for Fastic) shows the new logo. Older dashboards did not distinguish an explicitly chosen placeholder from a default. Select that symbol again and save to keep it. Other icon choices stay in place.

## Manage administrators

On the Docker host, use the running Rust image after it has opened the database. Replace `USER` with an existing username.

```sh
docker compose exec -T lumo /lumo admin grant USER
docker compose exec -T lumo /lumo admin revoke USER
```

For a standalone build, run `lumo admin grant USER` or `lumo admin revoke USER` as the server user with the same `DATA_DIR`. Granting access leaves other accounts alone. A changed role ends all sessions for that account. The last administrator cannot be revoked. Take a verified [backup](../docs/BACKUP.md) before changing roles. For volumes with multiple administrators, choose a [compatible Rust image](../docs/DELIVERY.md) for rollback.

## Reset a forgotten password

Administrators reset standard accounts in **Settings → Account**. For any account, including the last administrator, run this on the Docker host:

```sh
docker compose exec -T lumo /lumo admin reset-password USER
```

It prints a temporary password and ends all sessions for that account. Sign in and replace it in **Settings → Account**. The server keeps running and dashboards are not changed. For a standalone build, run `lumo admin reset-password USER` as the server user with the same `DATA_DIR`.

## Build and test

On Unix, use Rust with the `wasm32-unknown-unknown` target. The installer reads the wasm-bindgen CLI version from `native/Cargo.lock`. Docker builds the browser bundle once on the build platform and embeds it in the server built for each target platform. Use Node for the test drivers and Chromium for the browser checks. The Docker suite supplies both.

The release build precompresses the WASM module with Brotli quality 11 on the build host. The WASM client uses the browser's URL parser for link validation, normalization and hostname lookup, and Unicode regular expressions for Ask Hermes. Server rendering and API validation use the Rust implementations.

With 64 apps on Linux/arm64 and Edge, the historical browser benchmark measured 293,776 encoded bytes of WASM, JS and CSS for `7911d5d` and 591,516 for `61dc46a`. Both releases had a 110 ms median over five empty-cache loads after warm-up.

```sh
rustup target add wasm32-unknown-unknown
sh native/install-bindgen.sh
sh native/build.sh
cargo test --locked --workspace --manifest-path native/Cargo.toml
npm ci --ignore-scripts
npx playwright install chromium
npm run test:ui

# With Docker
bash native/check.sh
```

Run `sh native/build.sh --web-only` to generate `native/web` on its own.

The Linux check runs the HTTP and backup tests, [compatibility cases](../test/parity.mjs) and [native contracts](contract.mjs) against the release executable. Rust tests cover snapshot identity and timing boundaries. Browser tests cover shortcut validation, hostname search, the Ask Hermes preview, UTF-8 byte limit and input validation.

The comparison tools and original builds used for the measurements below are preserved in Git history at `7e69594`. The current checkout builds only Rust and WebAssembly.

## Three-way comparison

See the [repeat measurement after switching the default build](benchmarks/7599a93/README.md) for updated results. The original measurements below are retained for comparison.

The native image is built from `75ea834`. The two reference images come from `5747ba6` (Node 26 and Rust with the same React client). Docker reports Linux/arm64 for all three. Local image sizes are decimal MB from Docker inspect. The native executable is 15.49 MB including the UI. The benchmark has no explicit container resource limits.

### Server

Each of [five rounds](results.csv) used fresh volumes, rotating order, a member with 64 apps, eight favorites and eight groups, then 500 warm-up reads. The driver timed 1,000 sequential GETs, 10,000 GETs across eight clients and 100 sequential theme changes. The table shows medians across the five per-run measurements. RSS comes from the server process only. CPU counts the server's ticks during concurrent reads.

| Metric | Node + React | Rust + React | Rust + WASM |
| --- | ---: | ---: | ---: |
| Local Docker image, MB | 276.98 | 26.30 | 38.63 |
| RSS after restart, MiB | 90.64 | 4.75 | 6.85 |
| Warm RSS, MiB | 109.13 | 4.95 | 7.42 |
| Peak RSS including login, MiB | 122.52 | 36.64 | 38.62 |
| Login, ms | 262.75 | 260.61 | 267.20 |
| Dashboard GET p50, ms | 0.299 | 0.424 | 0.137 |
| Dashboard GET p95, ms | 0.545 | 0.678 | 0.438 |
| GET/s with eight clients | 3,687 | 3,298 | 8,554 |
| CPU ms per 1,000 concurrent reads | 195 | 315 | 92 |
| Dashboard PUT p50, ms | 6.097 | 6.028 | 6.231 |

The main benchmark repeatedly requests an unchanged dashboard. The native server reuses serialized bytes after checking SQLite's data version. The other servers rebuild the response. The speedup is specific to these implementations and this workload. Login and save times were similar.

A separate [write/read experiment](after-write.csv) isolates that effect. In a disposable copy of the same driver, keep enrollment, seeding and the 500 warm-up GETs, then replace the timed loops with 100 alternating theme PUTs. Immediately after each successful PUT, time two sequential GETs using the same cookie. Check both ETags against that PUT and drain each response. The five-run median of per-run p50s was 0.455 / 0.548 / 0.538 ms on the first read and 0.395 / 0.499 / 0.274 ms on the second, in table order. Node was fastest on the first read after a write. Compare values within each experiment, since the timing and workload differ.

### Browser

[Raw results](client-results.csv) include a warm-up round (0) that is excluded from the medians. A local headless Microsoft Edge browser with a 1440 × 930 viewport loaded an authenticated member dashboard in a fresh context and reloaded it. The timer stops once eight favorite links have layout and are outside the inert server-rendered subtree. This is a readiness indicator, not a timing of the first frame or a measured click. The test uses loopback with no network throttling.

| Metric | Node + React | Rust + React | Rust + WASM |
| --- | ---: | ---: | ---: |
| Empty browser cache, ms | 112 | 117 | 101 |
| Reload, ms | 75 | 89 | 60 |
| CSS, JS and WASM encoded body, kB | 126.4 | 126.4 | 591.3 |

The native client sent about 4.7 times as many bytes of code and styles on an empty browser cache. This figure excludes HTML (including native SSR state), artwork, fonts, headers and API bodies. Cached resources can retain their encoded size on reload. Real network latency, bandwidth, mobile hardware and user data may change the result. Browser memory and live provider traffic were outside this test.

### Verification scope

The candidate passed 84 Rust tests and 70 Linux HTTP, backup and interoperability tests with three Node-only hooks skipped. All six browser invocations were run separately, including native Watchlist scenarios with mocked responses and real Settings navigation. A separate local browser check saved a synthetic monitor through the actual API, reloaded and opened its status. The Docker smoke test covered setup, replacement, backup and restoration after losing a test volume. Provider and Hermes tests used fixtures. No production service was contacted.
