# Proposal — Familiar connection settings in the HEXE GUI (I1 messaging)

**Status: proposal for the operator** (requested 2026-11-29; updated 2026-11-30). The operator
**provisions and isolates the host themselves** — HEXE prescribes no qrexec/VM/Qubes mechanism.
In HEXE's GUI they enter the **connection** (the Familiar's `host:port` + token) and HEXE
**surfaces the fail-closed-egress (I1) posture**. HEXE's GUI may also, as a convenience, spawn a
Docker container. Delegate the build to `ux-engineer` + `implementation-engineer` once approved.

## Where
A **Connection** settings panel in the Familiar/Apprentice tab (keyboard-first, HEXE's normal
settings-field conventions). Fields: **endpoint** (the Familiar's `host:port`), **token**, and an
**isolation attestation** (has the operator exposed only HEXE's port?); plus an optional
**"spawn Docker container"** convenience. The live egress posture shows as a **persistent status
chip** on the tab and in the status line while the Familiar is connected.

## The core principle (why this needs care)
HEXE is the familiar's *sole intended egress*, fail-closed. But HEXE **cannot technically
force** an externally-managed host to have no other network path — that's a property of how
the host was launched. So the GUI must (1) state the consequence plainly per choice, (2)
default safe, and (3) **verify, not just trust** (egress self-test below).

## Isolation posture + exact consequence text
HEXE does not know or prescribe HOW the operator isolated the host (qube, container, VM — their
choice). It presents two postures, driven by the attestation and the optional egress self-test:
| Posture | Chip | Consequence line shown at the choice |
|---|---|---|
| **Operator-isolated** (only HEXE's port reachable) | `✓ Fail-closed` (green) | "You've isolated this host so it can reach the network only through HEXE. I1 holds." |
| **Not isolated** (host has its own networking) | `⚠ UNMEDIATED EGRESS` (red) | "This host has its own network path. The familiar can reach the internet and the target OUTSIDE HEXE's scope checks and logging. **Invariant I1 does not hold.**" |

## HEXE behaviour (FINALIZED 2026-11-29)
**Operator decisions: (1) RED WARNING ONLY — target-touching tools are NOT gated on the
self-test; (2) NO global lock.** Consequence recorded plainly: **I1 is operator-waivable per
host by design.** HEXE makes the posture unmissable but does not block. (The three hard
invariants are otherwise intact; this is a deliberate, informed waiver of I1 for a host the
operator chooses, not a silent gap.)
1. **Default** to a fail-closed host; the red option is never preselected.
2. **Egress self-test (informational — powers the chip, does NOT gate):** HEXE asks the
   familiar to reach a HEXE-controlled canary **not** via the HEXE channel. Reaches it →
   isolation is broken → red `⚠ UNMEDIATED EGRESS` chip. Fails → `✓ Fail-closed` confirmed.
   It sets the warning; per decision (1) it never blocks a tool.
3. **Red option requires an explicit typed confirm** ("I understand the familiar is not
   fail-closed") on selection, and keeps the red chip + a status-line banner for the **whole
   session** — visibility is the entire safety mechanism now that nothing is gated.
4. **Scope-only (I2/I3) is unaffected** — HEXE still scope-checks and logs everything that
   comes *through* it; the red option's risk is strictly traffic that **bypasses** HEXE.
5. **No global "require fail-closed" lock** (per decision 2).

## Status
Both sub-questions resolved by the operator 2026-11-29 (red-warning-only; no lock). Ready to
delegate to `ux-engineer` + `implementation-engineer` as a real item. Build note: keep the red
banner persistent and the typed confirm per session — that visibility is load-bearing.
