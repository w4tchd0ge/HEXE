# WP-16 — Apprentice window, lens, Tier-3 safety

**Size:** M · **Depends on:** WP-03, WP-06 · **Wave:** 5

## Goal
The Apprentice says only what is true about where data goes, starts Tier 2 and allows "allow
always" only through the outbound confirm, and joins the lens grammar.

## REDESIGN sections
§4.12, §4.28 (lens) · §2.6 Outbound confirm · P3, P5, P7.

## Files likely touched
`apprentice/**` (window, render, app_window, tier3, cards), `tools/apprentice/**`,
`testkit/capture/wp_16.rs` (handoff cards with a pinned clock — harness gap).

## Must NOT touch
`crates/hexe-core/src/apprentice/**` behaviour (cage, tiers) — UI only; `keymap/` (approve/deny
chords were moved in WP-04).

## Tasks
1. Trust line per connection kind (local model / external MCP client / off).
2. Tier-2 start and Tier-3 allow-always through `OutboundPolicy` dialogs naming scope/rule;
   `allow always ON · revoke` chip; release-fired Stop.
3. Window: Start offered once; no `about` row while off; `Esc hide · denies N` while pending;
   long-form keys in prose; handoff delete with undo.
4. Lens: pane rules, shared empty states, view switch via `lens.view_next/prev`, tool names in words.
5. Make the handoff timestamp injectable so the harness can capture cards.

## Acceptance criteria
Captures `apprentice__*` (+ `apprentice__window-cards`, `apprentice__tier2-confirm`,
`apprentice__t3-allow-always`) match §4.12/§4.28. Tests: no "never leaves this box" line with an
external client; Tier 2 cannot start without the dialog; allow-always shows the rule. Gate green.

## Closes
A-077, A-078, A-079, A-080, A-081, A-082, A-083, A-084, A-086, A-402, A-403, A-404, A-405, A-406,
A-610, A-612, A-613; UA5 APPRENTICE-02, APPRENTICE-05.

## Deviations
_(fill in when done)_
