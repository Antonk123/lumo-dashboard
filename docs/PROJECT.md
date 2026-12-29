# Project status

This file is the shared starting point for anyone picking the project up, on any machine or in a cloud workspace. Keep it short and current: update it in the same pull request that changes the state it describes. Details about a particular private installation do not belong here.

## What Lumo is

A self-hosted start page for a home network: your own app shortcuts, groups and favorites, plus selected status from services you already run. It does not replace the tools it links to. The interface is English. The aim is that anyone can install the published image with their own configuration.

## Where things stand

- Version `0.5.0-dev.3`. There is no numbered stable release yet; `latest` is the newest accepted build.
- Shipped: accounts and per-user dashboards, groups, favorites, search, themes, Widget Studio, Discover with Homepage import, Settings, Needs attention with a Watchlist, and the optional Ask Hermes handoff.
- Delivery: pull requests go to `dev` (image tag `edge`), and accepted work is merged to `main` (image tag `latest`). See [CONTRIBUTING.md](../CONTRIBUTING.md) and [DELIVERY.md](DELIVERY.md).

## Open work

Track new items as GitHub issues and link them here while they are the current focus.

- Make the container package public so the install in the README works for everyone.
- Decide the first numbered release and publish version tags and release notes alongside `latest`.
- First load in a hidden or embedded web view can show `Unknown` and `No connected feed` until a manual refresh. Suspected cause: the initial requests in the board are skipped while `document.hidden` is true.
- Verify the installed PWA on a physical iPhone: home screen icon, upgrade, sign-in after restart, offline and reconnect.
- Rehearse an upgrade and rollback with real writes in a disposable environment, including a restored backup.
- Tie each published image to its workflow run with a build attestation, so an installation can verify more than tags and labels.
- No password recovery in the interface yet.

## How decisions are recorded

Decisions that affect users or contributors are written into the relevant document in `docs/` in the pull request that implements them. The pull request description says why.
