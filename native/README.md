# Lumo in Rust

An experimental, self-hosted dashboard. The executable contains the web server, the rendered UI, static assets and separate operator commands. Production delivery and the root Dockerfile still use Node. Use synthetic data or a copy of an installation for evaluation.

## Try it locally

Run from the repository root with Docker and Compose.

```sh
docker build -f native/Dockerfile --build-arg REVISION="$(git rev-parse --short HEAD)" -t lumo:bench-native .
export LUMO_IMAGE=lumo:bench-native LUMO_PORT=18081 COMPOSE_PROJECT_NAME=lumo-native-preview
docker compose up -d --wait
```

Open [Lumo](http://127.0.0.1:18081/). The one-use setup code is in `/app/data/setup-code`. On macOS, copy it privately with `docker compose exec -T lumo cat /app/data/setup-code | pbcopy`. Stop with `docker compose down` in the same shell. The project volume survives. Back up before switching versions. Run one web server per volume.

## Design

- **core** defines the initial session and screen data shared by both compilation targets.
- **server** uses Axum and Tokio. SQLx manages sessions, scrypt authentication and dashboard transactions on SQLite. The app has one dashboard model. Each save also maintains the two legacy projections required for rollback. A bounded cache keeps serialized responses by user and view. A dedicated SQLite reader checks `data_version` before reuse, including after writes by an older version.
- **ui** renders the same Rust views on the server and in the browser. Leptos handles server rendering, hydration and reactive state. Maud produces escaped markup and a small DOM reconciler updates controls in place. The interactive dashboard requires WebAssembly and JavaScript for the generated wasm-bindgen loader. The existing offline service worker, CSS, fonts, artwork and icons preserve the original design. No React or npm build runs in the native image.
- The web process has no provider credentials. It reads snapshots published by a separate operator. An authenticated admin event stream announces changes with a refresh signal. Periodic reads and visible-tab refresh also work when streaming is unavailable.
- The two Rust targets share HTTP policy, backup, discovery snapshot validation and Watchlist logic in [rust/src](../rust/src). They can read each other's databases and backups. Test the [rollback procedure](../docs/DELIVERY.md) on a copy before any deployment.

## Commands

The default is `lumo serve`. The usual `DATA_DIR`, `HOST`, `PORT`, `LUMO_LABEL` and `REVISION` apply. Run `lumo doctor` to check storage, the embedded client and SQLite. Use `lumo backup > backup.gz`, `lumo backup verify < backup.gz` and `lumo restore backup.gz` with private files. Restore stages data for the next start. The [backup contract](../docs/BACKUP.md) also works with `/lumo backup create|verify|restore` in the container.

Run `lumo collect CONFIG DIRECTORY [--interval SECONDS]` outside the web container with the [provider configuration](../docs/DISCOVERY.md) and a writable snapshot directory. Run `lumo hermes` separately to see the required spool, journal and worker arguments. Follow [the handoff protocol](../docs/HERMES-HANDOFF.md). The worker is optional. The existing Python delivery updater is specific to the published Node image.

## Build and test

On Unix, use Rust with the wasm32-unknown-unknown target and the wasm-bindgen CLI matching Cargo.lock. Docker handles these tools for the release image. Node and Chromium are only required for the comparative tests.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131 --locked --bin wasm-bindgen
sh native/build.sh
cargo test --locked --workspace --manifest-path native/Cargo.toml
npm ci --ignore-scripts
npm run build
npx playwright install chromium
LUMO_RUST_BIN="$PWD/native/target/debug/lumo" LUMO_NATIVE_UI=1 npm run test:ui
bash native/check.sh
bash native/compare.sh
```

The Linux check runs the HTTP and backup tests, [cross-runtime cases](../rust/parity.mjs) and [native contracts](contract.mjs) against the release executable. Three tests that monkey-patch Node's clock and filesystem are Node-only. The Rust suite exercises the corresponding snapshot and timing checks. The native Watchlist test exercises the real app and uses the Settings suite for navigation in place of React component hooks.

The comparison rebuilds both reference images from Git commit `5747ba6` and the native image from this checkout. It requires local Git history. With the three images already built, use `SKIP_BUILD=1 ROUNDS=5 bash native/compare.sh`. The [load generator](../rust/bench.mjs) is unchanged. No production data is used.
