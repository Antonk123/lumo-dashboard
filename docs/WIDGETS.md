# Dashboard layouts and widgets

Each account owns its shortcuts, groups and widget instances. Use **New group** in All apps to collect existing shortcuts without moving their favorites. Categories and search still list individual apps. Ungrouping never removes an app. A shortcut folder is not a cluster: only the operator feed defines cluster membership. Review suggested shortcuts separately in Discover.

**Widgets** edits a draft. The library can add the same type multiple times. Overview cards page in sets of three. Storage and Proxmox stay visible when changing pages. Configure a storage card for up to three volumes; add another card to show more. Space is **free**, not used. Do not add two mounts of the same volume as separate capacity. Pick stable IDs so a missing disk never silently changes identity. Measured values are not substituted for missing samples. Standard accounts do not have access to operator telemetry.

## Choose the volumes on a Storage card

Choose **Select drives** on the card. **Automatic** shows the app data filesystem followed by the first available operator volumes, up to three in total. For a fixed selection, remove a drive with the minus button before adding another if all three slots are occupied. This only changes your card, never the disks. Use the arrows to reorder drives and the label fields to rename them for this card.

Set the warning threshold as a percentage of *free* space. Choose **Save changes** when editing from the card, or **Apply** and then **Save widgets** when editing through the library. Your other cards and other users' selections stay separate.

## Needs attention

From the administrator’s home screen or **Settings → Watchlist**, choose up to 24 monitors, volumes and backup checks. The list starts empty; saving a watchlist does not edit monitors, widgets or notifications. Removing a check from the list does not remove its source. Kuma groups are not individual checks and cannot be newly selected; an older saved group stays visible until removed. Regular accounts never receive the watchlist or its data. A selected item remains identifiable even when it disappears from a later snapshot. If another tab saves while you are editing, Lumo rejects the stale write and lets you reload the saved selection.

A monitor can report **Down** or **OK**. **Warning** means a selected volume is below its free-space threshold or PBS reports a failed backup job in the last 24 hours. If a volume appears on multiple Storage cards, the watchlist uses the first explicitly configured card that includes it, otherwise 15%. Capacity is not hardware health. A successful backup is not a tested restore. No completed jobs means unknown, not healthy. An old snapshot is **Stale data**, not evidence of an outage. The displayed time is the collection snapshot time, not the exact monitor heartbeat or time an outage began. Source links are shown only for unambiguous destinations already published by the operator. Lumo never requests them from the server.

If the optional [Hermes handoff](HERMES-HANDOFF.md) is installed, **Ask Hermes** lets you review and queue one explicitly selected check. A queue receipt is not an agent reply. Read the reply in Lumo once the worker returns it. The handoff does not make changes to any service.

## Optional operator data

All measurement fields below are optional extensions of the [discovery snapshot](DISCOVERY.md). Use a trusted local exporter; the application does not contact providers or need privileged mounts. The example Python collector exports the basic counters and volumes. The extended sources require an operator adapter. No credentials, URLs in labels, client names, personal sensor identifiers, monitor messages, titles or session records. Keep the **entire** feed under 512 KiB. An out-of-date feed loses its readings after five minutes. Omit a failed source instead of carrying old readings into a new snapshot.

* IDs: 1–64 ASCII letters, numbers, `_` or `-`. Use stable IDs, not list indices. Volume IDs must not use `local` (reserved for the app filesystem). Older volumes without IDs derive an ID from the name; renaming one changes its identity.
* `disks`: at most 64 `{id,name,free,total}` entries in bytes, name up to 32 characters. A `volumes` entry in the Python configuration accepts `id`, `name` and `path`.
* `clusters`: up to 16 `{id,name,quorum,nodes}` records. Each has 1–64 nodes: `{id,name,online,cpu,ram,vms,containers}`. Percent CPU and RAM, integer guest counts. Null means unknown. A single host can report one node with null quorum. Never infer quorum from reachability. Invalid or duplicate members suppress that cluster rather than present an incomplete healthy membership.
* `monitors`: up to 128 `{id,name,state,day,week}` records with an optional boolean `group`. Set `group: true` for a source group, not for individual checks. `state` is `up`, `down` or `unknown`. Each time window contains `up` and `down` counts of observed heartbeats plus `bars`: exactly 24 characters, oldest first. `u` observed up, `d` outage seen, `?` unknown, `-` no samples. Observed availability is not an SLA or a measure of elapsed outage time. Monitor frequency and gaps affect coverage.
* `sensors`: up to 128 `{id,name,value,unit}` records, finite numeric reading with short unit. Use an explicit allowlist. Cluster, node, sensor and monitor names are display labels up to 64 characters.
* `stats`: optional numeric `running`, `stopped`, `downloadMbps`, `uploadMbps`, `latencyMs`, `blockedPercent`, `downloadBps` (bytes/second), `queued` (download jobs waiting to start), `temperatureC`, `backupOk`, `backupFailed`, `backupAt` (UTC milliseconds). Downloads does not assume zero when a source has not supplied a value. Successful jobs alone do not prove recoverability.
* `history`: chronological arrays of 2–120 nonnegative readings for `clients`, `streams`, `lights`, `plays` and/or `downloadMbps`. Use evenly sampled values, resetting on gaps. No placeholder trend lines.

## Upgrade and rollback

Take an online SQLite backup and retain the other volume files before upgrading. Rehearse restore on a separate copy. Layout 3 uses `GET /api/dashboard?layout=3`, then `PUT` to that same URL with the returned ETag as `If-Match` and the complete updated document. Reload on conflict. Widget instances and app groups are stored separately from the legacy projection. A first read of an older layout does not require saving or re-enrollment. Keep the same volume during an image rollback. Older clients do not understand groups or new card settings; avoid editing from older tabs. Never replace a live database to roll back an image.
