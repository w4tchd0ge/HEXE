# WP-11 — Held

**Size:** M · **Depends on:** WP-09 · **Wave:** 6

## Goal
Held on the Traffic grammar: queue │ message from `two`, one signal per fact, honest states, a
bulk-forward warning, Held as an insertion host.

## REDESIGN sections
§4.4 · §2.6 Modal and confirm · P3, P5.

## Files likely touched
`tools/proxy/{intercept.rs,intercept_render.rs}`, `tools/proxy/mod.rs` (intercept parts and
`insertion_host` for Held), `assets/keymap.default.toml` (`[proxy]` forward/drop scope, done in
WP-04 — verify only), `testkit/capture/wp_11.rs` (incl. a parked **request** fixture — harness gap).

## Must NOT touch
History/list code (WP-09), `editor/` (WP-10).

## Tasks
1. Layout: queue │ message from `two`, queue only (Enter opens) below; age column with warn near
   time-out; buttons on the message only while held; switch reads `Intercept ● on`.
2. States: off, on idle, proxy stopped, framing warning on the rule, too large, edits discarded toasts.
3. `Turn off` with N held → confirm (Cancel default) naming the count, or forward + toast when
   "don't ask" is set.
4. Held request editor implements `insertion_host`.
5. Footer always `Ctrl+F forward · Ctrl+D drop`; WebSocket interception rows in the menu.

## Acceptance criteria
Captures `held__empty`, `held__parked-request` (new), `held__parked-response` at 80/120/200 match
§4.4; tests for the bulk-forward confirm, age warn, insertion mode on Held. Gate green.

## Closes
A-180, A-181, A-182, A-183, A-184, A-185, A-186, A-187; UA3 HELD-01, HELD-03.

## Deviations
_(fill in when done)_
