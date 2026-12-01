# Recast & send plans

> HEXE's **Repeater** equivalent — *"recast a spell = re-send a request"* — and the
> **shared send-plan primitive** that Recast and the scanner both consume. Part of
> the wiki; see [Architecture](../01-Architecture.md) and the
> [Tutorials](../10-Tutorials.md) (bind tabs → single-packet race).

## Purpose

Two things live here:

1. **Recast**, the interactive tool: tabs each holding one editable request draft, a
   target, the last response and a per-tab send history. Nothing goes on the wire
   until you send (arch rule 9). Today it is a **single cast** — one request per
   send, bytes as written — which is the Repeater most testers reach for.
2. **The send-plan primitive** (`hexe_core::send`): the *one* step/send engine that
   implements binding, connection strategy, simultaneity and volume **once**, so
   Recast's cast and the scanner's sequence checks are the same machinery minus
   payloads and detection.

> ```
> Recast bound group = steps + send plan             (no payloads, no detect)
> Scanner sequence   = steps + send plan + payloads + detect
> ```

## How it works

### The Recast tool

- **`RecastTab`** (`crates/hexe-core/src/recast/tab.rs`): one request draft, its
  `Target` (edited separately from the request bytes), per-tab `TabOptions`, and the
  tab's immutable send history with a cursor. Navigating history shows an older
  request/response pair; **editing while an older entry is shown forks a new draft**
  from it. `RecastTab::from_message` only builds a tab — it never sends (rule 9).
- **`RecastSet`** (`crates/hexe-core/src/recast/set.rs`): the ordered tab list —
  new / close / rename / move / duplicate / next / prev. Stepping past either end is
  *reported* (`TabNav::PastEnd`), not wrapped, so the UI decides whether to fall
  through to the neighbouring tool.
- **Send path.** `RecastEngine::send` snapshots the tab into a `SendSpec`, marks it
  in flight and runs the exchange on tokio via the send engine
  (`crates/hexe-core/src/recast/engine.rs`). Progress streams back as `RecastEvent`
  (`engine.rs:88`) — `Completed` / `Failed` / `Cancelled` — which the UI applies
  with `RecastSet::apply`, keeping the set lock-free, UI-owned state (never block the
  UI thread, rule 5). Exactly one request per cast; `Content-Length` is rewritten
  only when `TabOptions::update_content_length` is on (a mismatch always shows in the
  border).
- **Import / export / paste:** `to_curl` ("Copy as curl"), `parse_pasted` (smart
  paste of a raw request *or* a curl command — bash `$'…'`, Windows cmd `^`,
  Chrome/Firefox "Copy as cURL" — over HEXE's own shell-word splitter
  `recast/shell.rs`), and `template` (`recast/template.rs`, the L7 session template
  that rebuilds the request a discovered URL opens with, pinned to the scanned
  address). Every hop is recorded in the history store as `ToolSource::Recast`, so
  cross-surface search and [Canary](canary.md) tracking come free.
- **TUI** (`crates/hexe-tui/src/tools/recast/`): 50/50 Request | Response panes
  stacking below 80 columns, a tab strip with sending `↻` / failed `✗` / unsent `•`
  markers, and a target bar. Keys: `Ctrl+Space`/`F5` cast, `Ctrl+R` send-to,
  `Ctrl+N` new tab, `Ctrl+W`/`Alt+W` close, `Alt+Shift+T` reopen (a 10-deep stack),
  `F2` rename, `Ctrl+L` edit target, `Alt+←/→` history. Full layout, dialogs and
  toasts in [`docs/ux/recast.md`](../../ux/recast.md).

### The shared send-plan primitive (`hexe_core::send`)

The spec locks a single step/send engine; it exists and is tested
(`crates/hexe-core/tests/send_plan.rs`). Re-exports at
`crates/hexe-core/src/send/mod.rs:43`:

- **`SendPlan { mode, parallel, sync, repeat, rate }`**
  (`crates/hexe-core/src/send/plan.rs:67`) over two orthogonal axes:
  - `parallel` + `sync` — **simultaneity** (catches limit-overrun races);
  - `repeat` + `rate` — **volume / throughput** (rate-limit probing, timing),
    paced by a `Pacer`.
- **The four `SendMode`s** (`plan.rs:12`): `single` (the current cast),
  `sequence.shared_conn`, `sequence.multi_conn`, and `parallel.single_packet` — the
  headline **single-packet race**.
- **The real last-byte race** (`crates/hexe-core/src/send/race.rs`): N HTTP/1
  connections are primed with all but the trailing byte(s) via
  `Connection::prime_race`, then released together on one shared
  `tokio::sync::Barrier` (`Sync::{SinglePacket, LastByte}` reduce to the same
  last-byte release over HTTP/1). Not a `sleep`-and-hope — a genuine barrier.
- **The shared `Step`** (`send/step.rs`, `send/vars.rs`, `send/cookies.rs`):
  `{{var}}` interpolation, capture (`regex` / `json` / `header`) into a later
  `{{name}}`, rewrite points, and a shared opt-out `CookieJar`. This is the
  `{{csrf}}`-style passing the spec says is "the exact same machinery" for a bound
  Recast group and a scanner sequence.

Recast's single cast **already consumes this engine** (its exchange runs the
`single` mode). What is still being built is the Recast **bound-tab UI** that drives
the multi-step and race modes, and the scanner consumer that adds payloads + detect
(Phase H). Ritual's own runner (`concurrency` + `Delay`) remains a separate volume
path for now, to migrate onto this plan later rather than grow a third send path.

## Design choices & rationale

- **Implemented once, consumed twice.** Binding, connection strategy and sync are a
  single primitive so Recast and the scanner can never drift. A bound Recast sequence
  *is* a sequence check minus payloads and matcher — the same `Step` + `SendPlan`.
  One race implementation, one cookie jar, one capture/rewrite engine to test.
- **A real barrier race, not a timing trick.** Limit-overrun bugs (coupons, once-only
  tokens) hinge on genuine simultaneity; HEXE primes every connection and releases
  the last bytes together, so the race is deterministic and testable rather than
  dependent on wall-clock luck.
- **Raw bytes authoritative, never auto-rewritten.** A cast sends what you typed;
  `Content-Length` is only touched on an explicit opt-in, and a mismatch is always
  visible. Testers compare exact lengths.
- **Send-to opens a preloaded tab, never auto-sends** (rule 9) — the one exception
  being `Ctrl+I` adding the current selection as an injection point.
- **Editing history forks a draft.** History entries are immutable; you can always
  get back to what you sent.
- **One store downstream.** Every Recast hop lands as `source = recast` in the same
  table as proxy/Ritual, which is what makes cross-surface search and Canary free.

## Use cases

- **Repeater workflow:** send a request from proxy history to Recast, tweak a
  parameter, `Ctrl+Space`, read the response, step history to compare — the
  bread-and-butter manual test.
- **Smart paste:** paste a browser "Copy as cURL" or a raw request straight into a
  blank tab and cast it.
- **Single-packet race (via the send engine):** fire N identical requests with the
  last bytes released together to probe a quantity limit or a TOCTOU window.
- **Session-pinned replay:** open a discovered URL as a Recast tab that carries your
  session headers, pinned to the scanned IP.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) (the `Command` /
  `EngineEvent` bridge Recast events ride) · [Tutorials](../10-Tutorials.md)
- Siblings: [Ritual](ritual.md) (the separate attack runner, to migrate onto this
  plan), [Scanner](scanner.md) (the sequence-check consumer, Phase H),
  [Scope, net & certificates](scope-net-cert.md) (the shared `net::Client` and scope
  gate), [Transaction store](store.md), [Apprentice](apprentice.md) (`send_request`
  rides this primitive)
- Reference: [`docs/audit/reference/recast.md`](../../audit/reference/recast.md),
  [`docs/ux/recast.md`](../../ux/recast.md), [`docs/hexe-spec.md`](../../hexe-spec.md)
  §8 (Recast) and §6 (send plans)
