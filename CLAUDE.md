# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Lumo is a self-hosted dashboard (app launcher plus selected homelab telemetry). React 19 + TypeScript client, Fastify 5 server, SQLite through Node's built-in `node:sqlite`. The UI is English. The repository is public; the GHCR package is public, and there is no numbered stable release.

Read `docs/PROJECT.md` first for the current state and open work, and update it when a change alters either.

## Commands

Node 22.18+ or 24. No Docker, VPN or registry login is needed for app development.

```sh
npm ci --ignore-scripts
npm run build          # tsc --noEmit, then vite build into dist/
npm test               # node --test test/*.test.mjs
npm run check          # build + node --check + npm test (what CI runs first)
npm start              # serves on http://127.0.0.1:8080, data in ./data
node smoke.mjs http://127.0.0.1:8080 local 'My dashboard'   # against a running server
```

- One test file: `node --test test/api.test.mjs`. One test by name: `node --test --test-name-pattern='<regex>' test/api.test.mjs`.
- The server reads `dist/index.html` at startup and registers each built file as an exact route. Anything that calls `createApp` (server tests, all browser tests, `npm start`) needs a current `npm run build` first. There is no Vite dev server or proxy setup and no `vite.config`; the loop is build, then `npm start`.
- Browser tests are plain Node scripts, not `node --test`: `npm run test:ui`, or one at a time such as `node test/attention-ui.mjs`. They need `npx playwright install chromium` or `CHROMIUM=/path/to/chrome`. Set `SHOTS=<dir>` to keep screenshots from `test/browser.mjs`. `test/settings-ui.mjs` runs twice in the suite, the second time with `--draft`.
- Python tools (3.11+, stdlib; the collector also needs `urllib3` 2.x):
  - `python3 tools/test_collector.py`
  - `python3 -B -m unittest discover -s tools -p test_hermes_handoff.py -v`
  - `python3 -B tools/test_reconcile.py`
- There is no lint or format script.
- First launch creates `data/setup-code`; that single-use code enrolls the administrator. Tests create their own temporary data directories.

CI (`.github/workflows/delivery.yml`, job `check`) runs `npm run check`, the three Python suites, `npm run test:ui`, then a Docker build with `ci/smoke.sh`.

## Architecture

### Server (root `*.mjs`, plain ESM, no build step)

- `server.mjs` exports `createApp(directory, revision, label)` and returns the Node HTTP server. It owns `settings.json`, security headers, `/healthz` and static serving. Request paths are never mapped to filenames.
- `api.mjs` registers everything under `/api`: scrypt password auth with a `lumo_session` cookie, rate-limited setup and login, user creation, `/metrics`, `/discovery` and `/dashboard`. It opens `lumo.sqlite` in the data directory.
- `layout.mjs` holds card and group validation and `reconcile`/`project`, which convert between dashboard representations.
- `discovery.mjs` reads and validates `discovery.json`, a snapshot that a separate operator process drops into the data directory. The web app never contacts providers, scans the network or holds provider credentials.
- `backup.mjs` is the `create`/`verify`/`restore` command and the start-up step that puts a staged restore in place. A new file in the data directory that holds user or operator input must be added to its `FILES`; the contract is in `docs/BACKUP.md`.
- `attention.mjs` implements the Watchlist (`attention-watchlist.json`) and the Ask Hermes spool.

### Three dashboard representations

A dashboard is stored three ways so that an older image can still run on the same volume:

| Client request | Storage | Contents |
| --- | --- | --- |
| no `layout` (v0.1) | `dashboards` | apps, favorites, theme, base widgets only |
| `?layout=2` | `integration_layouts` | full widget order including admin-only integration widgets |
| `?layout=3` (current client) | `dashboard_layouts_v3` | widget instances (`cards`) and shortcut `groups` |

`PUT /api/dashboard` compares and writes all three in one `BEGIN IMMEDIATE` transaction. Layout 3 requires `If-Match` with the ETag from the last read and answers `412` on conflict. Legacy saves are reconciled so that an old tab or a rolled-back image cannot silently drop v3-only cards. Any change to the dashboard shape has to keep older images readable; `docs/DELIVERY.md` and `docs/WIDGETS.md` state the rollback contract.

### Roles

Operator telemetry, integration widgets, the discovery feed and the Watchlist are admin-only. `memberCard` and `isBase` in `layout.mjs` decide what a standard account may save. A non-admin must never receive feed or watchlist data.

### Client (`src/`)

A single-page app with no router. `main.tsx` holds the shell, auth screens and the board; the other `.tsx` files are the feature surfaces (Widget Studio, widget deck, Discover, Attention, Settings, Groups). `model.ts` has the `api()` fetch helper and shared types, `studio.ts` the card and telemetry types, `aggregates.ts` pure functions with unit tests. `public/` carries the PWA manifest, service worker and an offline page; dashboard data is not cached offline. Icons are bundled locally (Simple Icons, lucide); the CSP is `default-src 'self'`, so no remote assets or CDNs.

### Ask Hermes handoff

`docs/HERMES-HANDOFF.md` is the contract; read it before changing either side.

- Lumo side (`attention.mjs`, `src/Attention.tsx`): an admin reviews the exact alert preview, then explicitly sends. `POST /api/attention/hermes` binds key and preview bytes with an ephemeral HMAC tag and answers `412` if the preview or snapshot changed. The request goes to `attention-hermes/request.json` only when a fresh `heartbeat.json` exists. One outstanding job, 600 UTF-8 bytes of model text.
- Consumer side (`tools/hermes_handoff.py`): runs outside the web container, claims the request in a durable journal before inference, runs one tool-free Hermes turn and publishes `result.json`. An ambiguous or interrupted claim is settled as failed and is never rerun.
- Raw display names, check IDs, URLs and provider messages must not reach the model text. Aliases come only from the built-in product names and the operator's private `hermes-aliases.json`, never inferred from names. Never add installation-specific names to code, tests or docs.
- Message validation exists on both sides (`validMessage` in `attention.mjs`, the worker's own checks). Keep them in step.

`tools/reconcile.py` is an optional pull-based updater for a Portainer-managed installation; its contract is in `docs/DELIVERY.md`. `tools/collector.py` is the reference exporter for `discovery.json`; the feed schema and limits are in `docs/DISCOVERY.md` and `docs/WIDGETS.md`.

## Container and delivery

- `.dockerignore` is an allowlist and the `Dockerfile` copies server modules by name. A new runtime `.mjs` file must be added to both, or the image starts without it.
- Runtime dependencies must stay pure JavaScript; the build fails if a `.node` binary appears in `node_modules`.
- The container runs with a read-only root filesystem; only `/app/data` is writable.
- Branch flow: work goes to `dev` through a pull request, and `dev` reaches `main` through a pull request once the development build is accepted. `main` is protected (pull request, passing `check`, branch up to date).
- A push to `dev` or `main` builds and publishes a multi-arch image and verifies it by digest. `dev` then moves the `edge` tag, `main` moves `latest`. Installations may follow a tag automatically, and any merge, including a docs-only one, produces a new digest. Treat every merge to either branch as a delivery, not a routine push.
- Development must not depend on any particular machine or home server: everything needed to build, test and release is in this repository and on GitHub-hosted runners. `.devcontainer/` gives a ready cloud workspace. `CONTRIBUTING.md` has the contributor-facing version of these rules.
- Actions are pinned by commit SHA. The repository holds no home credentials, deploy hooks or self-hosted runners; keep it that way.
- The repository is public, and so are its Actions logs and pull request text. Keep examples fictional (`example.test`). Real hostnames, addresses, operator configuration and credentials do not belong in code, tests, docs, commit messages or PR text. Secret scanning with push protection is enabled on GitHub.
