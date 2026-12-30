# Project status

This file is the shared starting point for anyone picking the project up, on any machine or in a cloud workspace. Keep it short and current: update it in the same pull request that changes the state it describes. Details about a particular private installation do not belong here.

## What Lumo is

A self-hosted start page for a home network: your own app shortcuts, groups and favorites, plus selected status from services you already run. It does not replace the tools it links to. The interface is English. The aim is that anyone can install the published image with their own configuration.

## Where things stand

- Version `0.5.0-dev.3`. There is no numbered stable release yet; `latest` is the newest accepted build.
- Shipped: accounts and per-user dashboards, groups, searchable and reorderable favorites, search, themes, Widget Studio, Discover with Homepage import, Settings, Needs attention with a [Watchlist](WIDGETS.md#needs-attention) that can follow Kuma monitor deletions, the optional Ask Hermes handoff, and [backup and restore](BACKUP.md) from the command line.
- The dashboard requests its first metrics and discovery snapshot even when opened in a background tab. Periodic refresh resumes when visible.
- On mobile, overview widgets fit in three square columns with up to six per page. Storage uses the same square size for each drive. Open tiles for full readings and settings. Storage and Proxmox stay visible while paging.
- The [local Rust admin command](../native/README.md#manage-administrators) grants or revokes administrator access for existing accounts. A role change signs out that account.
- Delivery: pull requests go to `dev` (image tag `edge`), and accepted work is merged to `main` (image tag `latest`). See [CONTRIBUTING.md](../CONTRIBUTING.md) and [DELIVERY.md](DELIVERY.md).

## Default build and references

The [Rust and WebAssembly app](../native/README.md) is Lumo's primary build. The root Dockerfile, Compose and the delivery workflow use it. Use [local Compose](../README.md#run-this-checkout) to run it separately from an installed release. Run `bash native/check.sh` for Rust, HTTP, recovery and browser tests. The published tags change only through delivery.

The release build uses Brotli quality 11 for WebAssembly. The browser handles URL parsing and Ask Hermes pattern matching through its built-in APIs. On Linux/arm64 with Edge and 64 apps, `native/client.mjs` measured 293,776 encoded bytes of WASM, JS and CSS for `7911d5d` and 591,516 bytes for `61dc46a`. Both builds had a 110 ms median across five empty-cache loads after warm-up.

The [Node and React image](../rust/node.Dockerfile) and the [Rust and React image](../rust/README.md) remain as historical comparison builds. Run `bash native/compare.sh` with local Git history to measure all three on disposable data. Use a Rust image with multi-admin support on volumes with multiple administrators.

## Open work

Track new items as GitHub issues and link them here while they are the current focus.

- Decide the first numbered release and publish version tags and release notes alongside `latest`.
- Verify the installed PWA on a physical iPhone: home screen icon, upgrade, sign-in after restart, offline and reconnect.
- Rehearse an upgrade and an image rollback with real writes in a disposable environment. CI already restores a backup on an empty volume.
- Tie each published image to its workflow run with a build attestation, so an installation can verify more than tags and labels.
- No password recovery in the interface yet.

## How decisions are recorded

Decisions that affect users or contributors are written into the relevant document in `docs/` in the pull request that implements them. The pull request description says why.
