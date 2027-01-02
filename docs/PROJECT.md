# Project status

This file is the shared starting point for anyone picking the project up, on any machine or in a cloud workspace. Keep it short and current: update it in the same pull request that changes the state it describes. Details about a particular private installation do not belong here.

## What Lumo is

A self-hosted start page for a home network: your own app shortcuts, groups and favorites, plus selected status from services you already run. It does not replace the tools it links to. The interface is English. The aim is that anyone can install the published image with their own configuration.

## Where things stand

- A new installation shows only what works without a collector or Hermes. Provider cards, service status, the Watchlist strip and **Ask Hermes** appear once the operator sets up their source. Until then Discover opens on the Homepage import. See [Widgets](WIDGETS.md) and [the handoff](HERMES-HANDOFF.md).
- HTTPS checks can report a TLS failure separately from an unreachable service. See [Discovery](DISCOVERY.md) for the optional feed field.

- The optional Python collector supports current Plex sessions and small posters for administrators. [Enable explicitly](DISCOVERY.md#plex-session-details); the web server never connects to Plex.
- Version `0.5.0`, the first numbered release. `latest` is the newest accepted build; pin `0.5.0` or a digest for a fixed version.
- Shipped: accounts and per-user dashboards, groups, searchable and reorderable favorites, search, themes, Widget Studio, Discover with Homepage import, Settings, Needs attention with a [Watchlist](WIDGETS.md#needs-attention) that can follow Kuma monitor deletions, the optional Ask Hermes handoff, and [backup and restore](BACKUP.md) from the command line.
- **Settings → Dashboard** [exports and imports](WIDGETS.md#export-and-import-a-dashboard) one account's dashboard as a JSON file, with a preview before anything is replaced.
- **Settings → Apps & groups → Reorder apps** sets the app order for ungrouped apps on Home, category filters and search; groups and favorites keep their own order.
- Shortcuts recognize Filebrowser, What's Up Docker (WUD), Prowlarr, OpenSpeedTest (Speedtest), Scrypted, Seerr, Tautulli, Deckarr, Fastic and Homeboard. Existing placeholders display the matching logo without a database migration. See [shortcut logos](../native/README.md#shortcut-logos).
- The dashboard requests its first metrics and discovery snapshot even when opened in a background tab. Periodic refresh resumes when visible.
- Discover lets you [edit before adding](DISCOVERY.md#editing-an-imported-link). Administrators can link a suggestion to an existing shortcut, change its status source and hide or restore suggestions on their dashboard.
- **Widgets → Library** previews each permitted card and its details before adding it. Network trends, per-resolver counts and active playback depend on the optional [operator feed](DISCOVERY.md). Four-card pages use two or four columns.
- Overview widgets and drive cards adjust to the available space. Mobile fits up to three tiles per row. Wider cards can show more readings and charts. Open tiles for full readings and settings. Storage and Proxmox stay visible while paging.
- The [local Rust admin command](../native/README.md#manage-administrators) grants or revokes administrator access for existing accounts. A role change signs out that account.
- **Settings → Account** changes your password, signs out your other browsers and, for administrators, lists accounts and resets or deletes standard ones. An administrator who is locked out uses the [host command](../native/README.md#reset-a-forgotten-password). Changing or resetting a password ends the account's other sessions.
- The database has a [schema version](DELIVERY.md#database-schema-version). Older databases are upgraded at startup, and a database that is too new for the installed image is refused instead of being misread.
- CI rehearses an upgrade and an image rollback with real writes between the published `latest` and the build under test, on pull requests and every night against `dev`, see [Delivery](DELIVERY.md).
- Delivery: work goes to `dev` by a direct push from the maintainer or by a pull request (image tag `edge`), and accepted work is merged to `main` (image tag `latest`). A push to `dev` runs a fast test set and builds amd64 only; the full set runs on pull requests and nightly. A change to documentation alone builds nothing. See [CONTRIBUTING.md](../CONTRIBUTING.md) and [DELIVERY.md](DELIVERY.md).

## Release build and historical measurements

The [Rust and WebAssembly app](../native/README.md) is Lumo's only application build. The root Dockerfile, Compose and the delivery workflow use it. The workflow builds each platform on its own hardware, caches compiled crates between runs and does not build a commit that is already superseded. Use [local Compose](../README.md#run-this-checkout) to run it separately from an installed release. Run `bash native/check.sh` for Rust, HTTP, recovery and browser tests. The published image tags are changed only by the Delivery workflow (`edge`, `latest`, `sha-<commit>`) and the Release workflow (version tags).

The release build uses Brotli quality 11 for WebAssembly. The browser handles URL parsing and Ask Hermes pattern matching through its built-in APIs. On Linux/arm64 with Edge and 64 apps, the historical browser benchmark measured 293,776 encoded bytes of WASM, JS and CSS for `7911d5d` and 591,516 bytes for `61dc46a`. Both builds had a 110 ms median across five empty-cache loads after warm-up.

Earlier comparison builds remain in Git history at `7e69594`. See the [archived measurements](../native/README.md#three-way-comparison). Use a Rust image with multi-admin support on volumes with multiple administrators.

## Open work

Track new items as GitHub issues and link them here while they are the current focus.

- Verify the installed PWA on a physical iPhone: home screen icon, upgrade, sign-in after restart, offline and reconnect.
- Tie each published image to its workflow run with a build attestation, so an installation can verify more than tags and labels.

## How decisions are recorded

Decisions that affect users or contributors are written into the relevant document in `docs/` in the pull request that implements them. The pull request description says why.
