# UX spec: layered insertion points (SC7)

Status: spec, 2026-12-07. Milestone SC7 of `docs/design/scanner-checks-plan.md` (§3, §8).
Engine baseline: `docs/design/scanner-checks-sc7-baseline.md` (defaults 1-8, 15).
Extends the reveal (M6, `menu-layout.md` §4) and the strip of `insertion-structural.md`
(SC4); scan parameters in `scanner-params.md`. Keys are action ids only; any suggested
chord goes to `keybindings.md` §3.11 (no default chosen here).

## 1. What this is

SC7 detectors find points *inside* a value whose bytes are encoded: a field of JSON in
`cookie=base64(json)` (`prefs>lang`), a JWT claim (`sub`, `header.alg`), a GraphQL
argument literal (`user.id`). The engine returns them as **layered** points
(`Encoding::Chain`): each one's span is the whole **carrier** value it rebuilds, so it
overlaps the carrier's ordinary point and its sibling layered points. Painting them in the
text would bracket the same bytes several times, so (as in SC4) they get their own strip
row and the editor keeps showing the carrier. XML, multipart-metadata and plain plugin
points do not overlap and are **ordinary points**: painted like any value point, no new
UI.

## 2. The Inside strip

A second strip line, directly under the Structural strip (or in its place when the
message has no structural points), drawn only while insertion mode is on and at least one
layered point exists:

```
 Inside  prefs>lang  prefs>theme  header.alg  sub  exp  user.id
```

- One chip per layered point, labelled with the point's **name** (the baseline's
  `<carrier>><inner>`, claim key, `header.<key>`, `<field>.<arg>`), in request order.
- The strip is the same component as the Structural strip (hot chip, `[+]` when marked,
  hover, click, wheel); only the label word differs. Exactly one hot cue on screen across
  editor, Structural and Inside (U0).
- **Editor highlight of the hot layered point:** the carrier's outer span gets the hot
  `OverlayKind::Candidate` treatment (the same cells the carrier's ordinary point uses);
  no overlay is stored and no byte changes (rule 2). The strip chip is what tells *which*
  inner point is hot; the outer span never claims a position inside encoded bytes.
- A carrier with no ordinary point (a JWT in `Authorization: Bearer`) still highlights its
  value span in the same way.
- **Give-way** (80×24 and narrower): chips drop whole from the right, then a final chip
  `+N more` counts them (click or the jump action opens a menu of all, rows named by
  point, carrier right-aligned). The label `Inside` goes before any chip; below the width
  of `Inside ▸ N` the strip is that single item and opens the same menu. The strip costs
  one content row; at 80×24 with both strips the legend keeps its row and the editor loses
  two, so below 12 pane rows the Inside strip wins over the Structural one only when the
  user has a layered point hot, else it collapses to `Inside ▸ N`.
- **Over cap:** the engine stops at 256 points per detector per request
  (`MAX_DETECTED_POINTS`); the strip shows what exists and the end chip reads `capped
  256` (muted); the legend of the strip label says `first 256 of this request`. Counts in
  the pane rule use `99+` above 99.
- Keyboard: `insertion.next` / `insertion.prev` walk value points, then Structural chips,
  then Inside chips, then wrap, so nothing needs a new key. New action `insertion.inside`
  jumps to the Inside strip (first chip, or the last hot one) and back; chord:
  §3.11, none chosen. Mouse: hover makes a chip hot, click or right-click opens the
  dropdown, wheel steps; clicking the `Inside` label opens the all-points menu.

## 3. Legend and selection

The legend names the hot point as its taxonomy label, its name and the **decoded path**
joined by `›`, then one muted clause for what Enter does:

| Point | Legend |
|---|---|
| nested | `cookie.value prefs › base64 › json › lang · rebuilds prefs on send` |
| two levels | `param.value c › url › base64 › json › inner › x · rebuilds c on send` |
| JWT claim | `jwt.claim sub › base64url › json › sub · keeps header and signature` |
| JWT header | `jwt.claim header.alg › base64url › json › alg · keeps claims and signature` |
| GraphQL | `graphql.field user.id › json › graphql › user(id) · escaped for both layers` |

- The path always starts at the carrier (taxonomy label + carrier name) and ends at the
  inner point's name; the layers in between are the `ChainEncoding::layers` ids, at most
  three. The label never drops; the clause drops first, then middle layers collapse to
  `…` (`cookie.value prefs › … › lang`) when the pane is narrow.
- **Selection:** a layered point has no selectable bytes in the text. `Enter` opens the
  dropdown; a selection made in the editor is unchanged and picks value points only. The
  decoded value shows in the legend (first 40 cells, `…`, control characters as visible
  escapes) so the user sees what the inner point currently holds; non-UTF-8 inner bytes
  show as `\xNN`.
- **Marks:** `insertion.mark` works as on other points. A mark set containing two layered
  points of the *same carrier* is allowed for non-sequence checks only when the check
  accepts multi-point (otherwise the M6 refusal with a reason applies); layered points of
  different carriers never conflict.
- **Plugin attribution:** a point from a plugin detector ends the legend with
  `· plugin <id>` (muted) and its chip has a trailing `ᵖ` (`p` in `none`/16-colour
  fallback); a built-in point carries no mark. The dropdown's first muted line says
  `point from plugin <id> · built-in detectors found nothing here`. When a plugin point
  overlapped a built-in one it is not shown (built-in wins, QA-2802); nothing says so in
  the strip, the Settings › Extensions row for the plugin lists `N points dropped (overlap)`
  for the session.

## 4. The dropdown join

Same popup as M6 §4.5. Rules for layered points:

1. **Checks are those of the carrier's context** (baseline default 2): a nested point at
   `cookie.value` offers exactly the checks offered at `cookie.value`; at `param.value`,
   those; a JWT claim offers `jwt.claim` checks; a GraphQL argument offers `graphql.field`
   checks. Never both layered and ordinary lists merged.
2. A muted line under the section header names the layers: `payload goes inside base64 ›
   json` (the user must know the check's payload is encoded for them, not typed encoded).
3. No match: `no checks for cookie.value inside base64 › json`, never empty.
4. Intrusive checks follow SC4 §5.3 unchanged (disabled row while off, confirm with
   Cancel default when on). Document checks (GraphQL introspection and the like) are
   offered at the document carrier, not at a `graphql.field` chip (baseline default 12).
5. The SC5 params form, scope gate, scan confirm and recipe suffix are unchanged.
6. **Send to Ritual / Add point to Ritual** are offered (see §5). `Transmute value` acts
   on the decoded inner value, shown in its preview; `Insert Canary` is offered and the
   canary is the payload placed inside the layers.
7. `Pivot on value` is offered only for a layered point whose decoded value is a
   non-empty UTF-8 string.

## 5. Ritual

Core can already place payloads in a chain point (it re-encodes every layer, byte exact),
so Ritual may take them. **Recommendation: yes this milestone, but only by explicit
choice, never by Auto.**

- **Auto points** marks ordinary points only (plus plain plugin points, now merged in).
  Layered points overlap the carrier, and rule 7 forbids two points over the same bytes,
  so Auto never places them. Toast: `Marked 7 positions · 4 inside encoded values (send
  from the reveal)` (the second clause only when layered points exist; same toast style
  as §10 of `ritual.md`).
- **Send to Ritual with this point** / **Add point to Ritual** from the reveal dropdown
  adds the one layered point. If it overlaps a point already in the tab (the carrier from
  Auto), it **replaces** that point and the toast says so: `Ritual #3 · replaced cookie
  prefs with prefs>lang`. Replacing is one undo step. Two layered points of one carrier
  are refused with the existing `Not added · overlaps another point`, because Ritual's
  points are non-overlapping.
- **Positions list:** a layered row reads `n name kind · encoding`, as today, with the
  chain as the encoding: `2 prefs>lang  cookie.value · base64›json`; the template editor
  paints the carrier's span with the ordinary point overlay (the outer span highlights).
  Enter on the row selects the carrier span in the template (as for any point); the
  status line clarifies `layered point: payloads go inside base64 › json`.
- **Payload processing** (encode/hash steps of the payload set) runs on the payload
  first; the layers wrap the result. The Positions editing row shows the layers as
  read-only (`encoding: base64 › json (fixed)`); the user cannot reorder them.
- **Editing the template** over a carrier span: the point follows edits as today; if an
  edit makes the carrier undecodable, the point turns `stale` (muted, `!` on the row,
  "carrier changed · re-add") and the attack refuses to start with `1 position is stale`
  (the same pre-flight as an out-of-range point). It never sends a half-built carrier.
- **Plugin points** appear in Ritual like built-in ones, with `ᵖ` and `plugin <id>` in the
  row's detail line.
- **Not this milestone:** Ritual does not run `[[check.pair]]` or scan checks; layered
  points do not appear in Ritual's Auto menu per family; a "list all layered points"
  dialog is out of scope (the reveal strip is the list).

## 6. Fallbacks

- **80×24:** §2 give-way; the strip is one row, the Structural strip yields first (its
  `+N more` form) when both do not fit. Pane content is never reflowed.
- **16-colour:** hot chip reverse video; the outer span underlined; plugin chips `p`;
  marked `[+]`.
- **`none`:** chips `[ prefs>lang ]`, hot `[>prefs>lang<]`, marked `[+]`, plugin `[ x p ]`;
  the legend carries label, path and clause, so nothing depends on colour, underline or
  the `›` glyph (ASCII `>` is used when the glyph set is ASCII; the path still reads
  `cookie.value prefs > base64 > json > lang`).
- Tokens, semantic only: chips `text`; `Inside`, `+N more`, `capped` `text_muted`; hot fill
  `insertion` (background) with `text`; plugin mark `accent`; stale `warn`.

## 7. Empty and edge states

- No layered points (every request without an encoded value): no strip, no toast.
- A carrier whose decode fails or is not a recognised blob (a lookalike: base64 of text,
  a number, binary, a JWE): no point is made, so no chip; nothing is claimed.
- Response panes and read-only hosts without points: no strip; read-only host with points:
  strip drawn, dropdown offers scan and send-to rows only.
- Message edited after the reveal: a layered point whose carrier changed is dropped from
  marks with the existing stale-point toast.
- Nesting past 3 levels: the deepest level is not offered; the legend of the deepest point
  has no clause about more (the engine caps silently, so the UI says nothing).
- A panicking or out-of-bounds plugin point is simply absent; the Extensions row shows
  the fault as today.

## 8. Discoverability

Palette and `?` help list `insertion.inside` (and the walk) from the live keymap; in the
mode the status line adds `{insertion.inside} inside` when the strip exists. The
`Inside` label is a click target. Apprentice `list_insertion_points` returns layered
points with `layered: true` and the path string, read-only (same as SC4 §9 item 7).

## 9. Open points (recommendation first)

1. **Strip per kind or one `Inside` strip?** One; grouping by carrier is shown in the
   all-points menu, not the strip.
2. **Ritual placement this milestone:** yes, explicit only (§5); Auto stays ordinary.
3. **Offer `reflected-input` at plain `cookie.value`** (baseline default 2) is an engine
   question; UX asks that, if added, the dropdown line in §4.2 still names the layers.
4. **Replace-on-add in Ritual** versus refuse: recommend replace with undo.
5. **Plugin-dropped-point counter:** nice to have; skip if it costs state plumbing.

## Tutorial checklist
- Main tutorial:  none: layered points need a request with an encoded value that the demo shop's three planted leads do not use; the Insertion points chapter already teaches the strip pattern (`insertion-structural.md`), and this strip is the same component.
- First visit:    Insertion points (first time an Inside strip is drawn): the Inside row and what its chips are · a chip's legend shows the decoded path · the checks are those of the carrier, with the layers named
- Live tip:       first reveal on a request with a base64 cookie holding JSON -> `This cookie holds JSON inside base64. The Inside row lists its fields, and a scan fills in the encoding for you. {insertion.inside} jumps there.` (harmless: moves the cursor; at most three showings; `tip.dismiss_forever` applies)
- Practice:       none: the demo shop has no encoded-value request yet; add the task when the shop serves a `prefs` cookie (follow-up with the demo-shop change).
- Last card/help: `insertion.inside` — jumps between the value points and the Inside row (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the build item adds the first-visit tour and the tip; the tutorial test must find the Inside label hit target)

Build status (SC7 TUI pass, 2026-12-08): the Inside strip (same give-way as the Structural
strip, `+N more` and the label opening the all-points menu `insertion.inside_points`,
compact `Inside ▸ N` in the narrow lens, `capped 256`, `ᵖ`/`p` plugin marks, `none` and
16-colour forms), `insertion.inside` (palette only, no chord), `region:inside strip`, the
legend path (clause drops first, then middle layers collapse to `…`; the status line
carries the full path for a layered hot point), the dropdown's muted `payload goes inside …`
line, `point from plugin <id> · …` and `· plugin <id>` in the legend, and the Ritual rows
`Send to Ritual with this point` / `Add point to Ritual` (layered points only this pass).
Ritual: Auto counts layered points in its toast, an add replaces overlapped ordinary points
(one undo step via Undo in Positions), a second layered point of one carrier is refused, a
carrier changed under a layered point turns it stale (`! carrier changed · re-add`) and
Start refuses (`1 position is stale`). Tutorial: tour `insertion-inside`, tip
`inside-strip` (`layered-reveal`), last-card row `insertion.inside`. Discovery in the
reveal now runs every detector (hexe's and the plugins'; core
`discover_all_points_with_builtins`). Not built: the "below 12 pane rows" Inside/Structural
priority rule, the Extensions `N points dropped (overlap)` counter, `Transmute value` /
`Insert Canary` / `Pivot on value` for layered points, Ritual rows for ordinary points,
Apprentice `layered: true`, the Positions editing row's `encoding: … (fixed)` text.

## UX review (SC7)

Reviewed 2026-12-08 against `insertion_inside_strip_*` (80x24 classic, give-way, none, c16, lens, 120x40), `tutorial_last_*`, `insertion__*` captures, `tools/insertion/mod.rs::layered_legend`, `assets/tutorial/{tips,chapters}.toml`. Read-only; no run.

What matches the spec: one Inside strip under Structural; Structural yields first (`Structural ▸ 6` while Inside keeps chips at 80x24); `+N more` end chip; lens narrow `Inside ▸ 2`; none-mode chips `[>prefs>lang<] [+]` with ASCII `>` path and `...` collapse; status line names the decoded path; plugin text `· plugin <id>`; one hot cue; last-card row shortened to `inside encoded values`; the clause-first order in code (`fits(&full, "")`, clause added only if it fits).

### Narrow-legend question (QA-2805): is dropping the clause at 120 cols intended?
Yes, it is what §3 says (the clause drops first), and the code now does that in the right order: the path stays whole and only the clause goes. But at 120 cols (the common width; request pane 58 cells) `jwt.claim sub › base64url › json › sub` is 37 cells and `· keeps header and signature` makes 66, so the clause is never seen on the widths users mostly have. The clause is the only place that says the signature is kept and the carrier is rebuilt. Not a bug; see S1.

### Must-fix
None.

### Should-fix
1. **S1: keep the clause reachable when it drops.** Cut it with `…` to fit (`· keeps header and sig…`) when at least ~12 cells remain, else drop it whole; and put the full clause in the dropdown's muted layers line (`payload goes inside base64url › json · keeps header and signature`). Today a narrow user sees neither.
2. **S2: the tip lost its meaning.** `Inside row: fields of an encoded value · {insertion.inside}` no longer says a scan fills in the encoding for you (the checklist's point). Fine at 80 columns only if `short` is the one-line form and `text` keeps the second clause on wider terminals; the test allows `short`.
3. **S3: none-mode path collapse.** At 38 cells the none legend reads `cookie.value prefs > ... > lang  =en`; the decoded value `=en` is kept while the layers are collapsed. Prefer dropping the value before collapsing layers, since the layers are what §3 calls the point of the legend.
4. **S4: give-way snapshot has 30 points and 18 hidden chips** but no snapshot of the end chip `capped 256`; add one so the over-cap text is pinned.

### Sign-off
UX SIGN-OFF [SC7] with the four should-fixes as follow-ups (QA-2805 closed as intended, S1 raised in its place). Tutorial checklist: first-visit, tip and last-card row are built; main tutorial and practice stay `none` as specified.
