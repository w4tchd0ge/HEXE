# Tools, Target & Services

*Part of the [HEXE wiki](../Home.md). See also [Architecture](../01-Architecture.md) ·
[Tutorials](../10-Tutorials.md).*

The **Target** tab is where an engagement's *infrastructure* lives — the site map built
from traffic, the hosts and services imported from scans, and the scope editor — and the
**Tools** tab is the launcher that fires external FOSS tools (nmap, ffuf, nxc, sslscan, …)
at those services under a strict gate. Everything here obeys the house rule the whole app
is built on: **HEXE never auto-sends, never shells out, and never runs a tool at a target
without a scope verdict and a confirmation.**

> Authorized use only. Scope is not advice here; it is a gate a run has to pass, twice.

---

## Purpose

- Turn scans into a browsable **asset model** (hosts → services) that survives reloads and
  never silently loses data (`hexe-core/src/assets/mod.rs:1`).
- Offer, per service, exactly the tools that *fit* it — matched by service name, port and
  TLS — as reviewable argv, never a shell string (`hexe-core/src/actions/mod.rs:1`).
- Run those tools as **background jobs**: limited, cancellable, sandboxed in a private
  directory, with output stored compressed and re-parsed back into the asset model
  (`hexe-core/src/jobs/mod.rs:1`).
- Hand tools **credentials** without ever writing a secret into argv or the project
  (`hexe-core/src/creds/mod.rs:1`).

---

## How it works

### Assets: scan → hosts & services

A scan is a *file*, not a live capture. `AssetStore` ingests nmap XML (`-oX`,
`crate::tools::parse_nmap_xml`) and grepable output (`-oG`, `assets/gnmap.rs`) into a single
`NmapRun` shape, then merges it: re-importing **updates** fields a newer scan reports,
appends one `Observation` per service, and **never deletes** — a port the latest import
dropped is just `Service::seen_in_last_import = false` (`hexe-core/src/assets/mod.rs:6`).
The same bytes twice are an `ImportOutcome::Duplicate` no-op. A file dropped on *Import
scan…* is sniffed first (`assets/sniff.rs:134`) so plain nmap output, a stray JSON, or a
binary gets a precise "import the `.xml`/`.gnmap` instead" message rather than a parse
failure.

Scan files are **untrusted**: imports are byte-capped (`MAX_IMPORT_BYTES`), parsed off the
async threads, and merged in one transaction so a malformed file imports nothing. Hostnames
are stored `validated = false` unless they pass the strict checks in `assets/validate.rs`,
which the tool launcher *also* applies to every argv value. Storage is
`<project>/assets.sqlite` (0600, WAL, `application_id` `"hxas"`); the `jobs` table lives
here too.

When a job linked to a service finishes, `AssetStore::finish_job` files its parsed results
under that service in the same transaction: ffuf hits become `DiscoveredUrl`s (only URLs
that pass `validate::http_url` **and** point at the service's own address or validated name
and port), sslscan reports become `TlsRecord`s with HEXE's own `TlsResult::assess`ment
(`hexe-core/src/assets/mod.rs:33`). nxc output is parsed best-effort from stdout
(`assets/smb.rs`), raw output always kept.

### The Target tab (TUI)

`tools/target/mod.rs:1` is a one-row strip picking **Site map | Services | Scope**.

- **Site map** is a tree over the engine-built `hexe_core::sitemap::SiteMap` (origins →
  path segments → requests), kept live from `HistoryAdded` notices; its selection narrows a
  `HistoryTable` of the rows underneath (`hexe-core/src/sitemap/mod.rs:1`).
- **Services** is a host → service tree beside a detail pane, fed by nmap imports.
- **Scope** is the include/exclude rule editor. On the tree, `a` adds the selected item
  (and everything below it) to scope, `e` excludes it, `u` undoes (50 deep, session-only);
  the first enabled include asks once.

### The actions model — `[[actions]]` and service actions (S3)

An `ActionDef` (`hexe-core/src/actions/def.rs:251`) names a `tool`, a `ServiceMatch`
(service names with `ssl/` semantics, ports/ranges, protocol, TLS — `def.rs:158`), an
`ActionClass` (`Passive`/`Active`/`Intrusive`) and an argv `Template`. Built-ins ship in
`assets/actions.default.toml`; users add `[[actions]]` to `config.toml`. The registry's
three entry points (`hexe-core/src/actions/mod.rs:11`):

- `actions_for(service, host, env)` → the "Run ▸" rows, grouped by class, each carrying its
  tool's `Availability` (resolved path, version, or an install hint) and a `blocked_reason`.
- `prepare(id, host, service, env)` → a `PreparedAction` (exact argv, display command,
  **scope verdict**) or a `Blocked` with a `BlockReason`. **Nothing is spawned.**
- `PreparedAction::approve(Approval)` → `ApprovedAction`, which checks the needed
  confirmations (first-run command confirm, scope override) and whose `job_request` becomes
  the S4 `JobRequest`. `recheck_scope` runs once more against the *live* scope right before
  the job is queued.

**No shell, ever:** one template element is one argv entry, and every value passes
`assets/validate` before substitution — a failing value blocks the action with a reason.
Ad-hoc `[tools.<id>]` entries stay separate (`{target}` = a typed URL/CIDR) and are
deliberately **not** auto-surfaced on services (no class, no service match, unreviewed
argv); an `[[actions]]` may *name* one as its `tool` to reuse its binary/version/hint (see
CLAUDE.md, decision "Service actions vs `[tools.<id>]`").

### Argv review, scope confirm (QA-310) & the edit denylist (L5)

Scope is checked on the address connected to **and** on every hostname argument
(`crate::scope::check_tool_target`): `Denied` blocks; `NeedsConfirmation` needs a per-run
`ScopeOverride` recorded in the confirm. Intrusive actions *always* confirm; none is
built-in. Per **QA-310**, a host-less include (`*` host) puts a host in *tool* scope only
when it has no path/port/protocol limit — `/app` or `:8443` alone names no host for tools
(URL matching is unchanged).

A command may be **edited** before running, but an edit is untrusted — it is stored in
`project.toml` (`[settings.actions.edited]`) and travels with a shared project — so
`actions/edit_rules.rs:1` applies a **denylist plus generic rules**, not an allowlist: an
edit may not add command-running, file-reading/writing or intrusive options, new local
paths or `@file`. ffuf's `-w` parts must each be `{wordlist}[:KW]` and its keyword may not
sit in `-u`'s scheme/authority; nmap edits may add no script category/pattern/intrusive
script. A remembered edit the rules now refuse is ignored, not blocking. Definitions in the
user's own `config.toml` are trusted as written.

### Jobs (S4): the private dir, limits, zstd output

`JobManager::submit` queues a `JobRequest` (`hexe-core/src/jobs/mod.rs:1`). Scheduling is
FIFO under three caps — global `max_concurrent`, `per_host_concurrent`, and a
`per_host_min_interval` — so a busy host is *skipped*, not waited on, and other hosts keep
moving. Each job runs in **its own process group** with stdin closed, in a **private 0700
temp dir** created 0700 in the `mkdir` itself (no chmod window — `jobs/manager.rs:1100`)
holding `{output_file}`, deleted once the result is stored. The inherited environment loses
`HTTP(S)_PROXY`/`ALL_PROXY`/`NO_PROXY`. Cancel sends `SIGTERM` then `SIGKILL` to the group
after `kill_grace`; a timeout does the same and marks the job failed.

Output is stored compressed: `jobs/blob.rs:20` packs with the pure-Rust `ruzstd` encoder
(fastest level) and **falls back to raw** if the young encoder panics or a frame won't
decode back to the input. Unpacking treats the DB as untrusted (size-capped, a bad frame is
an error, never a panic).

### Credentials (S6/S7): keyring, 0600 job files, nxc `{creds.file}`

Secrets (passwords, NTLM hashes, tokens) live **only** in the OS keychain via `keyring`
behind HEXE's own `creds::SecretBackend` trait — `KeychainBackend` on the real app,
`MemoryBackend` in tests (`hexe-core/src/creds/backend.rs:26`). Keychain service is
`hexe`, account `<project id>/<credential id>`. **References** (`CredentialRef`: id, label,
kind, user, domain, key-file path, host hints) live in `<project>/credentials.toml` (0600).
No keychain ⇒ *unavailable* with a reason (no plaintext/encrypted-file fallback).

A secret never rides in the `PreparedAction`: after approval the engine reads it and writes
it to a **0600 file in the job's private dir** (`creds/deliver.rs:32`, marker
`{creds.file}`), tracked so a panic or quit can wipe it, or into `secret_env`. argv only
with `secret_in_argv = true` and a per-run warning. nxc reads an existing path as a one-line
credential list, so **S7 passes `{creds.file}` to `-p`/`-H`, never argv**; an action's
`cred_kinds` picks which credential kinds (and so which flag) it accepts
(`def.rs:277`,`303`). The output scrub list masks the secret and its common encodings
(`creds/deliver.rs:130`).

### Wordlist auto-detection (L3)

HEXE ships no wordlists. When an action's wordlist isn't configured, `actions/wordlists.rs`
checks the usual SecLists and dirb locations (Debian/Kali, Homebrew, `/opt`) and offers the
first file found — an *existence check only* (`check`), run on the blocking pool, never
opening or reading anything. The pick is saved through the J5 config writer.

### The ffuf `-request` session (L11) & live hit recording (L11b)

Ticking *Use session from history* on an ffuf run takes the newest same-origin, in-scope
Proxy/Recast request carrying a `Cookie` or `Authorization`, rewrites the `-u {origin}/…FUZZ`
pair to `-request {request_file}` + `-request-proto`, and nothing else changes
(`hexe-core/src/actions/session.rs:1`). The request file is built by the engine *at submit*,
never shown to the UI, and handed down as a `JobSession`: a **0600 file in the job dir,
wiped at job end/quit/panic**, shown as `«session template #N»`. A session run always
confirms, is never batched, and is never kept for re-runs. The vet skips only HEXE's exact
`-request … -request-proto` shape — a user-typed `-request` stays retargeting and is
refused. **Live hit recording (L11b)** runs ffuf with `-replay-proxy` pointed at a private,
per-job recorder confined to the run's origin (`actions/prepare.rs:458`, `RecorderUse`),
instead of replaying hits after the run.

---

## Design choices & rationale (WHY)

- **Scans are files, merges never delete.** An engagement accretes knowledge across many
  scans; a later `-F` fast scan must not erase a service an earlier `-sV` found. Append
  observations, flag `seen_in_last_import`, keep everything (`assets/mod.rs:6`).
- **No shell, one element = one argv entry.** The single largest footgun in "launch a tool"
  features is string interpolation into `/bin/sh`. HEXE forbids it structurally and
  validates every substituted value, so a hostname from an untrusted scan file can't become
  an injection (`actions/mod.rs` Safety rules).
- **Scope checked twice.** The live scope can change while a confirm dialog is open, so
  `recheck_scope`/`approve` re-verify right before queueing, and the job manager checks a
  third time at submit (`actions/mod.rs:11`).
- **Edits are a denylist, config is trusted.** A shared `project.toml` carries edits, so
  they're untrusted and must *subtract* capability; a user's own `config.toml` is the user
  speaking and is trusted as written (`edit_rules.rs:1`).
- **Secrets never touch argv or disk-in-the-clear.** Keychain-only storage + 0600 job
  files + a scrub list is the whole S6/S7 posture; nxc's file-reading flags are a feature,
  not a workaround (`creds/mod.rs:1`, `creds/deliver.rs:1`).
- **0700 dir created atomically, output zstd-with-fallback.** A private workspace means a
  tool can't read a sibling job's loot; compressing with a *young* pure-Rust encoder is
  made safe by always being willing to store raw (`jobs/blob.rs:1`).

---

## Use cases

- **Recon → action:** import an nmap `-oX` file, open **Services**, pick an HTTPS service,
  *Run ▸ ffuf (common)* — review the argv, confirm scope, watch the job, see discovered URLs
  land back under the service.
- **Authed fuzzing:** capture a logged-in request in the proxy, run ffuf with *Use session
  from history* so the fuzz carries your cookies without you pasting them anywhere.
- **SMB sweep:** store a credential in the keychain, run nxc against an in-scope host; the
  password reaches nxc as a 0600 `{creds.file}`, parsed results and raw output both kept.
- **Scoped scan expansion:** run a built-in nmap profile across the scope's hosts (L9,
  `actions/scan.rs:1`), each host scope-checked, oversized sweeps warned before they start.

---

## See also

- [Architecture](../01-Architecture.md) — the engine ⟂ TUI split, the `EngineHandle` bridge
  (`.assets()`, `.actions()`, `.jobs()`, `.creds()`).
- [Scope, net & certificates](scope-net-cert.md) — the scope rules the gate consults.
- [Transaction store](store.md) — history and the shared SQLite model assets sit beside.
- [Comparer, Logger & Findings](comparer-logger-findings.md) — where tool discoveries become
  findings.
- [TUI shell](tui-shell.md) — the Action/HitMap plumbing behind the Target and Tools tabs.
- [Tutorials](../10-Tutorials.md) — *import nmap → orchestrate from a host*.
- UX specs: [`docs/ux/target.md`](../../ux/target.md), [`docs/ux/jobs.md`](../../ux/jobs.md).
- Decision log: [`CLAUDE.md`](../../../CLAUDE.md) — ffuf/target spelling, edited commands,
  tool scope (QA-310), credentials (S6/S7), job output storage (S4).
