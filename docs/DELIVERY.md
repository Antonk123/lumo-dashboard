# Development delivery contract

- Untrusted PRs run checks on hosted workers without publish rights. Work lands on `dev` first and reaches `main` through a pull request once the development build is accepted. Only trusted `dev`, `main` and release tag runs may publish. Review workflow changes before merging, and protect main before accepting outside contributions. The repository is public: keep real hostnames, addresses, operator configuration and credentials out of code, tests, documentation, commit messages, pull requests and workflow logs. The container package is public.
- The root Dockerfile builds the Rust server, server-rendered Leptos views and the WebAssembly client. The container runs `/lumo serve` and uses `/lumo backup create|verify|restore` for [backup and recovery](BACKUP.md).
- GitHub Actions builds `linux/amd64` and `linux/arm64`, each on a GitHub-hosted runner of that architecture, and pushes them by digest without a tag. The platform builds start beside the tests, and only the publish job waits for the required `check`. A commit whose tests fail therefore leaves untagged digests but no `sha-<commit>` image and no moved channel tag. Publish joins the two as `sha-<commit>` and verifies that image by digest on both architectures before promoting the commit. The amd64 checks cover a clean install, forced replacement with a different seed, and backup and restore. The emulated arm64 check verifies the architecture, revision and runtime user, then runs `/lumo doctor`.
- The channel tag is the last successfully verified build of a commit that was the branch tip when it was promoted. If a newer delivery fails, the tag stays there. One publish runs at a time per branch, and waiting ones are queued rather than replaced.
- A pushed commit that is already superseded when its platform builds start is not built. Its push run succeeds with no `sha-<commit>` image, so a successful run alone does not mean that the image exists. A commit superseded later is still assembled and verified as `sha-<commit>` but moves no channel tag. The release workflow and the updater are unaffected, because both require the `sha-<commit>` digest to equal the channel tag's digest. A manual dispatch always builds.
- To repeat a failed delivery, use **Re-run all jobs**. An attempt publishes only what it built itself, so re-running just the failed jobs can end in an error that says so.
- The required `check` status covers two jobs that run in parallel and passes only if both do: `image` (Python tools, image build, release API, rollback, browser and Compose tests) and `unit` (the Rust tests). Steps that this document places in the `check` job run in `image`. A new push to a pull request cancels its older run.
- Compiled third-party crates are kept in the GitHub Actions cache to save time; without it everything is compiled again. Pull request runs read the caches of their base branch and of `main` and save nothing. GitHub does not let a branch read what a pull request run saved. The test results are never taken from the cache.
- The `check` job also follows the README as a new user would. `ci/readme-commands.mjs` requires the README to keep the install, setup-code, upgrade and backup commands, `ci/smoke.sh` requires a dashboard saved through the API to survive forced replacement and restore from backup, and `ci/upgrade.sh` enrolls on the published `latest`, then requires the same password and dashboard after the candidate image takes over the volume. The upgrade test is skipped with a warning if `latest` cannot be pulled.
- Rollback rehearsed on 2027-01-01 between the published `latest` image (commit `33ee06c`) and the development build (commit `937b896`), with fictional data on one Docker volume: `latest`, development build, `latest`, development build. Exercised: both roles signing in, all three dashboard representations, app reordering, groups, cards, an import-shaped save, changing and resetting a password, deleting a standard account, a backup, and saves by the older image through the paths without `layout`, with `?layout=2` and with `?layout=3`. Result: no data lost. The only structural change to the database was the schema version stamp (0 to 1), which the older image ignores. The older image refused, with `412`, an admin save without `layout` on a dashboard with integration cards, and widget order changes that would have dropped cards. `ci/rollback.sh` repeats the sequence against whatever `latest` is in the `check` job, and is skipped with a warning if `latest` cannot be pulled. A deliberately breaking schema step has to update this check.
- Two channels: a verified `dev` tip moves `edge`, a verified `main` tip moves `latest`. `edge` is for development only; `latest` is the build meant for installations. Never deploy arbitrary PR images. For managed installations, update a protected deployment reference with the exact verified digest, not a floating tag. No home credentials, SSH connections, Docker sockets, self-hosted CI runners or public Portainer webhooks in this repository. Local pull and health reporting belong to the installation owner.
- Numbered releases: in the release pull request, set the version in `package.json`, `native/Cargo.toml`, `native/server/Cargo.toml` and both lock files and replace `unreleased` in that version's heading in [`CHANGELOG.md`](../CHANGELOG.md) with the date. Merge to `dev` and on to `main`, wait for the delivery run on `main` to finish and move `latest`, then push the tag `v0.5.0` on the tip of `main`. Before using the workflow, the repository must have a tag protection rule for `v*` that blocks moving and deleting tags. This is a precondition: the workflow cannot stop a tag that is moved between its last check and publication. The Release workflow builds nothing. It requires the tag to match both versions without a pre-release suffix, a changelog heading of the form `## 0.5.0 - YYYY-MM-DD`, the tagged commit to be the current tip of `main`, a successful delivery push run on `main` for that commit, and `sha-<commit>` and `latest` to be the same digest. It refuses if a higher patch tag of the same minor version exists, if a release for the tag exists, if `0.5.0` already points at another digest or if the tag moves during the run. It then adds the tags `0.5.0` and `0.5` to that digest and creates the GitHub Release. A failed run can be re-run while the tagged commit is still the tip of `main`. The protected tag cannot be moved to a newer tip, so after `main` has moved, release a higher patch version. If the image tags exist but the release was not created and `main` has moved, you can instead create the release by hand for the existing tag, with the changelog section and the image digest. Pin `ghcr.io/antonk123/lumo-dashboard:0.5.0`, or the digest in the release notes. `0.5` moves with later patch releases.
- A green workflow does not imply a deployed instance. Read back the target digest, `/healthz` revision and persisted display setting. Only a manual workflow dispatch with `offline_copy` selected exports a tarball. The optional offline artifact contains an amd64 image only, never runtime data. It expires after one day.
- Rollback: redeploy the previous verified digest using the same volume; verify health and display setting. Discovery in v0.2 uses an optional operator file and an additive `integration_layouts` table. v0.1 reads the original dashboard row (base widgets); v0.2 requests `?layout=2`. The current client requests `?layout=3` and stores widget instances and shortcut groups in `dashboard_layouts_v3` alongside those projections. Existing widgets are lifted on read. Avoid editing during rollback: a changed widget order saved by an older image takes precedence and can replace v3-only cards and customizations on the next save. Confirm all proxy hops accept the 1 MiB dashboard request limit. Pause the collector and close old tabs before rollback. [Back up](BACKUP.md) first. The first dashboard adds `lumo.sqlite` and a temporary setup code in the existing volume, leaving the previous `settings.json` intact. The probe ignores both new files. Do not expose a rolled-back unauthenticated probe. Before future incompatible migrations require a tested restore, not just an old image.
- For a rollout from Node to Rust and WebAssembly, keep the same data volume and record the previous verified digest before the switch. Rehearse the upgrade and rollback on a disposable copy. Verify sign-in, a dashboard read and write, the persisted display setting and `/healthz` after switching images.
- Rust removes the old `single_admin` index on startup. A database with multiple administrators requires a Rust image with multi-admin support, including for image rollback and backup restore. Older images that recreate the single-admin index cannot start with multiple administrators. [Manage roles from the host](../native/README.md#manage-administrators).
- Keep port 3187 on localhost. Publish only behind private HTTPS with a matching Host and Origin; see the setup instructions in the README. No production deployment is implied.
- v0.4 adds a separate watchlist file and an optional operator-managed Hermes spool in the existing data volume. No schema migration is required. Stop the optional worker before rollback, retain the volume and close old tabs. Older images ignore the watchlist and spool; never restore the whole volume just to change images.
- Watchlist rollback to v0.4: its server ignores `If-Match`, so an editor left open across the rollback can overwrite a newer selection. Discard open drafts before switching images. After rollback, navigate away and reload Lumo before reopening the watchlist; do not save from a tab that was open during the switch.

## Database schema version

`lumo.sqlite` stores its schema version in `PRAGMA user_version`. The steps are listed in `native/server/src/schema.rs`. At startup Lumo runs the missing ones in a single transaction, so a failed upgrade leaves the database as it was. Databases from before versioning report `0` and move to version 1 without changes to their contents.

- **Compatible step** (a new table, or a new column that has a default): add one to the last version. An older image from the same generation still starts, ignores the addition and leaves the version alone, so an image rollback on the same volume keeps working. Only use this when older images can both read and write the result.
- **Breaking step** (renaming, removing or reinterpreting something an older image uses): start the next generation, `1000`, then `2000`. Images from an earlier generation that support schema versions refuse to start, and `doctor`, `admin` and `backup` refuse too, with "This database needs a newer version of Lumo". Images from before versioning do not check, so a breaking release must say so in its notes. Going back then means restoring a [backup](BACKUP.md) made before the upgrade. Test that restore before merging.
- Never edit, reorder or remove a released step. Each step runs with foreign keys enforced: dropping a table deletes the rows that reference it, so copy those first when rebuilding a table.
- Contents stored as JSON, such as dashboards, are not covered by the version. They keep the rollback contract above.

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

