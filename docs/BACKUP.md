# Backup and restore

The Lumo image includes `/lumo backup`. It writes one compressed file that is enough to bring an installation back on an empty volume, and it can run while Lumo is in use. Run the examples from the directory containing the Compose file.

## Back up

```sh
umask 077
docker compose exec -T lumo /lumo backup create > lumo-backup.tmp &&
  docker compose exec -T lumo /lumo backup verify < lumo-backup.tmp &&
  mv lumo-backup.tmp "lumo-$(date +%Y%m%d-%H%M%S).json.gz"
```

The rename happens only after `verify` has read the file back and checked its checksums and database, so a failed run never looks like a backup. Keep `-T`: without it a terminal alters the file.

Run it before every upgrade, and from cron or a systemd timer on the Docker host. Lumo has no scheduler, does not rotate files and does not send them anywhere. Copy them to another machine: a backup in the same volume, or on the same disk, is lost with it.

**Treat the file as a secret.** It contains usernames, password hashes and every dashboard, and it is not encrypted.

| Included | Left out |
| --- | --- |
| `lumo.sqlite`: accounts, administrator roles and dashboards | Active sign-ins; everyone signs in again after a restore |
| `settings.json`: display name | `setup-code`, which only exists before enrollment |
| `attention-watchlist.json` | `discovery.json`; the collector writes a new snapshot |
| `hermes-aliases.json` | `attention-hermes/`; a handoff job must never run twice |

The collector, the Hermes worker, the reverse proxy and the Compose settings live outside the data volume. Back them up separately.

## Restore

Restore into the version that made the backup or a newer one. An older backup is upgraded at the next start. A backup whose [schema](DELIVERY.md#database-schema-version) is too new for the installed version is refused by both `verify` and `restore`. A restore replaces all accounts and dashboards; changes made after the backup leave the running installation.

A backup with multiple administrators requires a Rust image with multi-admin support. Restoring it reinstates the roles from the backup. Review any grants or revocations made since then.

```sh
docker compose exec -T lumo /lumo backup restore < lumo-20260101-120000.json.gz
docker compose restart lumo
```

`restore` checks the whole file first and only stages it. Restart right away: the data is replaced at the next start, whenever that is. The container log then names the backup and the directory that holds the replaced data. Sign in with the username and password from the time of the backup.

For a new machine or a lost volume, start Lumo with `docker compose up -d --wait` first, then run the same two commands. The administrator does not need to be created; the setup code disappears with the restore.

If Lumo cannot start, because the database is damaged for example, use a temporary container on the same volume:

```sh
docker compose stop lumo
docker compose run --rm --no-deps -T lumo /lumo backup restore < lumo-20260101-120000.json.gz
docker compose up -d --wait
```

If a start is interrupted while the files are being replaced, the next one continues from the same point.

## Undo a restore

The replaced files stay in the volume in `before-restore-<time>`. The same commands bring them back:

```sh
docker compose exec -T -e DATA_DIR=/app/data/before-restore-20260101T120000000Z lumo \
  /lumo backup create > before-restore.json.gz
docker compose exec -T lumo /lumo backup restore < before-restore.json.gz
docker compose restart lumo
```

These directories are never removed automatically and hold the same private data as a backup. Delete them once the restored installation has been checked.

## Rolling back an image is not a restore

To return to an older image, keep the volume and follow [Delivery](DELIVERY.md). Images from before this command ignore a staged restore, so never change the image between `restore` and the restart.

## Installations without Compose

Use `docker exec -i NAME /lumo backup …` without `-t`. After staging a restore, run `docker restart NAME`. For a standalone Rust build, run `lumo backup …` with the same `DATA_DIR` and user as the server.

## Older Node images

For an older Node image with backup support, substitute `node backup.mjs` for `/lumo backup` in the container commands. Keep the same subcommands, redirections and restart steps. For a Node server run from a checkout, use `node backup.mjs …` in that checkout with the server's `DATA_DIR` and user.
