# HEXE ⇄ HEXE-familiar — coordination

**Single source of truth for the cross-repo seam.** Owned by the coordinator session.
Update this doc whenever the contract, sequencing, or either side's status changes.

- **HEXE** (hub): `/home/user/HEXE` — terminal pentest TUI (Rust + ratatui). Owns scope,
  egress, the real tools, and the Familiar front-end tab.
- **HEXE-familiar** (runtime): `/home/user/HEXE-familiar` — autonomous agent on its own operator-run host,
  runtime (Rust). No UI, no network of its own. Reaches the world **only** through HEXE.
- **ARTEX** (design reference, read-only): `/home/user/ARTEX` — Go/Postgres/Next.js
  planner-worker engine the Familiar's design is modelled on. Design reused, not code.

Protocol spec: [`familiar-protocol.md`](familiar-protocol.md) (the rulebook both sides follow).

---

## Decisions locked

| Date | Decision | Consequence |
|---|---|---|
| 2026-11-29 | **Familiar ≠ Apprentice.** Two distinct subsystems. Apprentice = local, in-process LLM (loopback MCP). Familiar = autonomous runtime on its own operator-run host (separate repo). | No rename. Keep both names. The Tier-3 host boundary is *new*, not a reskin of Apprentice. |
| 2026-11-29 | **HEXE will build "Tier-3": full attack toolset exposed to the Familiar, autonomous.** | HEXE grows a byte-duplex transport, a Tier-3 MCP tool surface over it, a connector to the operator-run Familiar + token validation, egress tags, and a banish lifecycle. Large new HEXE feature. |
| 2026-11-29 | **HEXE CONNECTS IN to an operator-run Familiar executable that LISTENS on a port — HEXE does not provision or manage the host** (operator). Host setup/isolation is **operator config**; HEXE's GUI may optionally spawn a Docker container. Banish = graceful flush then HEXE disconnects (host lifecycle is the operator's); local store persists; I8 on-demand. | **Resolves T6; reshapes T3** (connector, not spawner). I1 = the operator's host isolation (see flag below). |
| 2026-11-30 | **Transport = stream-agnostic byte-duplex; NO qrexec / Qubes / dom0 / AppVM in the repos** (user verbatim: "DO NOT DO ANYTHING ON QREXEC OR SIMILAR … THE QUBES SETUP WILL BE COVERED BY ME … just the executable running on a host … open the necessary ports"). The **Familiar LISTENS** on an operator-opened port (`FAMILIAR_TRANSPORT=tcp` / `FAMILIAR_LISTEN=<host:port>`); **HEXE CONNECTS IN** with `host:port` + the long-lived pre-shared token; Familiar speaks `Hello` first (wire unchanged). HEXE's GUI may optionally spawn a Docker container. **Direction FINAL.** | Supersedes the earlier qrexec / per-host-kind wording (cfcf432f/0796c892, now stripped). No wire/bind/`wire-v1.hex` change, no `proto_version` bump. |
| 2026-11-30 | **Token = long-lived pre-shared** (operator; resolves T3 token lifecycle). Operator places one token at host provisioning (HEXE doesn't manage the host), `0600`, reused every connect, read each boot, presented in every `Hello`; **no unlink, not per-connection, no TTL; manual rotation.** HEXE validates + binds per bind. | **Accepted tradeoff:** a leaked token is replayable for the host's lifetime. Corrects the earlier "single-session" framing. No wire change. |
| 2026-11-29 | **Host kind + constraints (incl. network isolation) are operator settings in the HEXE GUI** (operator), not doc-fixed. HEXE states + verifies the I1 consequence per choice; I1 holds only for a fail-closed host. **FINAL: red-warning-only (tools not gated), no global lock → I1 is operator-waivable per host.** | New GUI work (connection settings panel + informational egress self-test + persistent red banner + typed per-session confirm), specced in `familiar-connection-gui.md`. Ready for ux + impl. |
| 2026-11-29 | **I6 preserved.** Autonomy does not mean unsupervised: destructive / out-of-pattern actions still gate to the operator (Familiar invariant I6). | The HITL gate stays. "Autonomous" = runs its own loop; still asks before dangerous mutations. |
| 2026-11-29 | **One protocol spec, HEXE-owned.** `docs/coordination/familiar-protocol.md` is the rulebook. `fake-hexe` must conform to it, not the reverse. | Stops the two repos drifting apart. |

---

## The seam — current reality vs. target

### What exists today (2026-11-29)

| Layer | HEXE side | Familiar side |
|---|---|---|
| Transport | Loopback TCP `127.0.0.1:8072`, same machine, in-process (Apprentice). | Bespoke binary-framed handshake + mux (`crates/bind`, `crates/transport`). `PROTO_VERSION = 1`. |
| Handshake | MCP `initialize` (JSON-RPC 2.0, proto `2025-06-18`). | `Hello{token}` → `BindContext{project, scope, egress, tools}`. **Not MCP.** |
| Tool surface | Tier-1 analysis (`query_history`, `get_entity`, `list_insertion_points`, `add_note`, `cook_recipe`) + Tier-2 (`send_request`, `run_check`). | Expects a **larger target-touching set**: `run_nmap`, `run_ffuf`, `run_nxc`, `scan`, `oast`, `traffic_search`, `graph_write`, `canary_*`. HEXE exposes **none**. |
| Executable spec | — | `crates/fake-hexe` (the *only* written contract today). |

**Gap:** the Familiar's P0–P5 are complete but validated **entirely against `fake-hexe`**, a
simulation of a HEXE boundary that **does not exist in HEXE yet.** No live drift yet — the
risk is that one side is "done" against a mock of the other.

### Target (what we're converging to)

HEXE adopts the Familiar's proposed transport + bind + MCP framing (it's a reasonable,
already-implemented proposal) as written in `familiar-protocol.md`, and grows the Tier-3
tool surface. Where HEXE needs to differ, it changes the spec first and the Familiar
conforms.

---

## Cross-repo tickets (from Familiar DESIGN.md §13)

Each needs a HEXE-side build **before** the Familiar can leave `fake-hexe`. Tag:
`[HEXE-build]` = new work in HEXE; `[contract]` = define in spec; `[familiar]` = familiar-side only.

| # | Tag | Item | Owner repo | Status | Blocks |
|---|---|---|---|---|---|
| T1 | HEXE-build + contract | byte-duplex transport + framing (one muxed connection) | HEXE | **FT1 BUILT + QA-APPROVED + MERGED** 2026-11-29 (`60aa177`; frame codec + mux + bind handshake; green; golden fixture; hostile-input verified). Real host connection (Familiar listen/accept + HEXE dial) deferred to T3. | Familiar P0 real integration |
| T2 | HEXE-build | Tier-3 MCP tool surface (full target-touching set) | HEXE | **Lanes A+B BUILT + QA-APPROVED 2026-11-30**, merging to main. **A** (`t2-lane-a-mcp-wire` @ `1b545ff9`) wires the Familiar MCP stream → dispatcher as a Worker (QA: all fail-closed/gating sound; fixed a parked-send-after-hangup bug). **B** (`qa-t2-lane-b` @ `390fc4e5`) adds `oast`/`canary`/`scan` (scope-caged; QA added an intrusive-check guard). `graph_write` already covered by existing promotion tools. | Familiar P2+ |
| T2-C | HEXE-build | Expose the new tools to the **Worker** role (the Familiar binds as Worker) — gives the in-qube Familiar `oast`/`canary`/`scan`. | HEXE | **BUILT + QA-APPROVED 2026-11-30** (`t2c-worker-expose` @ `c326534c`, built on Opus; `scan` cage-first + confirm-held + intrusive-refusal for the Worker, no bypass; all gating invariants hold). Merging to main → **completes T2.** | Familiar uses the new tools |
| T2-d | HEXE-build | Deferred (own lanes, non-blocking): finalize inert `record_asset`/`prove_goal` (needs a new `AssetStore` upsert — core change); surface agent `scan` probes as Scanner tasks in the task book (parity with `run_check`). | HEXE | **deferred** (ISSUES.md T2-B-1) | — |
| T3 | HEXE-build | **Connector:** HEXE dials the operator-run Familiar's `host:port` (the Familiar listens, `FAMILIAR_TRANSPORT=tcp`), validates the long-lived pre-shared token, binds to project. No host spawner (operator runs the host; HEXE's GUI may optionally spawn a Docker container). | HEXE | **unbuilt; design FINAL 2026-11-30** (direction = Familiar-listens/HEXE-connects-in; token pre-shared). | bind handshake, auth |
| T4 | contract | Control/read API envelope + resumable live stream (drives the Familiar tab) | HEXE | **spec drafted** | Familiar tab, HITL gates |
| T5 | HEXE-build | Egress tags (attack vs research), per-call or fixed-at-bind | HEXE | **undecided** — needs values | I5 segregation |
| T6 | HEXE-build | Banish signal (graceful flush vs. hard kill) | HEXE | **DECIDED 2026-11-29**: graceful `banish` on API stream → flush promotions (~5 s) → HEXE **disconnects** (does NOT halt the host; lifecycle external); store persists. | I8 promotion-on-shutdown |
| T7 | done | Autonomy stance (Q7) | — | **resolved 2026-11-29** (Tier-3 yes, I6 kept) | — |

---

## Sequencing — who is blocked on whom

```
HEXE T1 (byte-duplex transport) ─┬─> HEXE T3 (connector/token) ─> Familiar: real bind
                            └─> HEXE T2 (Tier-3 tools)   ─> Familiar P2+ (real attacks)
HEXE T4 (control API)        ─> HEXE Familiar tab        ─> HITL gates (I6) live
HEXE T5 (egress tags)        ─> Familiar I5 enforcement
```

**Rule:** no Familiar "real integration" work is greenlit until its HEXE-side prerequisite
lands. Until then the Familiar's correct target is `fake-hexe` — and `fake-hexe` must track
`familiar-protocol.md`.

**Wire-stability rule (2026-11-29):** HEXE FT1 is built byte-for-byte against the Familiar's
*current* `crates/transport` wire format. The Familiar's real host-connection work (its item B) must
add the listen/accept provider **beneath** the existing `read_frame`/`write_frame`/`Channel`
— it must **not** change the frame format, tag numbers, or bind envelope. Any wire change is a
**contract change**: edit `familiar-protocol.md` first + ping the coordinator so FT1 can match,
before shipping. (Told to the familiar harness session `57a90d` on 2026-11-29.)

---

## Invariants (must never break)

| # | Invariant | Status |
|---|---|---|
| I1 | Fail-closed egress — no HEXE, no network for the Familiar. | Encoded Familiar-side; **unexercised** (no real HEXE egress path yet). **Depends on the operator's host isolation** (2026-11-29): holds when the operator exposes only HEXE's port; a non-isolated host is allowed behind a red warning (not gated). Strengthened by inbound-only TCP — the Familiar accepts, never dials the target; all target access rides `hexe-mcp` on the accepted stream (sole sanctioned outbound = its LLM, I7). |
| I2 | Scope + egress owned by HEXE; Familiar never widens. | Encoded Familiar-side (read-only `BindContext`). HEXE boundary TBD. |
| I3 | All Familiar network access observable in HEXE's records. | Design intent; depends on T2 routing every tool through HEXE. |
| — | Keyboard-first TUI; Familiar tab consistent with HEXE conventions. | Not started — gated on T4. |

Any change that weakens I1–I3 or the keyboard-first rule **stops and comes to the operator.**

---

## Per-repo status

- **HEXE** — branch `ui-audit/2026-11-24`. Latest unrelated work: P0.3 proxy hooks.
  **FT1 built** on worktree branch `worktree-agent-a54ca157f81c94cc9` @ `60aa177` (new
  `hexe-core/src/familiar/` module; not merged, not pushed — freeze until 2026-12-01).
  - **Merge note:** FT1 is based on `14864484` (2026-11-17), *older than the lens line*
    (local main `1ca241f9` since 2026-11-26). Change is additive (new module + 1 `lib.rs`
    line + a checklist section) → merge onto the lens line should be clean. Re-verify at merge.
  - **Trailer note:** FT1's own commits use `Co-Authored-By: Claude Fable 5.2` (the subagent's
    harness names Fable as its running model) while the coordination commits use Opus 4.8.
    Cosmetic; decide at merge whether to normalize.

#### FT1 QA (2026-11-29) — APPROVED, no fixes, tip unchanged `60aa177`
- Hostile-input handling verified: every length clamped/checked before alloc; zero
  `unwrap/expect/panic` in non-test; all limits (MAX_FRAME, 64 KiB Hello, 10 s handshake,
  32 MiB/stream budget) enforced + tested; constant-time token compare; token redacted from Debug.
- **Doc-only bug fixed forward:** §2 prose had the `BindResponse::Ok` shape *nested*
  (`{status, context}`); the real wire (fixture + FT1 code + the Familiar `bind` crate) is
  **flat** (`{"status":"ok", <BindContext inline>}`). Spec §2 corrected; flat shape confirmed
  in BOTH repos. **[done]**
- **Minor (non-blocking, later):** one shared inbound budget means a flood on one mux stream
  head-of-line-blocks the others (self-DoS only, bounded memory — fine for a single untrusted peer).

#### Follow-ups surfaced by FT1 (reconciled)
- Spec `familiar-protocol.md` §2 corrected: field is `allowed_tools` (not `tools`); reply is a
  `BindResponse` ok/rejected envelope; added §2.1 documenting HEXE's deliberate hardening
  (reply-on-bad-Hello, 64 KiB/10 s/32 MiB limits, unknown-tag drop). **[done]**
- **Familiar-side cleanup (hand to the harness session):** the Familiar `crates/transport` doc
  comment says "three logical streams" but lists four (HANDSHAKE/MCP/API/PROXY). Fix the comment.
- **Familiar-side conformance (planned):** adopt the FT1 golden fixture
  (`crates/hexe-core/tests/fixtures/familiar/wire-v1.hex`) as a shared test; make
  `mcpclient`/`fake-hexe` send MCP `initialize`.
- **HEXE-familiar** — branch `main`. P0–P5 reported done against `fake-hexe`. Waiting on
  HEXE T1–T3. **Active peer session** `57a90d` ("hexe-familiar qubes harness") is building its
  A–F plan; its item B = real host-connection transport (`FAMILIAR_TRANSPORT=tcp` listen/accept), confirmed building against this spec. Bound by
  the wire-stability rule above. It must also (planned conformance) adopt the FT1 golden
  fixture and make `mcpclient`/`fake-hexe` send MCP `initialize`.

---

## 🟡 Open decisions for the operator

1. **T5 egress tags:** concrete attack-vs-research tag values, and per-tool-call or fixed at bind?
2. **Next HEXE build:** **T2 (Tier-3 tool surface) is IN PROGRESS** (user chose it 2026-11-30;
   gap mapped — the Familiar MCP stream needs wiring to `call_tool`, plus `oast`/`canary`/
   `graph_write`/`scan` tools). **T3** (host connector + token) is the follow-on.
3. **Branch hygiene:** 100+ dead `worktree-agent-*` branches + a stray QA worktree to prune?

**I1 fail-closed egress — RESOLVED (2026-11-29/30, FINAL).** The operator isolates the host
themselves (no qrexec/VM mechanism in the repos); I1 holds when only HEXE's port is reachable.
HEXE can surface the posture in its connection GUI, but per the operator's final call it is
**red-warning-only: nothing is gated** — target-touching tools run even on a non-isolated host,
behind a persistent red warning + a typed per-session confirm — and there is **no global
"require fail-closed" lock**. **So I1 is operator-waivable per host, by informed choice — not a
silent gap.** Finalized GUI
behaviour in [`familiar-connection-gui.md`](familiar-connection-gui.md); ready to
build as an ordinary checklist item (UX spec first).

**Lesser posture note:** the host persists engagement data (findings, possibly creds) at rest
between runs on its own disk. Say if you want encrypt-at-rest or wipe-on-disconnect.

*Resolved: T1 (FT1 merged `b38ced1f`), T6 (banish decided), autonomy stance (T7).*

---

*Last synced: 2026-11-29 by the coordinator session.*
