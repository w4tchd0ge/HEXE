# Recast groups: design note (Q3)

**Status: awaits the user's approval; no code exists.** Q3 starts only after a go. Written 2026-11-18 against `feat/lens-shell`. Brief: `docs/design/lens-shell-additions.md` (design §2, §3, Phase Q item Q3, acceptance 6, rules of engagement). Spec: `docs/hexe-spec.md` §6 "Send plans", §8. Section 11 lists what needs the user; the note assumes each recommendation.

## 1. Summary

A group is an ordered list of Recast items plus a send mode. `[ Cast group ]` turns the members into `send::Step`s and runs them through `SendEngine::execute`, the same engine the scanner uses. Each member then gets its own attempt in its own tab, and each hop is recorded in history as `ToolSource::Recast`. A group is saved in `recast.json`. Nothing is sent when an item joins a group.

What exists today:

| Piece | Where | State |
|---|---|---|
| `SendPlan`, `SendMode` (four modes) | `send/plan.rs:12`, `:67` | built, unused by Recast except `single` |
| `SendEngine::execute(plan, target, steps, ..)` | `send/engine.rs:206` | **one `Target` for all steps** |
| `run_sequence` (capture → `{{var}}`, cookie jar, stop on first failure) | `send/engine.rs:259` | built |
| `run_parallel` → `race::run_race` | `send/engine.rs:325`, `send/race.rs:33` | races **N copies of one step** |
| `Step { source, request, captures, rewrites, use_cookie_jar }` | `send/step.rs:98` | built; `rewrite.point` resolves only `header.value:Name` (`step.rs:255`) |
| Recast single cast | `recast/engine.rs:304` `send`, `:347` `run`, `:456` `exchange` → `single_exchange` (`send/engine.rs:194`) | redirects and timeout handled in `RecastEngine::run` |
| History rows | `recast/engine.rs:475` `record` | `origin_ref`, `parent_id`, `session_id` all left `None` |
| Scope check on a cast | `tools/recast.rs:536` `send` | **none** (see 11.1) |
| Project file | `project/recast_file.rs:38` `FORMAT = "hexe.recast"`, `:43` `VERSION = 1` | `SetRepr` (`recast/set.rs:259`) has no `deny_unknown_fields` |

## 2. The model

```rust
// hexe-core/src/recast/group.rs (new)
pub struct GroupId(pub u64);              // allocated by RecastSet like TabId
pub struct RecastGroup {
    id: GroupId,
    name: String,                         // ≤ 40 chars, like TITLE_MAX_CHARS
    mode: GroupMode,
    members: Vec<GroupMember>,            // ordered
    shared_cookies: bool,                 // default true (spec §6)
}
pub struct GroupMember {
    tab: TabId,
    captures: Vec<CaptureDef>,            // read from this member's response
    use_cookie_jar: bool,                 // per-member opt-out, default true
}
pub struct CaptureDef { name: String, via: CaptureViaDef, source: CaptureSource }
pub enum CaptureViaDef { Regex(String), Json(String), Header(String) }
pub enum GroupMode { OneRequest, SequenceOneConn, SequenceSeparateConns, AtOnce }
```

Decisions:

- **An item is a `RecastTab`, referenced by `TabId`.** The group holds no request bytes. The tab stays the only source of truth, so editing a member is editing its tab. After the later bench merge an item is still a tab underneath, so the reference does not change.
- **An item is in at most one group.** This keeps the bench a tree (a heading with members under it) and makes the chip unambiguous. To use a request in two flows, duplicate the item (`tab_duplicate`). Adding an item that is already in a group moves it, after a confirm.
- **Groups live in `RecastSet`** next to `tabs` (`recast/set.rs`), so the set stays the one serialisable UI-owned model (`RecastSet::apply` pattern unchanged).
- **Closing a tab removes it from its group.** `tab_reopen` does not put it back (reason: the group may have changed since). A group that loses its last member is deleted.
- **Names:** `Group 1`, `Group 2`… by default, renamed in the dialog. Names need not be unique. Identity is the `GroupId`.
- **Captures belong to the member that produces them.** A member reads a captured value by writing `{{name}}` in its request bytes. That is the "workhorse" mechanism (F2). Structured `Rewrite`s are not offered in Q3, because `rewrite.point` only resolves header values today (`step.rs:255`) and a half-working field would mislead. They come with F3 point resolution.
- **Captured values are runtime only.** Each group cast starts with empty `Vars` (`Vars::for_target`, `send/vars.rs:30`).

## 3. The four modes

| Brief wording | `GroupMode` | Engine | Notes |
|---|---|---|---|
| `one request` | `OneRequest` | `SendPlan::single()` over the **current member only** | spec §8 "single cast (current tab only)". `[ Cast group ]` acts like `[ Cast ]` and says so (11.3) |
| `sequence, one connection` | `SequenceOneConn` | `SendPlan::sequence_shared()` | one keep-alive connection; a stale connection is reopened once (`exchange_shared`, `send/engine.rs:405`) |
| `sequence, separate connections` | `SequenceSeparateConns` | `SendPlan::sequence_multi()` | a fresh connection per member |
| `at once, single packet` | `AtOnce` | `SendPlan::parallel(n, Sync::SinglePacket)` over **N distinct requests** | needs an engine change (section 5) |

The default mode for a new group is `sequence, one connection`. Reason: it is the mode the brief's mocks and acceptance 6 use.

## 4. From group to steps

`RecastEngine::send_group(set, group)` does this on the UI thread, in order. It returns at once and the plan runs on tokio:

1. Every member's tab exists, has a target and a non-empty request, and is not sending. Otherwise nothing is sent and the error names the member (`/login has no target`).
2. Snapshot each member's shown request (the same snapshot `begin_send` takes for a single cast, `recast/tab.rs`), then `prepare_request` (`recast/engine.rs:548`: protocol preference). The opt-in `Content-Length` fix moves to **after** rendering (step 4). Reason: `{{csrf}}` changes the body length.
3. Build `Step::template(request)` with the member's `Capture`s (`regex::bytes` compiled with a size limit, `required = true` always, see 7) and `use_cookie_jar = group.shared_cookies && member.use_cookie_jar`.
4. Run `SendEngine::execute` with these engine changes (section 5): a per-step target, a per-step timeout, a post-render `Content-Length` fix, and a progress callback.
5. Map each `StepRun` back to its member's `TabId` by index, and emit one `RecastEvent` per member as it finishes.

Variables: `Vars::interpolate` replaces only names it knows and leaves the rest (`vars.rs` test `interpolates_known_leaves_unknown`). It always knows `target.*`, though, so a member whose bytes contain a literal `{{target.host}}` changes in a group cast and would not in a single cast. The editor highlights a `{{name}}` that names a group capture or `target.*` when the tab is a group member, so this is visible before casting.

## 5. Engine changes (hexe-core `send`)

All four are additive. Scanner checks keep today's behaviour because every new field defaults to it.

| Change | Why | Shape |
|---|---|---|
| Per-step target | members may hit different origins (login host, API host); `execute` takes one target (`engine.rs:206`) | `Step::target: Option<Target>`, `None` = the plan's target. `SequenceOneConn` and `AtOnce` **refuse** mixed targets (`SendError::Mode("one connection needs one target")`); the chip says so. Reason: silently reconnecting would break the "one connection" claim |
| Race over distinct requests | `run_race` primes N copies of one request (`race.rs:33`); a group race fires N different members | `run_race(client, target, requests: &[HttpMessage], sync, ..)`; `check_step_count` (`engine.rs:242`) allows N ≥ 1 steps for `ParallelSinglePacket` when `parallel == steps.len()`; the old "N copies" stays as `parallel > 1` with one step |
| Per-step timeout and the length fix | timeouts are per tab (`TabOptions::timeout`, `tab.rs:83`); `SendParams` is per plan | `Step::timeout: Option<Duration>`, `Step::fix_content_length: bool` applied after `render` (`engine.rs:376`) |
| Progress | `execute` returns only at the end; a member's attempt should show when it lands | `execute_observed(.., on_run: &mut (dyn FnMut(&StepRun) + Send))`; `execute` calls it with a no-op |

Under `AtOnce` captures cannot flow (everything leaves together). The engine already renders each step against empty `Vars`. The UI must flag a `{{capture}}` in a race member as "not available at once" and refuse the cast.

**Fix round (QA-1920, 2026-11-19).** The note was silent on two points; the stricter reading was chosen:

- **No cookie jar at once.** Under `AtOnce` no member uses the jar (`use_cookie_jar` is forced off for every step): no member's `Set-Cookie` reaches another member of the same cast, and the cast does not start from an earlier cast's jar either (every cast starts with an empty jar in any mode, like `Vars`). A raced request carries exactly the cookies written in its bytes. The dialog says `(no cookie jar at once)` beside the item's cookie switch.
- **A cast reads the request as written.** Step 2's "shown request" is, on an attempt a group cast rendered, that attempt's **template** (`HistoryItem::template`: the bytes before `{{name}}` values, the jar and the length fix), never its rendered bytes (`RecastTab::cast_template`). Otherwise a second cast re-sent the first cast's captured value as if typed, so the `at once` refusal never fired and a sequence kept an old token. The refusal itself is one shared check, `recast::capture_problem` (a member may read only what an earlier member of a sequence captures; nothing at once or under `one request`), used by `send_group`, the chip and the dialog (on its working copy, so the `✗` shows as soon as Mode is cycled there).

## 6. Recording attempts and history rows

- **Each member records its own attempt.** The member's tab gets a `HistoryItem` through the existing `RecastEvent::Completed`/`Failed` path and `RecastSet::apply` (`set.rs:232`), so the attempts strip works unchanged. New variants `RecastEvent::GroupStarted { group, cast }` and `GroupEnded { group, cast, sent, of }` frame it.
- **History rows** stay `ToolSource::Recast`, one per hop, written through the existing `record`/`record_failure` (`recast/engine.rs:475`, `:500`). They gain:

| Column | Value | Reason |
|---|---|---|
| `session_id` | `recast-group:<cast uuid>`, one per group cast, shared by all members | F1 defines it as "cookie-jar/flow", which is exactly this; `HistoryQuery::session_id` is indexed (`history/query.rs:268`) |
| `origin_ref` | `recast/group:<gid>/cast:<n>/member:<tab id>` | names the producer, like the scanner's `scan:<id>/check:<id>/step:<id>` (`scanner/runner.rs:497`) |
| `parent_id` | `None` | F1 defines it as resend/mutation lineage; the next member is not a mutation of the previous one |

  A single cast keeps `origin_ref = None`. Adding `recast/tab:<id>` there is a separate small change (11.6).
- **Not sent is recorded as not sent.** A member after a failure gets no history row and no attempt. Its tab shows a muted line `not sent · /login failed` in the response pane, not an attempt.

## 7. Scope, confirm, cancel and failure

- **Scope is checked for every member before anything is sent (all or nothing).** `Scope::url_status` on each member's target and path, against the project `SharedScope` (`EngineHandle::scope`, `engine/mod.rs:567`). If every member is in scope, the cast goes ahead. If any member is out of scope, a confirm lists them (`2 of 3 members are out of scope · /login, /account`) with `[ Cancel ]` as the default and `[ Cast anyway ]`. Nothing is sent per member. Reason: half a login flow leaves server state the user did not intend.
- `send_group` re-checks with the scope as it is at send time. If a member became out of scope after the confirm, the cast is refused rather than re-asked. Reason: same rule as the Apprentice cage re-check after a confirm.
- **`AtOnce` gets no extra confirm**, because the cast is already explicit. The button reads `Cast group · at once · 3`, so the count is visible before the press.
- **Cancel** (`recast.cancel`, Esc, the `↻`) cancels one `CancellationToken` shared by the whole cast. Members already finished keep their attempts. The member in flight ends as `Cancelled` (no attempt, as for a single cast, `RecastEvent::Cancelled`). Later members show `not sent · cancelled`.
- **A member fails** (connect, TLS, timeout): `run_sequence` stops there (`engine.rs:317`). The failed member records a failed attempt. Later members show `not sent · <member> failed`. A toast goes out only when the group is not on screen.
- **A required capture is missing**: the engine records the member's exchange and then stops with `StepError::MissingCapture` (`engine.rs:298`). The producing member keeps its attempt and response. The next member shows `not sent · {{csrf}} not found in /login's response`. All Recast captures are `required`. Reason: an optional miss would send `{{csrf}}` literally to the target.
- **Redirects are not followed in a group cast.** Each member's `3xx` is its response and captures read it. The chip's menu shows `redirects not followed in a group` when a member's tab has `follow_redirects` on. Reason: `RecastEngine::run`'s hop loop (`recast/engine.rs:382`) is outside the send plan, and a redirect inside `sequence, one connection` would change the connection.
- **Timeouts** apply per member from its `TabOptions::timeout`, through `Step::timeout`.

## 8. HTTP/2 and "single packet": what the UI must not claim

- Every group mode runs over **HTTP/1.1**. `client.connect(target, false)` is used by both `exchange_shared` and the race (`engine.rs:426`, `race.rs:50`). A member written as `HTTP/2` is sent downgraded, and its attempt carries `downgraded_h2` (`tab.rs:174`) as today.
- `at once, single packet` is **last-byte synchronisation over one HTTP/1.1 connection per member**: everything is written except one byte, and a barrier releases the last bytes together (`race.rs`, `plan.rs:28` `Sync`). It is not HTTP/2 single-packet coalescing, which is deferred (F2). Help, the chip menu and `docs/ux/recast.md` say `last-byte sync · one connection each · HTTP/1.1`. Nothing may say "one TCP packet" or "HTTP/2".

## 9. Persistence (`recast.json`)

- `SetRepr` gains `#[serde(default)] groups: Vec<GroupRepr>`, with `GroupRepr { id, name, mode, members: [{ tab, captures, use_cookie_jar }], shared_cookies }` and the mode in kebab-case (`sequence-one-connection`).
- **`VERSION` goes from 1 to 2.** Reason: `SetRepr` ignores unknown fields, so an older hexe would load a v2 file, drop `groups` and save. With v2 it refuses the file as `TooNew` (`recast_file.rs:151`) and saves nothing that session (the existing rule in `engine/recast_store.rs`). `FORMAT` stays `hexe.recast`. The legacy `hexe.repeater` tag is still read.
- A v1 file reads as v2 with no groups.
- Load repairs hand-edited data the way `From<SetRepr>` does for tabs (`set.rs:283`). It drops members whose tab does not exist, drops a second membership of a tab (the first group wins), drops empty groups, and renumbers duplicate or zero group ids. If a capture's regex does not compile, that capture is dropped with a warning toast and the group is kept.
- A bad file follows the existing rule: `recast.json.bad`, a toast, an empty set.
- Groups count toward `MAX_RECAST_FILE` (64 MiB) and toward the `MAX_ENTRIES` budget (`recast_file.rs:45`, `:49`); each member counts as one entry.
- **Not persisted:** captured values, in-flight state, the cast counter, the `not sent` lines.

## 10. Engine API, modules, bounds and tests

Modules: `hexe-core/src/recast/group.rs` (model, validation, serde), `recast/engine.rs` (`send_group`), `send/{step,engine,race}.rs` (section 5). In `hexe-tui`: `tools/recast/group.rs` (the dialog, the chip, the bench tree) and the Mark rows hook from Q1. Nothing new is added to `EngineHandle`: the Recast tool already calls `cx.engine().recast()` (`tools/recast.rs:531`), and events reach the UI as `EngineNotice::Recast` through `fanout::forward_recast` (`engine/mod.rs:1543`). Engine ⟂ TUI holds, because `RecastSet`, the groups and the engine are all core types.

Bounds (proposals): at most **16 members per group**, **64 groups per set**, **8 captures per member**, capture regex `size_limit` 64 KiB and capture name `[A-Za-z0-9_.-]{1,32}`, not `target.*`. Under `AtOnce` the members count is the race width (≤ 16, far under `MAX_PARALLEL`).

Tests:

- Unit (core): add, move, remove, reorder and rename; the one-group rule; close-tab removal; the serde round trip; v1 read; repairs on load; `TooNew` on a v2 file as seen by a v1 reader (fixture); bounds.
- Engine: per-step target refused under `SequenceOneConn`; post-render `Content-Length`; a race over distinct requests releases the barrier once; an unresolved capture never goes on the wire.
- **Acceptance 6 (integration, `crates/hexe-core/tests/recast_group.rs`):** a local loopback server serves `/login` → body `csrf=abc123`, `/account` expects `X-Csrf: abc123`, `/search`, and counts accepted connections. Three members cast as `sequence, one connection`. Assert three attempts in member order, the second request carries `abc123`, the server counts one connection, and three history rows share one `session_id`.
- Scope: an out-of-scope member means the server accepts zero connections until the confirm says yes.
- TUI: snapshots of the chip, the dialog and the bench tree (80×24, 160×45); mouse on the chip and buttons.

## 11. Open questions for the user

1. **A single cast has no scope check today** (`tools/recast.rs:536`). The brief says a group cast passes "the usual scope check" and confirms "where a single cast would", but a single cast never checks scope. *Recommendation:* the group cast checks every member (section 7), and the single cast gets the same confirm for an out-of-scope target in a separate small item, so the two agree.
2. **`at once, single packet` overclaims.** What is built is HTTP/1.1 last-byte sync. *Recommendation:* keep the brief's words on the chip and say `last-byte sync · HTTP/1.1` in help and the menu row (section 8), or rename the row to `at once, last byte`.
3. **What `one request` means for a group.** *Recommendation:* the current member only (spec §8), so `[ Cast group ]` is the same as `[ Cast ]` in that mode and says so in its hover. The alternative, every member once with no jar or captures, is closer to `separate connections`.
4. **Mixed targets.** *Recommendation:* allowed in `separate connections` only. `one connection` and `at once` refuse them with a reason.
5. **Redirects in a group.** *Recommendation:* not followed in Q3 (section 7).
6. **Origin of a single cast.** *Recommendation:* also tag single casts `origin_ref = recast/tab:<id>`, so "rows this tab produced" becomes a graph pivot. This is a one-line change but changes existing behaviour.

## 12. Build plan

1. Core model `recast/group.rs` plus `RecastSet` operations, serde, `VERSION = 2`, repairs, unit tests. No UI.
2. `send` changes (section 5) with their unit tests; scanner tests unchanged and green.
3. `RecastEngine::send_group`, group events, history columns, the acceptance-6 integration test, and the scope test.
4. TUI: the `[ Group… ]` dialog, the bench tree, Mark rows → group (Q1's mode), the chip and its mode menu, `[ Cast group ]`, the scope confirm, `not sent` lines; snapshots.
5. Docs: `docs/ux/recast.md` groups section, the `CLAUDE.md` decision line, and help text for the modes.

## Decided by the user (2026-11-18)

Approved with these answers; they override any recommendation above that differs.

- **A group may mix targets.** The send engine therefore needs a target per step (engine change, as the note warns).
- **An item belongs to at most one group.** An item with no group is a regular Recast item.
- **Redirects are not followed automatically by default.** The response offers a **`follow redirect`** control the operator clicks; whether redirects are followed directly is a per-request setting (below).
- **Per-request settings panel.** The side pane gets a small options panel for the current request: at least **HTTP version (HTTP/1.1 or HTTP/2)** and **follow redirects directly (on/off)**. Group members carry their own settings.
- **The pane is called "Cast Settings", not "Inspector"** (UI text, action titles, spec). It still holds the selection/decode views specified for the Inspector; action ids and code names follow the new name where they are not yet built.
- Not answered, so the note's recommendation stands: the meaning of `one request` for a group; `at once, single packet` must not claim more than last-byte sync over HTTP/1.1.
