# Apprentice Tier 3 — autonomous goal-driven exploration (roadmap)

*As of 2026-11-21. Status: **proposal / roadmap only** — no Tier-3 code written.
Builds on the Apprentice milestones M10 (Tier 1), M11 (Tier 2) and **Phase AP —
the built-in driver** (AP0–AP6).*

> Status legend: **[built]** already exists and is reused · **[decide]** a
> load-bearing decision the operator must make · **[verbatim]** text copied
> exactly from the source design, never paraphrased · **[v2]** deferred past the
> first Tier 3.

This roadmap lands the *"autonomous goal-driven exploration harness"* design as
**Tier 3 of the Apprentice**. The important correction over the first draft of
this file: HEXE is **already the driver** — the hard part (HEXE calling a local
model in a loop over the tool facade) is built and approved. Tier 3 is a
**planner→worker autonomy layer on top of the existing driver**, not a new engine.

---

## 0. The foundation already exists — read it first

**HEXE is not "only the MCP server" anymore.** Phase AP replaced the right-hand
drawer with a window + lens and built a **built-in driver** that talks to a local
model. This is live on `feat/lens-shell` / `feat/selection-actions` (tip
`7c445789`) and **not yet on `main`** — so Tier 3's first hard prerequisite is
AP6 landing on main.

What is **[built]** and directly reusable (do not rebuild):

- **The driver loop** — `hexe_core::apprentice::driver` (`run.rs`, `sse.rs`,
  `wire.rs`, `convo.rs`, `prompt.rs`, `endpoint.rs`, `http.rs`, `thread.rs`).
  `driver::run` is generic over `T: ApprenticeTools` + a `ModelTransport` trait,
  streams an OpenAI-compatible `POST …/chat/completions`, assembles tool calls,
  dispatches each through `tools::call_tool`, and emits `DriverEvent`s. **No new
  crate** — hand-rolled SSE over `net::Client`, `serde_json`, `rustix`.
- **The second-client architecture** — the driver is a second client of the
  **same `ApprenticeTools` facade** the MCP server uses (`tools::call_tool(&facade,
  tier, role, name, args)`), so it inherits the tier gate, the `ScopeCage`, the
  fail-closed `ConfirmQueue`, `ToolSource::Apprentice` + `listener_port = 8081`
  attribution, and every handoff type for free. (Design note
  `docs/design/apprentice-driver.md` §4.)
- **A `Role` enum already exists** — `Role { Main, Task, Observer, Namer, Mcp }`
  (`apprentice/role.rs`); `list_tools(tier, role)` and `call_tool` already gate
  tools by role as well as tier. **Tier 3 adds roles here, it does not invent the
  mechanism.**
- **Context policy is already owned, not inherited** — `driver::convo` builds a
  bounded context (system prompt + memory block + capped earlier exchanges); the
  caps table (`apprentice-driver.md` §4.4) is explicit and configurable. This is
  exactly the thing the source design §7 warns is the #1 silent-divergence risk,
  and HEXE already owns it.
- **Durable conversational state** — project memory (`apprentice/memory.rs`,
  `MEMORY.md` + topic files), threads (`driver/thread.rs`, `apprentice/threads/*.jsonl`),
  an **observer** that digests new in-scope traffic into memory on an interval
  (`apprentice/observer.rs`), and a **namer** (`apprentice/namer.rs`). Engine glue:
  `engine/apprentice_driver.rs`, `apprentice_background.rs`, `apprentice_threads.rs`,
  `apprentice_memory.rs`.
- **Endpoint safety** — loopback-by-literal-and-socket, `allow_remote` with a
  Settings guard + per-session consent + `warn` banner, keychain/env API key,
  no redirects, own client, never HEXE's own ports. Egress is proven in
  `tests/apprentice_driver_egress.rs`.
- **The trust posture** — model output is untrusted like traffic; HEXE builds
  typed handoff cards from tool results, **never** renders model prose as an
  action; nothing imports/applies/sends without the operator's key.

So Tier 3 does **not** need: a model client, an SSE parser, a chat loop, a
context policy, threads, memory, endpoint safety, or the cage. All present.

---

## 1. What Tier 3 adds (the gap)

The AP6 driver is a **conversational, operator-in-the-loop analyst**: one prompt →
one answer per thread, with cards, memory, a couple of agent-started *task*
threads (Tier 2, in-scope) and a background observer. It is *not* an autonomous
goal-driven exploration pipeline. Tier 3 is exactly that pipeline, expressed as
**two new confined driver roles + an orchestrator + an exploration store + the
evidence/quality gates**:

1. **A planner stage** (sole authority): on each debounced change, re-reads a
   pre-fetched *situation* digest and emits 0..N *intents* or `prove_goal`
   judgments. New `Role::Planner`.
2. **A worker stage** (one-shot, confined): executes exactly one intent, writes
   *observed* results back, stops. New `Role::Worker` with a **confined toolset**
   — crucially *not* the Main/Task role's memory, planning, or multi-thread tools.
3. **An exploration store**: goals, intents, facts, coverage + an activity log —
   new durable planning memory, distinct from the AP6 conversational memory.
4. **Goal decomposition + seeding**: free-text goal → operation constraints +
   verifiable goals + minimal test scope, before anything runs.
5. **Provenance / evidence / `prove_goal` gates** and the **five-axis adversarial
   gate + finding quality bar** — model-free, fully unit-testable.
6. **The untrusted-data envelope**: nonce-framed `[[DATA … ]]`/`[[END_DATA …]]`
   wrapping + a marker neutraliser + code-owned prompt tails. (AP6 treats tool
   output as data in prose; the nonce envelope + neutraliser are new and belong
   here if runs are ever to be compared byte-for-byte.)
7. **An orchestrator**: event loop, debounced planner wake, worker pool, claim
   sweep (heartbeat + TTL), budgets, deadline, model-error retry.
8. **An autonomy/approval policy** above the existing per-send `ConfirmQueue`, so
   an autonomous loop doesn't drown the operator in per-mutation prompts.

---

## 2. The non-negotiables Tier 3 inherits (already true in code; don't regress)

1. **Caged by code, not prompt.** Every worker send still goes through
   `apprentice::cage::ScopeCage` + the dial-time re-check in the facade.
   Out-of-scope is dropped before it leaves the box. Autonomy adds no send path
   that skips the facade.
2. **Local-LLM-first, cloud opt-in and loud.** Reuses the AP6 endpoint rules and
   banners verbatim. Note the source design's §9 caveat already lives here: an
   autonomous loop + remote endpoint uploads far more than a single prompt, so
   **Tier 3 at a remote endpoint needs its own explicit, loud opt-in** (D-T3.4).
3. **Quarantine / attribution.** Findings and facts the worker writes are
   provisional and Apprentice-attributed; agent traffic stays tagged and unmixed.
4. **Retrieval, not ingestion.** Planner gets a bounded situation; worker gets one
   intent + bounded anchor data. The 50-row / 40-graph-row / 200-point retrieval
   bounds are **not** context-budget knobs — they are the rule in code (reused).
5. **Engine ⟂ TUI.** All Tier-3 logic in `hexe-core`; the TUI sends commands via
   `EngineHandle::apprentice()` and renders a snapshot on the coalescing
   `EngineNotice::Apprentice(Changed)`. The TUI never awaits the driver.
6. **Never panic on untrusted input.** Model output *and* tool/target output are
   untrusted; the AP6 parser already refuses to panic (proptested) — Tier 3's new
   gate/store parsers hold the same bar.

---

## 3. Load-bearing decisions the operator must make  **[decide]**

The model-driver decision is **gone** — it's built. What remains:

### D-T3.1 — How Tier 3 relates to the AP6 prompt line

Is autonomous exploration a **new run mode** started from the Apprentice (a
`StartRun` beside the prompt line), running planner/worker driver loops in the
background, with the existing window/lens showing its activity, findings and
approvals? Or a third *tier* the whole Apprentice runs at?

- **Recommendation:** a **new run mode on the existing tier ladder**, started by a
  deliberate `apprentice.start_tier3` / `StartRun`, reusing the Tier-2 cage and
  confirm substrate. Keep the conversational prompt line working beside it. Model
  it as `Role::Planner` + `Role::Worker` driver runs managed by an orchestrator,
  exactly as the existing Main/Task/Observer roles are managed by
  `apprentice_background.rs`.

### D-T3.2 — The worker's toolset confinement (vs. the Main/Task role)

Source §3.2/§7.8: the executor must *not* get plan-reading, bulk, or the memory
tools, or it re-plans. The AP6 Main/Task roles *do* have memory + tasks. So the
`Role::Worker` tool set must be a **new, strictly smaller** set: the read tools
(`query_history`, `get_entity`, `list_insertion_points`), the caged send tools
(`send_request`, `run_check` at Tier 2), and the write-back tools (`write_fact`,
`report_finding`, new-asset) — and **nothing else**. No memory, no `prove_goal`,
no intent-creation, no thread tools.

- **[decide]** does the worker get a confined **shell** for external tools (nmap /
  ffuf / nxc via the S3/S4 job runner + L5 edit denylist + M9c orchestration), or
  is Tier-3 v1 **HTTP-only**? Source §3.2 names shell in the worker toolset; this
  is a real scope/safety call. **Recommend HTTP-only first**, shell as a later item.

### D-T3.3 — Autonomy / approval policy (what keeps Tier 3 safe to run unattended)

The Tier-2 `ConfirmQueue` confirms *every* mutation one at a time — unusable for an
autonomous loop. Tier 3 needs a policy layer above it (source §4.1
`Approve`/`Deny`/`ApprovalBatch`/`AllowAlways`, `approval_request` events).

- **Recommendation:** cage stays unconditional (out-of-scope never prompts, always
  drops); add an autonomy policy for *in-scope* sends with `AllowAlways` rules and
  a per-run posture. Default: **free safe-method sends, confirm mutations** (mirrors
  Tier 2 and the source "testing bounds" — state-change is in bounds *as the
  finding's mechanism*, still gated). Alternatives: confirm-all, or a per-run
  budget of unattended mutations.
- **As built (AT7, corrected by the AT9 second fix round, 2026-11-27):** the
  policy facade runs a **scope pre-flight** before it decides
  (`ApprenticeTools::preflight`, answered by the engine facade's own
  `ScopeCage`, never a second scope reader): a send, check or tool run the
  cage drops returns as a drop with no approval request, so *out-of-scope
  never prompts* holds for mutations too (it used to hold for safe sends
  only, because the posture decided first). The cage inside the inner facade
  is unchanged and still gates everything the policy lets through, including
  after an approval. The pre-flight also returns what the operator reads
  before approving (the request as built, a tool run's argv), bounded. An
  `AllowAlways` rule covers new requests only (it never releases what already
  waits) and can be cleared; a parked send is withdrawn when the work item it
  belongs to is cancelled. Coverage and the activity log are written by the
  worker's stage facade around the send it actually made.

### D-T3.4 — Remote-endpoint posture for an autonomous run

A conversational prompt uploads one prompt + memory; an autonomous run uploads
continuously for hours. Source §9 already made the observer/namer refuse to run
remote. Tier 3's planner/worker loops are the same risk, larger.

- **Recommendation:** **Tier-3 autonomous runs refuse a remote endpoint by
  default**, behind a *separate* explicit key even when `allow_remote` is set,
  with the loud banner naming what is uploaded. (Operator's call.)

### D-T3.5 — Where exploration state lives & whether a run resumes

The exploration store (goals/intents/facts/coverage) is genuinely new durable
planning memory — not derivable from traffic, so it does **not** violate "the
graph is a view" (D0.2). Findings keep their identity in `hxfi`; an exploration
finding-node references the finding id (the source's "two identities").

- **Recommendation:** new tables **in the one engagement DB** (F5 pattern, own
  connection, `subsystem_schema` version), so a run archives/absorbs with the
  engagement. Assets reuse `hxas`. **[decide]** resumable-after-restart
  (recommended) vs. in-memory-first; and whether exploration state is a *per-run*
  layer beside the AP6 *per-project* memory (it should be).

### D-T3.6 — Intrusive checks under autonomy

Tier 2 already hard-refuses intrusive checks to the agent. Keep that for the Tier-3
worker, or gate behind a per-run operator opt-in + the §2.4 testing-bounds
discipline? **Recommend keep the hard refusal for v1.**

### D-T3.7 — Default keychords

Per the standing decision (*keymap defaults are the operator's call*), every new
chord stays a **placeholder** here — not settled, not asked. New actions/contexts
(run control, approvals, runs view) are named; bindings TBD in a later pass.

---

## 4. Mechanism → HEXE seam (reuse vs new)

| Source-design mechanism | HEXE realisation | Status |
|---|---|---|
| HEXE drives the model (loop, SSE, transport, caps, cancellation) | `apprentice::driver` (`run`/`sse`/`wire`/`convo`) | **[built]** reuse |
| Tool dispatch = "just another operator" | `tools::call_tool(&facade, tier, role, …)` | **[built]** reuse |
| Scope enforced at request layer + dial-time re-check | `apprentice::cage::ScopeCage` in the facade | **[built]** reuse |
| Confined worker send / run_check | Tier-2 `send_request` / `run_check` facade paths | **[built]** reuse |
| Context policy owned & instrumented (§7 #1 risk) | `driver::convo` + caps table | **[built]** reuse/extend |
| Command/event contract (§4) | `EngineHandle::apprentice()` methods + `EngineNotice::Apprentice(Changed)` + `ApprenticeSnapshot` | **[built]** extend |
| Asset store (§2.0) | F5 assets tables (`hxas`), append-merge | **[built]** reuse |
| Finding = two identities (§2.0) | `hxfi` finding + exploration finding-node ref | **[built]** reuse + new ref |
| Durable project memory / observer (precursor to coverage) | `apprentice::memory` + `observer` | **[built]** reuse |
| Role-gated toolsets | `apprentice::role::Role` + `list_tools(tier, role)` | **[built]** extend: add Planner/Worker |
| **Planner (sole authority) / worker (one-shot)** | **new** `Role::Planner` + `Role::Worker` driver runs + an orchestrator | new |
| **Exploration store: goals/intents/facts/coverage** | **new** tables in the engagement DB | new |
| **Goal decomposition + seeding** | **new** `set_goals`/`set_constraints`/`add_test_scope` facade tools + stage | new |
| **Provenance/evidence/`prove_goal` gates** | **new** `tier3::gates` (model-free, unit-tested) | new |
| **Five-axis adversarial gate + quality bar** | **new**, verbatim in the worker system-prompt tail | new, [verbatim] |
| **Untrusted-data nonce envelope + neutraliser** | **new** `tier3::envelope` (code-owned tails) | new, [verbatim] markers |
| **Orchestrator: event loop, debounce, claim sweep, budgets** | **new** `tier3::orchestrator` (tokio, off UI thread) | new |
| **Autonomy/approval policy** above the confirm queue | **new** policy layer; `Approve`/`Deny`/`AllowAlways`/`approval_request` | new |
| Runs/plan/activity/findings/approval views | extend the Apprentice window + lens | extend |

---

## 5. Where the new code lives (extends the existing driver tree)

- **`hexe-core/src/apprentice/tier3/`** (new, feature-gated with the driver):
  - `prompts.rs` / `prompts/*.toml` — **all planner/worker/decompose/gate text,
    verbatim** (source §2.3/§2.4/§2.5/§3.5) + the code-owned untrusted-content
    tails, with a byte-match test. *This is the product.*
  - `envelope.rs` — nonce data envelope + marker neutraliser + tail assembly.
  - `store.rs` — the exploration store (goals/intents/facts/coverage/activity) in
    the engagement DB.
  - `gates.rs` — provenance/evidence/`prove_goal` refusals + fact `source` and
    `confidence` enums; **no model**, fully unit-tested.
  - `planner.rs` / `worker.rs` — the two stages as driver runs under the new roles
    (situation in the *user* message for the planner; intent in the *system*
    message for the worker — the §7.1 asymmetry).
  - `orchestrator.rs` — event loop, debounce, worker pool, claim sweep, budgets.
- **`apprentice/role.rs`** — add `Role::Planner`, `Role::Worker`; extend
  `list_tools(tier, role)` / `call_tool` with their confined sets.
- **`apprentice/tools.rs`** + facade (`engine/apprentice*.rs`) — new facade tools:
  `set_goals`, `set_constraints`, `add_test_scope`, record-intent, `write_fact`,
  `report_finding` (named exactly so — §7.4), `prove_goal`, `operator_request`.
  `exposes_no_target_tool()` must still hold for the read roles.
- **`engine/apprentice_tier3.rs`** (new) — the orchestrator's engine glue
  (run slot, worker pool, budgets, the §4 command surface) beside the existing
  `apprentice_driver.rs` / `apprentice_background.rs`.
- **`hexe-tui/src/apprentice/`** + `tools/apprentice/` — new run/plan/findings/
  approval views in the window + lens; new `ApprenticeCmd` variants. Pure render +
  hit-test over the snapshot.

`hexe-core` stays free of ratatui/crossterm. The TUI never awaits the orchestrator.

---

## 6. The prompts and gates are the product  **[verbatim]**

Source §5 ranks prompt wording and the evidence/quality gates as the two things
that must be carried over exactly. In HEXE:

- The planner decision-flow prompt (§2.3), the worker write-back + five-axis
  adversarial gate + quality-bar prompt (§2.4), the `prove_goal` refusals (§2.5),
  and the two code-owned untrusted-content tails (§3.5) are **verbatim** static
  data in `tier3/prompts`, pinned by a byte-match test against the recorded source.
- Tool **names** are fixed by the source (`report_finding` not `add_finding`;
  `set_goals`, `set_constraints`, `add_test_scope`, `prove_goal`): renaming
  changes model behaviour (§7.4). Tier 3 keeps these exact names even though they
  differ in style from the T1/T2 tool names.
- Envelope markers, the neutraliser keyword rewrite, and the caps/budget numbers
  (§7.3/§7.5) are copied exactly and pinned by tests — not "close enough". Note the
  AP6 caps table is its own set; Tier 3's planner/worker caps are the source's and
  must not be silently merged with AP6's conversational caps.

This roadmap does not re-paste that text; the implementation reads it verbatim
from the Tier-3 design spec in the project record.

---

## 7. The roadmap — milestones in build order

Proposed Phase **AT — Apprentice Tier 3**, IDs `AT1…AT11`, under the lean DoD
(impl → one parallel review pass → one fix round → qa-tester → fmt/clippy/test
green → tick). Feature-gated with the driver so the default build is unaffected.

> **Hard prereq:** AP6 (the driver) lands on `main` first. Until then Tier 3
> develops on a branch off `feat/lens-shell`.
>
> AT1–AT4 need **no model** and are fully testable offline — build them first.

- **AT1 — Prompts & gate text as static data.** `tier3/prompts` holding the
  §2.3/§2.4/§2.5/§3.5 text verbatim + the byte-match test. *Prereq:* AP6.
- **AT2 — Exploration store + write-back tools + `prove_goal` refusals.**
  New tables in the engagement DB (F5 pattern); the fact `source`/`confidence`
  enums and server-attached `provenance` (unverified when evidence matches no
  recorded activity); the asset write-back (`hxas`) and finding write-back
  (`hxfi` + the two-identity link); every `prove_goal` refusal path (`target_response`
  / `unverified` / `false_positive`·`duplicate`·`ignored` / unbound-finding /
  unmet-quantitative). **No model.** *Prereq:* AT1.
- **AT3 — The two confined roles + one planner round + one worker run.** Add
  `Role::Planner`/`Role::Worker` and their tool sets to `role.rs`/`list_tools`/
  `call_tool`; wire the planner (situation in the user message, planning tools
  only) and the worker (one intent in the system message, confined toolset) as
  driver runs. Drive with the existing `testkit::driver` scripted transport first,
  then a real model. *Prereq:* AT2, AP6 driver.
- **AT4 — Goal decomposition + task seeding.** The setup/decompose stages
  (§2.1/§2.2): goal in the user message, conservative constraint/scope extraction,
  only `set_goals`/`set_constraints`/`add_test_scope` exposed, ~8-turn bound.
  *Prereq:* AT2.
- **AT5 — The orchestrator.** Event loop, debounced planner wake, worker pool,
  claim sweep (heartbeat + TTL), quiet mode, step/wall-clock budgets, deadline,
  model-error retry — all tokio tasks managed like `apprentice_background.rs`,
  never on the UI thread. Terminal state on all-goals-met / budget / timeout /
  exhaustion. *Prereq:* AT3, AT4.
- **AT6 — The untrusted-data envelope.** Nonce-framed envelope + marker
  neutraliser + tool-output boundary on by default + code-owned prompt tails
  rendered after any editable body (§3.5/§7.3). Applied to the Tier-3 roles'
  messages. *Prereq:* AT3.
- **AT7 — Autonomy / approval policy.** The `approval_request` side-channel,
  `Approve`/`Deny`/`ApprovalBatch`/`AllowAlways` commands, and the per-run autonomy
  posture (D-T3.3) above the fail-closed `ConfirmQueue`. *Prereq:* AT5.
- **AT8 — The §4 command/event surface.** `StartRun`/`PauseRun`/`ResumeRun`/
  `ControlWorkItem`/`InterruptAndMessage`/`InjectGoal`/… as typed
  `EngineHandle::apprentice()` methods; run-state / finding-status / approvals
  signals on the coalescing notice. *Prereq:* AT5 (lands with AT9).
- **AT9 — The Tier-3 window/lens views.** Runs list + state, plan/intents list,
  live activity feed (reusing the ring + coalescing-notice pattern), findings +
  evidence/traffic view, coverage summary, approval prompts, mid-run message.
  Pure render + hit-test; every control an `Action`. *Prereq:* AT7, AT8. **UX
  sign-off required.**
- **AT10 — Remote-endpoint posture for autonomous runs** (D-T3.4): the separate
  explicit opt-in + the loud banner naming what a long run uploads; default refuse.
  *Prereq:* AT5.
- **AT11 — Worker external-tool access** *([decide] D-T3.2; may be [v2])* —
  confined shell for nmap/ffuf/nxc via the S3/S4 job runner + L5 denylist + M9c
  orchestration, fed back into assets/findings (graph stays a view). *Prereq:* AT5.

**Explicitly deferred past the first Tier 3** (source §5 latitude): rich graph /
ASCII node-link rendering (a list is enough), third-party scan ingestion, reuse /
lesson extraction, multi-viewer / SSE replay (single operator, in-memory ring),
model profile-chain / rotation / failover (the AP6 driver is single-endpoint
today — a later item), and the separate human-chat + retest agent (§2.6 — the AP6
prompt line already covers conversational chat).

**Roadmap.md:** add a milestone stub **M12 — Apprentice Tier 3** pointing here,
prereqs F5, M10, M11, **AP6-on-main**.

---

## 8. Silent-divergence risks to guard (HEXE-specific, source §7)

1. **Context policy.** AP6 already owns it (`convo` + caps). Tier 3 must keep the
   planner/worker caps **separate** from the AP6 conversational caps, not merge
   them, and keep logging system vs history vs tool-output bytes per call.
2. **Situation placement asymmetry.** Planner situation → **user** message (static
   cacheable system prompt, compaction-tolerant); worker intent → **system**
   message (survives compaction). Pin with a test on the assembled messages.
3. **Verbatim prompts & tool names.** Byte-match test in AT1; `report_finding`
   (not `add_finding`), `set_goals`, etc. exact.
4. **Envelope byte-compat.** Markers, neutraliser, caps copied exactly, pinned.
5. **Caps & budgets are tuned behaviour.** Overview caps, fact caps, spill cap,
   decompose ~8-turn bound, duration clamp — copied and pinned; not reused from the
   AP6 table by accident.
6. **Single emit point.** Store persists and the live view projects from one path
   (the existing single-writer-then-coalescing-notice pattern), so record and view
   never diverge.
7. **Dial-time re-check.** Already how `ScopeCage::check_connect` / the proxy
   agent-cage path work; no Tier-3 send path may skip it.
8. **Worker toolset confinement.** The Main/Task roles have memory + tasks; the
   **new** `Role::Worker` must not — give it only read + caged-send + write-back,
   or it re-plans.

---

## 9. Open questions for the operator (answers change the build)

1. **D-T3.1:** Tier 3 as a new *run mode* on the tier ladder beside the AP6 prompt
   line (recommended), or a distinct whole-Apprentice tier?
2. **D-T3.2:** worker HTTP-only first (recommended) vs. a confined shell for
   external tools from the start?
3. **D-T3.3:** default autonomy — confirm-all-mutations vs. free-safe /
   confirm-mutations (recommended) vs. a per-run unattended-mutation budget?
4. **D-T3.4:** autonomous runs refuse a remote endpoint by default behind a
   separate key (recommended), or ride the existing `allow_remote`?
5. **D-T3.5:** exploration state persisted-and-resumable (recommended) vs.
   in-memory first; per-run beside the AP6 per-project memory (recommended)?
6. **D-T3.6:** keep the hard refusal of intrusive checks to the worker
   (recommended), or a per-run opt-in?
7. **Headless mode** (source §8): must a run keep going with the TUI unfocused, and
   how is the operator pulled back for an approval (a push ping, or park-and-wait)?

---

## 10. Honest caveat (carried from source §1)

These are **quality mechanisms, not a measured score.** This roadmap defines how
Tier 3 would *produce trustworthy output* and *how to measure it*; it does not
assert effectiveness. Single runs are noisy — any observed difference between two
builds or two models must be replicated across several runs before it is believed.
No performance claim is made or implied.

---

## See also

- **Foundation:** `docs/design/apprentice-rework.md` (Phase AP brief) ·
  `docs/design/apprentice-driver.md` (AP5/AP6 driver note, approved 2026-11-18) ·
  `docs/ux/apprentice.md` (window/lens UX) · `PROJECT_CHECKLIST.md` Phase AP.
- **Spec/wiki:** `docs/hexe-spec.md` §11, §3, §4 · `docs/roadmap.md` M10/M11 ·
  `docs/wiki/sub/apprentice.md`.
- **Code (built, reused):** `crates/hexe-core/src/apprentice/` (`driver/`, `cage`,
  `role`, `tier`, `tools`, `memory`, `observer`, `namer`, `handoff`) ·
  `crates/hexe-tui/src/engine/apprentice*.rs` · `crates/hexe-tui/src/apprentice/`
  and `tools/apprentice/`.
