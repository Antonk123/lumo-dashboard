# Lumo

Lumo is a self-hosted start page for people who run services at home. You add your own app links, sort them into categories and groups, pin favorites and arrange widgets, and each account gets its own dashboard. It can also show selected status from services you already run, but it does not replace their own tools. It is built for a private network and is not meant to be exposed to the internet. It does not scan your network, fetch icons from other sites or keep provider credentials in the web process.

It is [built in Rust and WebAssembly](native/README.md), stores its data in SQLite and ships as one container image for amd64 and arm64. The interface is in English, and the browser needs JavaScript and WebAssembly. Lumo is under development.

## Screenshots

An example dashboard on a plain installation, with fictional addresses and none of the optional parts described below. [`test/demo-shots.mjs`](test/demo-shots.mjs) regenerates these images.

![Lumo home on a desktop screen in the dark theme with count, clock and storage widgets, eight favorites, category filters, three app groups and app cards](docs/img/home-desktop.webp)

Home on a desktop screen, with widgets, favorites, groups and apps.

<img src="docs/img/home-phone.webp" width="300" alt="Lumo home at phone width in the light theme with a clock, a storage widget, eight favorite apps and bottom navigation">

Home at phone width in the light theme, with the storage widget and favorites.

![Lumo settings listing apps with their addresses, categories and favorite stars](docs/img/settings-desktop.webp)

Settings, under Apps & groups, where you add and edit apps and pin favorites.

![Lumo Discover dialog with links read from a Homepage services.yaml, three of them selected to add](docs/img/discover-desktop.webp)

Moving from Homepage: choose your `services.yaml`, review the links and add the ones you want.

## Quick start

You need Docker with Compose. Download [`compose.yaml`](compose.yaml) into an empty directory and start it:

```sh
docker compose up -d --wait
curl -fsS http://127.0.0.1:3187/healthz
docker compose exec lumo cat /app/data/setup-code
```

The image is `ghcr.io/antonk123/lumo-dashboard`. `latest` follows `main` and is the build to install. `edge` follows `dev`, is built for amd64 only and can break. The package is public, so no registry login is needed.

## First launch

Open `http://127.0.0.1:3187` on the Docker host and create the administrator with the single-use setup code from `data/setup-code`. The last command above prints it. Read it privately. Never share this value, include it in a URL or paste it into a support ticket. The file is removed after enrollment. Sign in with your password from then on.

Then add apps with **Add app**, or open **Discover** to import a Homepage `services.yaml`. Nothing is added until you confirm.

## Configuration

Set these as environment variables, or in a `.env` file next to `compose.yaml` so that later commands keep them.

| Variable | Default | Purpose |
| --- | --- | --- |
| `LUMO_PORT` | `3187` | Port on the Docker host, bound to `127.0.0.1` only |
| `LUMO_LABEL` | `My dashboard` | Seeds the display name, only when `settings.json` does not exist yet. Do not store sensitive data in it |
| `LUMO_IMAGE` | `ghcr.io/antonk123/lumo-dashboard:latest` | The image to run |

### Access from other devices

Put an HTTPS reverse proxy in front of the loopback port and keep the original `Host` and `Origin` headers. Plain HTTP sign-in works only when the browser itself uses `localhost` or `127.0.0.1`, for example on the Docker host or through an SSH tunnel.

Use a dedicated hostname, keep the deployment private and do not cache private responses. The proxy must accept request bodies up to 1 MiB. Sign-in throttling is shared by everyone behind the proxy.

### iPhone and iPad

Open Lumo in Safari and choose Share, then Add to Home Screen. Offline mode is a reconnect screen only. Dashboard data is not cached for offline use.

## Upgrade and pin a version

[Back up](docs/BACKUP.md) first, then run:

```sh
docker compose pull && docker compose up -d --wait
```

Keep the same Compose project name and volume. Never delete the volume during an upgrade. After upgrading, reload open tabs and avoid editing from old ones, because an old client can replace the whole dashboard when it saves. If Lumo reports a conflict, reload before editing again.

To pin a version, set `LUMO_IMAGE` to the verified digest from a successful Delivery run on `main`:

```sh
export LUMO_IMAGE=ghcr.io/antonk123/lumo-dashboard@sha256:REPLACE_WITH_APPROVED_DIGEST
```

You can instead pin a numbered release by its tag, such as `ghcr.io/antonk123/lumo-dashboard:0.5.0` for release 0.5.0. Each release note also gives the image digest.

Images published after release 0.5.0 carry a signed build attestation. With the [GitHub CLI](https://cli.github.com/) you can check that an image was built by this repository's workflow before you run it:

```sh
gh attestation verify oci://ghcr.io/antonk123/lumo-dashboard:latest --repo Antonk123/lumo-dashboard
```

Before rolling back to an earlier image, read the upgrade and rollback contract in [Delivery](docs/DELIVERY.md).

## Back up and restore

Run this from the Compose project directory:

```sh
docker compose exec -T lumo /lumo backup create > lumo-backup.json.gz
```

The file holds accounts and dashboards, including password hashes, so store it privately and on another machine. [Backup and restore](docs/BACKUP.md) covers verification, scheduling and restoring. For the local build described below, add `-f compose.local.yaml` after `docker compose`.

**Export dashboard** under **Settings → Dashboard** is not a replacement for `/lumo backup`: the file is a copy of [one account's dashboard](docs/WIDGETS.md#export-and-import-a-dashboard) only.

## Optional parts

Lumo works without any of these. All three are for administrators.

- **Discovery collector (optional).** A separate program that you run outside the web container reads selected providers and writes a snapshot with app suggestions, status and some widget readings. Other widgets need your own feed adapter. See [Discovery](docs/DISCOVERY.md) and [Widgets and telemetry](docs/WIDGETS.md).
- **Watchlist (optional).** Choose up to 24 monitors, volumes and backup checks to follow under **Needs attention**. See [Needs attention](docs/WIDGETS.md#needs-attention).
- **Ask Hermes handoff (optional, off by default).** Review a question about a watched check and send it to a Hermes worker that you operate. The text goes to the model provider that Hermes is configured to use. See [Hermes handoff](docs/HERMES-HANDOFF.md).

## Accounts

The account created with the setup code is an administrator. Administrators can create standard accounts in **Settings → Account**. Each account has its own dashboard, theme and widgets. Standard accounts do not receive operator telemetry, the discovery feed or the Watchlist. The host operator can [grant or revoke administrator access](native/README.md#manage-administrators) for existing accounts.

Everyone can change their own password and sign out other browsers in **Settings → Account**. Administrators can reset the password of a standard account or delete it there. Deleting an account also deletes its dashboard. If an administrator forgets theirs, [reset it from the host](native/README.md#reset-a-forgotten-password).

## Run this checkout

From the repository root, build the local image with Docker Compose. This uses the `lumo-local` project and a separate data volume. Use a fresh shell without a Compose project override. Building locally leaves the published `latest` and `edge` tags unchanged.

```sh
export LUMO_PORT=18081
docker compose -f compose.local.yaml up -d --build --wait
docker compose -f compose.local.yaml exec lumo cat /app/data/setup-code
```

Open [Lumo on this host](http://127.0.0.1:18081/). Stop it with `docker compose -f compose.local.yaml down`. Your local data survives. For a build without Docker, see [Contributing](CONTRIBUTING.md).

## Support

Lumo is a hobby project maintained in spare time.

- Report bugs and suggest improvements as issues on GitHub. Do not include hostnames, addresses, tokens or screenshots of private dashboards.
- There is no guaranteed response time.
- Only the latest release receives fixes.
- Report a security problem privately, as [SECURITY.md](SECURITY.md) describes, and not as a public issue.

## Contributing, security and license

Issues are also the place for questions and ideas. See [CONTRIBUTING.md](CONTRIBUTING.md) to work on the code and [SECURITY.md](SECURITY.md) to report a vulnerability. Released under the [MIT License](LICENSE).
