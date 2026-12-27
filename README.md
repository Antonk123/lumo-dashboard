# Lumo

A self-hosted dashboard for apps, services and homelab widgets. **Milestone 0 is a delivery probe, not the dashboard.** It serves a static preview with the release revision, one persistent display setting and a health endpoint. No live integrations, user login or public listening port.

## Run in a fresh cloud workspace

Node 22 or 24, npm and an empty working directory are sufficient after checkout. No VPN, registry login, Docker or home network is needed for app development.

```sh
npm ci --ignore-scripts
npm run check
npm start
# in a second shell
node smoke.mjs http://127.0.0.1:8080 local 'My dashboard'
```

## Install an approved build

Use Docker Compose with the included `compose.yaml`. Use the **verified digest** from a successful Delivery run. Until the GHCR package is public, sign in with read-only package access on the target first. No on-host build or CI callback to the target is needed.

```sh
export LUMO_IMAGE=ghcr.io/antonk123/lumo-dashboard@sha256:REPLACE_WITH_APPROVED_DIGEST
docker compose pull
docker compose up --wait --no-build
curl -fsS http://127.0.0.1:3187/healthz
```

Keep the same Compose project name and volume. `LUMO_LABEL` seeds the display name only when `settings.json` does not exist. Do not store sensitive data in this value. Never delete the volume during upgrade. See [Delivery](docs/DELIVERY.md) before any deployment.
