# Lumo → Hermes question handoff

The handoff is off by default, and Lumo shows no Hermes controls until the operator creates the `attention-hermes` directory. If the directory exists without a fresh heartbeat, **Ask Hermes** stays visible but disabled. Lumo queues one request only when an admin sends the editable question for a saved check and the operator has published a fresh heartbeat. Opening the composer, choosing a suggestion or polling does not submit a question. It is not a continuation or a DM. Results go back to Lumo. Nothing here installs a timer, touches the live data volume, or changes Hermes services, config, or approvals.

## Fixed spool protocol

Use the `attention-hermes` directory under Lumo's persistent data directory, or stage its fixed files in a private local directory on the Hermes host. In direct mode the directory must be owned by the Lumo/consumer effective UID, with mode `0700`. Files must be private, single-link regular files owned by that UID; use `0600` and atomic same-directory rename. No symlinks. A bridge doing local staging must apply the respective receiving UID and modes on each side.

| File | Publisher | JSON |
| --- | --- | --- |
| `heartbeat.json` | Operator or trusted bridge | `version:1`; `at`: epoch ms; `generation`: operator-chosen lowercase UUIDv4, stable while enabled and rotated on every explicit activation. Age must be under 150 seconds; 30 seconds of future clock skew is allowed. |
| `request.json` | Lumo | `version:2`; `id`: lowercase UUIDv4; `generation`: copied from the active heartbeat; `key`: `monitor:<id>`, `disk:<id>`, or `backup`; `message`: exact reviewed alert context, `\n\nQuestion:\n`, and the exact submitted question; `queuedAt`: epoch ms. No other fields. |
| `result.json` | Consumer or trusted bridge | `version:1`; same `id`; `state`: `completed` with an `answer` (at most 500 Unicode code points of single-line plain text), or `failed` without an answer. Lumo associates results only with the outstanding UUID. |

The admin-only, same-origin `POST /api/attention/hermes` requires `{ "key": ..., "message": ..., "context": ..., "contextTag": ... }` with a watched key. `context` and `contextTag` must both match that check’s current `shareContext` and `contextTag` from `/api/attention`. The tag is opaque API metadata: Lumo binds the key and exact preview bytes with an ephemeral keyed SHA-256 HMAC. It is not part of the preview or spool, and a server restart invalidates old tags. An outdated, missing, or mismatched preview or tag gets `412` and nothing is queued. A missing, invalid, stale, or replaced discovery snapshot during admission also gets `412`. Refresh and review the new preview, then explicitly send again; do not retry automatically.

Extra fields are rejected. The question must contain visible text. The question and framed model message are both validated, and the context, separator and question **together must fit in 600 UTF-8 bytes**. The POST allows up to 4 KiB of JSON to accommodate escapes. LF and tab are allowed. Other C0/C1 controls, Unicode format controls (except joiners used in text), Unicode line/paragraph separators, and ill-formed Unicode are not allowed. The pinned Hermes build can expand built-in file, directory, Git, URL, diff and staged-content references **before** inference even in safe mode. Lumo rejects those directives and a leading slash command in the question before framing, and the worker validates the resulting message independently. A key suffix is 1–64 ASCII letters, digits, underscores or hyphens.

The consumer rejects malformed or oversized spool documents, extra fields, duplicate JSON keys, and requests dated over 30 seconds into the future. Private receipt reads allow 8 KiB for JSON escaping; the request limit stays at 4 KiB. Lumo allows one outstanding job and waits at least 30 seconds between admitted requests. A ten-minute-old request is not started. Stop the heartbeat publisher and worker when disabling; expiring the heartbeat alone does not cancel an already admitted turn. Re-enable with a fresh generation, never a timestamp-only cutoff. Settle pending requests from earlier generations as failed without forwarding them for inference.

## What is sent and what is saved

Lumo sends **the visible alert preview and the submitted question** as one model user message, including when you type your own question. The preview contains the source, state, a reviewed or generic label, and a checked time when available. Lumo never adds raw display names, check keys, ID hashes, links, provider messages, or raw summaries to the model text. Storage and backup context can include a typed free-space percentage or backup counts without guessing a cause.

- Kuma uses `Kuma monitor` unless the operator provides an exact reviewed `modelAlias`: `Proxmox`, `Proxmox Backup Server`, `Plex`, `qBittorrent for Plex`, `qBittorrent`, `Portainer`, `Tautulli`, `Audiobookshelf`, `qBittorrent for Audiobookshelf`, `Immich`, `Speedtest`, or a monitor name from the private alias file below. Lumo does not infer aliases from display names.
- Storage uses `Storage volume` unless its ID and name both exactly match the same volume name in the private alias file. Backups always use `Backup jobs`.

Names that belong to one installation are never built into Lumo. To use them, place `hermes-aliases.json` in the data directory, owned by the app user with mode `0600`:

```json
{"version":1,"monitors":["Garden Lights"],"volumes":["media-1"]}
```

All three fields are required. Each list holds at most 64 names; use an empty list for none. Monitor names have up to 48 letters, digits, spaces, parentheses or hyphens, starting with a letter or digit and ending with one or a closing parenthesis. Volume names have up to 32 ASCII letters, digits, underscores or hyphens. Everything listed can be sent to the model provider, so review each name first. Listing a monitor name only permits it: the feed must still supply it as `modelAlias`. A missing, unreadable, non-private or malformed file adds no names, and those checks use the generic labels. Lumo reads the file again on each request, so no restart is needed; refresh an open preview after a change. Older images ignore the file.

Kuma observations may include `observedAt` in integer Unix milliseconds. Lumo uses it only if it is at most five minutes old and no later than either the snapshot or the current time. Otherwise the available feed timestamp is labelled as a snapshot, not an observation. A down monitor may supply `diagnostic: { "kind": "http_status", "status": 503 }` with an integer status from 400 to 599, or an object containing only `kind` set to `timeout`, `dns`, `tls`, or `refused`. Lumo includes a typed diagnostic only with explicit `group: false` and an observation that is still fresh at admission. Legacy monitors can show status but cannot supply a diagnostic. Ineligible, malformed, or absent diagnostics on a down check produce “No error code supplied”; Lumo does not infer a code from arbitrary source fields or probe the monitor.

Details you leave in the visible question are part of what you send. The pinned route still has Hermes' built-in model instructions and provider protocol; the app supplies no system prompt, tools, files, memory or previous conversation. The answer filter rejects obvious links, endpoints, markup, control characters, and credential-like output rather than truncating it. It is not a secret detector. Answers are advisory: display them as plain text, never execute them or render them as markup.

**Do not include passwords, tokens, private URLs or other sensitive information.** The text is sent to the configured model provider (the private bridge uses OpenAI Codex); this is not local-only inference or automatic redaction. Lumo keeps the most recent request and result in its private spool until replaced, and Hermes can retain the turn in the local gateway session and transcript. The pinned Codex request builder sets `store: false` and does not continue a provider-side conversation; that flag is not a promise of zero provider retention, logging or training. The account's [OpenAI data controls](https://help.openai.com/en/articles/5722486-how-your-data-is-used-to-improve-model-performance) and applicable policies still apply.

## One poll on the Hermes host

For offline validation from the checkout (Python 3.11+, stdlib only):

```sh
python3 -B -m unittest discover -s tools -p test_hermes_handoff.py -v
```

Run the reviewed `lumo` executable on the Hermes host, outside the web container. The operator supplies the absolute paths, provider, and model, never the app or spool. The Hermes executable must be the exact reviewed/pinned launcher and must target a dedicated, private, already authorized Hermes home whose local runtime and dependencies are already prepared. Do not point it at the production gateway or rely on a mutable unreviewed launcher. Do not copy credentials into the handoff or put them in environment arguments. The consumer allows the built-in `openai-codex` and `nous` routes, requires an explicit model, and refuses the account's default Hermes tree. If a reviewed dedicated runtime is not available, leave the heartbeat unpublished.

```sh
lumo hermes \
  --spool-dir /operator/spool/attention-hermes \
  --journal-dir /operator/private/handoff-claims \
  --reviewed-hermes /operator/bin/reviewed-hermes \
  --hermes-home /operator/private/dedicated-hermes \
  --provider openai-codex --model "$HANDOFF_MODEL"
```

Before a new producer's first activation, create a private (`0700`) journal directory on a durable **local** filesystem separate from the spool, then run `lumo hermes --init-journal /operator/private/handoff-claims` once. Polling requires the same private journal and matching schema. It never creates or replaces it. Use one journal for all polls of one Lumo producer. A lock serializes polls. The consumer commits a claim and request fingerprint before invoking Hermes, then commits the terminal result before atomically publishing `result.json`. A matching finished run can be republished without another inference. A claim left incomplete by a crash is marked `failed` on the next poll. It never auto-runs. Reusing an ID with different data is invalid. If the journal is lost, stop the heartbeat and reconcile with Lumo before restarting. Replacing it with an empty journal loses replay protection.

Stdout reports one static outcome (`disabled`, `idle`, `busy`, `already-result`, `completed`, `failed`, `superseded`, `invalid-spool`, or `io-error`). For the last two outcomes, `lumo hermes` exits with status 1 and the Python consumer exits with status 2. No request or result contents are logged by the consumer. Treat `failed` as a terminal Lumo result and do not retry the UUID. `superseded` means the request was replaced or removed during the run, so no result was written over a newer request.

### Python consumer and older Node images

Existing Node installations and Python bridges can keep using the reviewed Python consumer on the Hermes host. To poll with it, replace `lumo hermes` with `python3 -B tools/hermes_handoff.py` and keep the same arguments. For a new producer, the same substitution works with `--init-journal`. Keep the existing journal when changing the app image or consumer.

## Private bridge contract

The bridge owns authentication, transport, file staging and heartbeat publication. No transport is installed here. Use one operator-selected fixed program and fixed destinations. Do not use host, user, command, filename, paths or executable arguments from the app payload. If remote transport is necessary, run the consumer on the Hermes host and keep its journal there:

```python
from hermes_handoff import HermesRunner, consume

runner = HermesRunner(reviewed_hermes, dedicated_hermes_home, provider, model)
outcome = consume(local_staging_dir, private_local_journal_dir, runner)
```

Stage only the current fixed heartbeat and request under the consumer UID, using atomic rename. Validate the original request's strict UTF-8, unique keys and schema before forwarding it; never normalize away invalid input. Check the existing journal before publishing readiness. Pin the reviewed producer revision and verify the actual workload isolation before operating the spool. Reuse the journal across staging directories, bridge disconnects, and restarts. Relay only the validated `result.json` for the same UUID as the still-outstanding Lumo request, atomically, on the Lumo side. Never relay CLI streams or diagnostics. If transport drops after claim, do not start a second turn; a later poll either republishes the stored answer or settles the interrupted claim as failed. Use a single logical publisher for each spool file and do not buffer a backlog.

### Upgrade and rollback boundary

- The alert-context update and its `0.5.0-dev.2` rollback both use v2. Pin only the exact reviewed versions (`0.5.0`, and `0.5.0-dev.3` as its rollback) in the private bridge, in addition to its independent image digest and workload restrictions. The v2 app can display a previous v1 result but never submits v1. The bridge preserves a matching terminal result and settles any unresolved request of the wrong protocol or generation as failed, without a model call.
- Before switching the app or bridge, prevent new sends at the server or trusted ingress, including from already-open browser tabs. Verify the gate rejects the Hermes POST while the existing worker can still publish a receipt. A disabled button, a briefly empty queue, or a stale heartbeat alone is not this gate. Let any admitted request settle. Verify the last accepted UUID has a matching durable terminal receipt (or that there was no request). An ambiguous or missing receipt is a stop condition; reconcile it without rerunning the turn.
- Stop future polls, let the current poll exit, then disable publishing under the existing operator lock. Recheck the terminal receipt and that readiness is off. Back up installed scripts, activation record and private spool; keep the claims journal, never replace it with an empty one. Keep the send gate across replacement. After the old app container is no longer running, recheck the final request and its matching terminal receipt before archiving or activating the new worker: a request forwarded before the gate could finish late. Activate only the approved digest after checking matching scripts and container/runtime pins. Rotate the generation, verify heartbeat, remove the send gate, and explicitly send one benign synthetic question to verify its matching answer in Lumo. Confirm opening or editing the composer does not create a request. Do not retry an uncertain submission.
- Before pinning the rollback digest, pause and drain automatic deployment reconciliation and verify it cannot overwrite the manual pin. Keep it paused until its approved target matches the desired runtime again. Use the same send gate, receipt checks, journal and generation handling for rollback.
- The approved `0.5.0-dev.2` rollback app understands v2 and can display a matching terminal result without replaying it. Do not convert a request to an earlier format, resubmit an archived request, or reuse a generation. Only a new explicit send from that rollback app uses its prior question-only behavior.

## Why the empty toolset is explicit

The installed Hermes source revision checked was `064c0c9df2d1df27a813b5978bcd11fd757dcb2d`. The reviewed CLI form is `hermes chat --safe-mode --toolsets= --max-turns 1 --format stream-json --provider … --model … --query=…`. No unconfigured fallback: **do not substitute `-t none`, omit the toolset flag, or use `--ignore-rules` alone**.

- In `hermes_cli/gateway_chat.py`, `_requested_policy` retains the empty flag and parses it into a literal JSON `toolsets: []`; omitting the flag sends no selection. `gateway/session_policy.py` keeps explicit lists, and `tools/toolsets.py` treats an explicit empty CLI list as no toolsets, not default tools/MCP. The safe worker passes `list(policy.toolsets)` to `AIAgent`, distinguishing `[]` from `None`. On this revision, `none` is not a valid toolset.
- `--safe-mode` implies config/rules bypass, requires an explicit model, and executes the turn in a fresh managed worker with user plugins, shell hooks, outbound webhooks, native MCP and context/memory injection disabled. It is not by itself a no-core-tools flag. Built-in inference transport still runs. See the [CLI reference](https://hermes-agent.nousresearch.com/docs/reference/cli-commands) and [security guide](https://hermes-agent.nousresearch.com/docs/user-guide/security); recheck the launcher and owner implementation on upgrade before publishing a heartbeat.
- The consumer uses argv, no shell, closed stdin, no ambient gateway/approval/provider environment, 45 seconds max per CLI invocation, ≤64 KiB of internal stdout, and discarded stderr. It accepts only the expected stream-JSON protocol and one terminal result; an unexpected tool event fails the poll. The CLI timeout bounds the consumer, not a promise that a locally admitted gateway turn was canceled: the CLI can detach. The durable claim prevents a second submission after an ambiguous outcome.
- The earlier offline runtime probe exercised the actual parser, safe policy, schema resolver and model-facing agent transport against a loopback fixture. The explicit empty list advertised zero tools; a `file` control advertised tools, and safe MCP discovery returned empty. The standalone CLI carries its query in process arguments; the private bridge passes its question via stdin. The standalone CLI's normal local connection can ensure a gateway, so do not point it at the live profile as a test fallback.
- The composer candidate was tested offline against a fixture owner with the pinned gateway client and Codex request builder. The test checks a fresh finite submission, exact multiline user text, no conversation continuation or tools in the constructed request, and the unchanged terminal-stream contract. It does not validate a live provider response, account retention settings, the deployed digest or running timer.
