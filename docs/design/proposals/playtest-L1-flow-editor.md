# Proposal L1 — from recipe builder to flow editor to automations
Status: approved 2026-12-13 (user: all as recommended). No code. Playtest item L1 (`docs/playtest-2026-12.md`).

## 1. The ask
> "GUI for creating transmutations → GUI for creating automations", as a node/flow editor.

## 2. Today
- The editor is Transmuter's `recipe` view (`docs/ux/transmuter-recipe.md`, code
  `crates/hexe-tui/src/tools/transmuter/recipe/`): a linear step list.
- Much of a guided builder **is already built** (TX-T8): operation picker with search and groups
  (§2), argument forms generated from `ArgSpec` (§3.4), output after any one step
  (`transmuter.recipe.preview_step`, §4), drag on `≡` and `move_up`/`move_down` (§7.3).
- Flow is steps: `fork`, `subsection`, `merge`, `register`, `label`, `jump`, `jump-if`, `return`.
  Blocks show as `│` indentation (§3.3). The engine builds the flat steps into a block tree
  (`crates/hexe-core/src/recipe/compile.rs`). There is one data stream plus registers (`$R0`…, ≤ 64
  KiB each, ≤ 100).
- There is no automation concept. Nothing runs a recipe on a trigger.

## 3. Constraints and earlier decisions
- Rule 9: "**Send-to-tool never auto-sends.** Send to Recast/Ritual opens a preloaded tab."
- Format (`transmutations-engine.md` §4): "`[[steps]]` is extended, not replaced … **flow control
  and comments are operations**"; "**Unknown keys stay refused** at every level."
- "`Payload` additionally refuses `label`/`jump`/`jump-if` at build." It is the profile for "where a
  recipe runs unattended".
- Rule 10: a tree schema per surface; "nothing that sends traffic or changes scope is reachable
  through the tree's agent surface." Rule 11: lens shell only. Keys: actions only.
- Tier 3 (`docs/roadmap.md`, 2026-11-22): "free in-scope **safe** sends unattended, every
  **mutation** parks for one-tap approval". Decided for the Apprentice only.
- **Reversal needed:** only phase 3c (send with no key press). It is an exception to rule 9.

## 4. Phase 1 — a better builder on the list
1. **Trace column.** From 120 columns every step row shows the first bytes of its own output; under
   120 the selected row shows it on its detail line. One bake fills all rows (the executor reports a
   sample of ≤ 256 B per top-level step). No extra runs.
2. **Try before adding.** The picker shows what the highlighted operation would do to the data at
   the insert position (`Workbench`, inline budget only; else `too large to try`).
3. **Register chips.** Rows that read a register show `← $R0`; selecting either end marks the other.
   A reference out of scope is marked before the bake.
4. **Block moves.** `transmuter.recipe.move_block_up` / `move_block_down` move a whole `fork …
   merge` in one undo step; `transmuter.recipe.wrap_block` wraps the marked rows.
5. **Jump gutter.** One cell draws `╭ │ ╰▸` between a `jump` and its `label`.

120×40 (rows 1–8), lens. At 80×24 the layout of today stays; only the gutter is added.
```
 Transmuter  panels  recipe · session-forge •        not for payloads · 1   open save share
─ Operations · 96 ──────────────────│━ ▸ Recipe · 7 steps ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 › hm                               │   ≡ 1 [x] ✓ Register ^(\w+):  $R0     24 B  → alice:eyJ0aGVtZS…
▸ HMAC             key       Crypto │   ≡ 2 [x] ✓ Fork \n → \r\n     ×3     61 B  → alice:9f2c…⏎bob:…
 ────────────────────────────────── │ ╭ ≡ 3 [x] ✓ │ Label again              ·
 HMAC · keyed digest                │ │ ≡ 4 [x] ✓ │ HMAC sha256 ← $R0       32 B  → 9f2c41aa07…
 try here → 9f2c41aa07d1…  32 B     │ ╰▸≡ 5 [x] ✓ │ Jump if ^.{0,31}$ ↑ 0/10 ·
 □ add after step 4 · □ details     │   ≡ 6 [x] ✓ └ Merge                   61 B
```

## 5. Phase 2 — a canvas in a terminal
**The graph is a view.** It is derived from `[[steps]]` on every change. File, share string and
engine do not change. No positions are stored: layout is automatic and deterministic.

**Cell-grid limits.** A box needs 3 rows and about 16 columns; a wire needs a free row or column.
80×24 shows about 4 boxes across and 3 lanes. No zoom: the canvas scrolls by cell and keeps the
selected box in view. For long recipes the list stays the better editor.

**Layout (layered, left to right).**
- One step = one box, in step order. Lane 0 is the main stream.
- `fork`/`subsection` drop to a lane below; the body runs there; `merge` returns up. Branches are
  not drawn N times: the box says `×12`, the branch stepper picks one.
- A register is a **dashed wire** from the `register` box to the argument that reads it.
- A jump is a **back wire** above lane 0 with its counter (`↺ 3/10`).
- Wires never cross a box; crossings draw `┼`; the selected wire is `accent` (bold in `none`).

80×24:
```
 Transmuter  panels  recipe  canvas · session-forge •            open save share
━ ▸ Canvas · 7 steps · 4 of 7 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
                    ╭───────────────── ↺ 0/10 ──────────────────╮
 ┌──────────────┐   │                                           │
 │ 1 Register   │─┐ │                                           │
 │ ^(\w+):  24 B│ │ │                                           │
 └──────┬───────┘ │ │                                           │
        ┆ $R0     │ │                                           │
        ┆   ┌─────┴─┴──────┐   ┏━━━━━━━━━━━━━━┓   ┌─────────────┴┐
        ┆   │ 2 Fork   ×3  │   ┃ 4 HMAC       ┃   │ 5 Jump if    │
        ┆   │ \n → \r\n    │─▸─┃ sha256  32 B ┃─▸─│ ^.{0,31}$    │─▸ …
        ┆   └──────────────┘   ┗━━━━━━┯━━━━━━━┛   └──────────────┘
        └┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┘ key
─ Step 4 · HMAC ────────────────────────│─ Output · after step 4 · 32 B ───────
 Hash  ‹ sha256 › 3 of 6                │ 9f2c41aa07d1…
 Transmuter › Canvas   □ next □ into block □ follow wire □ add after □ list view
```

Wide (160×50): the same strip with about 9 boxes across, Operations on the left, Input over Output
on the right. The Step pane is the existing argument form; no editing inside a box.

**Keyboard** (actions, no chords): `transmuter.canvas.next` / `prev` along the data wire,
`into_block` / `out_of_block`, `follow_wire` (cycle the box's register and jump wires, go to the
other end), `add_after`, `connect`, `show_list`. Every list action works on the box.

**Mouse.** Click selects. Drag a box onto a wire: move the step. Drag from a box's port to an
argument field: **connect**, one undo step (insert a `register` with a whole-input pattern after
the source, write `$Rn`). Drag a port back to an earlier box: insert `label` + `jump`.

**What does not fit.** No free DAG: a step has one data input, and a second input is a register
(64 KiB). Combining two parallel pipelines needs ports and edges in file and engine: out of scope.

**Tree schema.** `Region canvas` → `Tree` of `TreeItem step:<n>` nested by block (label = title,
state ok/error/off, value = size; the list actions plus `canvas.*`). A wire end is a `Link` child
(`reads $R0 from step 1`). Output samples are `Origin::Target` text. Custom role renderer.

## 6. Phase 3 — automations
An automation = a trigger + a recipe body + effects, one TOML file:
```toml
id = "jwt-note"                       # <config dir>/automations/jwt-note.toml
[trigger]
on = "traffic"                        # "manual" | "traffic" | "finding"
filter = "scope:in set-cookie:eyJ"    # the Logger filter language
side = "response"                     # the bytes handed to the steps
[[steps]]                             # ordinary recipe steps, Payload profile
op = "regex"
pattern = "eyJ[\\w-]+\\.[\\w-]+\\."
[[effects]]
do = "note"
text = "JWT in Set-Cookie: {{output}}"
```

| Level | Effects | Without a key press? |
|---|---|---|
| a. observe | `note`, `highlight`, `toast`, `draft-finding` (quarantined, like agent notes) | yes, while armed |
| b. propose | `open-in-recast` (rule 9 as written), `propose-send`, `propose-scan`: a card in a pending list | the card appears; the user's key sends |
| c. send | `send`, `scan` | only if decision 4 is yes |

**Running.** Traffic triggers use the existing `history::InsertObserver`: after commit, off the UI
thread. The body is built with `Profile::Payload` (no loops, bounded cost). A bounded queue (256)
drops and counts under load (`12 skipped`). Rows an automation made (`ToolSource::Automation`,
`origin_ref = automation/<id>`) never trigger one. Each automation has a rate and a session cap.

**Consent and arming.**
- Off when created or imported. Arming is per project and per session (`automation.arm`); a project
  always opens disarmed. The dialog shows trigger, effects and caps verbatim; `[ Cancel ]` is the
  default.
- The status line shows `AUTO 2 armed` while anything is armed. `automation.halt` disarms all and
  drops every pending card (fail-closed, as the Apprentice `ConfirmQueue`, which level b reuses with
  the handoff cards). Closing the project does the same.
- Level c, if approved: strict `ScopeCage`, safe methods only (others park as level b), no
  redirects, never armed by the Apprentice, a plugin or the tree's agent surface.

**Recommendation: build a and b; stop before c.** Level b already gives one key per send. Level c
is where a filter typo sends traffic to a client's system with nobody watching.

**UI.** A `Place` "Automations": a list (name, trigger, armed, runs, skipped, last result) and a
detail = the recipe view plus a Trigger form and an Effects list. Actions: `automation.new`,
`edit`, `arm`, `disarm`, `halt`, `run_now`, `show_log`.

## 7. Security and failure modes
- Phases 1–2 add no new input: same recipe, same caps (1 MiB, 100 steps).
- Share strings never carry an automation. Step samples are target text (escaped, untrusted).
- An automation that fails or goes over budget disarms itself and says why.
- Shell and python steps (L2, L3) cannot run in automations: `Payload` refuses them.

## 8. Out of scope
Free DAG recipes, multi-input operations, stored positions, zoom, timers, project-local automations
(they wait for L3's trust model), automations that change scope or settings.

## 9. Plan
| Phase | Content | Size |
|---|---|---|
| 1 | trace, try-before-add, register chips, block moves, jump gutter | M (about 1 week) |
| 2a | graph derivation and layout as a pure function, snapshot-tested | M |
| 2b | canvas view, keyboard, wires, Step pane, mouse connect and drag-move | L (3–4 weeks) |
| 3a | automations: files, observe effects, arming, status, halt | L |
| 3b | propose effects through the handoff cards | M |
| 3c | armed send (only after decision 4) | M + live QA |

## 10. Decisions for you
1. Phase 1 as listed? **Recommended: yes.** → decided: yes, phase 1 as listed.
2. Canvas storage: (a) a view over `[[steps]]`, automatic layout, nothing stored (**recommended**);
   (b) positions in a sidecar file; (c) a real DAG, new format and engine.
   → decided: (a) a view over `[[steps]]`, automatic layout, nothing stored.
3. Canvas width: (a) from 80 columns, scrolling as mocked (**recommended**); (b) only from 120.
   → decided: (a) from 80 columns, scrolling as mocked.
4. May an automation send with no key press (level c)? **Recommended: no.**
   → decided: no. An automation never sends without a key press; rule 9 stays as written and phase 3c is not built.
5. Automations live (a) in the global config dir only, until L3 lands (**recommended**); (b) also in
   the project folder, gated by project trust.
   → decided: (a) in the global config dir only, until L3 lands.
