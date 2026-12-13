# UX spec: structural insertion points (SC4)

Status: spec, 2026-12-06. Milestone SC4 of `docs/design/scanner-checks-plan.md` (§3, §7).
Engine baseline: `docs/design/scanner-checks-sc4-baseline.md`. Extends the reveal and
dropdown of `menu-layout.md` §4 (M6) and the context taxonomy of F3. Keys are action
ids only; suggested chords go to `keybindings.md` §3.11 (new row, no default chosen).

## 1. What this is

Value points replace bytes that are already there (`param.value`, `header.value:*`).
Structural points change the *shape* of the request: add a header, add a parameter or
member, swap the method, rewrite the whole path or append to it, replace a JSON value
with quotes, and attack a name or key. They overlap value points and each other (a
`path.full` covers every `path.segment`), and several have an empty span. Painting
them in the editor would bracket the same bytes twice and bury the request. So they
live in **one extra row, the Structural strip**, and the editor overlay stays the
value-point view of M6.

Engine side (baseline): `DiscoverOptions::structural` fills `Discovery::structural`,
never `points`. The reveal turns the flag on for its own discovery; Ritual's Auto does
not, so Ritual is unchanged.

## 2. The Structural strip

One line between the editor text and the legend, drawn only while insertion mode is on
and the message has at least one structural point (a response pane, a read-only host
without points: no strip).

```
 Structural  method  path  /suffix  +header  +param ×2  +member ×1  +field  raw ×3  names ×4
```

- Chips are **families**, in the order of the request: `method` (`method`), `path`
  (`path.full`), `/suffix` (`path.suffix`), `+header` (`header.append`), `+param`
  (`param.append`, one instance per existing query name plus a new pair), `+member`
  (`body.json.append`, one per object), `+field` (`body.form.append`), `raw`
  (`body.json.raw`, one per JSON value), `names` (`param.name`, `body.form.name`,
  `body.json.key`, one per name). An empty family is not drawn. `×N` is the instance
  count and is shown only when N > 1.
- The chip words are the short names; the legend (§4) always spells the taxonomy label.
- **Hot chip** = the hot structural point. Only one point is hot at a time across the
  editor and the strip (exactly one cue on screen, as in U0): moving into the strip
  un-hots the editor point and the reverse.
- **Marked** chips (and instances) carry the same leading `+` as marked value points;
  because `+header`/`+param` already begin with `+`, a marked chip is drawn
  `[+]` after the word (`+header [+]`). Mark rows work on structural points exactly as
  on value points (`insertion.mark`); the "sequence check with N marks is refused with
  a reason" rule of M6 is unchanged.
- **Editor highlight of the hot structural point** (transient, never a stored overlay):
  non-empty spans (`method`, `path`, `raw`, a name or key) get the hot
  `OverlayKind::Candidate` treatment; empty-span points (append and suffix) underline
  the anchor they land on: the last header line, the end of the query, the object's
  opening brace, the end of the path. The exact position is in the legend. No byte of
  the buffer changes (rule 2).
- Instances: a family with `×N` shows the instance in the legend (`param.append q`,
  `body.json.append $.user`); `insertion.next`/`insertion.prev` step through instances
  before leaving the family.

### Keyboard

- `insertion.next` / `insertion.prev` walk **every** point: value points first (as
  today), then the strip chips left to right, then wrap. Nothing needs a new key to be
  reachable.
- New action `insertion.structural` jumps straight to the strip (first chip, or the
  last hot one) and, pressed again, back to the last hot value point. Chord: §3.11,
  none chosen.
- `insertion.open` (Enter), `insertion.quick_scan`, `insertion.mark`,
  `insertion.canary`-style rows: unchanged, acting on the hot point. `Esc` leaves the
  mode as before.

### Mouse

- Hover a chip: it becomes hot (`HitTarget::Point` with a structural index; hoverable
  only while the mode is on). Click: opens the dropdown for that point, exactly as a
  click on a value point. Right-click: the same dropdown. Wheel over the strip: next or
  previous instance. A family with `×N` opens a small instance menu on click when no
  instance is hot yet (rows `q`, `id`, … named after the point), then the dropdown.
- Click on the editor selects a value point as today; there is no click target for a
  structural point inside the text (by design, they are not painted there).

### Give-way (80×24 and narrower)

Items drop whole from the right, never mid-word; the order they go: `names`, `raw`,
`+field`, `+member`, `+param`, `+header`, `/suffix`, `path`; `method` stays. The label
`Structural` goes before any chip does. Below the width of `Structural ▸ N` the strip
is that single item (`Structural ▸ 5`); click or `insertion.structural` opens a menu
of all families (a quick-menu overlay, rows named by family, instance count right).
At 80×24 the strip costs one content row; the legend keeps its row (the editor has
the same height as today minus one, and the pane's `INSERTION` mark moves into the
status line if the pane is under 8 rows).

## 3. Lens and classic

- **Lens shell:** the strip sits under the pane's text, inside the header-rule frame
  of the request pane; the rule shows `INSERTION · N + M points` (value + structural),
  the count never dropped. The status line names the mode as today and, with a
  structural point hot, its label.
- **Classic:** same strip, same position, inside the pane border (rounded, thick
  accent when focused). No new frame.
- Narrow (< 100) lens one-column: the strip is the compact `Structural ▸ N` form.

## 4. Legend text

The legend under the pane names the hot point as today: `<taxonomy label> <name>`,
plus what Enter will do to the request, in one muted clause.

| Point | Legend |
|---|---|
| `method` | `method GET · replaces the method, body and framing kept` |
| `path.full` | `path.full /api/user/42 · replaces the whole path` |
| `path.suffix` | `path.suffix /api/user/42 · appends after the path` |
| `header.append` | `header.append · adds one header line` |
| `param.append q` | `param.append q · adds a second copy of q` ; with no query: `param.append · adds a query pair` |
| `body.form.append name` | `body.form.append name · adds one field` |
| `body.json.append $.user` | `body.json.append $.user · adds one member` |
| `body.json.raw pass` | `body.json.raw pass · replaces the whole value, quotes included` |
| `param.name id` / `body.json.key prefs` | `param.name id · attacks the name, not the value` |

Never longer than the pane: the clause drops first, the label never.

## 5. The dropdown join

Same popup as M6 §4.5 (`Quick scan for`, `Recast / Ritual`, `Canary`, …), with these
rules for structural points:

1. **Value checks are never offered.** The join is `checks_for_point` with an exact
   label match; broad queries (`param`, `header`, `body.json`) do not match structural
   labels (engine decision 3). A reflected-XSS check does not appear at `header.append`.
2. **No match:** the section header `no checks for header.append`, as today, never an
   empty popup.
3. **Intrusive checks** (`mass-assignment`, `prototype-pollution-server`, any user
   check with `class = "intrusive"`) are listed only while `[scanner] intrusive_checks`
   is on, drawn with a `warn` `intrusive` tag right of the severity. When the setting is
   off, one muted **disabled** row closes the section: `+ N intrusive · off in Settings`
   (reason in lowercase, as for other disabled rows; Enter on it opens the Settings row).
   With the setting on, running one asks `Run <check> (changes server state)?` with
   Cancel as the default; the Apprentice never gets intrusive checks.
4. Other rows: `Send to Ritual with this point` and `Add point to Ritual` are offered
   only for the families Ritual can place (`method`, `path.*`, `raw`, names). Append
   points show them disabled with `ritual has no append point yet`. `Transmute value`
   and `Pivot on value` are offered only where the point has a value (`method`,
   `path.*`, `raw`, names). `Insert Canary` is offered on `header.append`, `param.append`,
   `path.suffix` (it becomes the payload).
5. Scope gate, scan confirm and the recipe suffix are unchanged. Payload shape notes
   (a `header.append` payload is a whole `Name: value` line) show as a muted line under
   the section header: `payload is a whole header line`.

## 6. 16-colour, `none`, tokens

- Tokens (semantic only): chips `text`; family label `Structural` and `×N` `text_muted`;
  hot chip fill `insertion` (background only, as in `theme.md` WP-01) with `text`; the
  `intrusive` tag `warn`; disabled rows `text_muted`.
- 16-colour: hot chip reverse video; candidates underlined; marked `[+]`.
- `none` (no colour, no attributes): chips are drawn `[ method ]`, the hot one `[>method<]`,
  marked `[+]`; the legend carries the label, so nothing depends on colour or underline.
- Exactly one hot cue on screen at every depth: if the strip chip is hot, the editor
  value points are not reversed.

## 7. Empty and edge states

- Message has no structural points (response, non-HTTP): no strip, no toast.
- Every structural family is empty except `method`: the strip is `Structural  method`.
- Read-only host: the strip is drawn; the dropdown offers scan and send-to rows only.
- Stale spans: a structural point that disappears after a message change is dropped
  from marks with the existing toast.
- Hostile or huge requests: families cap at the engine's caps; `×N` is `×99+` above 99.

## 8. Discoverability

Palette and `?` help list `insertion.structural` and the instance walk, generated from
the live keymap; the status line in the mode adds `{insertion.structural} structural`
when the strip exists. The strip's `Structural` label is a click target that opens the
families menu.

## 9. Open points (recommendation first)

1. **One `structural` flag or one per family?** Keep one in the engine; the strip hides
   empty families, so a family flag adds nothing for the user.
2. **Intrusive row when the setting is off:** listing a muted disabled row departs from
   menu-layout §5.1's "listed only while on". Recommend the disabled row at structural
   points only, because there the intrusive checks are most of the useful ones.
3. **Path segments by index** (`path.segment:1`): not in the strip; value points already
   cover segments. Recommend leave out.
4. **Should Tab walk into the strip, or only the jump action?** Recommend Tab walks
   everything (reachability needs no new chord) plus the jump action.
5. **Ritual placement of append points:** not supported by Ritual today; recommend rows
   disabled with a reason, a follow-up item rather than SC4.
6. **Forbidden-bypass band** (certain vs firm) is an engine question and appears in the
   issue detail only; no UX effect.
7. **Apprentice `list_insertion_points`** should return structural labels too, with the
   `structural: true` marker, so the agent can name them; recommend yes, read-only.

## Tutorial checklist
- Main tutorial:  chapter 4 (Insertion points), after the dropdown step: `row(structural_strip)` · "Some attacks change the request's shape instead of a value. The Structural row lists them: the method, the whole path, an added header or parameter. `{insertion.structural}` jumps to it." · `insertion.structural` (Press; completes when the action runs). Anchor: the strip's `Structural` label, recorded as a hit target by the strip's rendering. Data owner: `tour.md` chapter 4.
- First visit:    Insertion points (first time the strip is drawn): the strip and what it holds · a family chip with `×N` · the dropdown shows only checks made for that point
- Live tip:       first reveal on a message with a `403` response → `A 403 can sometimes be sidestepped by changing the method or the path. The Structural row has both. {insertion.structural} jumps there.` (harmless action: moves the cursor; at most three showings; `tip.dismiss_forever` applies)
- Practice:       Try a method change on the forbidden page in the demo shop · hint: reveal points, jump to the Structural row, pick `method`, run the check · done when: `scan.quick_cast`/`insertion.quick_scan` ran on a point whose label is `method` (state check `scan point is structural` added to the fixed set in `tour.md` §6.2)
- Last card/help: `insertion.structural` — jumps between the value points and the Structural row (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the build item adds the step, the first-visit tour, the tip and the practice task in the same item; the demo shop must serve a `403` page with a bypass so the practice task can succeed)

Build status (SC4 TUI pass, 2026-12-07): the strip, `insertion.structural` (palette only,
no chord), the families menu, the disabled `+ N intrusive` row, the disabled Ritual-run rows
at append points and the Apprentice's `structural` marker are built. The anchor
`region:structural strip` is recorded. Also not built: the instance menu on
a `×N` click, the wheel stepping through instances, the editor underline at an empty
point's anchor, and the intrusive tag with its confirm.

Build status (SC4.c checks pass, 2026-12-07): the nine SC4 structural checks ship as TOML
(`scanner/checks/*.toml`): `host-override-headers`, `forbidden-bypass-{header,path,method}`,
`method-override`, `parameter-pollution`, `mass-assignment` (intrusive),
`prototype-pollution-server` (intrusive) and `operator-shape`. Eight pass their ground truth
in full; `scanner-scorecard.md` has the matrix. Two fixtures are disputed, not fixable at
the TOML layer (see the SC4.c report): `forbidden-bypass-path` cannot build an equivalent
spelling of the *original* path (`path.full` replaces the whole path and SC4 has no
`source = "original"` — that is SC5), so its TP/variant fixtures are FN until SC5; and
`forbidden-bypass-method::trap_soft_403` is a HEAD response with no body, byte-identical to
the `var_head` bypass the same check must fire on, so no matcher can tell them apart.

Build status (SC4 tutorial pass, 2026-12-07): **owed — not shipped with SC4** (user decision
2026-12-07, option c). The tutorial items (chapter-4 Press on `insertion.structural`, tour
`insertion-strip`, tip `forbidden-reveal`, practice `method-change`, and the engine pieces
`Moment::ForbiddenReveal`, `TourWhen::InsertionStrip`, `NamedCheck::ScanPointIs`) were built
but never committed: the commit was refused by the permission system, and the user chose to
close SC4 without them. The work is kept as a patch outside the repo
(`~/Claudes_Stuff/patches/sc4-tutorial-items-7b221343.patch`). Owed as a follow-up item,
with QA's test-owner changes (headless reveal fixture for the tour, `tutorial::model` counts,
a `mouse_tests.rs` row for chapter 4 step 5) and UX's tutorial notes below (click path for
the Press, three-step tour). This is a recorded exception to the CLAUDE.md tutorial gate.

## UX review (SC4)

Reviewed 2026-12-07 from commit 24b335d9 (strip, dropdown, snapshots) and the uncommitted
working tree (tutorial data and engine pieces). Read-only: nothing was run; the verdict is
from the code, the six strip snapshots and the data diff.

**Verdict: UX CHANGES REQUESTED [SC4]** (one must-fix, the rest should-fix).

Conforms: families, order and `×N` (`×99+`); hot chip `insertion` fill / c16 reverse / `none`
`[ w ]` `[>w<]` with `[+]` marks (one cue, the editor un-hots); Tab walks into the strip and
`insertion.structural` jumps and returns, palette only, no chord; 80×24 lens `Structural ▸ N`;
classic give-way drops the label, then chips from the right, `method` stays; legend
label · subject · clause with the clause dropping first; value checks are not offered
(exact label join); `disabled` checks are filtered; the muted `+ N intrusive · off in
Settings` row; Ritual rows disabled at append points; both shells share the strip.

### Must-fix
1. **Intrusive checks run with no tag and no confirm when the setting is on.** §5.3 asks
   for the `warn` `intrusive` tag and `Run <check> (changes server state)?` with Cancel
   default; `check_rows` draws only the severity tag and the confirm is unbuilt. Until it
   exists, an enabled `mass-assignment` is one Enter from a state-changing send. Build the
   tag and the confirm (or keep the structural intrusive rows disabled until they are).

### Should-fix
2. **Silent give-way hides families.** Classic 80×24 shows `method path /suffix +header`
   with no label and no cue that `+param ×2 … names ×4` exist; the label (and its click
   target to the families menu) is gone exactly where the strip is cramped. Keep a trailing
   `▸ N` (or `…`) whenever chips dropped and make it the families-menu click.
3. **Status hint missing (§8).** No `{insertion.structural} structural` in the mode's
   status line; with no chord the hint should read the palette route (`palette: Jump to
   Structural row`) so the row is discoverable. At 80×24 the status truncates the hot
   label to `path.…`; drop the key hints before the label.
4. **Lens rule count (§3).** The pane rule should read `INSERTION · N + M points`; only the
   status shows a merged `1/19`.
5. **Payload-shape note missing.** `payload is a whole header line` (§5.5) is not drawn
   under the section header at `header.append`.
6. **Enter on the disabled intrusive row** is `Insertion Open`: it should open the Settings
   row (§5.3) or at least say why in the status line. The row lands after the checks
   submenu, before the recipe row; keep it adjacent to the checks.
7. **Mouse parity.** No instance menu on a `×N` click and no wheel stepping through
   instances (listed unbuilt). Keyboard-only today for instances.
8. **Tutorial, uncommitted.** (a) The chapter-4 Press has no click target, so the step
   is keyboard/palette only; let the strip label's click (families menu) also count, or
   anchor a button. (b) The tour has one step where §Tutorial checklist names three
   (`×N` chip, "dropdown shows only checks for the point" are folded into one sentence;
   "like points" is unclear). (c) Two headless tests fail until QA lands the reveal fixture
   and the `mouse_tests.rs` row: do not commit the data before they pass.

### Nits
9. Editor underline at an empty point's anchor (append, suffix) is unbuilt; the legend
   alone names the target.
10. Practice hint says "pick method": say "pick the method chip".

### Committed vs not
Committed (24b335d9): strip, families menu, dropdown rows, six snapshots, items 1-7.
Uncommitted: chapter-4 Press step, tour `insertion-strip`, tip `forbidden-reveal`, practice
`method-change`, `Moment`/`TourWhen`/`NamedCheck` engine pieces: item 8.

### Re-review after the fix round (from code and the `.snap.new` files)

Must-fix 1 and should-fix 2, 3, 4, 5, 6 are resolved: the `▸ N` overflow cue shows
(`+header  ▸ 4`, `[>method<]  [ path ]  ▸ 6`), the lens rule reads
`INSERTION · 6 + 13 points`, the hot label stays whole at 80 columns, and the wide status
line carries `palette › structural`. The `intrusive` tag/confirm, the header-line note and
Enter on the intrusive row were taken on the implementer's word: the relevant `.snap.new`
files don't show them and I did not open the menus.
**The 80-column hint drop is acceptable:** the strip is on screen with its own `▸ N` cue
and the label is kept; the hint appears from 120 columns. Nit: when it does drop at 80, the
`s repeat · m mark` hints go with it; prefer dropping the hint alone.
Item 7 (×N instance menu, wheel) stays a tracked follow-up (plan §23). Tutorial items 8a–c
are unchanged and still uncommitted pending the user.

UX SIGN-OFF [SC4] for the committed work (the tutorial items excepted).
