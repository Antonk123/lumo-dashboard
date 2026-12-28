# Lumo → Hermes observation handoff

The handoff is off by default. Lumo queues one request only when an admin presses the button for a selected check and the operator has published a fresh heartbeat. A poll cannot create a request, publish a heartbeat, or send a DM. Results go back to Lumo. Nothing here installs a timer, touches the live data volume, or changes Hermes services, config, or approvals.

## Fixed spool protocol

Use the `attention-hermes` directory under Lumo's persistent data directory, or stage its fixed files in a private local directory on the Hermes host. In direct mode the directory must be owned by the Lumo/consumer effective UID, with mode `0700`. Files must be private, single-link regular files owned by that UID; use `0600` and atomic same-directory rename. No symlinks. A bridge doing local staging must apply the respective receiving UID and modes on each side.

| File | Publisher | JSON v1 |
| --- | --- | --- |
| `heartbeat.json` | Operator or trusted bridge | `version:1`; `at`: epoch ms; `generation`: operator-chosen lowercase UUIDv4, stable while enabled and rotated on every explicit activation. Age must be under 150 seconds; 30 seconds of future clock skew is allowed. |
| `request.json` | Lumo | `version:1`; `id`: lowercase UUIDv4; `generation`: copied from the active heartbeat; `key`: `monitor:<id>`, `disk:<id>`, or `backup`; `label`: nonempty string (≤64); `source`: `Uptime Kuma`, `Storage collector`, or `Proxmox Backup Server` matching the key; `state`: `down`, `warning`, `stale`, `unknown`, or `ok`; `summary`: string (≤180); `at`: epoch ms or null; `queuedAt`: epoch ms. |
| `result.json` | Consumer or trusted bridge | `version:1`; same `id`; `state`: `completed` with an `answer` (≤500 characters of single-line plain text), or `failed` without an answer. Lumo associates results only with the outstanding UUID. |

A key suffix is 1–64 ASCII letters, digits, underscores or hyphens. The consumer rejects malformed or oversized spool documents, extra fields, duplicate JSON keys, control characters, and requests dated over 30 seconds into the future. A ten-minute-old request is not started. Stop the heartbeat publisher and worker when disabling; expiring the heartbeat alone does not cancel an already admitted turn. Re-enable with a fresh generation, never a timestamp-only cutoff. Settle pending requests from earlier generations as failed without forwarding them for inference.

The prompt is fixed. It receives only the source/state enums, observation timestamp or null, and numeric facts parsed from exact, known storage/backup summary templates (disk percentages or last-24-hour backup counts). Labels (even legitimate names), keys, UUIDs, and verbatim summaries never enter the prompt. No endpoints, raw HTML, logs, credentials or application-supplied commands travel to Hermes. Unknown templates contribute no free-text facts. The answer filter rejects obvious links, endpoints, markup, control characters, and credential-like output rather than truncating it; it is defense in depth, not a general secret detector. Answers are advisory and must be displayed as plain text, never executed or rendered as markup.

## One poll on the Hermes host

For offline validation from the checkout (Python 3.11+, stdlib only):

```sh
python3 -B -m unittest discover -s tools -p test_hermes_handoff.py -v
```

For deployment, the operator supplies the absolute paths, provider, and model, never the app or spool. The executable must be the exact reviewed/pinned launcher and must target a dedicated, private, already authorized Hermes home whose local runtime and dependencies are already prepared. Do not point it at the production gateway or rely on a mutable unreviewed launcher. Do not copy credentials into the handoff or put them in environment arguments. The consumer allows the built-in `openai-codex` and `nous` routes, requires an explicit model, and refuses the account's default Hermes tree. If a reviewed dedicated runtime is not available, leave the heartbeat unpublished.

```sh
python3 -B tools/hermes_handoff.py \
  --spool-dir /operator/spool/attention-hermes \
  --journal-dir /operator/private/handoff-claims \
  --reviewed-hermes /operator/bin/reviewed-hermes \
  --hermes-home /operator/private/dedicated-hermes \
  --provider openai-codex --model "$HANDOFF_MODEL"
```

Before a new producer's first activation, create a private (`0700`) journal directory on a durable **local** filesystem separate from the spool, then run `python3 -B tools/hermes_handoff.py --init-journal /absolute/private/handoff-claims` once. Polling requires the same private journal and matching schema; it never creates or replaces it. Use one journal for all polls of one Lumo producer. A lock serializes polls. The consumer commits a claim and request fingerprint before invoking Hermes, then commits the terminal result before atomically publishing `result.json`. A matching finished run can be republished without another inference. A claim left incomplete by a crash is marked `failed` on the next poll; it never auto-runs. Reusing an ID with different data is invalid. If the journal is lost, stop the heartbeat and reconcile with Lumo before restarting; replacing it with an empty journal loses replay protection.

Stdout is one static outcome: `disabled`, `idle`, `busy`, `already-result`, `completed`, `failed`, `superseded`, `invalid-spool`, or `io-error` (exit 2 for the last two). No request or result contents are logged by the consumer. `failed` is a terminal Lumo result, not a reason to retry the UUID. `superseded` means the request was replaced or removed during the run, so no result was written over a newer request.

## Private bridge contract

The bridge owns authentication, transport, file staging and heartbeat publication. No transport is installed here. Use one operator-selected fixed program and fixed destinations. Do not use host, user, command, filename, paths or executable arguments from the app payload. If remote transport is necessary, run the consumer on the Hermes host and keep its journal there:

```python
from hermes_handoff import HermesRunner, consume

runner = HermesRunner(reviewed_hermes, dedicated_hermes_home, provider, model)
outcome = consume(local_staging_dir, private_local_journal_dir, runner)
```

Stage only the current fixed heartbeat and request under the consumer UID, using atomic rename. Validate the original request's strict UTF-8, unique keys and schema before forwarding it; never normalize away invalid input. Check the existing journal before publishing readiness. Pin the reviewed producer revision and verify the actual workload isolation before operating the spool. Reuse the journal across staging directories, bridge disconnects, and restarts. Relay only the validated `result.json` for the same UUID as the still-outstanding Lumo request, atomically, on the Lumo side. Never relay CLI streams or diagnostics. If transport drops after claim, do not start a second turn; a later poll either republishes the stored answer or settles the interrupted claim as failed. Use a single logical publisher for each spool file and do not buffer a backlog.

## Why the empty toolset is explicit

The installed Hermes source revision checked was `064c0c9df2d1df27a813b5978bcd11fd757dcb2d`. The reviewed CLI form is `hermes chat --safe-mode --toolsets= --max-turns 1 --format stream-json --provider … --model … --query=…`. No unconfigured fallback: **do not substitute `-t none`, omit the toolset flag, or use `--ignore-rules` alone**.

- In `hermes_cli/gateway_chat.py`, `_requested_policy` retains the empty flag and parses it into a literal JSON `toolsets: []`; omitting the flag sends no selection. `gateway/session_policy.py` keeps explicit lists, and `tools/toolsets.py` treats an explicit empty CLI list as no toolsets, not default tools/MCP. The safe worker passes `list(policy.toolsets)` to `AIAgent`, distinguishing `[]` from `None`. On this revision, `none` is not a valid toolset.
- `--safe-mode` implies config/rules bypass, requires an explicit model, and executes the turn in a fresh managed worker with user plugins, shell hooks, outbound webhooks, native MCP and context/memory injection disabled. It is not by itself a no-core-tools flag. Built-in inference transport still runs. See the [CLI reference](https://hermes-agent.nousresearch.com/docs/reference/cli-commands) and [security guide](https://hermes-agent.nousresearch.com/docs/user-guide/security); recheck the launcher and owner implementation on upgrade before publishing a heartbeat.
- The consumer uses argv, no shell, closed stdin, no ambient gateway/approval/provider environment, 45 seconds max per CLI invocation, ≤64 KiB of internal stdout, and discarded stderr. It accepts only the expected stream-JSON protocol and one terminal result; an unexpected tool event fails the poll. The CLI timeout bounds the consumer, not a promise that a locally admitted gateway turn was canceled: the CLI can detach. The durable claim prevents a second submission after an ambiguous outcome.
- The offline installed-source probe exercised the actual parser, safe policy, schema resolver and model-facing agent transport against a loopback fixture. The explicit empty list advertised zero tools; a `file` control advertised tools, and safe MCP discovery returned empty. One packet carried the user turn; a separate message-free probe and the user-turn packet both had no tools. The probe blocked spawned processes and non-loopback connections and observed no user-plugin read. No live provider call was made: this CLI's normal local connection uses gateway ensure, which can start an installed service or replace an incompatible owner. A dedicated, already authorized and reviewed runtime was not established within this no-activation task. Do not use the live profile as a test fallback.
