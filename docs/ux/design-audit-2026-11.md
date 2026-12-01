# HEXE UI/UX design audit — 2026-11-17

A whole-surface audit of the HEXE terminal UI against the `hexe-tui-design` skill
(§1–13) and the authoritative `docs/ux/*.md` specs. Five read-only lanes covered
**keybindings**, **visual consistency**, **layout & responsiveness**, **states &
copy**, and **mouse parity / hover / customization**. This document is the
synthesis and the prioritized work plan. Nothing in the app was changed to produce
it.

## Verdict

The UI is **coherent and mature**, not in need of a rethink of its visual language
— which is exactly what the skill says it should be ("the look is already
decided; make each new surface feel like it was always part of it"). Colour-token
discipline is clean (no stray `Color::Rgb`/hex in draw code), borders are uniform,
every pane carries empty-state copy, destructive controls act on release, the wheel
doesn't steal focus, and `color = "none"` stays legible. The findings are
**targeted**: a short list of real bugs, a cluster of "accent-as-paint" slips, a
customization gap (preferences baked into code), spec-vs-code copy drift, and one
structural problem — **the keybinding namespace is exhausted**, which is the root
cause of the awkward chords (the F11 pane-resize family).

The highest-leverage work is therefore **not** repainting screens; it is (1)
fixing the handful of real bugs, (2) closing the customization gap (split ratios,
columns, wrap, timestamp, density → config keys), and (3) a keybinding strategy
that stops spending a scarce global chord on every rare action.

---

## Priority summary (MUST — real bugs or rule violations)

| # | Area | Problem | Fix | Source |
|---|---|---|---|---|
| M1 | Layout | **Comparer never restacks below 80 cols** — lists *and* diffs stay side-by-side; a request line can't fit at 60–79 wide. | Gate `halves()` on `width >= STACK_BELOW`, else stack in reading order. | `tools/comparer/render.rs:35,49` |
| M2 | Layout | **Scanner issues table has no header and truncates by `chars()` not cells** — wide chars misalign. | Add a header row like Proxy/Logger; truncate on cell width (`cells()`/`fit()`). | `tools/scanner/render.rs:218,337` |
| M3 | Mouse | **Recast target field has no hit region while editing** — clicking in the field (to place the caret) does nothing and it doesn't hover-light. | Push a hit region across the field width in the edit branch, as Proxy's search field does. | `tools/recast/render.rs:259–281` |
| M4 | Keys | **Recast/Ritual tab-step has no terminal-portable fallback** (kitty `ctrl+,/.` + Alt only). | Add `ctrl+pageup`/`ctrl+pagedown` to all four. | `keymap.default.toml:197,254` |
| M5 | Keys | **`apprentice.halt` (MCP panic key) has one fragile chord** — rxvt/Linux console deliver Shift+F9 as F21. | `["shift+f9","f21"]` + the every-chain guard. | `keymap.default.toml:180` |
| M6 | Keys | **Last Alt-only default** `recast.template_change = "alt+t"`. | Drop the chord (palette + target-bar click), or `f7` primary + `alt+t` fallback. | `keymap.default.toml:227` |
| M7 | Copy | **Exclamation + shouting in a dialog warning** (`QUITTING!`), colon instead of `·`. | `"! This profile needs root · hexe is not running as root, so nmap stops at once"`. | `tools/target/scan.rs:61` |
| M8 | Visual | **Accent used as a data paint** — WebSocket direction (`accent`/`key`), job/scan "running" (`accent`). Accent must mean focus/control only. | Direction → `text_muted`/`info` (arrow+word already carry it); running → `info`/`ok`. | `proxy/websockets.rs:992`, `jobs/render.rs:219`, `scanner/render.rs:101` |
| M9 | Customization | **Split ratios are `&'static`, no config key** — "a choice the user cannot change is a bug" (§8). | Runtime ratio + `[layout.<tool>]` config keys. **Being delivered by the pane-resize work.** | `tools/mod.rs:499` |

## SHOULD

- **Apprentice tier-1 chip holds a persistent second accent** (`status_bar.rs:773`); paint it `info` (tier-2 already switches to `warn`). The transient `INSERTION` chip is a legitimate accent chip.
- **`⚑` TLS glyph is outside the §4 vocabulary and may render double-width/emoji** (`target/services/render.rs:57,184`), painted accent; register a single-width marker (or drop it) and colour it `ok`/`text`.
- **Column visibility isn't remembered and has no config key** (`proxy/mod.rs:238,276` re-inits empty each launch); persist as per-project state + a `[proxy] history.columns` key; same for Logger (shares `columns.rs`).
- **Missing real-preference config keys**: `wrap`, `timestamp_format`, `density`, `default_view` — all named in §8; Recast wrap (`Alt+Z`) is session-only. Add, document, validate, hot-reload, expose in Settings.
- **Cross-tool global primaries shadowed** — `transmuter.send_to` (`ctrl+shift+t`) and `findings.create_from` (`ctrl+shift+b`) lose their primary in some panes, leaving only the Alt fallback/menu; document the reliance and stop reusing one chord as both a global send and a local toggle.
- **No lint for same-chord/same-context collisions** — "today only convention enforces it"; with the `Ctrl+Shift+letter` namespace exhausted, the next addition silently shadows. Add the lint.
- **Table column order diverges** across Proxy/Logger/Ritual (flexible column placement, Time/Tool position); either align, or document the deviation with an item id in `logger.md`/`ritual.md`.
- **Scanner/Ritual/Settings empty-state copy drifts from `shell.md` §6**; reconcile the spec table to the shipped copy (or restore the spec copy) so the authoritative table stays true.
- **Missing 200×60 snapshots** for scanner, ritual, transmuter, canary, extensions, dashboard, and shell overlays (palette/help/dialogs/proxy top out at 120×40); §5 requires every surface hold at 200×60.

## NICE

- Comparer/shell wide-screen: Logger detail stays stacked even at 200 cols — consider detail-beside-table at 120+ (as Graph does).
- `▸` overloaded as a renderer-cycle control (`render_view/draw.rs:764`) and `◆` project marker painted accent (`settings/render.rs:972`) — both already carry a non-colour signal; move to `‹ ›` / `info`.
- Page emphasis mapped to focus-accent orange (`render_view/draw.rs:110`) can read as interactive; use a distinct content token.
- Ritual attack sub-tab titles single-step ellipsize; step them full→short→bare like deck titles.
- `tab.select.1..9` unbound (documented decision; reachable via palette) — leave as is.

---

## The keybinding strategy (the structural finding)

**Root cause:** every `Ctrl+Shift+letter` is spent, F10–F12 are terminal-owned, and
the editor consumes every modifier+arrow combo inside request/response panes
(word-nav, selection, scroll). So each new *rare* action has nowhere to land — which
is why pane-resize ended up on the modified-F11 family.

**The fix is a policy, not a chord:** stop allocating a scarce global chord per rare
or manipulation action. Reach them through:

1. **Transient modes** — the proven insertion-mode pattern (`F9` enters, bare
   arrows/keys act, `Esc` leaves). Zero scarce chords, works on every terminal.
   A **pane-resize mode** (enter → arrows resize the focused split → `Esc`) is the
   clean home for resize. *This is an open decision vs. the modified-F11 bindings
   already built — see below.*
2. **The palette** (`Ctrl+Shift+P`, fuzzy) — already the universal fallback; every
   action is here.
3. **Pivots and context menus** — the `.` pivot and right-click already carry
   entity actions without a global chord each.

**MUST keybinding fixes** (M4–M6 above) are independent of this policy and
terminal-portable (`ctrl+pageup/down`, `f21`, dropping `alt+t`) — none introduces a
new kitty-only chord.

**Open decision — pane resize keys.** The resize feature was built on
`Shift+F11` / `Ctrl+F11` / `Ctrl+Shift+F11` (operator-approved). The keybindings
audit argues a resize *mode* is the more sustainable answer. Both are valid; this is
a product call, recorded here for the operator.

---

## Work plan & sequencing

A pane-resize feature is **in flight on a branch** (runtime split ratios + draggable
gutters + keyboard resize + `[layout.<tool>]` persistence across all multi-pane
tools). It touches `tools/mod.rs`, `app.rs`, `hit.rs`, `keymap.default.toml`,
config, and nearly every tool render — i.e. it overlaps most of the code fixes
below. To avoid merge churn, the audit fixes land **after** it merges.

1. **Resize lane merges first** (closes M9 and the split-ratio customization gap).
2. **Batch A — real bugs (low risk):** M1 Comparer restack, M2 Scanner table
   header + cell-width truncation, M3 Recast target-field hit region, M7 copy
   de-shout. Each with a regression/snapshot test.
3. **Batch B — accent discipline (low risk, snapshot-backed):** M8 + the tier-1
   chip, `⚑` glyph, `▸`/`◆` overloads.
4. **Batch C — keybinding MUSTs:** M4–M6 + the collision lint.
5. **Batch D — customization (larger):** column persistence/order, `wrap`/
   `timestamp_format`/`density`/`default_view` config keys, Settings integration.
6. **Batch E — coverage & spec reconcile:** missing 200×60 snapshots; reconcile
   `shell.md` §6 empty-state table and the Logger/Ritual column-order deviations
   with item ids.

Batches A–C are the "top changes" to start with: bounded, test-backed, and high
signal. D–E are follow-ups. The resize *mode* vs F11 question (above) is the one
open product decision.
