# Recast — reference (spec §8)

Audit-phase reference for Recast, HEXE's request re-sender. Covers what EXISTS today
(single-cast engine) and what the spec (§8, resting on §6's shared send-plan
primitive) calls for but is NEW (binding, four send modes, capture/rewrite).
Read-only audit; citations `path:line` or symbol; unconfirmed facts marked
**UNVERIFIED**. Spec: `docs/hexe-spec.md` §8 (300–316), §6 send plans (241–260).

> Name: "recast a spell = re-send a request." `hexe_core::recast`,
> `tools::recast`, keymap `[recast]`, `Action::CastRequest = recast.cast`.

---

## 1. EXISTING — the single-cast engine

`crates/hexe-core/src/recast/`. Module contract (`recast/mod.rs:1-37`). TUI in
`crates/hexe-tui/src/tools/recast/`.

### 1.1 Tabs, set, history

- **`RecastTab`** (`recast/tab.rs`): one editable request *draft*, its `Target`
  (edited separately from the request bytes), per-tab `TabOptions`, and the
  tab's send history (`HistoryItem`s) with a cursor (`HistoryView`). Navigating
  history shows an older request/response pair; editing while an older entry is
  shown **forks a new draft** from it. `RecastTab::from_message` only builds a
  tab — it never sends (arch rule 9).
- **`RecastSet`** (`recast/set.rs`): ordered list of tabs — new / close / rename
  / move / duplicate / `next_tab` / `prev_tab`. Stepping past either end is
  *reported* (`TabNav::PastEnd` / `PastStart`), not wrapped, so the UI decides
  whether to fall through to the neighbouring tool or wrap.
- Serde-serialisable for project files (message bytes stored base64,
  `recast/persist.rs`); project file `recast.json`.

### 1.2 Send path (single cast)

- `RecastEngine::send(&self, set: &mut RecastSet, tab: TabId) -> Result<SendHandle, RecastError>` (`recast/engine.rs:302`). Snapshots the tab into a `SendSpec`, marks it in flight, runs the exchange on **tokio** via the shared `net::Client`.
- Progress streams back as `RecastEvent` (`engine.rs:87`); the UI applies `Completed`/`Failed`/`Cancelled` to its set with `RecastSet::apply`, so the set stays lock-free UI-owned state. `SendHandle` (`:211`) carries `tab()`/`send_id()`/`cancel()`/`is_finished()`. `SendOutcome`/`SendSummary` report result.
- **Exactly one request per cast.** Bytes go on the wire as stored; `Content-Length` is rewritten only when `TabOptions::update_content_length` is on (C5, off by default; a mismatch always shows in the border).
- Builder wiring: `with_history(store)` (`:283`), `with_events(tx)` (`:290`).

### 1.3 `TabOptions` (`recast/tab.rs:72`)

`follow_redirects: RedirectPolicy` (default `Never`), `max_redirects: u32`,
`update_content_length: bool` (default false), `protocol: ProtocolPreference`
(default `AsWritten`). Redirect following in `recast/redirect.rs` (`Hop`s
recorded per redirect).

### 1.4 Import / export / paste

- `to_curl` (`recast/curl.rs`) — "Copy as curl" (E2).
- `parse_pasted` (`recast/paste.rs`) → `Pasted` — smart paste of a raw request
  or a curl command (bash, `$'…'`, Windows cmd `^`; Chrome/Firefox "Copy as
  cURL"); own shell-word splitter in `recast/shell.rs`.
- `template` (`recast/template.rs`, L7) — builds the request a discovered URL
  opens with (same-origin history request's session headers, the ffuf run's own
  request, or a bare `GET`), pinned to the scanned address. `{host}`/`{origin}`
  placeholders here are **tool/target naming**, not step variables (see §4).

### 1.5 TUI + keymap (EXISTING)

`tools/recast/{render,input,template}.rs`. Keymap `[recast]`
(`keymap.default.toml:171`): `recast.cast` = `ctrl+space` / `f5`;
`recast.send_to` = `ctrl+r`; `recast.switch_to` = `ctrl+shift+r`/`alt+shift+r`;
tabs `tab_new`/`tab_close`/`tab_reopen`/`tab_rename`/`tab_duplicate`;
`tab_next`/`tab_prev` (`ctrl+.`/`ctrl+,`); `history_next`/`history_prev`
(`ctrl+shift+.`/`ctrl+shift+,`); `edit_target` (`ctrl+l`); `template_change`
(`alt+t`); `auto_content_length`.

---

## 2. EXISTING — storage edge (`source = recast`)

Every hop Recast sends is recorded in the `HistoryStore` as
`ToolSource::Recast` (`recast/engine.rs:19,483,508`; `NewEntry::new(ToolSource::
Recast, …)`). This is the §2 "one canonical transaction store" premise — Recast
is a *producer into* the same table as proxy/Ritual, which is what makes
cross-surface search and Canary (§10) free.

> **Caveat (DIVERGENT, repo-map §3c):** today the tree has **multiple stores,
> not one** — the `entries.source` column already enumerates `proxy | recast |
> ritual | …`, but the single-canonical-store consolidation of §2–§3 is not
> fully realised. See `docs/audit/repo-map.md:197` and the storage reference.
> The Recast→history edge itself EXISTS and is correct; the "one store" invariant
> it is meant to feed is the open item.

**Edge:** `recast → storage` (entries `source = recast`) — EXISTING.

---

## 3. NEW-per-spec — tab binding & the four send modes

Spec §8: "Bind multiple request tabs and send them with the four send modes from
the shared send-plan primitive (§6)." **None of this exists.** Recast is
single-cast only.

### 3.1 Tab binding into a bound group — **Missing**

No bound-group model (`grep -ni bind\|bound` over `recast/` and TUI recast finds
only unrelated hits: a `ctrl+w` keybind, `TcpListener::bind` in tests). Binding
is the piece the spec says is "implemented once" and shared with the scanner
(§4) — it is implemented *nowhere*.

### 3.2 Four send modes — **Missing** (only `single` exists)

| Mode (spec §6/§8) | Status | Nearest existing primitive |
|---|---|---|
| `single` (current tab only) | **EXISTING** | `RecastEngine::send` (§1.2) — single cast |
| `sequence.shared_conn` (bound steps in order, one keep-alive conn) | **EXISTING** (F2 engine) | `send::SendMode::SequenceSharedConn` (`send/engine.rs`) over `net::Connection` reuse; not yet wired to a Recast bound-tab UI |
| `sequence.multi_conn` (bound steps, fresh conn each) | **EXISTING** (F2 engine) | `send::SendMode::SequenceMultiConn` (`send/engine.rs`); UI binding still NEW |
| `parallel.single_packet` (race; all fired together, single-packet/last-byte sync) | **EXISTING** (F2 engine) | `send::SendMode::ParallelSinglePacket` + `Connection::prime_race`/`finish_race` + a shared `tokio::sync::Barrier` (`send/race.rs`) — real last-byte sync |

The headline **single-packet race** now exists as the shared `send` engine
(F2): N HTTP/1 connections primed with all but the last byte(s), released
together at a barrier. What is still NEW is the **Recast bound-tab UI** that
drives these modes. Ritual's `concurrency` + `Delay` (`ritual/runner.rs:77,94`)
remain a separate runner (independent starts, volume parallelism), to migrate
onto the F2 primitive later.

### 3.3 Capture / rewrite `{{name}}` passing between bound tabs — **Missing**

Spec §8: "The `{{csrf}}`-style passing between bound tabs is the exact same
machinery as §6." Not implemented:

- No `{{…}}` step-variable substitution engine. Recast `template.rs` uses
  `{host}`/`{origin}`-style placeholders for tool/target *naming*, not step
  variables.
- No capture (`regex`/`json`/`header`) → later `{{name}}`. The closest existing
  code is Ritual grep-extract (`ritual/grep.rs`, `GrepExtract`/`ExtractRule`),
  which pulls values from each attack response for **result-row display only**
  (capped lossy UTF-8) — the extracted values are **not** fed into any later
  request. No json/header capture modes; no variable binding; no cross-request
  cookie jar.

---

## 4. EXISTING (F2) — the shared send-plan primitive (§6, [locked])

Spec §2 Decision 2 and §6/§8 lock a **single shared step/send primitive**:
"Binding, connection strategy, and sync are implemented once"; Recast and the
scanner both consume it.

```
Recast bound group = steps + send plan             (no payloads, no detect)
Scanner sequence   = steps + send plan + payloads + detect
```

**Status: EXISTING (F2).** `hexe_core::send` is the shared engine:
`SendPlan { mode, parallel, sync, repeat, rate }`, the four `SendMode`s and
the `Step` (capture/rewrite/cookie jar) — built over `net::Client::send`
(`net/client.rs`) and its new race seams (`Connection::prime_race`/`finish_race`).
Recast's **single cast already consumes it** (`RecastEngine::exchange` →
`SendEngine::single_exchange`, the `single` mode). What remains NEW is the
Recast **bound-tab UI** (tab binding, the §3.3 `{{csrf}}` passing surfaced in
the editor) and the scanner consumer (Phase H).

Spec's two orthogonal axes, now shared types in `send::plan`:

| field pair | axis | catches | status |
|---|---|---|---|
| `parallel` + `sync` (`single_packet`/`last_byte`) | simultaneity | limit-overrun races | **EXISTING** — `SendPlan.parallel`/`Sync`, real barrier race |
| `repeat` + `rate` (req/sec) | volume/throughput | rate-limit probing, timing | **EXISTING** — `SendPlan.repeat`/`rate` (`Pacer`) |

**Make explicit (per task):** Recast's bound-sequence **is** the scanner's
sequence-check step engine **minus** payloads and matcher/detect — the shared
`send::Step` + `SendPlan`. The engine exists and is tested
(`crates/hexe-core/tests/send_plan.rs`); the two consumers' *UIs* are still
being built (Recast binding; the scanner which is Phase H:
`plugin/scanner.rs` is reserved metadata only). Ritual's
`concurrency`/`Delay`/`reuse_connections` remain a separate runner and would
migrate onto this plan later to avoid a third send path.

---

## 5. Cross-references (for dependencies.md)

Direction: *consumer → provider*.

- **`recast → send-plan` (NEW).** Recast's four send modes consume the §6
  shared send-plan primitive. Provider does NOT exist; Recast consumes only the
  single-request `net::Client::send` today. The blocking edge for §8.
- **`scanner.sequence → send-plan` (NEW).** Same provider, with payloads +
  detect added. Also unbuilt (Phase H). ⇒ `recast ↔ scanner` share one engine
  ("implemented once, consumed twice") — **not realised**.
- **`recast → storage` (EXISTING).** Hops recorded as `ToolSource::Recast`
  (§2). Feeds the §2 single-store invariant (itself only partly realised — §2
  caveat) and, through it, Canary's "find the token across ALL surfaces"
  (`hexe-spec.md:331`, Canary unbuilt).
- **`recast.bound-sequence ↔ check.sequence` (NEW, definitional).** Per spec the
  same `steps` + capture/rewrite machinery; see §3.3/§4.
- **`recast → net::Client::send` (EXISTING).** The one shared primitive that
  *does* exist; also consumed by Ritual.
- **`recast → transmutations`:** none directly. (Payload transforms attach at
  the check/insertion layer, not in a bound Recast group — Recast is "steps +
  send plan, **no payloads**". See `transmutations.md` §6.)

---

## 6. Status summary

| Area | EXISTING | NEW-per-spec |
|---|---|---|
| Single cast | full single cast: draft edit, per-tab target, send history + cursor, redirect/protocol/`Content-Length` options, curl import/export, smart paste, L7 template | — |
| Tabs | new/close/rename/move/duplicate/next/prev, reopen, project persistence | binding tabs into a bound group |
| Send modes | `single` (consumed by Recast) + `sequence.shared_conn`, `sequence.multi_conn`, `parallel.single_packet` as the **F2 `send` engine** | Recast **bound-tab UI** driving the three multi-step/race modes |
| Step passing | **F2 `send::Step`**: `{{var}}` interpolation, capture (`regex`/`json`/`header`) → `{{name}}`, rewrite points (`header.*` today), shared `CookieJar` (opt-out) | editor/UI surface for binding; F3 taxonomy for non-header `rewrite.point` |
| Shared primitive | **`hexe_core::send`** `SendPlan` + four `SendMode`s + `Step` (`parallel`+`sync`, `repeat`+`rate`) over `net::Client`; Recast's single cast consumes it (F2) | scanner consumer (payloads + detect) — Phase H |
| Storage | hops → history `source = recast` | (rides the §2 one-store invariant, only partly realised) |
