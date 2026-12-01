# HEXE audit → documentation → UX → roadmap — task brief

> This is the task brief for a scheduled (4am) orchestration run. The target-state
> design is `docs/hexe-spec.md`. **CODE is ground truth for "what exists"; the SPEC
> is the target for "what's coming."** This is DOCUMENTATION work: **do not modify
> application code.** Write all outputs under `docs/` and commit at the end of each
> phase. Prefer parallel read-only subagent exploration to cover breadth.

## Hard rules
- Every claim about the code cites a real reference: `path/to/file.rs:123` or a
  fully-qualified symbol. If you can't cite it, mark it **UNVERIFIED** — don't assert it.
- Never invent features or files. If a spec item has no code counterpart, it is **MISSING** — say so.
- Where code and spec disagree, flag it **DIVERGENT** and describe both.
- Respect the spec's status markers (**[locked] / [open] / [v2]**). Do not roadmap
  [open] items as decided — surface the open decision instead.

## Phase 0 — Orientation
Read `docs/hexe-spec.md` in full. Map the repo: languages, entry points, module layout,
how TUI / proxy / storage are wired today. Produce `docs/audit/repo-map.md` (module tree
+ one-line purpose each, with path references). **Commit.**

## Phase 1 — Feature inventory & gap analysis
Walk the spec §1–§12. For every feature AND sub-feature, determine its state in the code.
Write `docs/audit/feature-inventory.md` as a table:

  `Feature | Spec § | Status | Code references | Notes/divergences`

Status ∈ { Implemented, Partial, Missing, Divergent }. "Partial" must say what's present
vs absent. Be exhaustive — insertion mode, each matcher type, calibration, single/sequence
checks, send plans, transmutations, Recast modes, Oracle/OAST, Canary two-tier matching,
Apprentice tiers, the transaction store, the entity graph, etc. Fan out read-only subagents
across section groups. **Commit.**

## Phase 2 — Functionality reference & dependency cross-refs
Produce `docs/reference/`, one file per subsystem (storage, scanner, matchers, checks,
transmutations, recast, oracle, canary, apprentice, graph, tui). For each: document every
public function/type that implements it, each with a reference and a one/two-line contract
(inputs → effect). Mark each EXISTING or NEW-PER-SPEC. Where functions are codependent,
cross-reference them in BOTH directions. Add `docs/reference/dependencies.md`: a dependency
matrix/graph of subsystems and key call edges so build order is visible (e.g. transaction
store → graph → canary → apprentice; send plan → recast + scanner). **Commit.**

## Phase 3 — UX design (keyboard-first, mouse-friendly)
Using the inventory + references, write `docs/ux/`:
- `menu-layout.md` — tab/pane structure and navigation model (proxy, Recast, scanner,
  Transmutations, Canary, Apprentice, graph, settings), and how insertion mode's
  Ctrl-reveal + dropdown fits in.
- `keybindings.md` — a complete, CONFLICT-CHECKED keymap; modal vs global; call out collisions.
  (Cross-check against the existing `keymap.default.toml` and the no-ALT remap already shipped.)
- `workflows.md` — core end-to-end flows as step sequences (capture → pivot to request;
  hover → insertion mode → quick scan; bind tabs → Recast race; create canary → inspect
  reflections; drive Apprentice scope-caged).
Flag any feature whose current code shape makes the intended UX hard, with a ref. **Commit.**

## Phase 4 — Roadmap
Write `docs/roadmap.md`. Order milestones by the Phase-2 dependency graph and the
locked/open/v2 markers. Per milestone: goal statement, concrete ordered tasks, the
feature-inventory rows it closes, the reference docs it touches, explicit prerequisites.
Separate "foundations that unblock many features" (transaction store, send plan, context
taxonomy, matcher evidence format) from leaf features. List every **[open]** decision as a
blocking question before its dependent milestone; every **[v2]** as explicitly
out-of-scope-for-now. **Commit.**

## Final summary (to the user)
Biggest gaps, the riskiest divergences, and the top 3 things to build first.

## Note on existing related docs
`docs/design/scanner.md` already holds a reviewed scanner/verdict (Detector) design, and
the plugin boundary (I1/I2) shipped — cross-reference them; the spec's "matcher" is the
scanner's detection primitive and may overlap the existing `scanner::Detector` design.
`hexe_core::oast` / the Oracle tool already exist. Treat these as EXISTING where cited.
