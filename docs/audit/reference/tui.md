# HEXE — TUI subsystem reference (`crates/hexe-tui`)

*Phase 2 audit, 2026-11-14. Code is ground truth; cites are `path/file.rs:line`
at time of writing. "EXISTING" = built today. "NEW-PER-SPEC" = a surface the
spec (`docs/hexe-spec.md`) requires that has no tab/widget yet; the row says
where it would attach.*

The binary `hexe` lives entirely in `crates/hexe-tui`. It never touches the
terminal model of the engine: it drives `hexe-core` through one cloneable
handle and renders a pure function of its own `AppState`. Arch rules 3–6
(Action choke point, pure render, non-blocking UI, restorable terminal) are the
spine of everything below.

---

## 1. Event loop & the Action input choke point

| Piece | Contract | Cite | Status |
|-------|----------|------|--------|
| `app::run` | The async event loop: builds `AppState`, owns the `TerminalGuard`, selects over input-channel polls, engine-notice channel, timers (spinner/toast ticks), and the panic flag; calls `draw_frame` each pass. | `app.rs:3920` | EXISTING |
| `AppState` | The whole UI state: tool deck, overlays, dialogs, menus, toasts, hover region, focus; the sole argument to rendering. | `app.rs:324` | EXISTING |
| `AppState::tick` | Advances time-based state (spinners, toast expiry, OAST status) off any input. | `app.rs:1220` | EXISTING |
| `input::translate` / `key_action` | Keyboard → `KeyChord` → (per-context keymap) → `Action`. Feature code never sees `KeyEvent` (rule 3). | `input.rs:26,45` | EXISTING |
| `MouseTracker::translate` | Mouse event + last frame's `HitMap` → `Action` (click/release/drag/wheel, multi-click). The only path from mouse to `Action`. | `hit.rs:465` | EXISTING |
| `Action` enum | The single input vocabulary; carries `id`/`title`/`category` metadata that generates palette + help. Ids are the `keymap.toml` names. Per-tool payloads ride as `*Cmd` variants (`InterceptCmd`, `RitualCmd`, `OastCmd`, `TransmuterCmd`, `TargetCmd`, `LoggerCmd`, `FindingsCmd`, `JobsCmd`, `ExtensionsCmd`, `SettingsCmd`, `ComparerCmd`, `CastRequest`, `RenderCmd`, `WalkCmd`). | `action.rs:1-8`, re-exports `action.rs:18-29` | EXISTING |
| `Keymap` | Per-`Context` chord→Action with chain inheritance from `Global`; `lookup(chain, chord)`, `bindings_for`, legacy context/id aliases, kitty-only detection. | `keymap/mod.rs:616,690`; `legacy.rs` | EXISTING |
| `Context` enum | 33 contexts (`Global`, `Proxy`, `Recast`, `Ritual`, `Editor`, `TextInput`, `List`, `History`, `Oracle`, `Target`, `Services`, `Transmuter`, `Comparer`, `Logger`, `Findings`, `Jobs`, `Extensions`, `Settings`, …). **No `Scanner`, `Insertion`, `Canary`, or `Apprentice` context.** | `keymap/mod.rs:43-140` | EXISTING |

Input is read on a dedicated thread into a bounded channel the UI only polls
(`terminal/reader.rs`, per CLAUDE.md QA-251); the UI never blocks on input.

---

## 2. Engine bridge — **DIVERGENT vs CLAUDE.md rule 1**

CLAUDE.md rule 1 names a `Command` mpsc enum for TUI→engine. **It does not
exist.** The actual bridge (flag for `dependencies.md`):

| Piece | Contract | Cite | Status |
|-------|----------|------|--------|
| `EngineHandle` | Cloneable `Arc<Inner>`; the TUI calls **methods** on it, not a channel. Synchronous accessors (`scope`, `history`, `client`, `recast`, `intercept`, `render_service`) + async requests that return a `RequestId` and reply later as an `EngineNotice`. | `engine/mod.rs:463,476` | EXISTING |
| `EngineNotice` | TUI-level enum, engine→UI over a **bounded** channel; the fanout coalesces to `EngineNotice::Resync` under backpressure. ~50 variants (`HistoryAdded/Changed/Page/Count/Record`, `Intercept*`, `Oast*`, `Ws*`, `Sitemap`, `Transmuted`, `Compared`, `Rendered`, `Ritual`, `Findings`, `Assets`, `Actions`, `Creds`, `Jobs`, `Plugins`, `ConfigLoaded`, `SettingsSaved`, …). | `engine/notice.rs:150` | EXISTING |
| `engine/fanout.rs` | Translates core `EngineEvent` (`hexe_core::event`) into `EngineNotice`; the UI never sees raw `EngineEvent` or full bodies — it learns of new rows by id and re-queries. | repo-map §3a | EXISTING |
| Sub-APIs | Namespaced request builders on the handle: `.findings()`, `.assets()`, `.actions()`, `.jobs()`, `.creds()`, `.plugins()` — each a thin `*Api<'_>` returning `RequestId`s. | `engine/{findings,assets,actions,jobs,creds,plugins}.rs` | EXISTING |

### tui → engine → core, per tool (the dependency EDGES for `dependencies.md`)

| Tool | `EngineHandle` calls it makes | core subsystem reached |
|------|------------------------------|------------------------|
| Proxy | `query_history`, `load_history`, `count_history`, `set_history_highlight/comment`, `delete_history`, `query_ws`/`load_ws`, `render`; `intercept()` handle | `history`, `websocket`, `intercept`, `render`, `proxy` (via events) |
| Recast | `recast()` engine, `save_recast`, `take_restored_recast`, `render`; `CastRequest` → `recast::engine` send | `recast`, `net`, `render` |
| Ritual | `load_history`, `compare`, `render`, `oast_generate_payload_noted`, `oast_poll_now/status`; attack runner via engine `Ritual` notices | `ritual`, `insertion`, `oast`, `compare`, `render` |
| Transmuter | `transmute` | `transmuter` |
| Oracle (OAST) | `oast_generate_payload_noted`, `query_oast`, `count_oast`, `load_oast`, `oast_payloads`, `oast_payload_records`, `oast_set_note`, `oast_poll_now`, `oast_reset_client`, `oast_status`, `oast_consent`, `render` | `oast` |
| Target/Services | `.assets()` (import/hosts/services/observations/results/replay), `.actions()` (actions_for/prepare/batch/submit/trust), `.creds()`, `.jobs()`, `scope`/`set_scope`/`import_scope`/`export_scope`, `rebuild_sitemap`/`rescope_sitemap` | `assets`, `actions`, `tools`, `jobs`, `creds`, `scope`, `sitemap` |
| Comparer | `compare` | `compare` |
| Logger | `query_history`/`load_history` (shared store, all `ToolSource` rows) | `history` |
| Findings | `.findings()` (list/get/create/update/delete/evidence/export/import/duplicates/tags/hosts) | `findings` |
| Jobs/Tools | `.jobs()` (submit/cancel/list/output/record/rerun_request), `.actions()` | `jobs`, `tools`, `actions` |
| Extensions | `.plugins()` (list/load/enable/disable/unload/offer), `plugin_registry` | `plugin` |
| Settings | `save_settings`, `reload_config`, `save_render_default`, `save_image_defaults`, `check_wordlist`, `.actions().configure` | `config` (writer), `render`, `actions` |

---

## 3. Render model (rule 4)

| Piece | Contract | Cite | Status |
|-------|----------|------|--------|
| `draw_frame` | Pure `fn(&AppState, &mut Frame)`: draws chrome + active tool + overlays, records hit-test regions into a fresh `HitMap`. No I/O. Snapshot-testable via `TestBackend` + `insta` (`testkit/`). | `app.rs:4130`; `testkit/mod.rs` | EXISTING |
| `HitMap` / `HitTarget` | Rendering records clickable/hoverable/scrollable regions; next frame's mouse hits resolve against it. Targets: `Button`, `ReleaseButton`, `Tab`, `TabBar`, `Label{press,double,middle}`, `Pane{tool,pane}`, `Row{tool,pane,row}`, `PaletteRow`, `MenuRow`, `Backdrop`, `Overlay`, plus `ImagePlacement`. | `hit.rs:45,237` | EXISTING |
| `HoverRegion` (E5) | Pointer motion → one `Action::PointerMoved` carrying the hoverable region under it; hover highlights controls only, never selects or reveals request internals. | `hit.rs:20-28,200` | EXISTING |
| `render_view` | The **Raw \| Render** response view (R2–R7): spinner/`Ready`/`Failed`, `RenderCmd::Cycle/SaveDefault`, image backends (kitty/iTerm2/sixel/half-block, optional `ratatui-image`). Asks `EngineHandle::render`; draws only cached results. | `render_view/mod.rs:1-20,59` | EXISTING |

---

## 4. ToolView registry & the tool tabs

| Piece | Contract | Cite | Status |
|-------|----------|------|--------|
| `ToolView` trait | What every tab implements: `panes()/panes_mut()` (a `PaneSet`: focus chain + scroll), `on_action` routing (returns `Handled::{Yes,No,Instead}`), `on_engine(&EngineNotice)`, `on_dialog*`, `render_source` (what Create-finding/Add-evidence take), `render`. Talks out via `ToolCx` (`engine()`, `request(AppRequest)`, `toast`). | `tools/mod.rs:717`; `ToolCx` `tools/mod.rs:359,395` | EXISTING |
| `ToolId` (14, fixed in source) | Tab order: Dashboard, Proxy, Recast, Ritual, Target, **Scanner**, Transmuter, Comparer, Logger, Findings, Tools, Oracle(=`Oast`), Extensions, Settings. | `tools/mod.rs` `ToolId::ALL` | EXISTING |
| `AppRequest` | How a tool asks the app to act without reaching into peers: `SendToRecast(As)`, `SendToRitual{positions}`, `SendToTransmuter`, `SendToComparer`, `CreateFinding`, `AddEvidence`, `Copy`/`CopyShown`, `Confirm`, `OpenOverlay`. Enforces rule 9 (never auto-sends). | `tools/mod.rs:185+` | EXISTING |

Existing tabs (each a `tools/<id>/` dir implementing `ToolView`): **Proxy**
(history + intercept + WebSockets), **Recast**, **Ritual** (setup/form/results,
uses the shared insertion-point model via `SendToRitual{positions}`),
**Transmuter**, **Oracle** (OAST), **Target/Services** (+ scope, sitemap,
actions, creds), **Comparer**, **Logger**, **Findings**, **Jobs** (`Tools`
tab), **Extensions**, **Settings**. `tools/scanner.rs:1` is **placeholder panes
only** ("until H1"); `ToolId::Scanner` has a tab slot but no engine, no
`Context`, no category.

---

## 5. Editor, terminal, theming, discoverability

| Piece | Contract | Cite | Status |
|-------|----------|------|--------|
| `Editor` widget | Hand-rolled byte-exact message editor embedded by Proxy/Recast/Ritual/viewers. Raw bytes authoritative (rule 2); view via `hexe_core::http::display`; edits are `HttpMessage::replace_span`; non-UTF-8/control bytes as `\xNN`/`\u{…}` (1 glyph/byte); read-time highlight → `theme::Syn` tokens; binary → hex view; byte-span overlays (injection points, search); >256 KiB highlighted off-thread. | `editor/mod.rs:1-30`; `editor/{render,highlight,job,history}.rs` | EXISTING |
| `TerminalGuard` | Owns every mode hexe switches on (raw, alt screen, mouse capture, kitty keyboard, motion, title); restores on `Drop`, in the panic hook, and on `Handover::suspend` (external editor/tool). Idempotent `restore`; a cross-thread panic flag the loop polls (rule 6). | `terminal.rs:3-9,128`; panic hook `terminal.rs:62-66` | EXISTING |
| `terminal/{decode,sgr,clamp,reader,probe,raw_paste}.rs` | Input decode, SGR mouse, width clamp, reader thread, capability probe, bracketed-paste. | — | EXISTING |
| `theme` | Semantic tokens only (no colour literals); built from palette (dark/light/auto/ansi) + `theme.toml` + colour depth; pure `ThemeInputs::build` for hot reload. | `theme/mod.rs:1-17` | EXISTING |
| `palette` | Command palette: fuzzy filter over `Action::all`, rows `Category: Title`, grouped on empty query; generated from the live keymap + action metadata. | `palette.rs:1-10` | EXISTING |
| `help` | `?`/`F1` overlay generated from the live keymap for the focused pane's `Context` chain (never hard-coded bindings). | `help.rs:1-10` | EXISTING |
| `menu`, `dialog`, `toast`, `ui/{status_bar,tab_bar,overlay}` | Context menus, modal dialogs, transient toasts, shared chrome. | `menu.rs`, `dialog.rs`, `toast.rs`, `ui/` | EXISTING |

---

## 6. NEW-PER-SPEC surfaces (no TUI attachment point yet)

The spec's three differentiators (§3, §5, §10, §11) have **no UI**. The core
`insertion` model exists and is wired to Ritual's manual positions, but the
spec's Ctrl-reveal hover/dropdown does not.

| Spec surface | What it needs | Where it would attach | Status |
|--------------|---------------|-----------------------|--------|
| **Insertion mode** (§5, Ctrl-hover highlights + per-point dropdown) | A request-byte hover layer + join of `checks.contexts ∩ point.context`. | The `Editor` overlay system (byte-span overlays exist) + a new `HoverRegion`/`HitTarget` kind for request-byte points (today hover highlights only *controls*, `hit.rs:119`); a new `Context::Insertion` + `Action`s. Core `hexe_core::insertion` already discovers points. | NEW |
| **Canary tab** (§10, cross-surface token reflection) | A tab finding every transaction carrying a token across all surfaces; live form-toggle workbench. | A new `ToolId`/`ToolView`; queries the shared `history` store (already one table keyed by `ToolSource`) via `query_history`. Needs an engine-side Aho-Corasick insert-time matcher (absent). | NEW |
| **Scanner results / panes** (§5–6) | Scan tasks, issues, calibration, matcher evidence. | `tools/scanner.rs` placeholder + `ToolId::Scanner` slot already reserved; needs a `Context::Scanner`, category, and a core scanner engine (`plugin/scanner.rs` is reserved marker traits only — not built). | NEW |
| **Graph / pivot view** (§4, "pivot anywhere→anywhere") | Stand on any node, one key shows next actions. | No tab, no `HitTarget`/`Action` for node pivot. Would layer over `history` + `assets` + `findings`; the spec's "graph is a view" is not reflected (assets/findings/oast are separate stores — repo-map §3c). | NEW |
| **Apprentice pane** (§11, local-LLM over MCP) | HEXE as MCP server exposing graph actions; scope caged in code. | No MCP server, no pane. MCP tools would wrap the same `EngineHandle` methods the TUI calls (`query_history`, `send_request`, `run_check`, …); `source=apprentice`/`port 8081` audit columns absent from the `history` row. | NEW |

---

## 7. Integration-point summary

- **Into the TUI:** one `EngineHandle` (method calls, not a `Command` channel —
  DIVERGENT) + one bounded `EngineNotice` channel (coalesces to `Resync`).
- **Out of the TUI:** `Action` is the only input vocabulary; `AppRequest` the
  only inter-tool/overlay effect; `HitMap` the only mouse surface.
- **Render:** pure `draw_frame(&AppState, &mut Frame)`, snapshot-tested.
- **Terminal:** one `TerminalGuard` restores on Drop + panic + handover.
- **Core subsystems each tool depends on:** see §2 table (the edges for
  `dependencies.md`).

*All paths above verified against the tree at 2026-11-14 except where marked
UNVERIFIED. The `EngineHandle`-not-`Command` divergence and the five
NEW-PER-SPEC gaps are the load-bearing findings.*
