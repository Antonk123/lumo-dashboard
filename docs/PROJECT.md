# Project status

This file is the shared starting point for anyone picking the project up, on any machine or in a cloud workspace. Keep it short and current: update it in the same pull request that changes the state it describes. Details about a particular private installation do not belong here.

## What Lumo is

A self-hosted start page for a home network: your own app shortcuts, groups and favorites, plus selected status from services you already run. It does not replace the tools it links to. The interface is English. The aim is that anyone can install the published image with their own configuration.

## Where things stand

- Version `0.5.0-dev.3`. There is no numbered stable release yet; `latest` is the newest accepted build.
- Shipped: accounts and per-user dashboards, groups, searchable and reorderable favorites, search, themes, Widget Studio, Discover with Homepage import, Settings, Needs attention with a [Watchlist](WIDGETS.md#needs-attention) that can follow Kuma monitor deletions, the optional Ask Hermes handoff, and [backup and restore](BACKUP.md) from the command line.
- The dashboard requests its first metrics and discovery snapshot even when opened in a background tab. Periodic refresh resumes when visible.
- Delivery: pull requests go to `dev` (image tag `edge`), and accepted work is merged to `main` (image tag `latest`). See [CONTRIBUTING.md](../CONTRIBUTING.md) and [DELIVERY.md](DELIVERY.md).

## Branch experiments

The [native edition](../native/README.md) builds the server and dashboard in Rust. Use `bash native/check.sh` to check the release executable and `bash native/compare.sh` to compare all three builds locally. Use disposable data. Neither experiment changes the published image.

The [Rust backend](../rust/README.md) serves the same React client with Axum, uses the existing SQLite schema and reads and writes Lumo backups. Test the branch with `bash rust/check.sh` and compare the two Docker images with `bash rust/compare.sh`. The published release path still uses Node.

## Open work

Track new items as GitHub issues and link them here while they are the current focus.

- Decide the first numbered release and publish version tags and release notes alongside `latest`.
- Verify the installed PWA on a physical iPhone: home screen icon, upgrade, sign-in after restart, offline and reconnect.
- Rehearse an upgrade and an image rollback with real writes in a disposable environment. CI already restores a backup on an empty volume.
- Tie each published image to its workflow run with a build attestation, so an installation can verify more than tags and labels.
- No password recovery in the interface yet.

## How decisions are recorded

Decisions that affect users or contributors are written into the relevant document in `docs/` in the pull request that implements them. The pull request description says why.
