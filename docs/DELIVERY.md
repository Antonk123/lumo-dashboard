# Development delivery contract

- Untrusted PRs run checks on hosted workers without publish rights. Work lands on `dev` first and reaches `main` through a pull request once the development build is accepted. Only trusted `dev` and `main` runs may publish. Review workflow changes before merging, and protect main before accepting outside contributions. The repository is public: keep real hostnames, addresses, operator configuration and credentials out of code, tests, documentation, commit messages, pull requests and workflow logs. The container package is public.
- The root Dockerfile builds the Rust server, server-rendered Leptos views and the WebAssembly client. The container runs `/lumo serve` and uses `/lumo backup create|verify|restore` for [backup and recovery](BACKUP.md).
- GitHub Actions builds `linux/amd64` and `linux/arm64` and verifies the published image by digest on both architectures before promoting the commit. The amd64 checks cover a clean install, forced replacement with a different seed, and backup and restore. The emulated arm64 check verifies the architecture, revision and runtime user, then runs `/lumo doctor`.
- Two channels: a verified `dev` tip moves `edge`, a verified `main` tip moves `latest`. `edge` is for development only; `latest` is the build meant for installations. Never deploy arbitrary PR images. For managed installations, update a protected deployment reference with the exact verified digest, not a floating tag. No home credentials, SSH connections, Docker sockets, self-hosted CI runners or public Portainer webhooks in this repository. Local pull and health reporting belong to the installation owner.
- A green workflow does not imply a deployed instance. Read back the target digest, `/healthz` revision and persisted display setting. Only a manual workflow dispatch with `offline_copy` selected exports a tarball. The optional offline artifact contains an amd64 image only, never runtime data. It expires after one day.
- Rollback: redeploy the previous verified digest using the same volume; verify health and display setting. Discovery in v0.2 uses an optional operator file and an additive `integration_layouts` table. v0.1 reads the original dashboard row (base widgets); v0.2 requests `?layout=2`. The current client requests `?layout=3` and stores widget instances and shortcut groups in `dashboard_layouts_v3` alongside those projections. Existing widgets are lifted on read. Avoid editing during rollback: a changed widget order saved by an older image takes precedence and can replace v3-only cards and customizations on the next save. Confirm all proxy hops accept the 1 MiB dashboard request limit. Pause the collector and close old tabs before rollback. [Back up](BACKUP.md) first. The first dashboard adds `lumo.sqlite` and a temporary setup code in the existing volume, leaving the previous `settings.json` intact. The probe ignores both new files. Do not expose a rolled-back unauthenticated probe. Before future incompatible migrations require a tested restore, not just an old image.
- For a rollout from Node to Rust and WebAssembly, keep the same data volume and record the previous verified digest before the switch. Rehearse the upgrade and rollback on a disposable copy. Verify sign-in, a dashboard read and write, the persisted display setting and `/healthz` after switching images.
- Rust removes the old `single_admin` index on startup. A database with multiple administrators requires a Rust image with multi-admin support, including for image rollback and backup restore. Older images that recreate the single-admin index cannot start with multiple administrators. [Manage roles from the host](../native/README.md#manage-administrators).
- Schema version: `lumo.sqlite` carries its schema version in SQLite's `user_version`. Version 1 is the account, session and dashboard tables that the server creates on startup; a volume from before versioning is stamped on the next start without any data change. Later versions are applied in order inside one transaction after that startup SQL, so a failed step rolls back every step of that run and the server does not start. Every step must be additive: new tables or nullable columns only, never a new constraint, unique index or trigger on an existing table, because older images still write to it. The startup SQL stays at version 1 and must not depend on a later step. An older image ignores the stamp and keeps working on the same volume, and an image that finds a newer version than it knows logs one line and continues. A change that cannot be additive needs a tested restore, as stated under Rollback. Backups carry the version with the database.
- Keep port 3187 on localhost. Publish only behind private HTTPS with a matching Host and Origin; see the setup instructions in the README. No production deployment is implied.
- v0.4 adds a separate watchlist file and an optional operator-managed Hermes spool in the existing data volume. No schema migration is required. Stop the optional worker before rollback, retain the volume and close old tabs. Older images ignore the watchlist and spool; never restore the whole volume just to change images.
- Watchlist rollback to v0.4: its server ignores `If-Match`, so an editor left open across the rollback can overwrite a newer selection. Discard open drafts before switching images. After rollback, navigate away and reload Lumo before reopening the watchlist; do not save from a tab that was open during the switch.

## Automatic updates for a Portainer stack

`tools/reconcile.py` is an optional pull-based updater for an installation that runs Lumo as a Portainer stack. Nothing in this repository calls it. Keep a reviewed copy on a host you trust and run it from a timer; it needs Python 3.11+ and `requests`. Do not schedule code pulled straight from a branch.

Each run follows one tag. It accepts an image only if it comes from this repository's Delivery workflow on an allowed branch, has a higher run number than the installed one, and the tag and `sha-<revision>` resolve to the same digest. It then replaces the stack with that exact digest and the fixed Compose shape from this repository, waits for the container to be healthy, and returns to the previous digest if it is not. A write whose outcome is unknown stays `pending` in the state file and is never sent twice; resolve it by hand instead of deleting the state.

The updater targets `linux/amd64`. It accepts the complete Rust runtime and the complete legacy Node runtime for upgrades and rollback. It checks the user, working directory, entrypoint, command and health-check command and requires the running container to match its image's runtime.

Before rolling out the Rust and WebAssembly image to an installation using an older updater, pause the timer. Review this revision of `tools/reconcile.py`, run its local tests, and update the reviewed copy on the updater host before resuming the timer. Older updater copies reject the Rust runtime. Keep the existing stack configuration and updater state for the switch.

```json
{
  "api": "https://portainer.example.test/api",
  "endpoint": 1,
  "engine": "DOCKER-ENGINE-ID-FROM-DOCKER-INFO",
  "registry": 1,
  "repo": "ghcr.io/antonk123/lumo-dashboard",
  "source": "https://github.com/Antonk123/lumo-dashboard",
  "stack": 7,
  "name": "lumo",
  "port": 3187,
  "label": "My dashboard",
  "tag": "latest",
  "refs": ["refs/heads/main"],
  "state": "/protected/lumo-state",
  "keyFile": "/protected/portainer.env",
  "keyName": "PORTAINER_API_KEY"
}
```

- Create the stack once with the Compose text the updater expects, then write `{"active": "sha256:..."}` with the installed digest to `state.json` in the state directory. The directory must be private to the account that runs the timer.
- `keyFile` holds one `NAME=value` line with a Portainer API key. Use a key limited to that environment. The configuration, key and state never belong in version control.
- A development installation follows `"tag": "edge"` with `"refs": ["refs/heads/dev"]`. Use a separate stack, port, volume and state directory for each installation.
- A file named `paused` in the state directory skips runs. `last.json` holds the latest outcome and `last-deployment.json` the latest replacement.

```sh
python3 -B tools/test_reconcile.py
python3 -I -B /reviewed/reconcile.py /protected/lumo.json
```

