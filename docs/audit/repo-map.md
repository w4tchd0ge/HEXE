# HEXE — Repository Map (Phase 0 audit)

*As of 2026-11-14. Code is ground truth; cites are `path/file.rs:line` at time of writing.*

This is a reference map of the repository **as it actually is today**, not the
target spec. Where today's shape is relevant to a spec bet (§2 "one canonical
transaction store", §4 "entity graph"), it is flagged inline.

---

## 1. Overview

### Languages & workspace
- **Rust 2021**, stable toolchain (`rust-toolchain.toml:1`), **MSRV 1.88**
  (`Cargo.toml:8` → `rust-version = "1.88"`).
- Cargo **workspace of two crates** (`Cargo.toml:3` members), enforcing the
  engine ⟂ TUI boundary at compile time:
  - `crates/hexe-core` — the engine library. Declares no ratatui/crossterm dep
    (`crates/hexe-core/Cargo.toml`); `lib.rs:1-12` states "must never depend on
    ratatui or crossterm".
  - `crates/hexe-tui` — the binary `hexe` (`crates/hexe-tui/Cargo.toml:17-19`,
    `[[bin]] name = "hexe" path = "src/main.rs"`).
- Workspace lints: `unsafe_code = "forbid"` (`Cargo.toml:17`); clippy
  `unwrap_used`/`expect_used`/`todo` = warn (`Cargo.toml:20-24`).

### Entry points
- **Main binary**: `crates/hexe-tui/src/main.rs:35` `fn main() -> ExitCode`.
  Parses CLI (`cli::parse`), loads config, opens+locks a project, builds a
  multi-thread tokio runtime, runs `app::run` (`main.rs:~230`).
- **Hidden subcommand**: `hexe --render-worker <kind>` → `run_render_worker`
  (`main.rs:~290`); only `pdf` is wired, behind feature `render-pdf-hayro`,
  running `hexe_core::render::pdf::worker::run()` in a sandboxed subprocess.
  All other kinds exit non-zero so the parent falls back.
- Other CLI invocations (`cli::Invocation`, `crates/hexe-tui/src/cli.rs`):
  `Help`, `Version`, `PrintDefaultConfig`, `Run(opts)`. `--list-projects`
  handled in `main.rs:~95`.

### Key external deps by role (`crates/hexe-core/Cargo.toml` unless noted)
- **TUI**: `ratatui 0.30` + `crossterm 0.29` (with `use-dev-tty`) —
  `crates/hexe-tui/Cargo.toml`.
- **Async**: `tokio 1.54` (core: `rt, macros, process, io-util, sync, time,
  net`).
- **HTTP**: `hyper`/`http 1` + `h2 0.4` (HTTP/2 framing only; HTTP/1 is framed
  by hand — `net/h1.rs`). *NB: `hyper`/`hyper-util`/`http-body-util` named in
  CLAUDE.md are **not** in the manifests; the client is built on `h2` + hand-
  rolled h1.* **UNVERIFIED** whether hyper was ever used; manifest shows `h2`
  + `http` only.
- **TLS**: `rustls 0.23` + `tokio-rustls 0.26`, pinned to the **`ring`**
  provider (no aws-lc); `rcgen 0.14` (ring) for the CA; `webpki-roots 1`.
- **Storage/search**: `rusqlite 0.40` (`bundled`, FTS5 via `trigram`
  tokenizer); see §3c.
- **Transforms/decode**: `base64`, `flate2` (rust_backend), `brotli-
  decompressor 6`, `ruzstd 0.9`, `md-5`/`sha1`/`sha2`.
- **Plugins**: `rhai 1.21` (`std, sync`, sandboxed) — scripting bridge.
- **OAST crypto**: `rsa 0.9` + `aes 0.8` (interactsh client).
- **Findings**: `cvss 3.0` (`v4` feature) for CVSS 4.0 scoring.
- **Render (optional, off by default)**: `image 0.25`, `resvg/usvg 0.49`,
  `html2text 0.17`, `encoding_rs`; features `render-chromium` (chromiumoxide
  `=0.9.1`), `render-pdf-hayro` (hayro `=0.4.0`).
- **Creds**: `keyring 3.6` (OS keychain, per-target features).
- **Unix**: `rustix 1.1` (flock project lock, rlimits).

---

## 2. Module tree

### 2a. `crates/hexe-core/src/` (engine)

Top-level modules declared in `lib.rs:14-43`:

| Module | Purpose | Path |
|--------|---------|------|
| `actions` | Node/service action model: build, prepare, batch, replay, edit-rules, wordlists, sessions for external-tool runs | `actions/mod.rs` (+ `def.rs`, `prepare.rs`, `replay.rs`, `scan.rs`, `session.rs`, `edit_rules.rs`, `wordlists.rs`, `registry.rs`) |
| `assets` | Hosts/services/nmap-import model + **its own SQLite store** (`hxas`); gnmap/smb/tls parsers, sniffing, validation | `assets/mod.rs`, `assets/store.rs:120` |
| `cert` | Local MITM CA + per-host leaf signing/caching | `cert/mod.rs`, `cert/host.rs` |
| `compare` | Comparer diff engine: own linear-space Myers with a work budget | `compare/mod.rs`, `compare/myers.rs` |
| `contain` | Panic/hook containment helpers (bound untrusted-input work) | `contain.rs` |
| `creds` | Credential refs + OS-keychain backend trait, secret delivery to tools | `creds/mod.rs` (`backend.rs`, `deliver.rs`, `secret.rs`, `store.rs`) |
| `event` | **`EngineEvent`** enum: engine → TUI channel payloads | `event.rs:15` |
| `findings` | Findings model, CVSS validator/scorer, evidence, Markdown/JSON export + **own SQLite store** (`hxfi`) | `findings/mod.rs`, `findings/store.rs:70`, `findings/cvss.rs` |
| `history` | Proxy/tool traffic store: entries+messages+FTS5+WebSocket tables, recorder, query; **the shared traffic store** (`hxhi`) | `history/mod.rs`, `history/schema.rs:26`, `history/recorder.rs`, `history/store.rs` |
| `http` | Raw-bytes `HttpMessage` model, parse, spans, tokens, display, multipart, h2 view | `http/mod.rs`, `http/message.rs`, `http/parse.rs`, `http/span.rs` |
| `insertion` | **Insertion-point model** (byte range + encoding): discover points, encoding | `insertion/mod.rs`, `insertion/discover.rs`, `insertion/encoding.rs` |
| `intercept` | Intercept queue controller + rules | `intercept/mod.rs`, `intercept/controller.rs`, `intercept/rules.rs` |
| `jobs` | External-tool job manager: process spawn, progress, scrollback, zstd output blobs, redaction | `jobs/mod.rs`, `jobs/manager.rs`, `jobs/blob.rs`, `jobs/redact.rs` |
| `net` | Upstream client: h1 (byte-exact), h2 conversion, TLS, io | `net/mod.rs`, `net/client.rs`, `net/h1.rs`, `net/tls.rs` |
| `oast` | OAST/Oracle: interactsh + native backends, poller, payload registry, **own SQLite store** (`hxoa`), filter, key crypto | `oast/mod.rs`, `oast/store.rs:77`, `oast/poller.rs`, `oast/payload.rs` |
| `ops` | Cauldron ops: codecs/hashes/decompress/find-replace/json fmt — adapters over `transmuter::Transform` | `ops/mod.rs`, `ops/adapter.rs`, `ops/find_replace.rs` |
| `plugin` | Plugin host: native Rust trait API + Rhai bridge, `Registration`-handle registry, **reserved scanner surfaces** | `plugin/mod.rs`, `plugin/host.rs`, `plugin/registry.rs`, `plugin/rhai_bridge.rs`, `plugin/scanner.rs:1` |
| `project` | Project dir/manifest, flock lock, recent list, temporary projects, recast-file I/O | `project/mod.rs`, `project/lock.rs`, `project/manifest.rs`, `project/recast_file.rs` |
| `proxy` | Intercepting MITM proxy: listener, CONNECT/TLS, h2 server, WebSocket relay, hooks | `proxy/mod.rs:1`, `proxy/session.rs`, `proxy/h2srv.rs`, `proxy/ws.rs`, `proxy/hooks.rs` |
| `recast` | Request replay engine (Recast): engine, tabs/sets, curl/paste import, redirect follow, persist, templates | `recast/mod.rs`, `recast/engine.rs`, `recast/tab.rs`, `recast/curl.rs` |
| `recipe` | Transmutation recipe library + run (chained transforms) | `recipe/mod.rs`, `recipe/run.rs`, `recipe/library.rs` |
| `recorder` | (thin) recorder glue re-exported from history | `recorder.rs` |
| `redact` | Shared secret/auth-header redaction (findings export, job output) | `redact.rs` |
| `render` | Response render pipeline: classify, charset, html/svg/image/text renderers, image_source, pdf worker/stub, registry/service/cache | `render/mod.rs`, `render/classify.rs`, `render/image_source.rs`, `render/pdf_stub.rs` |
| `ritual` | Fuzzer (Ritual, ex-Intruder): attack model, runner, payload sets, grep-match, Oracle payloads, records | `ritual/mod.rs`, `ritual/attack.rs`, `ritual/runner.rs`, `ritual/payload.rs`, `ritual/oracle.rs` |
| `scope` | Scope rules engine (host/path/port), JSON import/export, review, hooks | `scope/mod.rs`, `scope/rule.rs`, `scope/host.rs`, `scope/hooks.rs` |
| `sitemap` | Site map built as a **view over history** (not a store) | `sitemap/mod.rs` |
| `tools` | External-tool adapters + registry: nmap, ffuf, nxc, subfinder, sslscan, generic; target naming, retarget, policy, discovery, runner | `tools/mod.rs`, `tools/registry.rs`, `tools/nmap.rs`, `tools/ffuf.rs`, `tools/target.rs` |
| `transmuter` | Byte transforms (`Transform`): b64/hex/url/html/unicode/jwt/compress/hash/hexdump/smart-decode | `transmuter/mod.rs` |
| `websocket` | RFC 6455 frame codec + permessage-deflate (hand-rolled) | `websocket/mod.rs`, `websocket/frame.rs`, `websocket/deflate.rs` |

**No `scanner` module in core** — the scanner engine (spec §5–6) is **not
built**; `plugin/scanner.rs:1` is "**Reserved** … scanner engine is not built
(Phase H)" with marker traits only. `ToolSource::Scanner` exists as an enum
variant (`history/mod.rs:93`) but has no producer.

### 2b. `crates/hexe-tui/src/` (binary `hexe`)

Top-level modules declared in `main.rs:3-27`:

| Module | Purpose | Path |
|--------|---------|------|
| `action` | **`Action` enum** (`action.rs:141`): single input vocabulary; id/title/category metadata drives palette + help | `action.rs:1-8` |
| `app` | App event loop + `AppState` (`app.rs:324`), `run` (`app.rs:~3978`), `draw_frame` (`app.rs:4130`) | `app.rs` |
| `cli` | Argument parsing, `Invocation`, usage text, safe-text escaping | `cli.rs` |
| `clipboard` | Native (arboard)/OSC52 clipboard abstraction | `clipboard.rs`, `clipboard/app_tests.rs` |
| `config` | Config load/merge/watch, schema, settings, keymap-config, render-config, in-place edits (`toml_edit`) | `config/mod.rs`, `config/schema.rs`, `config/settings.rs`, `config/watch.rs`, `config/edit.rs` |
| `dialog` | Modal dialog model + ids | `dialog.rs` |
| `editor` | Hand-rolled byte-exact request/response editor widget: layout, render, highlight, history, job, status | `editor/mod.rs`, `editor/handle.rs`, `editor/render.rs`, `editor/highlight.rs` |
| `engine` | **Engine wiring (W1)**: starts core subsystems, `EngineHandle` (`engine/mod.rs:463`), `EngineNotice` (`engine/notice.rs:150`), fanout, recorder, per-feature glue | `engine/mod.rs:1` |
| `external_editor` | `$EDITOR` round-trip over a private temp file | `external_editor.rs` |
| `help` | Help-overlay model generated from live keymap | `help.rs` |
| `hit` | Hit-test regions (`HitMap`, `HitTarget`): mouse → Action | `hit.rs` |
| `input` | Keyboard→keymap→Action and mouse→hit-test→Action choke point | `input.rs` |
| `keymap` | Per-context chord→Action bindings, chord canonicalisation, legacy aliases, labels | `keymap/mod.rs:1`, `keymap/chord.rs`, `keymap/legacy.rs` |
| `logging` | `tracing` file-only setup, base-dir resolution | `logging.rs` |
| `menu` | Context menu model | `menu.rs`, `menu/tests.rs` |
| `onboarding` | First-run walkthrough (`WalkCmd`) | `onboarding.rs` |
| `palette` | Command palette (generated from keymap + actions) | `palette.rs` |
| `project` / `project_picker` | In-app project switch marker/exec, project-picker UI | `project.rs`, `project_picker.rs` |
| `render_view` | Response Render view: draw, graphics protocols, selection; `RenderCmd` | `render_view/mod.rs:59`, `render_view/draw.rs`, `render_view/graphics.rs` |
| `startup` | Startup prompt (choose/open project) | `startup.rs` |
| `terminal` | Terminal guard (raw/alt/mouse restore), input reader thread, probe, SGR/decode/clamp | `terminal.rs`, `terminal/reader.rs`, `terminal/probe.rs` |
| `testkit` | Test harness: TestBackend driver, synthetic keys, CPU budget | `testkit/mod.rs`, `testkit/driver.rs` |
| `theme` | Theme tokens, palette, detection, styles | `theme/mod.rs`, `theme/palette.rs` |
| `toast` | Transient status toasts | `toast.rs` |
| `tools` | The main-tab tools (`ToolView`) and their panes/cmds | `tools/mod.rs:1` (see §2c) |
| `ui` | Shared chrome: status bar, tab bar, overlays, menus, escape model | `ui/mod.rs`, `ui/status_bar.rs`, `ui/tab_bar.rs` |

### 2c. TUI tools (`crates/hexe-tui/src/tools/`)
Each implements `ToolView` (`tools/mod.rs`) owning a `PaneSet`.
- `proxy/` (history + intercept; `InterceptCmd` `proxy/actions.rs:350`),
  `recast/` + `recast.rs` (`CastRequest`), `ritual/` (`RitualCmd`
  `ritual/actions.rs:158`), `transmuter/` (`TransmuterCmd`/`PanelCmd`),
  `oracle/` (OAST, `OastCmd` `oracle/actions.rs:10`), `target/` (`TargetCmd`),
  `comparer/`, `logger/` (`LoggerCmd`), `findings/` (`FindingsCmd`),
  `jobs/` (`JobsCmd`), `extensions/` (`ExtensionsCmd`), `settings/`
  (`SettingsCmd`).
- `scanner.rs:1` — **placeholder panes only** ("placeholder panes until H1").
- Shared: `border.rs`, `dashboard.rs`, `deck.rs` (tab deck).

---

## 3. Wiring narrative (how it is actually plumbed today)

### 3a. TUI ↔ engine channels
- **Engine → TUI**: `EngineEvent` (`event.rs:15`, `tokio::sync::mpsc`) is the
  core-level event. Variants: `ProxyExchange`, `ProxyError`,
  `InterceptQueued/Resolved/Toggled`, `OastInteraction/Status/Polled`,
  `WsMessage/WsClosed`, `Notice` (`event.rs:15-58`). These are consumed by the
  `HistoryRecorder` (`history/recorder.rs`) and the fan-out task, **not**
  directly by the UI.
  The UI instead receives lightweight **`EngineNotice`** (TUI-level,
  `engine/notice.rs:150`), offered over a *bounded* channel; the fan-out drops
  and coalesces into `EngineNotice::Resync` under backpressure
  (`engine/fanout.rs:1-24`).
- **TUI → engine**: there is **no single `Command` enum**. Despite CLAUDE.md
  rule 1 ("`Command` (TUI → engine, `tokio::sync::mpsc`)"), the TUI calls
  methods on a cloneable **`EngineHandle`** (`engine/mod.rs:463`, an
  `Arc<Inner>`); async requests (e.g. `query_history`, `load_history`) use
  internal `mpsc`/`oneshot` and reply as `EngineNotice` tagged with a
  `RequestId` (`engine/mod.rs:56-62`). **DIVERGENT vs CLAUDE.md** — flag for
  the inventory. (The per-tool `*Cmd` enums — `RitualCmd`, `OastCmd`,
  `TransmuterCmd`, etc. — are UI-internal tool-action payloads, not the
  engine channel.)

### 3b. Proxy data path
`ProxyServer::start` (`proxy/mod.rs:1-55`) binds a listener; each client
connection is its own task. Plain HTTP / CONNECT+TLS / h2 / WebSocket are all
relayed byte-exactly, each request/response pair getting an `ExchangeId` and
emitting `EngineEvent::ProxyExchange` (`proxy/mod.rs:~48`). The hook chain is
**`ScopeHooks → InterceptController → PassThrough`** over one `SharedScope`
(`engine/mod.rs:36-45`). Events flow:

```
proxy+intercept ─unbounded→ fan-out ─unbounded→ HistoryRecorder ─→ SQLite
                              │  ▲                                    │
                              │  └── HistoryEvent (broadcast) ◀───────┘
                              └─ bounded (offer/Resync) → UI (EngineNotice)
```
(`engine/fanout.rs:3-9`). The recorder batches events into history
transactions (`history/recorder.rs:1`). The UI learns of new rows from the
store's broadcast carrying the row id, never from the full-body events.

### 3c. Storage today — **MULTIPLE stores, not one**
There are **four separate per-project SQLite databases**, each with its own
`application_id`:

| Store | File | `application_id` | Cite |
|-------|------|------------------|------|
| History (traffic) | `<project>/history.sqlite` | `hxhi` | `history/schema.rs:20,233` |
| Findings | `<project>/findings.sqlite` | `hxfi` | `findings/store.rs:70` |
| Assets (hosts/services/nmap, jobs) | `<project>/assets.sqlite` | `hxas` | `assets/store.rs:120`; `assets/mod.rs:27` |
| OAST interactions | `<project>/oast/…` | `hxoa` | `oast/store.rs:77` |

(Paths listed in `engine/mod.rs:18-28`.)

- **The history store IS the shared traffic log** across producers: its
  `entries.source` column takes `ToolSource` = `proxy | recast | ritual |
  scanner | extension | tool:<name>` (`history/mod.rs:85-98`,
  `schema.rs:28,59`). So proxy history, Recast and (future) scanner **are**
  views over one table, keyed by `source` — matching spec §2 Decision 1 for
  *traffic*.
- **But** findings, assets and OAST are **independent databases**, not derived
  views over the transaction store. The spec §4 "entity graph is a view, not a
  system" bet is **not** reflected: hosts/services live in `assets.sqlite`,
  not as nodes over history.
- **Transaction-row gaps vs spec §3**: the `entries` table
  (`history/schema.rs:26-57`) has `source`, `host/method/path/status/length/
  mime`, timings, `outcome`. It **lacks** `origin_ref`, `parent_id`,
  `session_id` (the entity-graph edge columns) and the operator/apprentice
  `port` distinction. Request/response bodies live in a separate `messages`
  table as **raw BLOBs** (`schema.rs:64-67`), **not content-addressed by hash**
  — spec §3's dedup/lineage model is **MISSING**. Flag as the central gap for
  the "one canonical transaction store" + "entity graph" bets.

### 3d. Action / keymap input choke point
Keyboard and mouse both resolve to `Action` (`action.rs:1-8`). Input is read on
a dedicated thread (`terminal/reader.rs`) into a bounded channel the UI polls;
`input.rs` turns a `KeyChord` (via the per-context keymap, `keymap/mod.rs`)
and a hit-tested `MouseAt` (via `hit.rs`) into `Action`s. Feature code handles
`Action`, never raw key/mouse events. Each `Action` carries id/title/category
metadata (`action.rs:4-7`) from which `palette.rs` and `help.rs` are generated.
Keymap is per-context with chain inheritance (`keymap/mod.rs:16-24`); legacy
context/id aliases live in `keymap/legacy.rs`.

### 3e. Tool registration / rendering
Tools are the main tabs, each an impl of `ToolView` (`tools/mod.rs:1-20`)
owning a `PaneSet` (focusable panes, focus, scroll). They reach the engine via
`ToolCx` (`cx.engine()` → `EngineHandle`; `cx.request(..)` → `AppRequest` for
send-to-tool/overlays/toasts) and receive async replies via
`ToolView::on_engine`. Rendering is a pure function recording hit-test
regions. The tool set is fixed in source (`tools/mod.rs:21-35`): proxy, recast,
ritual, transmuter, oracle, target, comparer, logger, findings, jobs,
extensions, settings (+ placeholder scanner). **Plugins** register through the
`Registration`-handle registry in `plugin/registry.rs` (arch rule 8); scanner
checks/oracles are **reserved** surfaces (`plugin/scanner.rs`), not yet driven.
External CLI tools (nmap/ffuf/nxc/subfinder/sslscan) are adapters under
`core::tools` run via `jobs` (`tools/runner.rs`, `jobs/manager.rs`).

---

## 4. Spec-relevant flags (summary)
- **One canonical transaction store (spec §2/§3)**: *partially* true — traffic
  is one `history.sqlite` keyed by `source`, but findings/assets/oast are three
  more separate DBs, and the row lacks `origin_ref`/`parent_id`/`session_id`
  and content-addressed blobs. **DIVERGENT/PARTIAL.**
- **Entity graph (spec §4)**: **MISSING** as a view over the store; assets are
  a parallel store, sitemap is a view over history only.
- **Scanner / insertion mode / matchers (spec §5–6)**: engine **not built**;
  only `insertion` model + reserved `plugin/scanner` surfaces + placeholder UI.
- **TUI→engine `Command` channel (CLAUDE.md rule 1)**: **DIVERGENT** — it is
  `EngineHandle` method calls, not a `Command` mpsc enum.
