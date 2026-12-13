# Architecture

HEXE is two Rust crates: an engine (`hexe-core`) that knows nothing about terminals, and a TUI
binary (`hexe-tui`) that drives it. Almost everything else in the wiki is a consequence of a few
load-bearing decisions — one engagement store, one input vocabulary, one send primitive, a graph
that is a *view* and not a system — plus nine hard rules that the workspace boundary enforces at
compile time. This page explains the split, the rules (with the real mechanism behind each), the
data model, and the channel that carries messages between the two crates.

> Cites are `path/file.rs:line` or a symbol, current at `v0.2.0`. For the whole map, start at the
> [Home page](Home.md); each subsystem has its own page under [`sub/`](sub/).

---

## The two-crate workspace

HEXE is a Cargo **workspace of exactly two crates** (`Cargo.toml:3` members), and that is the
first architectural decision made physical:

| Crate | Role | Rule it enforces |
|-------|------|------------------|
| **`hexe-core`** | The engine library: HTTP model, proxy, CA, request engine, intercept queue, the one history store, scope, scanner/matcher/send, Ritual, Transmuter/Cauldron, OAST, graph, canary, tools, jobs, render, persistence. | Declares **no** `ratatui`/`crossterm` dependency; `lib.rs:4-6` states it "must never depend on `ratatui` or `crossterm`." |
| **`hexe-tui`** | The binary `hexe`: event loop, `Action` enum, keymap, hit-testing, state, rendering, theming, config. | The only crate that touches the terminal. |

**Why split?** Putting the engine in its own crate that *cannot* name a terminal type makes the
"engine ⟂ TUI" rule a compile error rather than a code-review note. The engine stays
snapshot-free, headless and testable; the TUI stays a pure renderer over typed messages.

**MSRV is 1.88** (`Cargo.toml:8`, `rust-version = "1.88"`), chosen so the project can use
`ratatui 0.30` / `crossterm 0.29` and avoid a later migration. The workspace also sets
`unsafe_code = "forbid"` (`Cargo.toml:17`) and warns on `unwrap`/`expect`/`todo` in non-test code.

### Key dependencies by role

- **TUI**: `ratatui 0.30` + `crossterm 0.29` (with `use-dev-tty` for level-triggered input).
- **Async**: `tokio 1.54` — every network, disk, subprocess and scan runs here, never on the UI thread.
- **HTTP/TLS**: `http`/`h2 0.4` (HTTP/2 framing; HTTP/1 is framed by hand in `net/h1.rs`),
  `rustls 0.23`/`tokio-rustls` pinned to the **`ring`** provider (no aws-lc), `rcgen 0.14` for the
  local CA, `webpki-roots 1` for upstream roots.
- **Storage/search**: `rusqlite 0.40` (`bundled`), FTS5 with the `trigram` tokenizer.
- **Transforms/decode**: `base64`, `flate2`, `brotli-decompressor`, `ruzstd 0.9`, `md-5`/`sha1`/`sha2`.
- **Plugins**: `rhai 1.21` (pure-Rust, sandboxed) as the scripting bridge over a native Rust trait API.
- **Findings**: `cvss 3.x` (`v4` feature) for CVSS 4.0 scoring, behind HEXE's own validator.
- **Render (optional, off by default)**: `image 0.25`, `resvg/usvg 0.49`, `html2text 0.17`,
  `encoding_rs`; features `render-chromium` (chromiumoxide `=0.9.1`) and `render-pdf-hayro`
  (hayro `=0.4.0`), both sandboxed.
- **Creds / Unix**: `keyring 3.6` (OS keychain), `rustix 1.1` (flock project lock, rlimits).

The [dependency reference](../audit/reference/dependencies.md) records the rationale for each pin.

---

## The nine hard rules

These are the project's non-negotiables (`CLAUDE.md` "Architecture rules"). Each is stated below
in plain terms, with the actual mechanism and a cite.

**1 — Engine ⟂ TUI.** The two crates never share types across the terminal boundary; the TUI talks
to the engine only through typed messages. **Correction to the written rule:** `CLAUDE.md` rule 1
names a `Command` (TUI → engine) `mpsc` enum — *that enum does not exist in the code*. The real
bridge is **method calls on a cloneable `EngineHandle`** (`engine/mod.rs:490`, an `Arc<Inner>`),
with results flowing back as `EngineEvent` (`event.rs:15`) into the recorder/fan-out and as
coalescing `EngineNotice` (`engine/notice.rs:150`) into the UI. The per-tool `*Cmd` enums
(`RitualCmd`, `OastCmd`, …) are UI-internal action payloads, not the engine channel. See
[the engine bridge](#the-engine-bridge) below.

**2 — Raw bytes are authoritative.** Every HTTP message is raw bytes
(`HttpMessage`, `http/message.rs`); displayed text is a *view*, and parsed fields (start-line,
headers, cookies, params, body) are computed on demand and carry **byte-offset spans**
(`http/span.rs`) back into the raw buffer. Highlighting is read-time and never mutates bytes
(`http/mod.rs:104`). Round-trip fidelity is tested in `http/c5_tests.rs`.

**3 — `Action` is the single input choke point.** Keyboard → keymap → `Action`; mouse → hit-test →
`Action`. `input.rs` turns a `KeyChord` (via the per-context keymap, `keymap/mod.rs`) or a
hit-tested pointer (via `hit.rs`) into at most one `Action` (`action.rs:1`). Feature code handles
`Action`s, never raw `KeyEvent`/`MouseEvent`. Each `Action` carries `id`/`title`/`category`
metadata from which the command palette (`palette.rs`) and help overlay (`help.rs`) are generated.

**4 — Rendering is a pure function of state.** `ui/mod.rs:263` — "Pure functions of `AppState`: no
I/O, no blocking." Rendering records hit-test regions as a side output but performs no I/O, so the
whole UI is snapshot-testable with `ratatui::backend::TestBackend` + `insta` through the `testkit`
harness (`testkit/mod.rs`).

**5 — Never block the UI thread.** Network, disk, subprocesses and scans all run async on tokio;
progress streams back as events. Even terminal input is read on a dedicated thread
(`terminal/reader.rs`) into a bounded channel the UI only *polls*.

**6 — The terminal is always restorable.** `TerminalGuard` (`terminal.rs:3`) owns raw mode, the
alternate screen, mouse capture and friends, and restores them on `Drop`; `install_panic_hook`
restores the terminal *before* the panic message prints, so a crash never leaves a broken shell.
`restore` is idempotent across the guard, the panic hook and suspend-to-shell.

**7 — One insertion-point model.** An `InsertionPoint` is a byte range plus the encoding a payload
needs for its context (`insertion/mod.rs:113`); the set is validated non-overlapping and
on-boundary. Ritual and the Scanner share it verbatim, so a check or a payload never has to know
whether it lands in a query string, a JSON string or a cookie.

**8 — Registry-with-handles.** Every plugin registration returns a `Registration` handle that
deregisters on drop; unload drops them all (`plugin/registry.rs:189`). Hook dispatch runs under
`contain` so a panicking plugin is disabled without tripping the terminal-restore hook. Scanner
checks and oracles are registration surfaces on the same boundary.

**9 — Send-to-tool never auto-sends.** Sending to Recast/Ritual opens a *preloaded* tab; it never
fires. The one exception is `Ctrl+I`, which also adds the current selection as an injection point.

---

## The data model

### One engagement store

An engagement lives in **one SQLite database**, `<project>/history.sqlite`
(`PRAGMA application_id = "hxhi"`, `history/schema.rs:20`). It began as the proxy/traffic log and,
through the F5 convergence (migration v7), **also holds findings, pinned evidence and the
host/service assets** (`engine/mod.rs:24`; the earlier `findings.sqlite`/`assets.sqlite` were
absorbed and retired, `engine/mod.rs:27-28`). This is the structural win over GUI proxies that silo
proxy history, request re-sending and fuzzing into logs you cannot query together — HEXE has one log, so
cross-surface search and [Canary](sub/canary.md) are free.

Shape of the store (`history/schema.rs`):

- **`entries`** — one row per recorded exchange, keyed by a `source` column
  (`ToolSource` = `proxy | recast | ritual | scanner | extension | tool:<name> | apprentice`).
  Proxy history, Recast and the scanner are **producers into and views over the same table**, not
  separate logs.
- **Lineage columns** (migration v7, `history/schema.rs:124-139`): a stable per-row `uuid` plus
  `parent_id`, `origin_ref` and `session_id`, each indexed. These are the **edges** the entity
  graph derives over.
- **Content-addressed blobs** (`history/schema.rs:140-165`): request/response bodies live in a
  `blobs` table keyed by `hash` (SHA-256, deduped with a `refcount`); `messages` references them by
  hash rather than storing bytes inline.
- **FTS5** — `entries_fts` virtual table with the `trigram` tokenizer (`history/schema.rs:69`) for
  case-insensitive substring search over URL/host/headers; bodies are scanned, not indexed.

Because hosts/services, findings and traffic are all tables in one DB, the **[entity graph](sub/graph.md)
is a pure view, not a second datastore** (`graph/mod.rs:1` — "no materialized graph table"): nodes,
typed edges, pivots and reverse-enrichment are *derived* at view time by querying the store over the
F5 indexes, with hard caps so a pivot over a 100k-row store never hangs the UI (`graph/derive.rs`).

### One send primitive

There is a single `SendPlan` (`send/plan.rs`): two orthogonal axes (`parallel` race width, `repeat`
+ rate) and four send modes (`Single`, shared-connection sequence, multi-connection sequence,
parallel single-packet). Recast's bound tabs and the scanner's sequence checks are the *same*
machinery over `net::Client` — "build once, consume twice." See [Recast & send plans](sub/recast.md).

### Config as plaintext

Everything the user configures is plaintext and git-friendly: `config.toml`, `keymap.toml`,
`theme.toml`, `project.toml`, `canary.toml`, `recipes/`, scope JSON, `recast.json`. Edits are made
span-level over `toml_edit` so comments survive (`config/edit.rs`), written atomically off the UI
thread. Captured traffic and secrets never go in these files; secrets live in the OS keychain
([creds](sub/tools-target.md)).

---

## The engine bridge

The TUI and engine meet at three types. Nothing on the hot path ever waits for the UI.

- **`EngineHandle`** (`engine/mod.rs:490`) — a cloneable `Arc<Inner>` the UI calls like an ordinary
  object: `handle.scope()`, `handle.transmute(job)`, `handle.render(req)`, `handle.graph()`, …
  Synchronous queries return directly; async work is dispatched onto tokio and the result comes back
  later as a notice tagged with the `RequestId` the call returned (e.g. `rebuild_sitemap` →
  `EngineNotice::Sitemap { request, result }`).
- **`EngineEvent`** (`event.rs:15`) — the *core-level* event with full bodies (`ProxyExchange`,
  `InterceptQueued/Resolved`, `OastInteraction`, `WsMessage`, …). These go on an **unbounded**
  channel read only by the **fan-out task** (`engine/fanout.rs`), which drains them to the
  `HistoryRecorder` and SQLite. The UI never sees these heavy events.
- **`EngineNotice`** (`engine/notice.rs:150`) — the lightweight *TUI-level* notice (no bodies),
  delivered over a **bounded** channel (`engine/notice.rs:826`). The UI learns of new history rows
  from the store's broadcast (which carries just the row id), and of intercepts/errors from the
  proxy events. Every notice is **offered**: when the channel is full it is dropped and counted, the
  fan-out marks itself stale, and as soon as there is room it sends one coalescing
  `EngineNotice::Resync` (`notice.rs:214`) with authoritative counters. A fast Ritual attack
  therefore costs one notice per batch, and the proxy — which only ever pushes into an unbounded
  channel — is never blocked by a slow UI.

**How a tool talks to the engine.** Each main tab is a `ToolView` (`tools/mod.rs`) that reaches the
engine through a `ToolCx`: `cx.engine()` yields the `EngineHandle`, and async replies arrive via
`ToolView::on_engine(EngineNotice)`. External CLI tools (nmap/ffuf/nxc/…) are core adapters run
through the `jobs` manager, streaming progress back as notices.

**How the Apprentice talks to the engine.** The [Apprentice](sub/apprentice.md) is a local MCP
server (`apprentice/mod.rs:22`) that a separate local LLM connects to. Its MCP tools are *graph
actions*; its reach is bounded in code, not by prompt, by the deterministic **scope cage**
(`apprentice/cage.rs:21`) at the request layer, and its writes land in a quarantined, attributed
notes layer (`apprentice/notes.rs`). Tier 1 is read-only; Tier 2 (send) is gated behind the cage.
The engine side is wired in `engine/apprentice.rs`; the drawer that shows its activity lives at
`apprentice/mod.rs` (TUI).

---

## The layering, end to end

```
        ┌───────────────────────────── terminal ─────────────────────────────┐
        │  raw mode · alt screen · mouse capture   (owned by TerminalGuard,   │
        │                                           restored on Drop + panic) │
        └───────────────┬──────────────────────────────────▲─────────────────┘
       key / mouse bytes │                                  │ frames + escapes
   (terminal/reader.rs,  ▼                                  │ (ui/*, render_view/*)
    dedicated thread)  ┌─────────────────────────────────────────────────────┐
                       │                  hexe-tui                            │
                       │  input.rs ──▶ Action ──▶ tool dispatch ──▶ render()  │
                       │   (keymap / hit.rs)      (ToolView)       (pure fn)  │
                       └──────────────┬───────────────────▲──────────────────┘
          EngineHandle method calls   │                   │  EngineNotice (bounded,
          (engine/mod.rs:490)         ▼                   │   coalescing → Resync)
                       ┌─────────────────────────────────────────────────────┐
                       │                  hexe-core                           │
                       │   proxy · intercept · net/CA · history (one DB) ·    │
                       │   scope · send-plan · scanner/matcher · ritual ·     │
                       │   transmuter/cauldron · oast · graph (a view) ·      │
                       │   canary · tools/jobs · render · findings · plugins  │
                       └──────────────┬──────────────────────────────────────┘
                 EngineEvent (unbounded, full bodies)  │
                                      ▼                 ▼
                            fan-out ──▶ HistoryRecorder ──▶ SQLite (hxhi)
                         (engine/fanout.rs)              (broadcast: row id ↑ to UI)
```

Keyboard and mouse become `Action`s; feature code acts on them and asks the engine through the
handle; the engine does all the real work on tokio and streams lightweight notices back; rendering
is a pure function of the resulting state. Every arrow that could stall is bounded-and-coalescing or
unbounded-toward-disk, so the UI thread never blocks and the terminal is always restorable.

---

## See also

- **[Home](Home.md)** — the wiki map and the three core bets.
- **[File Index](02-File-Index.md)** — every source file, by crate and module.
- **[Design decisions](11-Design-Decisions.md)** — *why* the store is one, the send plan is shared,
  the graph is a view, and the Apprentice is caged by code.
- **[TUI shell](sub/tui-shell.md)** — the event loop, Action dispatch, keymap, terminal guard,
  theming and the engine bridge in UI terms.
- **[Transaction store](sub/store.md)** · **[Entity graph](sub/graph.md)** ·
  **[Recast & send plans](sub/recast.md)** · **[Apprentice](sub/apprentice.md)** — the subsystems
  this page sketches.
- Reference: [`docs/audit/repo-map.md`](../audit/repo-map.md),
  [`docs/hexe-spec.md`](../hexe-spec.md) §2, [`CLAUDE.md`](../../CLAUDE.md).
