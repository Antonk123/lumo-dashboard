# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Lumo is a self-hosted dashboard (app launcher plus selected homelab telemetry). The Rust workspace under `native/` builds the Axum server, SQLite storage and Leptos dashboard with WebAssembly. The UI is English. The repository is public; the GHCR package is public, and there is no numbered stable release.

Read `docs/PROJECT.md` first for the current state and open work, and update it when a change alters either.

## Commands

Run from the root. See `native/README.md` for rustup, wasm32 and the matching wasm-bindgen version. The Docker path needs no host Rust or Node installation.

```sh
LUMO_PORT=18081 docker compose -f compose.local.yaml up -d --wait --build
bash native/check.sh  # Docker release, Rust tests, API, rollback and Chromium
```

Local Unix development with the Rust toolchain and Node 22.18+ for test drivers and npm shortcuts:

```sh
npm run build          # sh native/build.sh
npm test               # Rust workspace, after building web assets
npm start              # http://127.0.0.1:8080, data in ./data
node smoke.mjs http://127.0.0.1:8080 local 'My dashboard'
```

- Rebuild after changing source or assets. For browser tests run `npm ci --ignore-scripts`, install Chromium via `npx playwright install chromium` or set `CHROMIUM`, then run `npm run test:ui`. Set `SHOTS=<dir>` to keep screenshots from `test/browser.mjs`.
- `npm run check` wraps `bash native/check.sh`. The test container runs HTTP and UI tests against the mounted Rust binary. For a single local test set `LUMO_RUST_BIN` to an absolute path and run `node --test test/api.test.mjs` on Linux.
- Python tools (3.11+, stdlib; the collector also needs `urllib3` 2.x):
  - `python3 tools/test_collector.py`
  - `python3 -B -m unittest discover -s tools -p test_hermes_handoff.py -v`
  - `python3 -B tools/test_reconcile.py`
- There is no lint or format script.
- First launch creates `data/setup-code`; that single-use code enrolls the administrator. Tests create their own temporary data directories.

CI (`.github/workflows/delivery.yml`) runs the Python tests, builds the root image and uses that image for the Docker suite and `ci/smoke.sh`. `NATIVE_UI=skip` limits `native/check.sh` to the API suites.

## Architecture

### Server (`native/server/src/`)

- `main.rs` selects an explicit command. `server.rs` owns the Axum app, settings, security headers, health and embedded files. `auth.rs` handles accounts, scrypt, sessions and rate limits. `dashboard.rs` validates layouts, reconciles projections and manages SQLite transactions. `updates.rs` handles feed change notifications.
- `schema.rs` owns the SQLite tables and the schema version. Change the schema only by adding a step there; `docs/DELIVERY.md` says when a step is compatible with older images.
- Server code in `native/server/src/` includes HTTP policy, discovery parsing, Watchlist and backup. A new persistent file with user or operator input requires a review of `native/server/src/backup.rs` and `docs/BACKUP.md`.
- The web process reads snapshots from disk. It never contacts providers, scans the network or holds provider credentials. Keep `collect` and `hermes` separate operator processes.
- The release build uses only the Rust workspace and its static assets. Node runs test drivers and npm shortcuts. Keep test tooling out of the web image.

### Three dashboard representations

A dashboard is stored three ways so that an older image can still run on the same volume:

| Client request | Storage | Contents |
| --- | --- | --- |
| no `layout` (v0.1) | `dashboards` | apps, favorites, theme, base widgets only |
| `?layout=2` | `integration_layouts` | full widget order including admin-only integration widgets |
| `?layout=3` (current client) | `dashboard_layouts_v3` | widget instances (`cards`) and shortcut `groups` |

`PUT /api/dashboard` compares and writes all three in one `BEGIN IMMEDIATE` transaction. Layout 3 requires `If-Match` with the ETag from the last read and answers `412` on conflict. Legacy saves are reconciled so that an old tab or a rolled-back image cannot silently drop v3-only cards. Any change to the dashboard shape has to keep older images readable; `docs/DELIVERY.md` and `docs/WIDGETS.md` state the rollback contract.

### Roles

Operator telemetry, integration widgets, the discovery feed and the Watchlist are admin-only. `member_card` and `is_base` in `native/server/src/dashboard.rs` decide what a standard account may save. A non-admin must never receive feed or watchlist data.

### Client (`native/ui/src/`)

Leptos renders on the server and hydrates in the browser. Shared session and screen data lives in `native/core`. Maud escapes markup and the DOM reconciler updates controls in place. `native/build.sh` bundles wasm-bindgen output, CSS from `src/` and local assets from `public/` for embedding. Keep icons, fonts and other assets local and the CSP restrictive. The PWA has a reconnect page. Do not cache dashboard data offline.

### Ask Hermes handoff

`docs/HERMES-HANDOFF.md` is the contract; read it before changing either side.

- Lumo side (`native/server/src/attention/`, `native/ui/src/attention.rs`): an admin reviews the exact alert preview, then explicitly sends. `POST /api/attention/hermes` binds key and preview bytes with an ephemeral HMAC tag and answers `412` if the preview or snapshot changed. The request goes to `attention-hermes/request.json` only when a fresh `heartbeat.json` exists. One outstanding job, 600 UTF-8 bytes of model text.
- Consumer side (`native/server/src/hermes.rs` or `tools/hermes_handoff.py`): runs outside the web container, claims the request in a durable journal before inference, runs one tool-free Hermes turn and publishes `result.json`. An ambiguous or interrupted claim is settled as failed and is never rerun.
- Raw display names, check IDs, URLs and provider messages must not reach the model text. Aliases come only from the built-in product names and the operator's private `hermes-aliases.json`, never inferred from names. Never add installation-specific names to code, tests or docs.
- Message validation exists on both sides (`valid_message` in `native/server/src/attention/mod.rs`, the worker's own checks). Keep them in step.

`tools/reconcile.py` is an optional pull-based updater for a Portainer-managed installation; its contract is in `docs/DELIVERY.md`. `native/server/src/collector.rs` and `tools/collector.py` are exporters for `discovery.json`; the feed schema and limits are in `docs/DISCOVERY.md` and `docs/WIDGETS.md`.

## How agents deliver a change

This applies to every agent working for the maintainer in this repository. It is specific to Lumo.

`dev` means the development branch and the development environment. `main` means the production branch and the production environment. Use `edge`, `latest` and other image tag names only where a technical explanation needs them.

When the maintainer orders a change, own the whole task without waiting to be asked how it is going:

1. Investigate and implement the change.
2. Run the relevant local tests.
3. Review the diff.
4. Commit and push to `dev`. No pull request, unless the change is large or risky or runs in parallel with other work. Never force-push.
5. Watch the GitHub Actions run until it has finished.
6. If it fails, find the cause and fix it, or re-run it with a stated reason. A test that fails at random is a defect to fix.
7. Check that the development environment runs the pushed commit.
8. Verify the actual behaviour there.
9. Clean up branches, temporary files and test environments.
10. Report what was implemented, tested, pushed, deployed and verified.

Do not end the work while a run it depends on is still going. Continue with independent work while tests and builds run. Routine technical steps that are part of the task need no approval. Report a real obstacle that needs the maintainer's decision at once.

A release to `main` needs the maintainer's explicit approval each time. Then carry out the whole release: the pull request from `dev`, the merge, the check that production runs it, and a fast-forward of `dev` to the merge commit on `main`. Open no pull request to bring `main` back into `dev`.

## Container and delivery

- The root Dockerfile builds `/lumo` with the client embedded. Check the `.dockerignore` allowlist when adding source directories or assets. The test driver uses `test/Dockerfile.dockerignore`.
- The container runs with a read-only root filesystem; only `/app/data` is writable.
- Branch flow: the maintainer pushes work directly to `dev`, or uses a pull request for a larger or riskier change. Outside contributions come as pull requests against `dev`. `dev` is protected only against force-push and deletion, so a pushed commit that fails the tests stays on the branch and has to be fixed by a new commit; it is not published. `dev` reaches `main` through a pull request once the development build is accepted. `main` is protected (pull request, passing `check`, branch up to date).
- A push to `dev` runs the fast tests (Python tools, Rust, release API) and builds an amd64 image beside them. A pull request runs every test. A push to `main` of a tree that a pull request run already tested repeats no test and builds both platforms. Only a passing run publishes, and the image is verified by digest; `dev` then moves the `edge` tag, `main` moves `latest`. A change that touches only the files listed in `ci/docs-only.sh` builds nothing; add a path there only if no build or test reads it. The nightly workflow runs every test against `dev`. `docs/DELIVERY.md` has the details. Installations may follow a tag automatically, so treat every push that builds as a delivery.
- Development must not depend on any particular machine or home server: everything needed to build, test and release is in this repository and on GitHub-hosted runners. `.devcontainer/` gives a ready cloud workspace. `CONTRIBUTING.md` has the contributor-facing version of these rules.
- Actions are pinned by commit SHA. The repository holds no home credentials, deploy hooks or self-hosted runners; keep it that way.
- The repository is public, and so are its Actions logs and pull request text. Keep examples fictional (`example.test`). Real hostnames, addresses, operator configuration and credentials do not belong in code, tests, docs, commit messages or PR text. Secret scanning with push protection is enabled on GitHub.
