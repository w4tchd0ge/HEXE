# WP-06 — Outbound confirm and target chip

**Size:** M · **Depends on:** WP-02, WP-04 · **Wave:** 3

## Goal
One component that every send, run and agent action uses to show target · scope · volume before
it fires, and one confirm with a single rule set. This package builds the components and the
policy; the view packages wire them in.

## REDESIGN sections
§2.6 Target chip, Outbound confirm, Modal and confirm (default-button classes, undo toast) · P3.

## Files likely touched
new `ui/kit/target_chip.rs`, `ui/kit/outbound.rs`, `ui/kit/undo.rs`; `dialog.rs` (an `Outbound`
builder on the existing widget; `Purpose::Outbound`); `config/settings.rs` + `config/schema.rs`
(`[outbound] confirm_over = 100`, `always_confirm_races = true`, `always_confirm_multi_host = true`),
`docs/CONFIG.md`; `crates/hexe-core/src/scope/` **read-only use** (verdict + matching rule via
existing APIs; add a pure `Scope::explain(target) -> Verdict{state, rule}` helper if missing);
`testkit/capture/wp_06.rs`.

## Must NOT touch
Tool files (Recast/Ritual/QuickCast/Run/Apprentice wiring is in WP-12…WP-16); `app.rs` except
registering the dialog purpose; `hit.rs` (WP-07).

## Tasks
1. `TargetChip { target, verdict, options }` render + hit targets (click edit, right-click menu
   actions `target.show_in_map`, `target.add_to_scope`, `copy`) as `Action`s.
2. `OutboundPlan { targets: Vec<(Target, Verdict)>, requests: u64, mode, source, rate }` and
   `OutboundPolicy::decide(plan, settings) -> NoAsk | Ask(reason) | Refuse(excluded)`; the dialog
   with Cancel default, grace, "don't ask again for <target> this session", release-fired buttons.
3. Undo toast helper: run, then `Done · u undo` for 6 s; the undo is an `Action`.
4. Default-button classes in `dialog.rs` (reversible → verb, destructive/data-loss → Cancel).
5. Pure policy unit tests (every row of the REDESIGN rule list) + render snapshots of the dialog
   (1 target out of scope; 3 targets / 2 hosts; race; > threshold).

## Acceptance criteria
- New captures `outbound__out-of-scope`, `outbound__volume`, `outbound__multi-host`,
  `target-chip__states` at 80/120/200 match REDESIGN §2.6.
- Policy tests cover excluded (refuse), out of scope (ask), in-scope ≤ threshold (no ask), in-scope
  > threshold (ask), race (ask), multi-host (ask).
- Gate green.

## Closes
A-251 (component), A-614 (template kept), A-615 (recipe written), A-611 (classes); feeds A-250,
A-252, A-254, A-269, A-365, A-366, A-368, A-606–A-610, A-612.

## Deviations
_(fill in when done)_
