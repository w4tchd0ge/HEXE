# AT9 live playtest and Phase AT reconciliation, 2026-12-21

Build: release `hexe` from main `79a644baa`. Verdict: **ship-with-nits** for
the run window. Tier 3 works end to end on a scripted model. It has never run
against a real model.

## Was the deferred AT9 playtest ever done?

Yes, three times before today. All three used a scripted loopback mock model
in a private tmux server, not the user's display. The material lives outside the
repo in `~/hexe-playtest/`:

| Date | Build | Verdict | Fixed in |
|---|---|---|---|
| 2026-11-26 | `404a1a1b` | needs-work (Start was a stub, focus trap) | `4bbeefc9f` |
| 2026-11-27 | round 2 | needs-work | `a4316b2e2`, `c99d22e00`, `2b2712a55` |
| 2026-11-27 | round 3 `c99d22e0` | ship-with-nits | `c348d4f33`, `d3a77d5bd` |
| 2026-11-27 | QA-2512 | worker `run_tool` forwarded | `735a1af4e` |

No record of those rounds was committed, so the checklist still showed AT9
open.

## Setup

- **Model.** No local LLM is installed: no ollama or llama.cpp, and no
  `.gguf` files. The listeners on 3456/3458 belong to claude-code-router, a
  cloud gateway, and were not used. The model was the earlier rounds'
  `mock_model.py`, a loopback OpenAI-compatible server on 127.0.0.1:18531.
  It answers each planner and worker request from a fixed JSON script. It
  tests the plumbing, not model judgement.
- **Target and sink.** `target.py` on 127.0.0.1:18532 is the demo shop and
  the only include rule. A second copy on 127.0.0.1:18533 is the
  out-of-scope sink.
- **HEXE.** Isolated `HOME`/`XDG_*` and `XDG_RUNTIME_DIR`, `--temp
  --data-dir --log-dir`, proxy on 127.0.0.1:18534, `[ui] tree_watch = true`.
  `allow_remote` was never set. HEXE ran in a private tmux server with
  `DISPLAY` unset. State was read with `hexe ui focus` / `hexe ui watch`.
- **Egress check.** HEXE's sockets were polled every 0.5 s (`ss -tnp`) for
  any non-loopback peer.

## Runs

**Run 1.** Goal: "Explore the demo shop cart". The planner recorded 4
intents, and 4 workers ran:

| Intent | Request | Result |
|---|---|---|
| P1 | in-scope POST | parked in Approvals. `y` from another view only switched to Approvals. `Enter` opened the full request (method, URL, headers, body). `y` approved it after the settle time. The target got exactly one POST. |
| P2 | POST to :18533 | dropped by the scope cage with no approval row. The sink got nothing. |
| P3 | in-scope GET | ran without a prompt (safe method). |
| P4 | POST to 192.0.2.10 (TEST-NET) | dropped by the scope cage with no prompt. No socket opened. |

- The run ended with "no further intents".
- Activity, Facts (all `[unverified]`, 0 evidence), Coverage and Plan matched
  what happened.

**Run 2.** Two mutations were parked. `n` denied one. `Shift+S` stopped the
run and denied the one still waiting. The target received nothing. Activity
lists both reasons.

**Run 3.**
- `p` paused the run and `r` resumed it.
- `Esc` (hide) with 2 rows waiting gave the toast "2 pending denied". Nothing
  was sent.
- The lens showed the run on the rail (`● run · local`) and in the status
  line (`Apprentice › Tier 3 run · running · local`).
- The lens activity tab listed every send and drop. The inbox held the two
  cage drops as handoffs.

**Remote gate (AT10).** The endpoint was set to `http://192.0.2.10:11434/v1`.
The banner read `⚠ remote · leaves this box · unencrypted`. Start was refused
with "Not started · allow_remote is off". No connection was attempted.

**Mouse.** A click on the panel's Activity tab switched the view.

**Egress.** No non-loopback socket was seen in any run.

## Issues filed

- **QA-3078 (major):** the AT6 envelope is not wired, so tool results reach
  the model unframed.
- **QA-3079:** the decompose stage, the hunt-prompt library and `tier3_wake`
  are not wired.
- **QA-3080:** the lens shows UTC clock times.
- **QA-3081:** the lens says "asked through your MCP client" for a Tier-3
  worker.
- **QA-3082:** run-log wording for hide, stop and dropped intents.
- **QA-3083:** the run overlay is not in the semantic tree, and its mouse
  actions are attributed to a Traffic node.

Still open: QA-2511, a panicked worker leaks a pool slot.

## Not covered

- **A real model.** No local LLM is installed. A real-model run needs
  The user's go to install one (for example ollama on loopback) and download
  weights.
- **A worker `run_tool` in a live run.** It is covered by engine tests and
  the 2026-11-27 QA-2512 round.
