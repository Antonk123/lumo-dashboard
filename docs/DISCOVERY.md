# Discovery and integrations

Use **Discover → Import Homepage** with a local `services.yaml`, or connect an operator feed for the administrator. Without a feed, Discover opens on the import. Both show a review list. Select the apps you want, then choose **Add**. No automatic writes, favorites or removals. URLs are matched after browser normalization and trimming a final slash. Deleting a shortcut makes it eligible again. New shortcuts are saved to the current account only. The optional feed and integration metrics are never sent to non-admin accounts.

Homepage parsing runs in the browser (512 KiB, up to 500 links, nested groups, no aliases). Only groups, names and HTTP(S) links are used. URL userinfo, query strings and fragments are excluded. Review hostnames and paths: if secrets are embedded in a name or path, do not import it. Treat supplied URLs as untrusted. Do not put credentials in any link or label. The logo picker uses 36 local [Simple Icons](https://simpleicons.org) marks. Names and trademarks belong to their owners. No logo CDN requests.

## Editing an imported link

You can change a shortcut's name and launch URL, for example from a local address to a reverse proxy. Discover remembers the original normalized URL as well as the current URL. The inbox, Suggested and Homepage review use the same matching rule. Names alone never match: separate ports and paths can represent distinct instances. Deleting the shortcut releases its original match.

Choose **Edit** beside a suggestion or Homepage import, change the name, URL, category, description or icon and choose **Save & add**. This saves one app. Use **Back to Discover** to return without saving, or use **+** and **Add** to take several suggestions as they are.

For administrator accounts:

- If you already saved the DNS address and see the same service at its IP address, use **Edit → Link to an existing app** on that suggestion. Check the URL and choose **Link** beside the right app. This replaces its previous discovery association without changing the shortcut, group or favorites. Lumo cannot infer identity from a name alone.
- Use **Settings → Apps & groups → Edit → Status source** to change the association or select **Launch URL only** to remove it. Direct checks take precedence. **Source:** labels a result for a linked endpoint, not a TLS or availability check of your new URL. **No check configured** means no result was provided, not that the app is down. Editing a shortcut never changes the collector's targets.
- **Edit → Hide suggestion** removes an item from Suggested and the dashboard count, not the source. Use **Hidden → Restore** to bring it back. Hiding does not affect a manual Homepage import or another user's dashboard. Layout 3 stores up to 512 endpoint fingerprints in `hiddenDiscovery`, not a copy of the feed. Older layouts omit this list; an explicit empty list clears it.

Layout 3 apps can include a `discoveryKey` (lowercase SHA-256 hex of the normalized original URL). It is a matching hint, not a credential. It is stored by shortcut ID inside the account's existing v3 layout, not in the legacy dashboard row. As with other v3-only settings, avoid editing during rollback: writing with an older image can discard the mapping.

## Optional operator feed

Optional fields for the fresh administrator view only (same 512 KiB total snapshot limit):

- `resolvers`: up to eight records with unique `id`, a distinct display `name`, and integer `queries` and `blocked` counts for the same interval. Keep unavailable sources present with just their ID and name so totals remain unknown. Do not send client names or domains. Omit the field for legacy `stats.blockedPercent`.
- `playback`: up to 12 **current** sessions. Supply reviewed `viewer` and `player` labels (64 characters each), `title` (200), `state` (`playing`, `paused`, `buffering`) and optionally `quality`, `decision` (32 each), `positionMs` and `durationMs`. Lengths are in UTF-16 code units. Use only if **all** administrators may see these fields. Never include these rows in history, logs, backups or questions. The default collector does not provide them.
- Optional `poster` on a session: re-encode on the trusted operator as a small static WebP without metadata (single VP8 or VP8L chunk, up to 320 × 480, 12 KiB decoded file), then prefix standard padded base64 with `data:image/webp;base64,`. No remote URLs, paths or access tokens. Missing artwork does not suppress the session.

No provider connection is required to run the app or tests. A separately managed, trusted operator can publish `discovery.json` in the data directory. Run the collector on a trusted operator host, outside the Lumo web container, using a reviewed executable or script. Do **not** put a Docker socket, API key, network scanner or service configuration inside the web container. Do not schedule automatic execution of code pulled from a development branch. Keep the local configuration outside version control. The example uses fictional names.

```json
{
  "providers": {
    "portainer": {"base":"https://containers.example.test", "env":"PORTAINER_READ_KEY", "endpoint":1},
    "proxy": {"base":"https://proxy-admin.example.test", "env":"PROXY_READ_TOKEN", "suffix":"example.test"},
    "plex": {"base":"https://media.example.test", "env":"PLEX_READ_TOKEN"},
    "ha": {"base":"https://home.example.test", "env":"HOME_READ_TOKEN"},
    "unifi": {"base":"https://router.example.test/proxy/network/integration/v1", "env":"NETWORK_READ_KEY"}
  },
  "links":[{"name":"Photos","url":"https://photos.example.test/","category":"Home"}],
  "check":["https://photos.example.test/"],
  "volumes":[{"name":"Media","path":"/srv/media"}]
}
```

Remove unused providers. Use a protected operator environment and minimum necessary read permissions. Supply a valid bearer token for Nginx Proxy Manager. If your API uses expiring tokens, renew them outside the collector. Set a UniFi site ID if you have multiple sites. Provider HTTPS is verified by default. Use `tlsName` to select an existing certificate name on a private HTTPS address. Do not opt into plain HTTP for credentials on untrusted networks. Only explicitly listed check URLs that are also in the catalog are requested, with no redirects or auth. Use safe read-only endpoints without side effects. An imported link cannot cause an HTTP probe.

Take one sample with the reviewed Rust executable on the operator host.

```sh
lumo collect /protected/collector.local.json /protected/output
```

For continuous sampling, add `--interval 60` to the same command. An attempt that fails leaves the previous snapshot in place. Interval mode keeps running and reloads the configuration on each attempt.

The Python collector can publish the same feed for the current Rust image and for older Node images. Use a reviewed copy of `tools/collector.py` with Python 3.11+ and `urllib3` 2.x. Pin reviewed dependencies in your deployment.

```sh
python3 tools/test_collector.py
python3 tools/collector.py /protected/collector.local.json /protected/output
```

### Plex session details

Both collectors report only the count by default. For **all administrators** to see current viewers, titles, players and progress, install `tools/plex_playback.py` next to the reviewed Python collector and set `"playback": true` inside `providers.plex`. Set `"posters": true` there as well for artwork. Install a supported, patched Pillow build with WebP support on the operator host for that option. These options apply to the Python collector, not `lumo collect`.

The operator reads `/status/sessions` and requests resized images only for numeric library references. Episodes use series art, then season art if no series reference exists. No episode stills. The total includes sessions beyond the first twelve; missing or invalid details and unavailable images are omitted. Only the current snapshot should contain this data: exclude it from backups, diagnostics and historical samples. Disable the options and publish a fresh count-only snapshot to remove details.

### Delivering the snapshot

Use a trusted output directory outside the web container that the web process cannot write to. Deliver the single generated file atomically as the app user, mode `0600`, to `/app/data/discovery.json`. Never publish the complete operator configuration. Run every 1–2 minutes. An alternative exporter must use the schema below with UTC milliseconds, at most 500 entries, 64 distinct disk options (three per card, see [Widgets](WIDGETS.md)) and 512 KiB in total.

```json
{"version":1,"at":1700000000000,"apps":[{"name":"Photos","url":"https://photos.example.test/","category":"Home","source":"Proxy","status":"up"}],"metrics":{"streams":0,"plays":5,"clients":7,"devices":2,"lights":1,"entities":150,"version":"2026.1"},"disks":[{"name":"Media","free":4000000000,"total":8000000000}]}
```

Portainer discovers containers declaring `lumo.url` or `homepage.href`; use `lumo.name`, `homepage.name` or the container name. Add `overrides` keyed by container name with `name`, `url`, `category` or null to exclude. Ports alone do not describe a safe web UI. The proxy adapter accepts enabled, non-wildcard vhosts under the selected DNS suffix; overrides use the full hostname as key. Sources: `Proxy`, `Portainer`, `Homepage`, `Manual`.

An operator reporting a failed HTTPS check can include `"failure": "tls"` alongside `"status": "down"`. Lumo shows **TLS check failed** rather than implying the host is offline. Older clients see a failed check. Never include exception text or disable certificate verification.

HTTP status: `up` = 2xx/3xx response, `protected` = 401/403, `down` = other status or connection failure. This does not prove a working login or a functioning backend. `running`/`stopped` describe a container only, `unknown` is not checked. Visible dashboards refresh every minute. After five minutes without a new sample the app hides provider metrics and marks status unknown. **Widgets** lets the admin add Plex session count, Home Assistant lights on (light entities, including groups), UniFi clients and storage. `plays` is optional 24-hour history; the bundled direct Plex provider reports active sessions only. Do not aggregate aliases of the same volume.
