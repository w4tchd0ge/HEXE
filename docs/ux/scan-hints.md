# Scan hints: the `suggested` cue (SC8.a)

Spec as built, reviewed 2026-12-12 (commits be0b6ca42, b40631531). Design: `docs/design/scanner-sc8.md` §3.
A check's `[check.hints]` (name/value shapes) only **reorders** the insertion dropdown and Quick Cast list;
it never hides a row. The cue tells the user why a row moved up.

## The cue

- **Where:** inside the row, left of the right column (severity tag), 2 cells gap: `label…  suggested  med`.
  Enabled check rows only; never on the tutorial's flat `Quick scan for …` rows, held (`needs Oracle`)
  rows, or the `any` list (no classification, no hint order).
- **Token:** `accent` foreground on an unselected row. A selected row keeps its single row style (reverse
  video in 16 colours and `none`), so exactly one highlight shows.
- **Fallback:** the cue is the **word** `suggested`, not a glyph or colour. It reads identically in
  true colour, 256, 16 and `none` (the two pending 16-colour/`none` snapshots are identical, as intended).
  No glyph needed; a glyph would add a second mark beside `▸` and the severity tag.
- **Give-way order (80 cols):** severity tag keeps its place; the cue gives way second-last; the label is
  cut with `…` first, down to 12 label cells; below that the cue is dropped whole (never a clipped word).
  At 80×24 the dropdown is 56 wide: `Open redirect to a tester-chosen h…  suggested  med` fits.
- **Mouse/keyboard:** no new interaction; the row activates exactly as before.

## Review

Verdict: **UX SIGN-OFF [SC8.a]** with should-fixes.

Should-fix (not blocking):
1. Both pending snapshots show the suggested row **selected**, so the `accent` styling of the unselected
   cue is untested. Add a snapshot (or style assertion) with the cursor on another row.
2. A dropped cue (narrow menu) is silent; the sort order then looks arbitrary. Acceptable below ~50 cols;
   note it in the test so the behaviour is intentional.
3. Accept the `.snap.new` files only after (1), then remove the `.snap.new` suffix by review, not by hand.

Nothing must-fix.

## Tutorial checklist
- Main tutorial:  none: it only reorders an existing menu; the tutorial's dropdown is flat and carries no cue
- First visit:    none
- Live tip:       none: the row says `suggested` itself
- Practice:       none
- Last card/help: none
- Data and test:  not needed
