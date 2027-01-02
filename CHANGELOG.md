# Changelog

Notable changes in numbered releases of Lumo are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

### Added

- Published images carry a signed build attestation that ties the digest to the workflow run and commit that built it. Verify one with `gh attestation verify`; see the README.

### Changed

- The `edge` image, which follows `dev`, is built for amd64 only. `latest` and numbered releases still cover amd64 and arm64.

## 0.5.0 - 2027-01-01

The first numbered release. It collects what Lumo contains so far.

### Dashboard

- Accounts with their own dashboard: reorderable app shortcuts, groups, searchable and reorderable favorites, search and themes.
- Widget Studio with a library that previews each card before you add it. The layout adapts from desktop to phone.
- Export your own dashboard to a file and import it again, with a preview before it replaces anything.
- Local logos for common self-hosted apps.
- Discover with Homepage `services.yaml` import, editing before adding, and hiding of suggestions.
- Installable on a phone home screen, with a reconnect page when offline.

### Accounts

- Administrator and standard accounts, with provider data shown to administrators only.
- Change your password and sign out your other browsers. Administrators can reset or delete standard accounts.
- A sign-in lasts 30 days and is renewed when you use Lumo.
- Host commands to grant or revoke administrator access and to reset a forgotten password.

### Optional parts for administrators

- A separate discovery collector for app suggestions, service status and widget readings, including current Plex sessions.
- Needs attention with a Watchlist of monitors, volumes and backup checks.
- Ask Hermes, which sends a reviewed question about one watched check to a worker that you operate.
- Integration cards stay hidden until their source is set up.

### Running it

- One container image for amd64 and arm64, built in Rust and WebAssembly, with data in SQLite.
- Backup, verification and restore from the command line.

### Upgrade notes

- [Back up](https://github.com/Antonk123/lumo-dashboard/blob/v0.5.0/docs/BACKUP.md) before upgrading and keep the same volume.
- The database schema version is recorded from this release. Older databases are upgraded at startup.
- Images built before schema versioning do not check it. Before a future breaking upgrade, keep a backup you can restore.
- Reload open tabs after upgrading. An old tab can replace the whole dashboard when it saves.
