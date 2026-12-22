# Plugin process runtime (PC8): design note

Status: **design note, 2026-12-15. No code.** The open questions in §8 (O1–O7) are the user's; the
build starts after they are answered. Item `PC8` in `PROJECT_CHECKLIST.md`; parent design
[`plugin-contributions.md`](plugin-contributions.md) §6.10 ("Process contract (a), outline").
Verified against local `main` at `7801e8d2`. Paths are under `crates/` unless they start with `docs/`.

This is a document of its own rather than a §6.12 of `plugin-contributions.md`: that file is the
phase plan for PC1–PC9 and is already long, and this note has to sit beside the process-host
proposal it extends (`docs/design/proposals/playtest-L2-python-steps.md`). §6.10 points here.

## 1. What is already decided, and what this note builds on

| Source | What it fixes for PC8 |
|---|---|
| D1 (2026-12-06) | Process plugins, JSON-RPC over stdio, built last; WASM not now |
| §6.10 (a) outline | Newline-delimited JSON-RPC 2.0, the Apprentice framing and 1 MiB line cap (`hexe_core::apprentice::protocol::MAX_LINE`); hexe is the client; methods mirror the Rhai functions one to one; per-call timeout, then kill; the Rhai corpus contracts are the test plan |
| §6.8, PC6 as built | `exec` capability ("run as a program of its own", asked with the command line shown, `Capability::Exec`, `available()` false today); grants pinned to a SHA-256 over the plugin's files in `<state dir>/plugins/grants.toml`; `runtime = "process"` parses and is refused (`needs a newer hexe`) |
| D3 | Autoload is opt-in, pinned to the hash; a changed hash asks again |
| D10 + PC6 fix round | Secrets in the keychain only, every read through the `secrets` gate |
| PC7 as built | `ScriptedBackend` adapter (hexe keeps the key, mints ids, caps and validates); the host-performed `Fetcher` (`plugin/fetch.rs`: grant, scope, rate, resolved-address checks, no redirects, 5 s, 2 MiB) |
| PT-L2 decision 4 | **One process host** (`hexe_core::process_host`, checklist `PT-L2.1`), the python step its first user; PC8 adds JSON-RPC on top, never a second launcher |
| PT-L2 decision 5 | A python *step* runs where the network cannot be isolated, labelled `not isolated` (see O1: whether plugins follow) |
| PT-L3.0 | Project files never name a program: launch settings are global config only |
| QA-2961 (open, blocks PC8) | Project-overridden plugin settings must not reach a program unchecked (O5) |

Existing code the process host folds together (none of it is replaced; the host becomes the one
place it lives): `render/pdf/sandbox.rs` (`bwrap`/`unshare` lookup and prefix), `render/pdf/mod.rs`
(`process_group(0)`, group SIGKILL, bounded stderr tail, reap grace), `render/pdf/worker.rs`
(rlimits through `rustix`), `pipe.rs` (bounded capture, drain grace), `tools/runner.rs` (job token and
the `/proc` sweep for processes that left the group), `childenv.rs` (`scrub_own`). The workspace
forbids `unsafe` (`Cargo.toml` `unsafe_code = "forbid"`), so nothing may run between `fork` and
`exec` in hexe's own process (`pre_exec`); §2.2 solves that with a trampoline.

## 2. Process model on the shared process host

### 2.1 What is configured where

| What | Where | Who writes it |
|---|---|---|
| `runtime = "process"`, `entry = "<file in the folder>"`, `api`, capabilities (must include `exec`) | `<config>/plugins/<dir>/plugin.toml` | the plugin author |
| The program that runs: by default the folder's `entry`, executed directly (no shell; a script runs through its `#!` line) | the plugin folder | the plugin author |
| A replacement command line, isolation, limits, extra read paths, extra environment | `config.toml [plugin_process.<key>]` (key = the folded plugin id, as `[plugins.<key>]`) | **the user only**: global config, never `project.toml` (PT-L3.0), never written by a plugin |

```toml
# config.toml — all optional; nothing here is needed for a plugin that runs its own entry
[plugin_process.acme-oast]
command   = ["/home/u/venvs/acme/bin/python", "{entry}"]  # argv; {entry} = the hashed copy of the entry
isolation = "auto"       # "auto" (hexe's sandbox) | "none" (the user's own command does it, see 3.3)
memory_mib = 1024        # RLIMIT_DATA
read      = []           # extra read-only paths inside the sandbox (O7)
env       = {}           # extra environment, plain values only (never a secret: 5.3)
```

- `{entry}` is the only placeholder; there is no other interpolation. The manifest cannot set any of
  these keys, so a plugin cannot name a program outside its folder, widen its own sandbox or switch
  it off.
- The `[plugins.<key>]` table stays the plugin's own settings; `[plugin_process.*]` is hexe's and is
  validated by hexe (unknown keys are config warnings, as everywhere).
- **Operator commands.** Whatever `command` names is the user's program: hexe knows only "an
  executable and its three pipes". A command that hands the pipes to another machine or another
  isolated environment is the operator's business; the repository carries no such wrapper and no
  platform-specific code for one.

### 2.2 Launch

```
hexe ──spawn──▶ hexe --plugin-exec <limits> -- [bwrap … --] <program> <args>
                 (trampoline: setrlimit, setsid, PR_SET_PDEATHSIG, then exec)
```

1. **Run copy.** At enable, after the hash check, hexe copies the plugin folder's **exact hashed
   bytes** to `<data dir>/plugins/<key>/run/<hash>/` (0700, hexe-owned, replaced on a new hash) and
   runs from there. This is PC6's rule ("the plugin is compiled from the very bytes hashed") for
   programs, and closes the gap between the hash and `exec` (no swap of the entry after consent).
2. **Trampoline.** hexe spawns itself as `hexe --plugin-exec` (the hidden-subcommand pattern of
   `--render-worker pdf`). The trampoline, single-threaded and before anything else, sets the rlimits
   (2.4), calls `setsid()` (a new session: the program has **no controlling terminal**, so it cannot
   open `/dev/tty` and write into the user's TUI), sets `PR_SET_PDEATHSIG = SIGKILL` (Linux), then
   `exec`s the sandbox wrapper or the program (`std::os::unix::process::CommandExt::exec`). All
   through safe `rustix` and `std` calls; no `pre_exec`.
3. **Who spawns.** The process host's own long-lived supervisor thread spawns every plugin
   (`PDEATHSIG` fires when the *spawning thread* ends, so never a pooled thread). `bwrap
   --die-with-parent` covers the setuid-`bwrap` case, where `exec` clears `PDEATHSIG`.
4. **Pipes.** stdin and stdout are the protocol; stderr is drained continuously into a 64 KiB ring
   (the plugin's log, §5.4), so a chatty program never blocks on a full pipe.
5. **Descriptors.** The program gets fds 0–2 only. Every descriptor hexe opens is `O_CLOEXEC` (std,
   tokio, rusqlite); `close_range` is an `unsafe` call in `rustix`, so the guarantee is the
   `CLOEXEC` discipline plus a regression test that lists `/proc/self/fd` from inside the fake
   plugin (§6).
6. **Environment.** Cleared (`env_clear`), then: `PATH`, `LANG`, `LC_*`, `TZ` copied from hexe's;
   `HOME` and `TMPDIR` = the scratch folder; the process host's job token (the runner's escape sweep,
   2.5); the user's `env` table. No `HEXE_*` variable, no proxy variable, no secret.
7. **Working directory.** A fresh scratch folder per start, `<data dir>/plugins/<key>/scratch/`
   (0700, emptied at each start and on stop). Durable data goes through the store (`store_set`), as
   for Rhai.

### 2.3 Lifecycle

| Event | What happens |
|---|---|
| Enable / load / autoload | Hash check → run copy → spawn → `initialize` handshake (§4.4) → declaration calls (`settings`, `views`, `commands`, `oracle_providers`, …) → registrations (subset rule against the manifest) → `ENABLED`. Off the UI thread, on the plugin's load thread |
| Disable, unload, quit, project switch | Registrations dropped first (rule 8), then `shutdown` (1 s) → stdin closed → 1 s → SIGKILL of the group, the sweep, scratch emptied |
| Crash (exit, EOF, broken pipe) or kill (timeout, flood, protocol errors) | Registrations dropped; then the restart policy (O4); after it gives up: `FAULTED` with the reason, as a contained Rhai fault today |
| Restart | A fresh process and the full load path again (handshake, declarations, registrations), so a restarted program is checked exactly as the first one |
| Files changed | As PC6: the hash differs, grants and autoload are forgotten, the plugin is stopped (`files changed · enable to review`) |
| Effective command line or isolation changed in `config.toml` | Treated as a changed hash (5.1): stopped, asked again |

One process per plugin, started at enable and kept while enabled. No lazy start in PC8.

### 2.4 Limits

| Limit | Default | How |
|---|---|---|
| Memory | `RLIMIT_DATA` 1 GiB (`memory_mib`) | trampoline. `RLIMIT_AS` is not used: V8- and Go-based programs reserve far more address space than they use and fail under it |
| Open files | `RLIMIT_NOFILE` 256 | trampoline |
| File size | `RLIMIT_FSIZE` 64 MiB | trampoline (scratch writes) |
| Core dumps | `RLIMIT_CORE` 0 | trampoline (a dump could hold a secret) |
| CPU | none (long-lived); per-call wall-clock timeouts instead (§4.6) | hexe |
| Processes | the pid namespace under `bwrap`; the group kill and the sweep otherwise | sandbox, 2.5 |
| Wire | line ≤ 1 MiB, in-flight calls, queue, flood caps (§4.7) | hexe |

### 2.5 Kill

SIGKILL of the process group (`process_group(0)` at spawn, the pattern of `render/pdf/mod.rs`),
then the runner's `/proc` sweep by job token for anything that called `setsid` to leave the group.
Under `bwrap --unshare-pid` the program's namespace dies with its init, which is exact. hexe never
waits unboundedly for a reap (the QA-700 rule): kill, then a bounded wait.

## 3. Sandbox

### 3.1 What exists per platform

| Platform | Isolation level | What the program gets |
|---|---|---|
| Linux with a working `bwrap` | `full` | No network (own net namespace, loopback down), own pid/ipc/uts namespace, the filesystem view of 3.2, new session |
| Linux with `unshare` only | `network` | No network, own pid namespace (`--net --pid --fork --kill-child`); the filesystem is not restricted |
| Linux with neither, or user namespaces disabled; macOS | `none` | rlimits, new session, group kill; the program can open sockets and read what the user can |
| Windows | — | Not supported in PC8: `process plugins need Linux or macOS in this build` |

hexe **probes** the wrapper once per session (`bwrap … -- true`, 2 s) because a present `bwrap`
can still fail (unprivileged user namespaces switched off). The level found is shown in the consent
dialog and in Extensions, never assumed. What happens at `none` is open question **O1**.

### 3.2 Filesystem view (`full` level)

```
bwrap --unshare-all --unshare-user-try --new-session --die-with-parent
      --ro-bind /usr /usr  --ro-bind /etc /etc  (+ /bin /lib /lib64 /sbin /opt when present, as symlinks or binds)
      --proc /proc --dev /dev --tmpfs /tmp
      --ro-bind <run copy> <run copy>  --bind <scratch> <scratch>
      --ro-bind <each path of `read`> …  --chdir <scratch> -- <program> <args>
```

The user's home, hexe's config, data and state folders (the CA private key, `grants.toml`, the
history database), project folders and every other path are **absent**. The reason is the capability
model: a plugin reaches history only through `history.read`, and a plugin that could read `~/.ssh`
could carry it to a host it holds `net:` for, inside a fetch body. Whether the default is this
minimal view or the whole filesystem read-only with hexe's folders hidden is open question **O7**.

### 3.3 Network: none, and hexe fetches

Under `full` and `network` the program has no route at all, loopback included. Its only way out is
the host-performed fetch of PC7, unchanged: the same `Fetcher`, grant check at every call, scope
refusal (`in scope · use send`), 60 a minute, resolve once and check every address, no redirects,
5 s, 2 MiB, every fetch a line in the Extensions activity log. The §6.10 table's "the process may
hold a long connection" does not hold under hexe's sandbox; a provider polls through hexe as a Rhai
one does. The QA-3017 and QA-3018 decisions, when made, apply to process plugins without extra work
because the code path is the same.

**`isolation = "none"`** in the user's `[plugin_process.<key>]` is the operator's own choice: hexe
runs the command as given (rlimits, new session, group kill still apply) and the consent dialog and
Extensions say `not isolated · by your config`. This is how a user runs a command that needs its own
network (one that forwards the pipes elsewhere), and it is never reachable from the manifest.

## 4. Protocol

### 4.1 Framing

- One JSON-RPC 2.0 object per line, UTF-8, `\n`-terminated, both directions. No batches, no
  `Content-Length` headers.
- **Line cap 1 MiB** both ways. The Apprentice server's cancel-safe `LineReader` (private in
  `apprentice/protocol.rs`) moves to `process_host::framing` and serves both. An oversized line is
  consumed and discarded and counts as a protocol error; it never grows memory.
- Bytes (requests, bodies, operation input) are base64 strings. A message that does not fit the
  line is passed cut with `"truncated": true` (the Rhai string-budget rule, QA-1471); a hook may not
  modify a cut message (its modification is refused and counted).
- Non-JSON on stdout (a library that prints) is a protocol error. Plugin authors log to stderr.

### 4.2 Methods: hexe → plugin

Names are the Rhai function names, parameters a named object with the Rhai arguments' names, the
result the value the Rhai function returns. Every answer is converted JSON → Rhai `Dynamic`
(`rhai_graph::from_json`, in tree today) and read by **the same reader** the Rhai bridge uses
(`rhai_fields`, `rhai_views`, `rhai_commands`, `rhai_oracle`, …), so the caps, clamps, escapes and
refusals are identical by construction, and the PC1 corpus contracts double as the protocol tests.

| Group | Methods (hexe → plugin) | Surface it backs |
|---|---|---|
| Lifecycle | `initialize`, `initialized` (notification), `shutdown`, `$/cancelRequest` (notification) | — |
| Settings | `settings`, `on_settings_changed` | `Registrar::settings` |
| Views | `views`, `view`, `on_view_event` | `ViewProvider` |
| Commands | `commands`, `run_command` | `CommandProvider` |
| Oracle | `oracle_providers`, `oracle_register`, `oracle_payload`, `oracle_poll`, `oracle_parse` | `OracleProvider` → `ScriptedProvider` → `ScriptedBackend` |
| Fetch | `on_fetch` | the answer to a `fetch` effect |
| Traffic | `on_request`, `on_response`, `inspect`, `context_menu`, `invoke`, `detect` | `HttpHandler`, `PassiveCheck`, `ContextMenuContributor`, `InsertionDetector` |
| Graph | `graph`, `on_graph_change`, `graph_pivots`, `graph_invoke` | graph surfaces |
| Operations | `operations`, `run_operation` | `Registrar::operation` |

`initialize`'s result lists the functions the program implements (the `has_fn` probe of
`rhai_bridge.rs`); hexe calls nothing else. The pairs Rhai requires together (`views`+`view`,
`commands`+`run_command`, `operations`+`run_operation`, the five `oracle_*`) are required together
here, with the same refusal text.

### 4.3 Host calls: plugin → hexe

The Rhai host functions that touch hexe state become requests from the plugin, prefixed `hexe/`:
`hexe/setting`, `hexe/setting_secret`, `hexe/store_available`, `hexe/store_get`, `hexe/store_set`,
`hexe/state_get`, `hexe/state_set`, `hexe/graph_get`, `…_has`, `…_keys`, `…_set`, `…_remove`,
`…_relate`, `…_unrelate`, `…_neighbors`. Pure helpers (`header`, `find_bytes`, `finding`, `sleep`)
have no RPC form: the plugin's own language does them.

- A host call is answered **only while a hexe → plugin call is in flight**, with that call's rules
  (`store_set` refused inside `view`, as in Rhai). Outside one it is refused `no call in progress`.
  The gates are the registry's (`PluginRegistry::gate`): a refusal is counted, never a fault.
- One unsolicited notification exists: `hexe/invalidate { view }` (the `ViewNotifier` of a linked
  view), at most 10 a second per plugin, coalesced as today (QA-2530).
- Host calls are served on the reader task from locked in-memory state; none calls plugin code or
  waits on I/O, so a host call cannot deadlock against the call that is waiting for it.

### 4.4 Handshake and versioning

```json
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{
     "api":"1.8","hexe":"0.3.2","plugin":"acme.oast","plugin_dir":"/…/run/9f3c…",
     "granted":["oracle.provider","net:oast.acme.example"],
     "limits":{"max_line":1048576,"max_in_flight":8,"timeouts_ms":{"view":2000,"on_request":250}}}}
← {"jsonrpc":"2.0","id":1,"result":{"api":"1.8","functions":["settings","oracle_providers", "…"]}}
→ {"jsonrpc":"2.0","method":"initialized"}
```

- The one gate is the plugin `API_VERSION` (D7). PC8 takes the **next free minor** (1.8 if nothing
  else lands first). The program's `api` must equal the manifest's, share hexe's major and be at most
  hexe's minor; otherwise the load is refused with both numbers shown.
- `granted` is informative (the program can hide unusable features); enforcement stays in hexe.
- Additive evolution as everywhere on major 1: new methods are only called when listed in
  `functions`; new optional parameters are ignored by older programs.

### 4.5 Effects

Effects are Rhai's: the answer to `run_command` or a deliberate `on_view_event` may carry
`effects` (at most 8, QA-2534), including `{ "kind": "fetch", "id": 7, "request": {…} }`. hexe
performs the fetch through the `Fetcher` and calls `on_fetch { id, response }` later. `oracle_*`
return request maps, sent by `ScriptedBackend` exactly as for Rhai. No effect sends to a target:
that is `PC9`, through the outbound confirm.

### 4.6 Timeouts, cancellation, kill

| Call | Soft deadline | Then |
|---|---|---|
| `initialize`, declarations | 10 s / 5 s | load fails, process killed |
| `on_request`, `on_response`, `context_menu`, `detect` (proxy and menu paths) | 250 ms (Rhai's budget) | the message passes unchanged / no items; counted |
| `view`, `on_view_event`, `run_command`, `on_settings_changed`, `on_fetch`, `inspect`, graph | 2 s | `waiting` / `busy` cue as for a slow provider |
| `oracle_*`, `run_operation` | 5 s | the provider stops with the reason / the step fails |
| `shutdown` | 1 s | kill |

At the soft deadline hexe sends `$/cancelRequest { id }` and stops waiting (the caller gets a
timeout); if no answer or error arrives within **1 s more**, the process group is killed and the
plugin goes through the restart policy (O4). A user's cancel (closing a tab, `Esc` on a busy command)
sends the same notification. Callers wait on their own threads exactly as today: plugin views on
the per-plugin worker threads (TV3), `ScriptedBackend` on the blocking pool, hooks on the proxy
tasks with the 250 ms bound. **Nothing waits on the UI thread** (rule 5); the reader, writer and
stderr tasks run on tokio.

### 4.7 Backpressure and hostile output

- At most 8 calls in flight per plugin; up to 64 more queue in hexe; past that a hook skips the
  plugin (`skipped · busy`, counted) and a view call shows `waiting`.
- Writes to the program's stdin go through a bounded channel; a write blocked for 2 s (the program
  stopped reading) kills it.
- The reader never stops reading. An answer to an unknown id, a malformed object, a non-JSON line,
  an oversized line or a host call outside a call is a **protocol error**; 16 in a minute kill the
  program (`protocol errors`). More than 200 lines a second for 5 s kills it (`flooding`).
- Every value read goes through the Rhai readers' caps (4.2) and the escape model; JSON nesting is
  bounded by `serde_json`'s recursion limit (an error, not a stack overflow). No `unwrap`, no
  indexing on what the program wrote.
- Error mapping: a JSON-RPC error answer is the plugin's error (`◇ <plugin>: <message>`, escaped,
  cut as Rhai errors are); a timeout, kill or crash is hexe's text (`stopped · timed out in view`,
  `stopped · exited with 1`), with the last stderr line as the detail.

## 5. Trust and consent

### 5.1 What the user confirms, and when it is asked again

A process plugin is code the user runs. The PC6 consent dialog gains one section for it; the rest
of the dialog (other capabilities, Cancel default, 400 ms guard, re-ask on changed files) is PC6's.

- `exec` is the runtime, not an option: the dialog shows it first, as a block, not a bullet:
  `It runs as a program on your computer, as you:` + the **effective command line** in the escape
  model, wrapped in full, never cut, + one line for the isolation level found (`network: none ·
  files: system folders only`, or `not isolated on this machine`, or `not isolated · by your
  config`).
- The buttons become `[ Cancel ]`, `[ Run without these ]` (the program runs; the other
  capabilities are refused) and `[ Grant and run ]`. Without `exec` nothing runs, so there is no
  "enable without exec".
- **The hash pin** for a process plugin covers more than the folder (PC6 hashes the folder only).
  What it covers is open question **O2**; the recommendation is folder files + the effective command
  line + the isolation level, so editing `config.toml` to point elsewhere, or losing `bwrap`, asks
  again.
- The project trust store of PT-L3 does **not** gate plugins: plugins load from the config folder,
  never from a project, and their grants are already machine-local and hashed (the pattern L3 copied).
  The one place a project reaches a process plugin is project-overridden settings (QA-2961, **O5**).
- Autoload (D3) works as for Rhai: off until turned on, pinned to the same extended hash.
- The Apprentice can neither enable, restart nor grant a process plugin (it starts a program); its
  actions are `AgentExposure::Never` (semantic-tree O7).

### 5.2 Operations and the determinism rule

A process plugin's transmutation operation is a **process step** in the sense of PT-L2/PT-L3: a
recipe holding one shows `runs a command`, is never `payload-safe`, and stays refused in `Sample`
and `Payload` unless `plugin_ops_outside_workbench` (config only) says otherwise, as for any plugin
operation.

### 5.3 Secrets

Never in argv, the environment or a file. With the `secrets` grant, `hexe/setting_secret` answers
the value over the pipe, inside a call, as Rhai's `setting_secret` does. The program's own memory and
its stderr log can then hold it; the log is kept local (5.4). Whether a process plugin may hold
`secrets` at all is open question **O3**.

### 5.4 What Extensions and Settings show

Extensions detail, a new `process` block after `access` (UX wording to be specified in
`docs/ux/plugin-views.md` §14 during the build):

```
source    process · directory plugins/acme-oast
process   running · network none · files system only · 1 restart
command   /home/u/venvs/acme/bin/python …/run/9f3c…/main.py
limits    memory 1024 MiB · files 256
log       12 lines · [ Show ]                    [ Restart ]
```

Settings: the plugin's own section as today. `[plugin_process.<key>]` is edited in `config.toml` in
PC8 (Extensions shows it read-only with the file and table name); a Settings editor is a follow-up.

**Tree schema** (format `docs/arch/semantic-tree.md` §17; Extensions is still `Opaque`, so these
are its nodes when it is ported, as `docs/ux/oracle.md` did for PC7):

```text
Group "process"                                          #extensions/<id>/process
├─ Status "running · network none · 1 restart" (live)    …/state     Origin::Hexe
├─ Value "command" «argv, escape model»                  …/command   Origin::User (config) | Origin::Plugin (entry)
├─ Value "limits" «memory 1024 MiB · files 256»          …/limits    Origin::Hexe
├─ Link "log · N lines"  {extensions.show_log}           …/log       content Origin::Plugin; exported as the count only
└─ Button "Restart"      {extensions.restart}            …/restart   AgentExposure::Never (starts a program)
AlertDialog "Enable <id>?" (PC6) gains, before "It asks to:":
└─ Group "runs as a program"                             #consent/<id>/exec
   ├─ Text «effective command line»  never cut           Origin::Plugin | Origin::User
   └─ Status "network none" | "not isolated: <why>"      Origin::Hexe
   buttons {nav.cancel, extensions.run_without, extensions.grant_and_run}: AgentExposure::Never
```

The log is the program's text (untrusted, possibly holding a secret it printed): shown escaped,
never exported beyond its line count, never sent to the Apprentice.

Tutorial: `none` for steps, tip, practice and last card (the tutorial loads no plugin; the consent
dialog never opens in it, PC6 §13.14). Filled in the UX doc's checklist during the build.

## 6. Testing

- **Fake plugin.** A small Rust program, `hexe-fake-plugin`, a `[[bin]]` of `hexe-core` (a library
  nobody installs, so it ships nowhere; integration tests reach it through
  `CARGO_BIN_EXE_hexe-fake-plugin`). Its first argument picks a behaviour: `echo` (speaks the
  protocol and implements every corpus function from a fixture), `hang-in <method>`, `slow <ms>`,
  `crash-after <n>`, `garbage`, `huge-line`, `flood`, `no-read` (never reads stdin), `stdout-noise`,
  `fork-and-setsid` (leaves the group), `list-fds`, `try-connect <addr>`, `read-path <path>`,
  `print-env`, `tty-write` (opens `/dev/tty`).
- **Protocol unit tests** over `tokio::io::duplex` (no process): framing, cancel-safe reads,
  host-call rules, id matching, error mapping, `$/cancelRequest`.
- **Property tests** of hostile output: any bytes on stdout (including cut UTF-8, 1 MiB + 1 lines,
  deep nesting, huge numbers, duplicate ids) never panic, never grow memory past the caps, and end
  in a counted error or a kill.
- **Process tests** (`crates/hexe-core/tests/plugin_process.rs`, Linux and macOS): a hung call is
  cancelled then killed within soft + 1 s and the plugin is `FAULTED`/restarted per O4; a
  `setsid` escapee is swept; `list-fds` shows only 0–2; `print-env` shows no `HEXE_*`, no proxy
  variable, no secret; `tty-write` fails (no controlling terminal); `no-read` is killed; rlimits are
  in `/proc/self/limits`. Linux with `bwrap`: `try-connect` to a loopback server hexe runs fails,
  `read-path` of hexe's data folder and of `$HOME` fails (skipped with a printed reason where `bwrap`
  is missing).
- **Corpus over RPC.** The PC1 contracts run against `hexe-fake-plugin echo` serving the same
  fixtures, so a Rhai plugin and its process twin register the same surfaces and produce the same
  models (the §9 acceptance line). The PC1 corpus files and pins are not edited.
- **Oracle**: the PC7 integration test (`tests/plugin_oracle_provider.rs`) gains a process-provider
  twin against the same loopback server.
- **TUI**: snapshots of the consent dialog with the exec block (80×24, 120×40, 60×16) and of the
  Extensions `process` block; a real-app run by keyboard and mouse (enable, kill by timeout, restart,
  log) per the DoD.

## 7. Build plan

`PT-L2.1` (the process host: launcher, wrapper reuse, limits, framing, kill) is decided to come
first, with the python step as its first user; PC8 builds on it (see O6).

| Part | Content | Size |
|---|---|---|
| PC8.1 | Process host, long-lived mode: `hexe --plugin-exec` trampoline (rlimits, `setsid`, `PDEATHSIG`), supervisor thread, run copy of the hashed bytes, strict `bwrap` profile and probe, isolation levels, stderr ring, restart policy (O4); `hexe-fake-plugin` | M |
| PC8.2 | JSON-RPC client: `LineReader` moved to `process_host::framing` (the Apprentice server uses it unchanged), bidirectional dispatcher, in-flight and queue caps, cancel, timeouts → kill, flood and protocol-error kills; duplex and property tests | M |
| PC8.3 | Manifest `runtime = "process"`, `PluginSource::Process`, `exec` available, `[plugin_process.<key>]` config (global only), extended hash pin (O2), consent exec block, Extensions `process` block, QA-2961 (O5); plugin API next free minor | M |
| PC8.4 | Surfaces, part 1: settings, views, commands, Oracle provider (`ScriptedProvider` over RPC), fetch effect + `on_fetch`, the `hexe/*` host calls; corpus contracts for these; PC7 twin test | M–L |
| PC8.5 | Surfaces, part 2: traffic hooks with the 250 ms bound, passive, menus, detectors, graph, operations (process-step marking); rest of the corpus contracts | M |
| PC8.6 | UX spec (`docs/ux/plugin-views.md` §14, tutorial checklist), `docs/EXTENSIONS.md` process chapter with the protocol reference and a small example plugin in `docs/examples/plugins/`, real-app run | S–M |

No new crate is expected (`rustix`, `serde_json`, `tokio`, `sha2` are in the tree; PC8.1 checks
that the enabled `rustix` features cover `setsid` and `set_parent_process_death_signal`).

## 8. Open questions for the user

1. **O1 — No network isolation on this machine** (macOS; Linux without a working `bwrap` or
   `unshare`). (a) Refuse to run process plugins there. (b) Run, saying `not isolated` in the consent
   dialog and Extensions (the python-step rule, PT-L2 decision 5). (c) Refuse, unless the user sets
   `isolation = "none"` for that plugin in `config.toml`, then as (b). **Recommended: (c).** Unlike a
   step, the code is third-party and runs all session, and without the namespace a `net:` grant is
   no boundary at all.
2. **O2 — What the hash pin covers.** (a) The folder's files + the effective command line + the
   isolation level. (b) Also the bytes of an external program named in `command` (re-asks after
   every interpreter upgrade). (c) The folder only, as PC6. **Recommended: (a).**
3. **O3 — Secrets to a process plugin.** (a) Yes, with the `secrets` grant, only as an answer over the
   pipe, never argv, environment or file (as Rhai). (b) Never: a process plugin cannot hold `secrets`.
   **Recommended: (a).** The program already runs as the user; (b) would only push tokens into plain
   settings.
4. **O4 — Restart policy.** (a) None: a crash or kill is `FAULTED`, the user reloads (as Rhai and
   native). (b) Up to 3 restarts in 10 minutes, after 1 s, 5 s, 30 s, then `FAULTED`; a kill for a
   timeout, a flood or protocol errors counts. **Recommended: (b)**, for providers that should
   survive a transient crash; the Extensions row counts restarts.
5. **O5 — Project-overridden settings (QA-2961).** (a) A process plugin takes no project value at
   all. (b) It takes them only in a project the PT-L3 trust store trusts, and is told which values
   came from the project. **Recommended: (b) once `PT-L3.1` exists, (a) until then.**
6. **O6 — Order against PT-L2.1.** (a) As decided: PC8 waits for `PT-L2.1`, which itself waits for
   `PT-L3.1` and `PT-L3.3`. (b) Let `PT-L2.1` start now (the host has no consent of its own; only
   the python *op* needs L3), with the python step still its first user if it lands first.
   **Recommended: (b)**; PC8 then needs only `PT-L2.1`, not the trust store (except O5's (b)).
7. **O7 — Filesystem view under `bwrap`.** (a) System folders only, plus the plugin's copy, its
   scratch and the user's `read` paths. (b) The whole filesystem read-only, with hexe's config, data,
   state and project folders hidden. **Recommended: (a)**: a plugin that can read the home folder can
   carry it out in a fetch body to a host it holds; (b) breaks fewer interpreters installed in the
   home folder, which `read` fixes under (a).
