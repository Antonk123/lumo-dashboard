# Dashboard layouts and widgets

Each account owns its shortcuts, groups and widget instances. Use **New group** in All apps to collect existing shortcuts without moving their favorites. Categories and search still list individual apps. Ungrouping never removes an app. A shortcut folder is not a cluster: only the operator feed defines cluster membership. Review suggested shortcuts separately in Discover.

**Edit favorites** saves each change immediately. Search by app name, category, description or hostname. Pinned apps appear first in their dashboard order. The arrows move an app one position in the full list, even when search hides some pins.

**Settings → Apps & groups → Reorder apps** changes the order of your apps the same way; that order applies to ungrouped apps on Home, to category filters (which list grouped apps too) and to search, while groups and favorites keep their own order.

**Widgets** edits a draft. In **Library**, select a name to preview the tile and details without adding it. Use **Back to library** to keep browsing or **+** to add a card. Without an operator feed, the library lists only the cards Lumo can fill by itself. With a fresh feed, cards it has no readings for move to **Waiting for data**. They can still be added. You can add the same type multiple times. The dashboard shows up to six overview widgets per page. Use the arrows or swipe to change pages. **Cancel** discards your changes.

Cards adjust automatically to the space available. Narrow screens show up to three compact tiles per row with an icon, title and primary reading. Wider cards can also show supporting readings and charts. Open any card for its full details and settings. Previously saved size choices no longer affect the layout.

Uptime Kuma drops trailing zeroes and shows `<100 %` when a reading below 100 would otherwise round up to full availability.

## Export and import a dashboard

**Settings → Dashboard → Export dashboard** downloads your own apps, groups, favorites, cards and theme as a JSON file: `{"format":"lumo-dashboard","version":1,"exportedAt":…,"dashboard":{…}}`. It is per account and holds no account, feed or Watchlist data, but it does hold your app addresses and card settings, so keep it private. **Import dashboard** shows what the file holds and replaces your dashboard only after you confirm; suggestions you hid in Discover stay hidden. A standard account leaves out administrator cards and volumes. An imported dashboard can be at most 1 MiB as saved (the indented file may be up to 2 MiB), and the server validates it like any other save.

## Reading widget details

Network charts use actual samples in chronological order, not a speed test. A missing series has no trend line. Storage shows the margin above or below the free-space warning; online-node averages do not treat an unavailable node as zero. Docker and Backups use the two reported counters for their ratios. An empty sample is not a successful backup or a health check.

The administrator's Plex view distinguishes active sessions from plays in the last day. Names, titles, local artwork and progress require an operator that supplies current sessions. Counts alone never identify a viewer. Missing session data is not the same as zero streams.

When per-resolver counts are available, open Pi-hole and choose **All** or a named resolver. Each card keeps its selection until you reload or sign out. **All** divides the total blocked count by total queries. An incomplete source or no queries leaves the combined percentage unknown. Older feeds can still show their original percentage without a selector.

## Choose the volumes on a Storage card

Storage and Proxmox stay visible when changing pages. Each selected drive gets its own card below the Storage heading. Choose **Select drives** to configure up to three volumes. **Automatic** shows the app data filesystem followed by the first available operator volumes. For a fixed selection, remove a drive with the minus button before adding another if all three slots are occupied. Use the arrows to reorder drives and the label fields to rename them for this card.

Set the warning threshold as a percentage of *free* space. Pick stable IDs so a missing volume keeps its place and shows **No data**. Avoid adding multiple mounts of the same volume as separate capacity. Choose **Save changes** when editing from the card, or **Apply** and then **Save widgets** when editing through the library. Other cards and other users' selections stay separate. Operator telemetry is available to administrators.

## Needs attention

From the administrator’s home screen or **Settings → Watchlist**, choose up to 24 monitors, volumes and backup checks. Without an operator feed there is nothing to choose, so the home screen leaves the strip out until a feed arrives or a check is already saved. The list starts empty; saving a watchlist does not edit monitors, widgets or notifications. Removing a check from the list does not remove its source. Kuma groups are not individual checks and cannot be newly selected; an older saved group remains removable. Regular accounts never receive the watchlist or its data. Missing readings leave selections intact. When a complete inventory confirms a deleted Kuma monitor, Lumo removes it from the saved watchlist on the next admin watchlist request. This does not change widget selections. If the list changes while you are editing, Lumo rejects the stale write and lets you reload the saved selection.

A monitor can report **Down** or **OK**. **Warning** means a selected volume is below its free-space threshold or PBS reports a failed backup job in the last 24 hours. If a volume appears on multiple Storage cards, the watchlist uses the first explicitly configured card that includes it, otherwise 15%. Capacity is not hardware health. A successful backup is not a tested restore. No completed jobs means unknown, not healthy. An old snapshot is **Stale data**, not evidence of an outage. Details distinguish the snapshot age from the observation age when a recent monitor timestamp is available. Previous Hermes answers refer to the earlier request. The request time, when available, records when it entered the queue. Source links are shown only for unambiguous destinations already published by the operator. Lumo never requests them from the server.

If the optional [Hermes handoff](HERMES-HANDOFF.md) is installed, **Ask Hermes** appears in the check details and lets you review and queue one explicitly selected check. A queue receipt is not an agent reply. Read the reply in Lumo once the worker returns it. The handoff does not make changes to any service.

## Optional operator data

All measurement fields below are optional extensions of the [discovery snapshot](DISCOVERY.md). Use a trusted local exporter; the application does not contact providers or need privileged mounts. The example Python collector exports the basic counters and volumes. The extended sources require an operator adapter. Keep the **entire** feed under 512 KiB. An out-of-date feed loses its readings after five minutes. Omit a failed source instead of carrying old readings into a new snapshot.

Never include credentials, URLs in labels, client names, personal sensor identifiers or monitor messages. Titles and current session records are allowed only in the [optional `playback` field](DISCOVERY.md#optional-operator-feed) of a fresh, admin-only snapshot, and only if all administrators may see them.

* IDs: 1–64 ASCII letters, numbers, `_` or `-`. Use stable IDs, not list indices. Volume IDs must not use `local` (reserved for the app filesystem). Older volumes without IDs derive an ID from the name; renaming one changes its identity.
* `disks`: at most 64 `{id,name,free,total}` entries in bytes, name up to 32 characters. A `volumes` entry in the Python configuration accepts `id`, `name` and `path`.
* `clusters`: up to 16 `{id,name,quorum,nodes}` records. Each has 1–64 nodes: `{id,name,online,cpu,ram,vms,containers}`. Percent CPU and RAM, integer guest counts. Null means unknown. A single host can report one node with null quorum. Never infer quorum from reachability. Invalid or duplicate members suppress that cluster rather than present an incomplete healthy membership.
* `monitors`: up to 128 `{id,name,state,day,week}` records with an optional boolean `group`. Set `group: true` for a source group, not for individual checks. `state` is `up`, `down` or `unknown`. Each time window contains `up` and `down` counts of observed heartbeats plus `bars`: exactly 24 characters, oldest first. `u` observed up, `d` outage seen, `?` unknown, `-` no samples. Observed availability is not an SLA or a measure of elapsed outage time. Monitor frequency and gaps affect coverage.
* Optional `monitorInventory` enables automatic watchlist cleanup. Send `{"complete":true,"ids":["m1","m2"]}` alongside `monitors`, using up to 1024 unique stable IDs from the same consistent read. Include **all** monitors, even paused ones, groups and those outside the telemetry limit. Omit the inventory on errors, partial access or overflow. A successful empty inventory with `monitors: []` removes every watched monitor. Stale snapshots, invalid inventories, rejected monitor rows and conflicts between measurements and inventory skip cleanup.
* `sensors`: up to 128 `{id,name,value,unit}` records, finite numeric reading with short unit. Use an explicit allowlist. Cluster, node, sensor and monitor names are display labels up to 64 characters.
* `stats`: optional numeric `running`, `stopped`, `downloadMbps`, `uploadMbps`, `latencyMs`, `blockedPercent`, `downloadBps` (bytes/second), `queued` (download jobs waiting to start), `temperatureC`, `backupOk`, `backupFailed`, `backupAt` (UTC milliseconds). Downloads does not assume zero when a source has not supplied a value. Successful jobs alone do not prove recoverability.
* `history`: chronological arrays of 2–120 nonnegative readings for `clients`, `streams`, `lights`, `plays`, `downloadMbps` and/or `uploadMbps`. Use evenly sampled values, resetting on gaps. No placeholder trend lines.

## Upgrade and rollback

[Back up](BACKUP.md) before upgrading, and rehearse the restore on a separate copy. Layout 3 uses `GET /api/dashboard?layout=3`, then `PUT` to that same URL with the returned ETag as `If-Match` and the complete updated document. Reload on conflict. Widget instances and app groups are stored separately from the legacy projection. A first read of an older layout does not require saving or re-enrollment. Keep the same volume during an image rollback. Older clients do not understand groups or new card settings; avoid editing from older tabs. Never replace a live database to roll back an image.
