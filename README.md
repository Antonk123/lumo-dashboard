# Lumo

This branch contains the [Rust and WebAssembly edition](native/README.md). It ships the server, dashboard and operator commands in one executable. The [Rust backend with React](rust/README.md) and the original Node app remain available for comparison. The installation instructions below use the published Node image.

A development preview of a self-hosted dashboard built with React, TypeScript, Fastify and SQLite. Add your own HTTP(S) links, organize them by category and pin up to eight favorites. Each account owns its dashboard, theme and widgets. Organize saved shortcuts with **New group**. Favorites and search still reach grouped apps directly. In **Widgets**, add cards from the library, configure each instance, then save. Storage reports free space on the data filesystem and on volumes explicitly published by an operator. See [Widgets and telemetry](docs/WIDGETS.md). The optional [Discovery collector](docs/DISCOVERY.md) reads selected providers outside the web container. No network scans, remote icon requests or provider credentials in the dashboard. Open **Discover** to review suggestions or import a Homepage file. Nothing is added until you confirm.

Use **Settings** for the editable parts of your workspace: apps and groups, favorites, Widget Studio, theme, sources and account. The owner can also edit Watchlist there. Shortcut edits affect only Lumo; source status is read-only and provider access is managed outside the web container. Existing shortcuts to the individual editors still work from Home.

## Run in a fresh cloud workspace

Node 22.18+ or 24, npm and an empty working directory are sufficient after checkout. No VPN, registry login, Docker or home network is needed for app development.

```sh
npm ci --ignore-scripts
npm run check
npm start
# in a second shell
node smoke.mjs http://127.0.0.1:8080 local 'My dashboard'
```

Open `http://127.0.0.1:8080` from the same host. For the browser test, use `npx playwright install chromium` then `npm run test:ui` or set `CHROMIUM` to a local Chrome/Chromium executable. Tests create isolated, disposable data directories.

## First launch

Use the single-use code in `data/setup-code` from the server console to create the administrator. In Compose, open a private terminal on the Docker host and run `docker compose exec lumo cat /app/data/setup-code`. Never share this value, include it in a URL or paste it into a support ticket. The file is removed after enrollment. Sign in with your password from then on. In Account, the administrator can create additional users. There is no password recovery UI yet.

For Docker or remote access, use an HTTPS reverse proxy targeting the loopback binding, with the original `Host` and `Origin` preserved. Plain HTTP sign-in works only when the browser itself uses `localhost` or `127.0.0.1`, for example on the Docker host or through an SSH tunnel. Use a dedicated hostname, keep the deployment private, and do not cache private responses. On iOS, use Safari → Share → Add to Home Screen. Offline mode is a reconnect screen only. Dashboard data is not cached for offline use. Instance sign-in throttling is shared behind a proxy. Dashboard edits from current clients use If-Match: reload after a conflict. Avoid editing from old tabs; legacy saves still replace the complete document.

## Install

You need Docker with Compose. Download [`compose.yaml`](compose.yaml) into an empty directory and start it:

```sh
docker compose up -d --wait
curl -fsS http://127.0.0.1:3187/healthz
docker compose exec lumo cat /app/data/setup-code
```

Open `http://127.0.0.1:3187` on the same host and create the administrator with the setup code. For access from other devices, put an HTTPS reverse proxy in front as described under First launch. Lumo is meant for a private network; do not expose it to the internet.

The image is `ghcr.io/antonk123/lumo-dashboard`. `latest` follows `main` and is the build to install. `edge` follows `dev` and can break. The package is public, so no registry login is needed.

To upgrade, run `docker compose pull && docker compose up -d --wait`. To pin a version, set `LUMO_IMAGE` to the verified digest from a successful Delivery run on `main`:

```sh
export LUMO_IMAGE=ghcr.io/antonk123/lumo-dashboard@sha256:REPLACE_WITH_APPROVED_DIGEST
```

Keep the same Compose project name and volume. `LUMO_LABEL` seeds the display name only when `settings.json` does not exist. Do not store sensitive data in this value. Never delete the volume during upgrade. [Back up](docs/BACKUP.md) first. See [Delivery](docs/DELIVERY.md) for the upgrade and rollback contract.

## Back up

```sh
docker compose exec -T lumo node backup.mjs create > lumo-backup.json.gz
```

The file holds accounts and dashboards, including password hashes, so store it privately and on another machine. [Backup and restore](docs/BACKUP.md) covers verification, scheduling and restoring.

## Feedback and license

Lumo is under development. Open an issue for bugs, questions and ideas; do not include hostnames, addresses, tokens or screenshots of private dashboards. See [CONTRIBUTING.md](CONTRIBUTING.md) to work on the code and [SECURITY.md](SECURITY.md) to report a vulnerability. Released under the [MIT License](LICENSE).
