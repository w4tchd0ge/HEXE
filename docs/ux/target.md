# Target spec: Site map and Scope (G1, B6 UI)

Owner: ux-engineer. Status: **UX SIGN-OFF [G1] at `a7407be`** (§14).
The first review at `7223e26` requested T1–T15 (§13); the fix round
(`c1b4e63`, `8b4ae14`, `6a01b31`) built them, and this text now
describes the build. A **(Tn)** tag points to the §13 request that
shaped a passage. Items folded into later work are listed in §13
(16–21) and §14. It follows `interaction.md`,
`shell.md`, `proxy-history.md` and `theme.md`, and only records what is
specific to Target.

Evidence: the snapshots in `crates/hexe-tui/src/tools/target/snapshots/`
(site map and scope at 80×24 and 120×40, empty, scope empty, rule form,
import prompt, hostile), `tools/target/tests.rs`, and the real binary in
a pty at 80×24, 80×16, 79×16, 60×16 and 200×60. Traffic was curl
through the proxy to the local `b7_origin.py`, with temp data and config
directories.

## 1. What it is

This is the Target tool. The **site map** shows every origin and path
seen in the history as a tree, with the requests under the selected
item. The **scope** is the include and exclude rules that decide what
counts as "in scope" for intercept, the history and site-map filters,
and tools.

```
 Site map   Scope 1                                              ← strip (§2)
┏ ▸ Site map · 3 hosts ━━━━━━━━┓┌ Contents · 1 request ─────────────────┐
┃ / filter…              scope ┃│ 2xx · json · ?id ?page                │ ← aggregates
┃    ▶ https://cdn.test      1 ┃│    #▲ Method URL        Status Length │ ← header (click sorts)
┃  ○ ▼ https://shop.test     5 ┃│ ▸   2 GET    /api/user… 200       512 │
┃  ●   ▼ api                 2 ┃└───────────────────────────────────────┘
┃  ●       login             1 ┃┌ Request · 69 B ───────────────────────┐
┃ ▸●       users?            1 ┃│ GET /api/users?id=1&page=2 HTTP/1.1   │
┃        missing             1 ┃└─ Ln 1, Col 1 · 0/69 B ─ read-only ────┘
┃      ▶ static              1 ┃┌ Response · 200 · 89 B ────────────────┐
┗━ ● in scope · ○ partly ━━━━━━┛└───────────────────────────────────────┘
```

## 2. Views and layout

- A one-row strip (`shell.md` §2.1 style) picks the view: ` Site map `,
  ` Services N ` (S2, §15; N is the number of scanned hosts) or
  ` Scope N `, where N is the number of rules; counts are left out at 0.
  All labels are buttons. In the palette they are `Target: Show site
  map`, `Show services` and `Show scope rules` (Navigation). A scope action that opens
  the rule form, the import or export prompt, or runs toggle or remove
  from the site map switches to the Scope view first.
- **Site map** panes, in reading and Tab order: **Site map** (the tree),
  **Contents**, **Request**, **Response**.
  - **≥ 80 columns:** the tree takes the left 40 %. The right 60 % holds
    Contents (45 %) above the two message panes. The message panes sit
    side by side when the right column is at least 80 cells wide (about
    200 columns) and are stacked otherwise.
  - **Message deck (T5).** Stacked Request and Response panes
    merge into **one pane slot** whenever either would get fewer than 4
    content rows. At 80×24 each gets 4 rows, so they stay apart. At
    80×16 they would get 1 row each, so they merge. The slot's title
    names both panes, ` Request · 69 B │ Response · 200 ` . The shown
    pane's title is in the pane title style and the other is `text_muted`.
    Each title is a click target that shows (and focuses) its pane.
    Focus order does not change: Tab from Request goes to Response, and
    the slot shows whichever of the two is focused. When neither is
    focused it shows the last one that was. `Enter` in Contents still
    focuses Request.
  - **Below 80 columns (T5)** the screen is two slots: the tree
    on top (45 %) and a **detail deck** below (55 %) that holds
    Contents, Request and Response in that order, with titles
    ` Contents · 5 │ Request │ Response `. Tab still cycles through all
    four panes. At 60×16 the tree keeps 3 item rows under its filter row
    and the shown detail pane 5 content rows (snapshot
    `target_site_map_deck_60x16`). Deck titles shrink in steps: all
    full, then the shown one full and the others bare, then all bare.
  - The deck is a `PaneSet` capability (a slot that shows one of N panes,
    with clickable titles), not Target-only code (`tools/deck.rs`). Proxy and Oracle
    adopt it in their own items (§13 #21). This settles the question
    `proxy-history.md` §2 left open for D1.
- **Scope** is one pane, **Scope**, with a toolbar row inside it.

## 3. Site map tree

### 3.1 Shape (core `hexe_core::sitemap`)

- Roots are origins, `scheme://host[:port]`. The host is lower-cased,
  the default port is left out and IPv6 hosts are in brackets. Roots
  sort by host, then port, then scheme. Hosts sort IPv4 addresses
  first, numerically (`127.10.5.5`, `127.10.5.50`, `127.10.9.1`), then
  IPv6 addresses, numerically, then names as text (G1+).
- Below an origin, each `/` segment is an item, sorted by label. Query
  strings never create items. Their parameter names are collected on the
  item for their path and shown in Contents (§4). A directory index
  (`/a/`) is the child `/` of `a`. A bare path (`OPTIONS *`) is one
  item.
- Labels are the stored URL text, not decoded. They are escaped for
  display like every traffic cell: controls, bidi and zero-width
  characters become `·` (`proxy-history.md` §3.1, hostile snapshot
  approved). An empty segment shows as a muted `/`.
- Bounds: 200 000 items (and 32 MiB of labels) for the map; 1 KiB per
  label and 64 levels for one path. Past a bound, the request still
  counts at the deepest item that exists. A full map stops growing and
  the bottom border adds `Truncated at N items` (`warn`); a path that
  was too deep or long is cut on its own, the rest of the map is
  complete, and the border adds `Long paths cut` (`text_muted`)
  (QA-63).

### 3.2 Rows

`{▸}{mark} {indent}{arrow} {label}{?}   {count}`

| Part | Meaning | Style |
|---|---|---|
| `▸` | the selected row | `accent` bold; the row uses `selection` |
| mark | `●` the item's own path is in scope; `○` only something below it is | `ok`. Hidden while no rule is enabled (T1); an exclude alone shows them |
| arrow | `▶` collapsed, `▼` expanded, blank for a leaf | `text_muted`; a click on it toggles |
| label | the item; origin labels are bold | out-of-scope items are `text_muted` (only while marks show) |
| `?` | the path has query parameters | `text_muted` |
| count | requests at or below the item | `text_muted`, right-aligned |

Indent is 2 cells per level, capped at a third of the pane. Labels are
cut with `…`. The count is never cut.

**Bottom border (T6)**: the scope part first, then a bound note after
` · ` when it fits (QA-63: the note never hides the legend). The note
falls back to its short form, then is dropped.

| Situation | Copy | Style |
|---|---|---|
| no enabled rule | `No rules · all in scope` | `text_muted` |
| marks showing | `● in scope · ○ partly` (the legend; dropped below 24 cells) | glyphs `ok`, words `text_muted` |
| map full (cap or label budget) | `Truncated at N items` / `Map full` | `warn` |
| a path too deep or long | `Long paths cut` / `Paths cut` | `text_muted` |

### 3.3 Keys and mouse

Chain: `global > target > sitemap > list` (`text_input` is added while
the filter is open).

| Capability | Keyboard | Mouse |
|---|---|---|
| move | `↑↓ j k PgUp PgDn Home End g G` | click a row |
| expand, or go to the first child | `→`, `l` | click `▶` |
| collapse, or go to the parent | `←`, `h` | click `▼` |
| toggle | `Enter` | double-click a row |
| expand everything below | `*` (at most 20 000 items; a toast says when it stops short) | menu |
| collapse the whole map | palette, menu | menu |
| filter | `/` (§3.4) | click the filter text |
| filter chips | palette; `x` clears | click a chip |
| scroll | (the selection moves) | wheel; never moves the selection |
| add to scope / exclude from scope | `a` / `e` (§5) | menu |
| undo the last scope change | `u` (T3) | menu: `Undo scope change` |

`h`/`l` and `j`/`k` are approved. They sit in `[sitemap]`/`[list]`, so
history's `h` (highlight) does not collide; a tree is where vim users
expect them. `*` is the common tree convention and is approved.

Expansion and the selection are remembered by origin and path, so they
survive a rebuild of the map. With nothing selected, the first `↓`
selects the first row and the first `↑` selects the last.

### 3.4 Filter bar

Row 1 of the tree pane uses the same pattern as the history filter bar
(`proxy-history.md` §4):
- idle: `/ filter…`
- open: `Filter: text` with a caret, and the muted placeholder `host or
  path` while the text is empty (T13).
- closed with text: `Filter: text`

Enter keeps the text. Esc restores the text the field opened with. Blur
keeps the text. The text matches item labels case-insensitively. A match
shows with every item above it (expanded automatically) and everything
below it.

Chips are right-aligned and dropped from the right when the text would
keep fewer than 14 cells:
- `scope`: only in-scope items and the items above them.
- `hide:404`: hides items whose every request got a 404.
- `hide:static`: hides items whose every response is an image, font,
  CSS, script or media file.
- `clear`: shown while any filter is active.

Chip style is the same as in the history. **(T14)** Turning
`scope` on while no rule is enabled changes nothing on screen, so it
toasts `No scope rules · every item stays` (Info). The history chip does
the same (§10).

No match: `No matching items` / `N hosts hidden by the filter` /
`{nav.search} edit · {target.filter.clear} clear filters`. Approved.

### 3.5 States

| Situation | Copy |
|---|---|
| empty history (T12) | `No hosts yet` / `Browse through {proxy.listener}` / `Hosts and paths appear here`. A line that does not fit with a 1-cell gutter on each side breaks before the listener: `Browse through` / `127.0.0.1:8080` (at 80×24 the inner width is 30; §14 #3, done). Contents says `No hosts yet` too (§14 #4, done). |
| first build running | `Loading site map…` |
| build failed | `Site map unavailable` / the error |

Title: `Site map`, `Site map · 1 host`, `Site map · N hosts`.

### 3.6 Live updates

The engine builds the map from the whole history when it attaches, and
again after deletes, a clear or lost notices. The build is paged and runs
off the UI thread. New rows are added as they are recorded, and the rows
on screen refresh at most every 100 ms. Scope changes re-mark the items
at once; the engine re-marks large maps.

## 4. Contents and messages

- **Contents** lists the history rows at or below the selected item (its
  origin and path prefix). It uses the HTTP history table: the same row
  style, selection, sorting (click a header; `#` sorts ascending first)
  and virtual paging. Columns are `# Method URL Status`, then `Length`,
  `MIME` and `Took` while they fit. URL takes the rest. The title is
  `Contents · N requests`. Contents re-queries 150 ms after the
  selection settles.
- Row 1 shows the item's aggregates: status classes (`2xx` in `ok`, `3xx`
  in `info`, `4xx` in `warn`, `5xx` and `err` in `danger`), MIME kinds
  (muted), and the query parameter names of the item's own requests
  (`?id ?page`, then `…` past 32).
- States: `No hosts yet` while the map is empty; `No item selected` /
  `Select a host or path in Site map`; `Loading…`; `No requests here`.
- **Request** and **Response** are read-only editors of the selected row,
  exactly as in Proxy › HTTP history (`proxy-history.md` §7–8: titles,
  border status, the 256 KiB view limit). Empty: `No request selected` /
  `Select one in Contents`.
- Keys: the list keys. `Enter` or a double click focuses Request. `/`
  opens the site map filter. `Ctrl+R`, `Alt+I`, and Copy URL / as curl /
  as HTTP request act on the selected row from Contents, Request and
  Response. From the tree, Copy URL copies the item's URL.
- **Q5, decided (fold, §13 #17):** Contents follows the **chips**
  (`scope`, `hide:404`, `hide:static`), each applied per row (in-scope
  URL, status 404, static MIME). It does not follow the **text**: the
  text matches item labels, and every row under a matching item is
  relevant. While a chip hides rows, the title reads `Contents · 3 of 5
  requests`. Today an item shown under `hide:404` can list 404 rows,
  which contradicts the tree.

## 5. Scope from the site map

### 5.1 Items

| Item | What it adds | Notes |
|---|---|---|
| Add to scope (`a`) | include: the item's protocol, host and port, and the item's path **with everything below it** but no sibling that shares the prefix (`/api` takes `/api/users`, not `/api-internal`). It is stored as the regex `re:/api(/.*)?` and the rule list shows it as `/api (subtree)`. For an origin: protocol, host and port | Already in scope by **any** enabled rule, including a broader one: nothing is added, and the toast says `Already in scope · {what}` (Info, no undo suffix) (T9). A disabled identical rule is re-enabled. Paths are compared by the rule's shape: only an any-path, prefix or subtree rule can cover; a hand-written regex never does, even when it matches the item (§14 #1, G1+). An item an enabled exclude takes out adds nothing either (the exclude wins): `Excluded by a rule · remove it first` (Info) (QA-60). |
| Add host to scope | include: the host, with any protocol, port and path | as above |
| Exclude from scope (`e`) | exclude: the item's plain path prefix (`/api` also takes `/api-internal`: wider is the safe side for an exclude) | already excluded by any rule: `Already excluded · {what}` |
| Exclude host from scope | exclude: the host | |
| Remove from scope… | removes the include rules that Add to scope (and, on an origin, Add host to scope) would have created for this item | destructive dialog `Remove N scope rules?`, Cancel is the default. In the menu, the row is **disabled** with a reason when there is nothing to remove: `no rule` or `broader rule` (T16, built in this round). From the palette it toasts as built: `No rule adds this item`, or `Included by a broader rule · exclude it`. |

The item menu (right click, `Alt+M`) lists these, then `Undo scope
change` (disabled, `nothing to undo`, when the stack is empty)
(T3), then Copy URL, then Expand everything below and
Collapse the whole site map. Mnemonics are approved: two rows start with
`a` and two with `e`, so those letters jump and never run.

### 5.2 Why single keys, and what makes them safe (decided)

`a` and `e` change what tools may hit and what intercept and the scope
filters see. They are **reversible and send nothing**, so
`interaction.md` §3 rule 5 (destructive actions never on a bare key)
does not forbid them. A confirm on every press would make the most
common Target gesture tedious. Comparable tools add to scope from a menu
with no confirm. The risk is a stray `a` on the wrong row, such as a
third-party CDN origin. That risk is handled with visibility and undo,
plus one confirm at the moment the meaning of scope flips
(`interaction.md` §3 rule 8, added by this review):

1. **The first include confirms (T2).** When no include rule is
   enabled, every URL counts as in scope. The first include flips that
   to "only this". If Add to scope or Add host to scope would create the
   first enabled include rule, a **non-destructive** dialog opens first:

   ```
   ┏ Start the target scope? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
   ┃                                                          ┃
   ┃        Only 127.0.0.1:42333/404 will be in scope         ┃  ← text
   ┃     Intercept and the scope filters follow it at once    ┃  ← text
   ┃          Tools may run there without asking              ┃  ← text
   ┃            Enter or A adds it · Esc cancels              ┃  ← text_muted
   ┃                                                          ┃
   ┃              [ Add to scope ]   [ Cancel ]               ┃
   ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
   ```

   The accent style is used, the default button is the affirmative one,
   and the trigger chord again (`a a`) or `y` confirms (`shell.md` §8).
   The key line names the live chord of `target.scope.include`; with no
   deliverable chord it reads `Enter or Y adds it · Esc cancels`.
   `{what}` follows the toast rule below (no scheme). It asks again
   whenever the includes are all gone or disabled.
   The rule form and import are deliberate, so they do not ask. Comparable
   tools ask a one-time question at the same moment, which is precedent for
   this.
2. **(T3) Every scope change can be undone.** `Undo scope change`
   (`target.scope.undo`, category Target, `u` in `[sitemap]` and
   `[scope]`, also in both menus) restores the scope as it was before
   the last change made in Target: tree add or exclude, remove, rule
   toggle, edit, add, remove, and import. The stack is session-only, 50
   deep, with no redo. The restored scope is applied and saved like any
   other change. Toast `Scope change undone` (Info); with an empty stack,
   `Nothing to undo`.
3. **(T3) Toasts name the change and the undo key**, each 44
   cells or fewer including the level glyph. `{what}` is
   `host[:port]/path` without the scheme, cut with `…`. A unit test
   renders every template at its widest and holds it to 44 cells.

   | When | Toast | Level |
   |---|---|---|
   | Add to scope / Add host | `In scope · {what ≤ 20} · u undoes` | Success |
   | Exclude / Exclude host | `Excluded · {what ≤ 20} · u undoes` | Success |
   | already covered | `Already in scope · {what ≤ 23}` / `Already excluded · {what ≤ 23}` | Info |
   | add on an excluded item | `Excluded by a rule · remove it first` | Info |
   | remove (tree or list) | `Removed N scope rule(s) · u undoes` | Success |
   | toggle | `Scope rule disabled · u undoes` / `enabled` | Info |
   | form save | `Include rule saved · u undoes` / `Exclude rule saved · …` | Success |
   | import | `Imported N scope rules · u undoes` / `Nothing new to import` | Success / Info |
   | undo | `Scope change undone` / `Nothing to undo` | Info |

   `u` is the live label of `target.scope.undo`. If it is unbound in the
   pane's chain, or the toast would pass 44 cells with it, the
   `· u undoes` suffix is dropped.
4. The `●`/`○` marks and the bottom-border legend (§3.2) show the result
   on the row itself. A stray `a` is visible where it happened.

## 6. Scope view

### 6.1 The rule list

```
┏ ▸ Scope · 3 include · 1 exclude ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ + Include  + Exclude  Edit  Remove  Import…  Export…                       ┃ ← toolbar (buttons)
┃                                                                            ┃
┃ Include (3)                                                                ┃
┃   [x] *.shop.test /api                                                     ┃
┃ ▸ [x] https 10.0.0.0/8 port 443,8443                                       ┃
┃   [ ] staging.shop.test  # staging, ask Ana first                          ┃ ← disabled: muted
┃                                                                            ┃
┃ Exclude (1)                                                                ┃
┃   [x] any host /logout                                                     ┃
┗━ Saved to ~/.local/state/hexe/projects/default/scope.toml ━━━━━━━━━━━━━━━━┛
```

- Each rule takes one line: `[x]` or `[ ]`, then only the constraints it
  has (protocol, host or `any host`, `port …`, path), then `# comment`
  when there is room. Approved. A path made by Add to scope reads as the
  item, `/api (subtree)`; the rule form shows the stored regex.
- **Excludes always apply (T1, decided).** With no enabled include
  rule, everything that no enabled exclude rule matches is in scope. One
  core helper, `Scope::in_scope_or_everything`, serves the three "empty
  means everything" sites: `EmptyMeansEverything` (intercept),
  `history::schema` `hexe_in_scope`, and `sitemap::ScopeView`; a
  regression test checks them against each other over a rules × URLs
  matrix. Tools are unchanged: they deny what an exclude takes out, and
  with no include they still ask. `CONFIG.md` (Scope) says the same. The
  view states the rule rather than warning about it:
  - no include rule at all: under `Include (0)`, `None · everything not
    excluded is in scope` (`text_muted`)
  - include rules exist but all are disabled: `! All disabled · everything
    not excluded is in scope` (`warn`). This is a surprising state, so it
    gets the non-colour `!`.
- With no rules at all (CQ-4, 2026-11-29: the old first line, `No scope
  rules · everything counts as in scope`, was true only for the proxy
  side): `No scope rules` / `The proxy, intercept, filters and Recast
  take every host` / `Ritual, Quick Cast and tools ask before each run` / `Scanner
  checks and the Apprentice need an include rule` /
  `{target.rule.add_include} adds one · or use Add to scope in Site map`.
- The bottom border shows where the rules are saved. Approved.
- **(T10)** When the view shows rules and none is selected (on first
  open), the first rule is selected. Space, Del and the toolbar's
  Edit/Remove work at once, and their hints are honest. A click on a
  rule's `[x]`/`[ ]` toggles that rule and selects it.

| Capability | Keyboard (`scope` context) | Mouse |
|---|---|---|
| select | list keys | click |
| add include / exclude rule | `a` / `e` | toolbar `+ Include` / `+ Exclude`, menu |
| edit | `Enter`, `F2` | double-click, toolbar `Edit`, menu |
| enable or disable | `Space` | click the `[x]` box (T10), menu |
| remove (asks; `Del` again or `y` removes) | `Del` | toolbar `Remove`, menu |
| undo the last scope change | `u` (T3) | menu |
| import / export | palette, menu | toolbar `Import…` / `Export…` |

Toolbar buttons that need a selected rule are muted and inert when none
is selected. Approved.

**Remove dialog copy (T15).** The consequence line names the
effect in place of `Traffic it matched changes scope at once`:
- include: `Its URLs leave scope at once`
- exclude: `Its URLs come back into scope at once`

The rest is approved: the rule line, `Del or Y removes · Esc keeps it`,
and Cancel as the default.

### 6.2 The rule form

This is a modal drawn by Target, like Recast's rename. Its chain is
`global > target > text_input`, and its title is `Add include rule` or
`Edit exclude rule`:

```
┏ Edit include rule ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                              ┃
┃  Protocol  ‹ https ›                                         ┃
┃  Host      10.0.0.0/8                                        ┃
┃  Port      443,8443                                          ┃
┃  Path      api                                               ┃ ← label in danger when it is the bad field
┃  Comment                                                     ┃
┃                                                              ┃
┃  Path starts with / or re:                                   ┃ ← error (danger) or the field's help (muted)
┃  Enter saves · Tab next field · Esc cancels                  ┃
┃                    [ Save ]   [ Cancel ]                     ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Fields: Protocol (a choice: `←`/`→`/`Space`, or click it again), Host,
  Port, Path, Comment. An empty field means any.
- `Tab`/`Shift+Tab` and `↓`/`↑` move between fields, and a click
  focuses one. `Enter` or `[ Save ]` validates. On an error, the first
  bad field gets focus, its label turns `danger`, the message replaces
  the help line, and the form stays open. `Esc` or `[ Cancel ]`
  discards. Approved.
- **An include rule needs a host (T4).** An untouched form must not
  save `[x] any host`, which would put every host in scope and let tools
  run anywhere without asking. For **include** rules:
  - the Host help reads `Required · name, *.domain, IP, CIDR, re:regex`
  - an empty Host fails with `An include rule needs a host · * means any`
  - `*` is accepted. While Host is `*` (or `re:.*`), the help line is
    replaced by `! Every host is in scope · tools will not ask` in
    `warn`.
  - `*` is shown as `*` when an include rule is edited, so an edit of
    an any-host include saves unchanged.

  Exclude rules keep "empty means any host" (`any host /logout` is the
  common case).
- **Error messages are UI copy, not parser text (T8).** They are
  sentence case, contain no Rust-style `<regex>` placeholders, and fit
  the 58-cell line. The form maps the core error kinds:

  | Field | Message |
  |---|---|
  | Host | `Not a host · use name, *.domain, IP, CIDR or re:` |
  | Port | `Ports are 1-65535 · 443, 80,443 or 8000-8100` |
  | Path | `Path starts with / or re:` |
  | any regex | `Bad regex · {first line of the error, cut}` |

- An edit replaces the rule in place. If the list changed meanwhile, the
  rule is found by value. Toast per §5.2.

### 6.3 Import and export (T7)

A one-field modal titled `Import scope rules` or `Export scope rules`:

```
┏ Import scope rules ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                              ┃
┃  File  ~/scope.toml or a scope .json export                  ┃ ← label + muted placeholder
┃                                                              ┃
┃  TOML, or scope JSON (.json) · ~ is your home                ┃ ← help, or the error (danger)
┃  Enter imports · Esc cancels                                 ┃ ← keys, always shown
┃                   [ Import ]   [ Cancel ]                    ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The field has the label `File` and a muted placeholder. Export is
  **prefilled** with `~/hexe-scope.toml`, so Enter works at once.
- An error replaces the **help** line, never the keys line. Errors are
  mapped to UI copy:

  | Cause | Message |
  |---|---|
  | not found | `No file at {path, cut}` |
  | permission | `Can't read {name} · permission denied` / `Can't write …` |
  | over 1 MiB | `{name} is over 1 MiB · not a scope file?` |
  | not a scope | `Not a scope file · {first parse error, cut}` |
  | export target exists | `{name} exists · choose another name` |

- While the engine works, the help line reads `Working…`. Import
  **adds** the rules that are not already there. Export never replaces
  a file. Toasts per §5.2 and `Exported to {name}`.

## 7. Palette, hints, persistence

- Palette category **Target** holds every item in §3.3, §5 and §6, plus
  `Rebuild site map` and **`Undo scope change`** [T3]. `Show site map` and
  `Show scope rules` are Navigation. A Target action run from another
  tool goes to Target first.
- **Status-bar hints (T11)** (highest priority first, then
  `M-M menu`, then the pinned tail):

  | Pane | Hints |
  |---|---|
  | Site map | `/ filter` · `a include` · `u undo` (only while the undo stack is not empty) · `e exclude` |
  | Site map, filter open | `Esc cancel` |
  | Contents | `/ filter` · `^R Recast` · `M-I Ritual` |
  | Request, Response | `^R Recast` · `M-I Ritual` |
  | Scope, no rules | `a include` · `e exclude` |
  | Scope, rules | `a include` · `e exclude` · `Space toggle` · `Del remove` (these two only with a selected rule, hint rule 6) · `u undo` (as above) |
  | form or prompt open | none (the modal prints its keys) |

  `a scope` becomes `a include`, which is the same verb as the Scope
  view. `Right expand` is dropped (Q6): the `▶` glyph and the arrow keys
  teach expansion, and the cells go to scope actions. Hints give way
  from the right of the table, then `M-M menu`: at 80×24 the site map
  shows `/ filter · a include · e exclude`, the Scope view `a include ·
  e exclude · Space toggle` (`Del remove` gives way; the status context
  shrinks to `Target`), and at 60×16 the site map keeps `/ filter · a
  include`.
- Scope edits apply at once: to intercept's in-scope rule, the HTTP
  history's `scope` chip, the site map, and tools. They are saved to the
  project (`CONFIG.md`, Scope). A broken file at start is moved aside
  with the warning toast `scope.toml unreadable · kept as scope.toml.bad`
  (40 cells, approved).

## 8. Glyphs (Q1, Q2 decided)

- `●` in scope and `○` partly are kept. Filled and hollow is a
  well-known pair, and with no colour the shapes still differ. Showing
  nothing for "partly" would make an origin whose children are in scope
  look out of scope. The legend lives in the bottom border (§3.2) and in
  the help overlay's Target group (J1, §13 #19).
- `▶`/`▼` are kept next to the `▸` selection marker. The marker sits in
  column 1 on the `selection` band, and arrows are indented at least 3
  cells after it, so they never touch. `+`/`-` would read as add/remove
  next to `+ Include` and the scope verbs.

## 9. Q3 and Q4

- **Q3, `a`/`e` in both contexts: keep.** The concept is the same (add
  an include or exclude). In the tree it applies the item's rule; in the
  list it opens a blank rule. The tree's version is the one that commits
  at once, so it gets the undo and first-include safeguards (§5.2).
- **Q4, below 80 columns:** decided as the detail deck (§2, T5).

## 10. Proxy › HTTP history: the `scope` chip (B4 follow-up)

The history filter's `scope` chip is live: the chips read `hide:static
params scope mime:all`. It keeps in-scope rows and re-queries when the
scope changes. Palette: `Toggle history filter: only in scope`.
Approved, with two dependencies:
- It follows the T1 rule. With no include rule, excluded rows are
  hidden while the chip is on.
- T14: turning it on with no enabled rule toasts `No scope rules · every
  row stays` (Info), so a click that changes nothing still answers. The
  site map's chip says `No scope rules · every item stays`. Turning
  either off says nothing.

## 11. Deviations from convention

- Contents follows the site map's chips but not its text (§4); conventional
  tools filter both.
- There is no "Issues" pane next to Contents (that comes with Scanner,
  H1).
- Remove from scope removes rules and never adds an exclude (that is
  Exclude from scope).
- With no include rule, everything not excluded is in scope for
  proxy-side views (T1). Tools still ask.
- URLs a tool found and nothing requested show as `◌` "not requested"
  items (L6, §15.23): their count column reads `◌` and the label is
  muted until a request lands on them.
- The first Add to scope asks once per transition, not once per session
  (§5.2).
- The tree and Contents are built from **every** tool's history rows
  (Proxy, Recast, Ritual); the convention maps the Proxy by default. Decided in
  the G3 review (`logger.md` §10 Q2, #11, fold): one site-map source set
  for the tree and Contents together, default proxy + recast, Ritual
  opt-in, so an attack does not flood the tree. Contents alone must not
  become proxy-only (its counts would disagree with the tree).

## 12. Answers to the implementer's questions (§10 of the as-built draft)

1. `○` partial: keep it, and add the legend (§8, T6).
2. `▶`/`▼` beside `▸`: keep them (§8).
3. `a`/`e` in both contexts: keep them, with undo and the first-include
   confirm (§9, §5.2).
4. Below 80 columns: the detail deck (§2, T5).
5. Contents follows the chips, not the text (§4, #17).
6. `Right expand` vs `l`: neither; the hint is dropped (§7, T11).

## 13. Review at `7223e26`: UX CHANGES REQUESTED [G1]

Fix now (G1):
1. **T1** Excludes always apply: with no enabled include, in scope means
   "not excluded" in intercept, history and site map (one core helper,
   three call sites). Update the Scope-view notes and `CONFIG.md`.
   Regression test: exclude-only scope, `/admin` is out for all three.
2. **T2** A non-destructive confirm before the first enabled include
   from Add to scope / Add host to scope. `a a` / `y` / Enter confirm.
3. **T3** `target.scope.undo` (`u` in `[sitemap]`/`[scope]`, palette,
   both menus), a 50-deep session stack over every Target scope edit,
   and the §5.2 toast table. Add a unit test that renders every
   template with the widest `{what}` and asserts ≤ 44 cells including
   the glyph.
4. **T4** An include rule needs a host. `*` is explicit, shown as `*`,
   and warned about in the form.
5. **T5** The message deck, plus the detail deck below 80 columns.
   Snapshots at 60×16, 79×24 and 80×16. At 60×16 the shown pane has at
   least 4 content rows.
6. **T6** Bottom border: `No rules · all in scope` only with no enabled
   rule. Otherwise show the `● in scope · ○ partly` legend.
7. **T7** Import/export prompt: the `File` label, a placeholder, export
   prefilled, mapped error copy in place of the help line, and the keys
   line always shown.
8. **T8** Form errors mapped to the §6.2 table.
9. **T9** `a`/`e` on an item already covered by any enabled rule adds
   nothing and says `Already …`.
10. **T10** Scope view selects the first rule when it has rules and no
    selection, and a click on `[x]`/`[ ]` toggles that rule.
11. **T11** The §7 hint table (`a include`, `u undo`, `e exclude`; drop
    `Right expand`; Space/Del only with a selection).
12. **T12** Site map empty state: `No hosts yet` / `Browse through
    {proxy.listener}` / `Hosts and paths appear here`.
13. **T13** Filter placeholder `host or path`.
14. **T14** `scope` chip (site map and history) toggled on with no
    enabled rule: an Info toast.
15. **T15** Remove-dialog consequence copy per §6.1.

Fold into later items:

16. **T16 → A6/E fix round** Menu rows that would only toast are disabled
    with a reason (`Remove from scope…`: `no rule` / `broader rule`;
    `Undo scope change`: `nothing to undo`), per `interaction.md` §8
    rule 6.
17. **→ G1+ follow-up** Contents follows the chips, with an `N of M`
    title (§4).
18. **→ A6** Widened hint rule 5 (already listed). Target › Scope at
    80×24 is another case.
19. **→ J1** Target help group: the `●`/`○`/`▶`/`▼` legend, `h`/`l`,
    and `*`.
20. **→ shared splitter work** Cap the tree at 64 columns when the body
    is 160 wide or more (at 200×60 the tree is 80 wide and the counts
    sit 50 cells from short labels), until the splitter is draggable.
21. **→ Proxy (B7+) and Oracle (K6)** Adopt the `PaneSet` deck
    below 80 columns and when stacked message panes fall under 4 rows.

The Scope toolbar, the rule list shape, the destructive remove dialog
(Cancel default, `Del or Y`), the hostile-label escaping, the chips, the
no-match state, Contents/Request/Response reuse of the history widgets,
the 80×24 and 120×40 layouts, and keyboard/mouse parity in the tree
(click, double-click, arrow click, wheel, right-click menu) are
approved.

## 14. Re-check at `a7407be`: UX SIGN-OFF [G1]

Fix round `c1b4e63` (core), `8b4ae14` (TUI), `6a01b31` (merge with the
dialog-id and A6/E status-bar work). Evidence: the twelve snapshots in
`crates/hexe-tui/src/tools/target/snapshots/` (including the new decks
at 60×16, 79×24 and 80×16), `tools/target/tests/g1_fix.rs`,
`tools/target/tests.rs`, the toast-width test in `tools/target/change.rs`
and the deck tests in `tools/deck.rs`. No pty run this round; the
behaviour under review is covered by the tests above.

| Request | Result |
|---|---|
| T1 | Done. One helper, three call sites, and a rules × URLs matrix test that intercept, history, site map and core agree, and that tools never allow what they deny elsewhere. Notes and `CONFIG.md` match §6.1. |
| T2 | Done. Accent, affirmative default, `a a`/`y`/Enter, live key line (`Enter or A adds it · Esc cancels`), nothing sent before the answer, asks again once includes are gone or disabled. |
| T3 | Done. `u` in both views, palette, both menus (disabled `nothing to undo`), 50 deep, every template ≤ 44 cells, suffix dropped when unbound or too wide. |
| T4, T8 | Done. Copy matches the §6.2 tables. |
| T5 | Done as a reusable `PaneSet` deck. At 60×16 the shown pane has 5 content rows; titles are buttons and shrink in steps. |
| T6, T12, T13, T14, T15 | Done; copy as specified. |
| T7 | Done. `File` label, placeholder, prefilled export, `Working…`, typed errors mapped to copy, keys line always shown. |
| T9 | Done for host, prefix and subtree rules (#1 below). |
| T10, T11 | Done. First rule selected; boxes are click targets; hints follow §7. |
| T16 | Done early (disabled rows with reasons). |

Fold (not blocking):

1. **→ G1+ follow-up (with §13 #17)** T9's coverage check samples the
   item's path and one path below it. That is exact for any-path,
   prefix and subtree rules, but a hand-written path regex can match
   both samples without covering the subtree; for an exclude, the
   resulting `Already excluded` would be the unsafe direction. Only an
   any-path, prefix or subtree-root matcher may count as covering; any
   other regex never does (a redundant rule is harmless). Add a test
   with `re:/static(/x)?$`.
2. **→ shared splitter work (§13 #20)** Below 80 columns the tree gets
   45 %, which is 3 item rows at 60×16, and the origin row scrolls off
   (`api` shows without its host). When the splitter lands, let the
   detail deck take only its 6-row minimum when the tree would get fewer
   than 4 item rows.
3. **Polish (next Target touch)** The empty-state line `Browse through
   127.0.0.1:8080` uses all 30 cells at 80×24 with no right gutter, and a
   longer listener would be cut. When it does not fit with 1-cell
   gutters, break it as `Browse through` / `{listener}`.
4. **Polish (next Target touch)** While the map is empty, Contents says
   `Select a host or path in Site map`, but there is nothing to select.
   Show `No hosts yet` there too (no second line).
5. **Tests (next Target touch)** Add insta snapshots of the first-include
   dialog at 80×24 and of the 60×16 detail deck with Request focused
   (thick border, `▸` on the shown title), so the styles in §2 and §5.2
   are pinned, not only the text.

**UX SIGN-OFF [G1]**

## 15. Services (S2, as built; reviewed in §15.9, signed off in §15.10; S3 reviewed in §15.11, re-checked in §15.12; S5 reviewed in §15.14, re-checked in §15.15)

Design: `docs/design/target-overhaul.md` §2–§3 and §7. Data: the
project's asset store (`hexe_core::assets`, S1), filled by nmap imports.
Evidence: `tools/target/tests/s2.rs` and its snapshots
(`target_services_{60x16,80x24,200x60}`, `_empty_80x24`, `_host_80x24`,
`_import_prompt_80x24`), plus a real-engine import of the S1 fixtures.

```
 Site map   Services 3   Scope                                                  ← strip
┏ ▸ Services · 3 hosts ━━━━━━━━━━━━━━━━━━━━┓┌ Service · 443/tcp ───────────────┐
┃ / filter…              scope open closed ┃│ Port        443/tcp on 192.0.2.… │
┃    ▼ 192.0.2.10  www.example · Linux … 3 ┃│ State       open · not seen in … │
┃      ▶ 22/tcp    open     ssh OpenSSH 9… ┃│ Service     ssl/http  ⚑ TLS      │
┃      ▶ 80/tcp    closed   http Apache h… ┃│ Product     nginx                │
┃ ▸    ▶ 443/tcp   open     ssl/http ⚑ ng… ┃│ URL         https://192.0.2.10/  │
┃    ▼ 192.0.2.20  !a\x1b]52;c;aGk=\x07  2 ┃│             Show in Site map  n… │
┃      ▶ 25/tcp    open     smtp Postfix … ┃│ Scope       no include rule · t… │
┗━ ! unverified name · ⚑ TLS ━━━━━━━━━━━━━━┛└──────────────────────────────────┘
```

### 15.1 Layout

- Two panes, in reading and Tab order: **Services** (the tree) and
  **Details**. From 80 columns they sit side by side, 55 % / 45 %; below
  80 they stack in the same order and shares. At 60×16 the tree keeps its
  filter row and 4 item rows, the detail 4 rows.
- Chain: `global > target > services > list` for both panes (`> text_input`
  while the filter field is open).

### 15.2 The tree

- **Host** rows: `{▸}{●} ▼ {address}{ +N}  {name}  · {state} · {OS}   {count}`.
  The address is the first IP (bold); `+N` counts more addresses. The name
  is the first **validated** hostname. When a host has no validated name
  but has others, the first is shown as `!name` in `warn`. A host without
  an address is labelled by its validated name. `· down` (warn) shows when
  the state is not `up`. The count is the host's services.
- **Service** rows: `{port}/{proto}  {state}  {name} {⚑} {product version}`.
  The state is `ok` when it includes `open`, `warn` with `filtered`, else
  muted; its column is 8 cells (13 when the row has room for
  `open|filtered`; in 8 cells it reads `open|flt`). The name is nmap's,
  with `ssl/` for a TLS tunnel. `⚑` (accent) marks TLS. A service the
  host's last scan did not list is drawn muted with a right-aligned `not
  in last scan`, or `unseen` once port, state and 6 cells of the name
  fit; the note outranks product and version (§15.9 request 1).
- **Placeholder** rows under an expanded service: `URLs · none yet`,
  `Job runs · none yet`, `Findings · none yet` (muted). URLs fill from
  ffuf (S5), job runs from the Jobs panel (S4), findings from V3.
- Hosts start expanded, services collapsed; both are remembered by id
  across reloads, and so is the selection (it falls back to the nearest
  shown item above it).
- `●` (ok) marks a host **in scope for tools**, shown while any include
  rule is enabled. The reading is the tools' (`Scope::target_status` on
  every address; a host without an address uses its validated name), not
  the proxy's "empty means everything": with no include rule tools still
  ask, so nothing is marked. PTR names never bring a host in.
- Bottom border legend, dropped from the right: `● in scope` (marks shown)
  · `! unverified name` (one is listed) · `⚑ TLS` (one is listed).
- Title: `Services`, `Services · N hosts`, `Services · 2 of 5 hosts`
  while the filter hides some.

### 15.3 Filter bar

The site map's pattern (§3.4): `/ filter…`, `Filter: text` with the
placeholder `host, port or name:http`; Enter keeps, Esc restores, blur
keeps. Words (space separated, case-insensitive, all must match) look at
the host's addresses, names, OS and MAC and the service's port,
`port/proto`, name, product, version, extra info and OS type. A host's
own words keep all its services. `name:http` (or `service:`) keeps
services whose name starts with `http` (`name:ssl/` keeps TLS ones).
Chips, dropped from the right below 14 text cells: `scope` (hosts in
scope for tools; with no include rule it toasts `No include rule · no
host is in scope`), `open`, `closed`, `filtered` (state chips add up;
`open|filtered` counts for both), then `clear`. No match: `No matching
hosts` / `N hosts hidden by the filter` / `/ edit · x clear filters`.

### 15.4 Details

The detail pane follows the selection and scrolls (keys while focused,
the wheel anywhere over it). Labels sit in a 12-cell muted column; a
value too wide wraps with a hanging indent at that column, up to 3 rows
and then `…` (import file lines hang at 4; the nmap command line is cut).
- **Host**: Address(es), MAC, Names (validated: `name  source`;
  unverified: `! name  ptr · unverified` in `warn`), OS (`(96%)`), OS CPE,
  State, Scope (`● in scope` / `not in scope · tools ask first` / `no
  include rule · tools ask first` / `excluded · tools never run` in
  `danger`), Seen (first → last, UTC), Services (`3 · 2 open`), Notes,
  then **Host scripts**.
- **Service**: Port (`443/tcp on 192.0.2.10`), State (`· not in the last
  scan`, warn), Service (`⚑ TLS`), Product, Version, Extra info,
  OS type, CPE, then for HTTP services URL and a **`[ Show in Site map ]`**
  button (with `not browsed yet` when the site map has no such origin),
  Scope, Seen, **Scripts**, and **Observations**: one row per import that
  listed the service (`file  state  name product version`), oldest first.
- **Placeholder**: `Service 443/tcp`, then `No URLs yet` / `Paths found
  on this service by ffuf appear here` (and the job-run and findings
  equivalents).
- Nothing selected: Hosts and Services counts and `Select a host or
  service`.
- Every view ends with **Imports (N)**, newest first: `file · scan date`,
  then the counts (`2 new hosts · 5 new services · 1 updated`), then the
  nmap command line, cut to the pane.
- Script output is escaped line by line (a CRLF's `\r` is dropped; a lone
  one shows), wrapped to the pane, and capped at 40 rows per script with
  `… N more rows`; output the store cut at 64 KiB adds `Output cut at
  64 KiB`.

### 15.5 Untrusted text

Hostnames, banners, script output, CPEs, OS names, nmap arguments and
file names are stored exactly as received. Everything shown, toasts
included, goes through the editor's escape model (C3): ASCII controls as
`\xNN`, other hidden characters (C1, bidi, zero-width) as `\u{…}`. No raw
control byte reaches the terminal (tests render ESC, OSC 52, CSI, NUL,
RLO and 300-cell names at 40, 60, 80 and 200 columns). Unvalidated
hostnames are always marked `!` and never label a host, key a site-map
lookup, decide scope or get copied.

### 15.6 Import

- `Import scan…` (`target.services.import`, `i` in `[services]`,
  palette, both menus, the empty state's button; L8 renamed it from
  `Import nmap scan…`) opens the scope import prompt's pattern (§6.3)
  titled `Import scan…`: field `File`, placeholder `~/scan.xml,
  scan.gnmap, ffuf.json or ~/scans/*.xml`, help `nmap -oX/-oG/-oA, ffuf
  -of json · globs ok · ~ is home`, keys `Enter imports · Tab completes
  · Esc cancels`. While the engine works the help reads `Working…`.
  See §15.27 for ffuf JSON, batches and Tab completion (§15.28: review).
- Results, as toasts (≤ 44 cells with the glyph; the file name gives way
  first, then the updates, then the words of what was skipped, then
  "new": `+5000 hosts`, never a sum of hosts and services, QA-193):

  | Result | Toast | Level |
  |---|---|---|
  | merged | `Imported scan2.xml · 1 new host · 2 updated`, else `Imported · 3 new hosts · 7 new services`, else `Imported · +5000 hosts · +5000 services` | Success |
  | merged, some skipped | `Imported · 1 updated · 2 ports skipped`, else `Imported +1 host +5 services · 2 skipped` | Success |
  | nothing new | `Imported scan.xml · nothing changed` | Success |
  | no host up | `Imported · 0 hosts up · nothing changed` | Success |
  | same file again | `Already imported · scan1.xml` | Info |
  | refused | `Not imported · {reason's first clause, escaped, a leading "this is " dropped}` (`Not imported · the scan file ends early`, `Not imported · nmap's normal output`; every wrong-file advice fits uncut) | Error |

- Merged or duplicate: the prompt closes. Refused: it stays, and the
  reason replaces the help line **in full** (L4, QA-184): capitalised,
  escaped, word-wrapped over as many rows as it needs (the prompt grows
  to 100 columns and in height; on a short screen the last row it has is
  cut with `…`; the keys and buttons always stay), with a blank row
  between it and the keys line, so the path can be fixed. Editing the
  path keeps the reason, muted, and the prompt's width until the next
  submit or Esc (the scope import prompt too). Esc while working closes
  it; the reply still toasts.
- Reasons (engine text, first clause before ` · `): `No such file ·
  <path>`, `Permission denied · <path>` (plain OS words, never `(os error
  N)`), `Scan file is too large · 400.0 MiB (the limit is 256 MiB)`, `The
  scan file ends early · nmap was stopped before it finished? Re-run it,
  or import its -oG file` (a file cut short, at a tag or mid-tag), `Cannot
  read this nmap XML · <parser reason>`. Wrong files are recognised
  (QA-191): `This is nmap's normal output · import the .xml (-oX/-oA) or
  the .gnmap (-oG)` (also a `# Nmap … scan initiated` file with no host up
  and no gnmap `Host:` line, when it has a non-comment line or its command
  wrote `-oN`), `This is a JSON file` (ffuf JSON imports since L8), `This is UTF-32 text`, `The file is empty`, `This is not a text
  file`, else `Not a scan file · hexe reads nmap XML (-oX), grepable
  (-oG) or ffuf JSON (-of json)`. UTF-16 files (a PowerShell `>` redirect) are
  decoded and import.
- What an import could not represent is counted, never silent (QA-190):
  hosts down (`0 hosts up` when none was up), up hosts without a usable
  address or valid name, link-local IPv6 hosts with a zone
  (`fe80::1%eth0`), and ports that are not a port number (`99999`, `abc`,
  `0`) or have an unknown protocol. The toast says `N skipped`; the
  **Imports** list's counts line wraps at its indent (never cut), then one
  warn row per reason (`1 host skipped (no usable address or name)`, `1
  host skipped (zoned link-local IPv6, e.g. fe80::1%eth0)`, `2 ports
  skipped (bad port number or protocol)`).
- After a merge the view reloads (hosts and services swap in together).
- **nmap jobs** (L1): when an nmap job (the Tools form, or an `nmap-xml`
  action such as `ssh.nmap.enum`) ends `done`, the engine imports its XML
  as `job #N nmap` (the job's command line is the import's nmap command
  line), from any tab, and the Services view reloads. The job is told
  **once**: its L2 end toast carries the import instead of the generic
  `done · N results` (same `ToastFit`: label → tool → `Job #N`, the
  `jobs.show` key when it fits, no key on the Tools tab; a burst still
  folds it into `N jobs done`, and a refused import makes it a warning:
  `Jobs: 2 done · 1 not imported`). Phrases after the name, the first
  that fits: `done · 2 new hosts · 9 services` (`· 2 skipped` when it
  fits), `done · 1 host · 3 services` for a rescan, `done · 0 hosts up ·
  nothing to add`, `done · same output as before` (Info), `not imported
  · {reason's head}` (Warn; `nmap not imported · nmap's normal output`,
  the reason kept over the key). Failure, timeout and cancel toasts stay
  L2's. The outcome is kept with the job: Jobs › Results says it
  (`docs/ux/jobs.md` §1, the lower pane) with a `[ Show in Services ]` button that
  comes back here, the import's hosts expanded and the first selected.
- The empty state's interim `Or run nmap from Tools · {jobs.show}: hosts
  land here` (L1) is replaced by L9's `Scan with nmap · n` line and
  `[ Scan with nmap… ]` button (§15.25).

### 15.7 Keys, mouse, menus

| Capability | Keyboard | Mouse |
|---|---|---|
| move | list keys | click a row |
| expand, or first child / collapse, or parent | `→ l` / `← h` | click `▶`/`▼` |
| toggle | `Enter` | double-click a row |
| expand every host | `*` | menu |
| filter / clear | `/` / `x` | click the filter text / chips |
| scan with nmap (L9, §15.25) | `n` | empty-state button, menu, palette |
| rescan a host with nmap (L9) | menu `Rescan host ▸` | menu |
| import | `i` | empty-state button, menu |
| show in site map (HTTP) | `s` | the detail button, menu |
| add host to scope / exclude / undo | `a` / `e` / `u` | menu |
| run a service action | `r` (opens `Run ▸`), palette `Run action on service…` | menu `Run ▸` |
| scroll the detail | list keys with Details focused | wheel |
| menu | `M-M` (at the selected row) | right click |

Service menu: `Run ▸` · `Add host to scope` (`a`), `Exclude host from
scope` (`e`), `Undo scope change` (`u`, disabled `nothing to undo`) ·
`Show in Site map` (disabled `not an HTTP service`), `Only <name>
services` · `Copy host`, `Copy host:port`, `Copy URL` (disabled `not an
HTTP service`) · `Import scan…`. Host menu: the three scope rows ·
`Rescan host ▸` (L9, §15.25) · `Copy host`, `Copy host:port` (disabled
`select a service`) · `Expand every host`, `Collapse everything` ·
`Import scan…`, `Reload services`. With nothing selected: `Scan
with nmap…`, `Import scan…`, `Reload services` · the expand rows.

`Run ▸` (S3) lists the action registry's rows for the service
(`[[actions]]`, `docs/CONFIG.md`): passive, active, then intrusive
actions, separated; an installed tool's version follows the label,
intrusive ones end in `(intrusive)`. A missing tool's row is disabled
with `install: <hint>`, a row blocked by an unsafe scan value, a missing
wordlist or an excluded target with its reason (the menu shows the
start; activating the row toasts the whole reason). While the engine
looks the rows up: `checking…`; none: `no action matches this service`.
Running one prepares the exact command, then asks as needed: out of
scope → `Run <label> out of scope?` (destructive style, Cancel default,
no letter shortcut, logged override); first run → `Run <label>?` with the
exact command and `[ ] Don't ask again for this action in this project`
(Space or a click ticks it; never for intrusive actions or overrides).
The answer is kept on this machine, outside the project folder (PT-L3.0,
`CONFIG.md`): a project copied, received or moved asks again, and a
project that still carries answers in its `project.toml` gets one warning
toast at its first open, `"Don't ask again" answers in project.toml are no
longer used · tool actions ask again`.
The approved run is queued as a job (S4, the vetted command unchanged,
with its scope verdict and any override) with the toast `Queued
<label> · M-Sh-J shows it` (`Queued <tool> · …` when the label does not
fit the toast with the key, L2); a refused submission toasts `Not
queued · …`. When the job ends, a toast says so whichever tab is shown
(`ffuf: common paths done · 37 URLs`, `… failed (exit 2)`, `…
cancelled`; `docs/ux/jobs.md` §5). The
palette's `Run action on service…` opens the selected service's menu at
`Run ▸` (no service selected: `Select a service in Target › Services
first`).

Scope verbs (§15.9 request 4) reuse the Site map's path: the first
include asks `Start the target scope?`, every change goes on the undo
stack, toasts `In scope · 192.0.2.10 +1 · u undoes`. They cover every
address of the host (a host without one: its validated names that are
not PTR records), never a PTR name. Since L5 (QA-142) they also cover the
name tools are pointed at when it is a user-given or scan name (never a
PTR or certificate name), so `a` on a named host makes its runs in scope.
The detail's `Scope` reads the addresses and that name; when only the
name is out, it says `<name> not in scope · tools target it, so runs
ask`.

Show in Site map tries each address, then each validated name, with the
scheme nmap suggests first (`https` for a TLS tunnel or an `https`/`ssl/`
name), and selects the first origin the site map has, clearing site map
filters that hide it. None: `Not in the site map yet · browse it first`.

Hints (§7): `/ filter` · `s site map` (HTTP service selected) · `i
import`; `Esc cancel` while the field is open.

### 15.8 Open questions for UX (answered in §15.9)

1. `!` for unverified names: same glyph as the Scope view's warn notes.
   Is a word (`unverified`) needed in the tree too, at the cost of width?
2. The `scope` chip and `●` use the tools' reading of scope (no include
   rule: nothing in scope), unlike the site map. Keep, or follow the
   proxy's reading with a note?
3. `i` and `s` are new bare letters in `[services]` (no collision with
   `[list]`). OK?
4. Below 80 columns the panes stack 55/45 rather than using a deck
   (`PaneSet` §2). A deck would give the tree more rows at 60×16.

### 15.9 Review at `cededac`: UX CHANGES REQUESTED [S2]

Reviewed from the S2 snapshots (60×16, 80×24, 200×60, empty, host
detail, import prompt), `tests/s2.rs`, `[services]` in
`keymap.default.toml` and the row and detail renderers, against the
Site map view (§2–§8) and `tools/deck.rs`.

**What works.** The strip, the focus title (`▸ Services`), the `▸` gutter
marker with `▶`/`▼` at the site map's offsets, the right-aligned counts,
the bottom-border legend and the `/ filter…` bar with chips all match
the Site map, so the views read as one tool. The empty state teaches the
next step and has a button, and the import prompt reuses §6.3. Escaping
holds at every width that was tested. Hosts named only by a validated
name (`internal.example`) and the muted placeholder rows that say what
will fill them both read well. Every capability has a key, a mouse path
and a palette entry: all the chips and menu rows exist as
`target.services.*` actions, so the chips dropped at 80 columns are
still reachable.

#### Answers to §15.8

1. **`!` for unverified names: keep it, with no word in the tree.**
   A hostname cannot contain `!`, so `!name` is never ambiguous. It is
   drawn in `warn`, the legend names it whenever one is listed, and the
   detail spells out `ptr · unverified`. Spending 11 cells per row on the
   word would cost product text at 80 columns, where width is already
   short. The detail must actually show the word, though (request 2: at
   80×24 it is cut to `ptr ·…`).
2. **Scope: keep the tools' reading.** This view is the launch surface
   for tools. The proxy's reading would put a `●` on every host while
   the action gate (S3) still asks, so the mark would be a lie exactly
   where it matters. On screen the two views agree anyway: both draw
   marks only while an include rule is enabled. The divergence lives in
   the `scope` chip's toast and the detail's `Scope` row, and both
   already say `no include rule`. What is missing is a way out from here
   (request 4).
3. **`i` and `s`: approved.** Neither clashes with `[list]` or
   `[target]`. `i` opens a prompt and sends nothing, so a bare letter is
   fine (`interaction.md` §3 rule 5). `s` means "sort" in `[history]`
   and `[results]` and "status" in Findings. Services has no sortable
   columns, so the reuse is acceptable, but if Services ever gets them,
   sorting must not take `s`. **Reserve `a` / `e` / `u` in `[services]`**
   for the scope verbs (request 4) so the Site map's grammar carries over.
4. **Stacking below 80 columns: keep it, no deck.** At the 60×16
   minimum (shell §1) the body is 13 rows, so both stacked panes get at
   least 4 content rows and `deck::too_short(13, 2)` is false. The
   shared rule therefore never asks for a deck at any legal size. A
   two-member deck would also hide the tree, which is how you navigate,
   just to show a single detail pane. The 55/45 order (tree first)
   matches Tab order. If the minimum ever drops, call
   `deck::too_short` and do not special-case it.

#### Requests

1. **Fix now: a stale service needs a text mark at 80×24.** The note
   takes only what `SERVICE_CORE + 7` (37 cells) leaves. At 80×24 the
   tree has 33, so `443/tcp … ssl/http ⚑ ng…` shows nothing but a
   muted tint, which is invisible with 16 colours or none. Give the
   note priority over product and version, which are in the detail
   anyway. Show `unseen` whenever port, state and name fit (about 26
   cells), and let product and version give way first. Add a snapshot
   assertion at 80×24 and at 60×16.
2. **Fix now: wrap detail values at 80×24.** The detail is about 32
   content cells there, and the values that are the reason to open it
   get cut: the address in `443/tcp on 192.0.2.…`, `not seen in …`,
   `Show in Site map  n…`, `no include rule · t…`, the last-seen time
   (`→ …`), `(96…` in OS and `ptr ·…` in Names. Wrap values with a
   hanging indent at the 12-cell label column, up to 3 rows per field
   and then `…`, as script output already does. Import file and date
   lines may wrap too. The nmap command line may stay cut (it is
   long, and the history keeps it). Snapshot the host and service
   detail at 80×24 again.
3. **Fix now: use one term for "absent from the latest scan".** The tree
   says `not in last scan`, the detail `not seen in the last import`,
   and the spec mixes both. Use **scan** for the nmap run (`not in last
   scan` / `unseen`; detail `open · not in the last scan`) and
   **import** only for the act and its history (`Imports (N)`,
   `Imported …`).
4. **Fold (S3, required before S3 sign-off): scope from Services.**
   After an import, the next step is to put hosts in scope, and
   otherwise every S3 action asks. There is no path from this view:
   the `scope` chip toasts `No include rule · no host is in scope` and
   stops there. Add `Add host to scope` (`a`), `Exclude host from scope`
   (`e`) and `Undo scope change` (`u`) to the host and service menus and
   to `[services]`. Reuse the site map's actions and their safeguards
   (first-include dialog §5.2.1, undo stack, toasts §5.2.3). Include
   **every address** of the host and never a PTR name. Until that lands,
   change the chip toast to `No include rule · add one in Scope`
   (35 cells).
5. **Fold (S3): the disabled `Run ▸` reason must not cite a checklist
   ID.** `actions arrive with S3` is development language. When S3
   replaces the hook, the empty case reads `no action matches this
   service` (and the palette and help name `[[actions]]`).
6. **Fold: draw the detail's button like a button.** `Show in Site map`
   is bold `key` colour with no frame, so without colour it reads as
   text. Use `[ Show in Site map ]`, as the empty state and the dialogs
   do, and keep `not browsed yet` muted after it.
7. **Fold: make the empty state name both formats and the command.**
   Change `Import an nmap XML scan · i` to `Import an nmap scan · i`
   and add a muted example, `nmap -sV -oX scan.xml <targets>`. The prompt
   already says that `-oG` works.
8. **Fold: abbreviate `open|filtered` rather than cut it.** In the
   8-cell state column it shows as `open|fi…`. Use `open|flt` (8
   cells), and `closed|flt` the same way when it does not fit, so the
   state stays whole.

Not requests: the legend, the strip counts, the hint priorities
(`/ filter · s site map · i import`; `i import` gives way at 60×16), the
toasts and the import prompt's states all match the house rules. There
are no draggable splitters here, the same as everywhere else in the app
today (a shell item, not S2's). In the 200×60 snapshot,
`Observations · None` next to two `Seen` dates looks like the fake's
unloaded observations. QA should confirm that the real view shows
`Loading…` rather than `None` while the reply is pending.

UX CHANGES REQUESTED [S2]: requests 1–3 fix now; 4–8 fold (4 and 5
into S3).

### 15.10 Re-check at `b2fbad1` (fix `95a1cf5`): UX SIGN-OFF [S2]

Re-checked from the six updated S2 snapshots, `tests/s2.rs`
(`snapshots_services`, `the_empty_state_teaches_import_…`,
`qa_detail_values_wrap_and_states_abbreviate`,
`qa_observations_say_loading_until_the_reply`,
`qa_forged_validated_names_are_not_trusted`) and the row and detail
renderers.

**Fix-now requests: all done.**

1. **Stale services.** At 80×24 the row reads `443/tcp open ssl/ht…
   unseen`. At 60×16 the tree is wide enough for `not in last scan`. At
   200×60 the full note sits right-aligned after product and version.
   The note now outranks product and version, and the snapshot test
   checks for a text mark at all three sizes.
2. **Detail wrapping.** At 80×24 the address, `not in the last scan`,
   `no include rule · tools ask first`, both Seen stamps, `(96%)` and
   `ptr · unverified` are all readable, hanging at the label column.
   Clicks still land only on the button's span, even when its line wraps.
   Import file lines hang at 4. The nmap command line stays cut, as
   agreed.
3. **Wording.** The tree uses `not in last scan` / `unseen` and the detail
   uses `open · not in the last scan`. The test fails if `last import`
   comes back.

**Folds 6–8: done.** `[ Show in Site map ]` is framed and `not browsed
yet` stays muted. The empty state reads `Import an nmap scan · i` and
shows the muted `nmap -sV -oX scan.xml <targets>`. At 60×16 the example
gives way to the button, and a test checks both sizes. The state shows
`open|flt` in 8 cells and `open|filtered` in 13. The `Loading…`
question from §15.9 is answered: the real view shows `Loading…` until
the reply arrives, and the `None` in the 200×60 snapshot comes from the
fixture.

**QA's copy change: approved.** `No address or verified name to copy`
(35 cells) fits the toast budget and uses the legend's terms.

#### Polish (fold, non-blocking)

1. **Continuation rows must start at the hang.** When a row has to break
   with no space available (as after the button), the next row keeps the
   value's leading spaces. At 80×24, `not browsed yet` therefore starts at
   column 14 instead of 12. Trim leading spaces on every continuation
   row, not only after a space break, and assert the column in
   `qa_detail_values_wrap_…`.
2. **Do not wrap inside an unverified name.** The `! name` guard covers
   only the first two cells. An escaped hostile name can contain
   spaces (`! -oX /tmp/x`) and would then break, leaving part of the
   name at the label column where it reads like a value of its own. Make
   the name's span non-breaking, as the button's already is: cut it with
   `…` on the last row. Keep `ptr · unverified` together as well.
3. **No 1-cell product stubs.** At 60×16 the row reads `ssl/http ⚑ n…
   not in last scan`. When fewer than 4 cells of product and version
   are left, drop them entirely; the detail shows them.
4. **Copy host with no usable name: disable the row, too.** Keep the
   toast for the keys, but also disable `Copy host` and `Copy host:port`
   in the menu with the reason `no address or verified name`, just as
   `Copy URL` is disabled with `not an HTTP service`.

Requests 4 and 5 of §15.9 remain with S3 and are part of S3's sign-off.

UX SIGN-OFF [S2]: fix-now 1–3 and folds 6–8 verified; polish 1–4 fold.

### 15.11 Review of S3 at `e69ea9a`: UX CHANGES REQUESTED [S3]

Reviewed from `tools/target/tests/s3.rs`, the `run.rs` tests and their
three dialog snapshots (`run_first_confirm_80x24`,
`run_long_command_80x24`, `run_scope_override_80x24`), `ui/menu.rs`
(row layout), `menu.rs` (mnemonics, disabled-row toasts), `dialog.rs` and
`ui/overlay.rs` (the checkbox), `toast.rs`, `[services]` in
`keymap.default.toml`, the built-in `actions.default.toml`,
`docs/CONFIG.md` (`[[actions]]`, `[wordlists]`) and design §4. There is no
snapshot of the `Run ▸` submenu itself, so its layout below is worked out
from `ui/menu.rs` (request 6 adds the snapshot).

**What works.** `Run ▸` opens the service menu, so the launch surface is
next to the data it acts on, which is what conventional context menus do. The
class order (passive, active, intrusive) with plain rules between
non-empty groups is the right amount of structure. Group headers are
not needed. Every built-in is active, and the one class worth marking
is marked (request 2). The confirm flow is sound: an out-of-scope run is
destructive-style with Cancel as the default and no letter accelerator,
and it is never remembered. The first run shows the command. An
intrusive run always asks. The scope verbs reuse the Site map's path
exactly: `a`/`e`/`u`, the first-include dialog, the undo stack, and
toasts within budget (`In scope · 198.51.100.7 +1 · u undoes`, 36
cells). They cover every address and never a PTR name, and a forged
`validated` flag is not trusted. §15.9 request 4 is done, and so is the
first half of request 5 (`no action matches this service`).

#### Answers to the five questions

1. **The checkbox in a dialog: approved as a house pattern.** The
   keyboard model is right. Space toggles the box whichever
   button is selected. Enter only ever activates the selected button, so Enter
   never ticks the box and Space never confirms. In the grace period
   Space is swallowed like every other non-Cancel action. Rules, now in
   `shell.md` §8.1:
   - at most one checkbox per dialog;
   - never ticked by default;
   - never in a destructive-style dialog;
   - it sits after the body and a blank row, just above the key line;
   - `[ ]`/`[x]` in `key` colour, so it reads as a control without
     colour;
   - the whole row (box and label) is the click target;
   - the key line names Space.

   As built, it misses the blank row and the colour (request 5).
2. **The 30-cell reason plus a toast: neither works. Keep the menu at
   56.** Menus have one width cap (`MAX_WIDTH` 56, inner 54). With a
   30-cell reason, a disabled row's label gets 54 − 2 − 30 − 2 − 1 = 19
   cells. The three `smtp-user-enum` rows, all disabled by default (no
   `smtp-users`), therefore read `smtp-user-enum: VR…`, `…: EX…` and
   `…: RC…`: the label, which is the thing you are choosing, loses to
   its reason. The toast cannot hold the full reason either. Its budget
   is 44 cells (`shell.md` §5). `ffuf: common paths: install: go
   install github.com/ffuf/ffuf/v2@latest` is 69 cells. The wordlist
   case is 97 cells and is cut at 80 columns, just where it names the
   fix. An install command in a 4-second toast also cannot be copied.
   Decision (request 1): the menu shows the short fixed reason
   (`interaction.md` §8.6; `short_reason` already has it, ≤ 19 cells,
   so labels get 30), and activating a disabled `Run ▸` row opens a
   small info dialog with the whole reason and a copyable fix.
3. **Tools gets a chord: `Alt+Shift+J` → "Go to Tools" (`jobs.show`,
   global).** Not `Alt+0`. `tab.select.N` follow tool order (`shell.md` §2)
   and tool 10 is Findings, so `Alt+0` would point at the wrong tool.
   This also follows the cross-tool `Alt+Shift+<letter>` family
   (`R`, `C`, `F`). `T` is taken by Recast's reopen-tab, `J` is free
   in every context, and J is for Jobs, the panel the toast sends you
   to. Today Tools has no palette entry either (`tab.select.*` stop at
   9), so this also fixes a checklist-3 gap. Request 4 uses the key in
   the toast.
4. **Wordlist actions: keep them disabled by default, but make the way
   out one step.** Shipping no wordlists is right, and disabling the
   rows with a reason is right. As built, though, the reason is cut in
   the menu and in the toast. And after you add `[wordlists]` and save,
   the rows stay disabled until you select another service, because
   config reload does not invalidate `RunRows` (only scope changes do).
   The info dialog (request 1) must name the wordlist, the config file
   (its real path), the exact line to add, and `docs/CONFIG.md ›
   [wordlists]`. It must also say that saving re-enables the row.
   Request 3 makes that true.
5. **Order and grouping: approved. Intrusive needs a stronger mark, in
   the right column.** `(intrusive)` is appended to the label, so it is
   the first text the menu's ellipsis cuts. A long user label (up to
   80 characters), or any label plus an 18-cell version, loses the
   mark. Request 2 moves it to the right column, which a `Run ▸` row
   never uses for a key: `! intrusive` in `danger`, bold. Disabled
   reasons never start with `!`, so it still reads without colour. Do
   not colour the label: one danger accent per row is enough, and the
   confirmation dialog is destructive-style anyway.

#### Requests

1. **Fix now: short reason in the menu, the full reason in an info
   dialog.** A disabled `Run ▸` row shows `short_reason` in the right
   column (`not installed`, `no wordlist`, `unsafe value`, `needs
   credentials`, `excluded from scope`, `no address`, `checking…`).
   Activating it (Enter, click, `RunEntry`) opens a non-destructive
   dialog instead of a toast:
   - missing tool: title `ffuf is not installed`. Body `Install it, then
     open this menu again:`, then the hint as a command line (request
     5 styling), then `Or set [tools.ffuf] binary in config.toml`.
     Buttons `[ Copy command ]  [ Close ]`.
   - missing wordlist: title `ffuf: common paths needs a wordlist`. Body
     `hexe ships no wordlists. Add this under [wordlists] in
     <config path>:`, then `common = "/path/to/common.txt"`, then
     `Saving reloads the config and enables the row · docs/CONFIG.md`.
     Buttons `[ Copy line ]  [ Close ]`.
   - everything else (unsafe value, credentials, excluded, no address):
     title `Can't run <label>`, body the whole escaped reason, buttons
     `[ Copy reason ]  [ Close ]`.

   Copy is the default (harmless, and it is why you opened the dialog).
   The prepare-time block (a scope change between menu and run) stays a
   toast within 44 cells: `Not run · 192.0.2.10 is excluded from scope`
   (41).
2. **Fix now: mark intrusive rows in the right column.** Show `!
   intrusive` (`danger`, bold; selected rows use the row's reverse video
   as usual) instead of the `(intrusive)` suffix, reserved before the
   label is fitted. A disabled intrusive row shows its reason there
   instead. It cannot run, and the info dialog says it is intrusive.
3. **Fix now: Run rows follow config reloads.** Invalidate `RunRows` on
   `ConfigEvent::Reloaded`, just as on `ScopeChanged`. Add a test: add
   `[wordlists] common`, reload, and the ffuf row is enabled without
   moving the selection.
4. **Fix now: the hand-off toast within budget, honest, with a key.**
   `Started sslscan: protocols, ciphe… · Tools tab` is 48 cells with
   `✓ `, over the 44 budget. It also says "Started" when the manager may
   hold the job (per-host limits). Add `jobs.show` = `alt+shift+j` (Go
   to Tools, Navigation category, in the help overlay). Toast `Queued
   <label> · Alt+Shift+J shows it` when it fits in 44. Otherwise drop
   the label, `Job queued · Alt+Shift+J shows it` (35), the same way
   the E2 rule drops `<what>`. Use the live key label, and drop the key
   part when `jobs.show` is unbound. `Not queued · …` and
   `blocked_toast` fit 44 too (cut the reason, not the verb).
5. **Fix now: make the command unmistakable in both confirm dialogs.**
   - Draw the command as a block: a `$ ` prefix, continuation rows
     hanging 2 cells under it, in `http.header_value`-style code colour
     on `surface`, so its first and last character are clear without
     colour.
   - Put a blank row between the command and the checkbox, and draw
     `[ ]` in `key`.
   - Split the lead: `Active action on 192.0.2.10:445/tcp.` then `This
     exact command runs:`. Today `It runs` / `exactly:` breaks across
     rows.
   - The scope-override dialog leads with the same class sentence,
     because an **intrusive** out-of-scope run is approved by this one
     dialog and today it never says "Intrusive".
   - Add a 60×16 snapshot of the long-command dialog. The buttons, the
     checkbox and the key line must stay visible. If command rows must
     give way, show `… N more rows · widen the terminal`, never a
     silently cut command.
6. **Fix now: menu safety and evidence.**
   - In the `Run ▸` submenu a letter only moves to the next matching
     row and never runs one. Today `menu::mnemonic` activates a sole
     match, so `s` on an HTTPS service starts a trusted sslscan job
     straight away. The new rule, in `interaction.md` §8 item 10, is
     that rows that start a tool never run on a mnemonic.
   - Add snapshots of the service menu with `Run ▸` open at 80×24 and
     200×60: enabled, missing tool, no wordlist, intrusive, and a long
     label. Take the dialog snapshots over Target › Services rather
     than over Proxy.
7. **Fold: palette and keys reach the actions directly.** `Run action
   on service…` opens the menu with `Run ▸` highlighted but closed. It
   should open the submenu. Bind `r` in `[services]` to it. `r` is
   free there and in `[list]`. Add the hint `r run` while a service is
   selected (it gives way before `i import`).
8. **Fold: drop the tool version from row labels.** It repeats on every
   row of a tool (ten sslscan rows), it is raw banner text (`Nmap
   version 7.94SVN…`), and it takes label room. Show it once in the
   first-run dialog's lead (`Active action · nxc 1.2.0 · on …`) and in
   the job. Update CONFIG.md's last safety bullet.
9. **Fold: a way back from "don't ask again".** Today only editing
   `project.toml` undoes it. Add a palette action `Ask again before
   service actions…` (it confirms and names the count), and mention it
   in CONFIG.md.
10. **Fold: finish §15.9 request 5.** The help overlay's Services
    section names `[[actions]]` (`Run ▸ lists service actions · add
    your own with [[actions]] in config.toml`). Activating the disabled
    `Run` with no match opens the request-1 dialog: `No action matches
    9/tcp discard · add one with [[actions]]`.
11. **Fold: copy.**
    - Scope-override title: `Out of scope · run nxc: host info?`. Today
      it reads as "host info out of scope".
    - The intrusive first-run body gains `Intrusive actions can lock
      accounts or change data · hexe asks every time`, which explains
      the missing checkbox.
    - `'{output_file}'` is drawn unquoted in `text_muted`, with a muted
      note under the command: `{output_file}: a file in the job's
      private folder`.
    - Now that `a` exists, the `scope` chip toasts `No include rule · a
      adds this host` (32).
12. **Fold: re-probe missing tools.** The presence cache keeps `Missing`
    for the whole session, so installing ffuf as the hint says changes
    nothing until restart. Cache only `Present`, and re-check missing
    tools when the `Run ▸` rows are asked for again.

Checklist: (1) what this is and what to do next: yes, once requests 1
and 3 make the disabled rows lead somewhere. (2) Keyboard and mouse:
equal. The dialogs, checkbox, menus and scope verbs all work both ways.
(3) Hidden paths: Tools had no key or palette entry (request 4), and
"don't ask again" cannot be undone (request 9). (4) Consistency: the
scope verbs and dialogs match the Site map and the house dialog rules.
The menu's reason column and the toast budget did not (requests 1, 4).
(5) Sizes: the dialogs hold at 80×24. 60×16 and the submenu are
unverified (requests 5, 6).

UX CHANGES REQUESTED [S3]: requests 1–6 fix now; 7–12 fold.

### 15.12 Re-check of S3 at `3bc7588` (fix `e207845`): UX CHANGES REQUESTED [S3]

Re-checked from `tools/target/tests/s3_qa.rs` and its six snapshots
(`run_submenu_{80x24,200x60}`, `run_long_command_{60x16,80x24}`,
`run_scope_override_services_80x24`, `run_info_wordlist_80x24`), the three
updated `run.rs` dialog snapshots, `tools/target/run.rs` (`info_dialog`,
`queued_toast`, `blocked_toast`, `short_reason`), `ui/overlay.rs`
(`command_rows`, the cut path, the checkbox row), `ui/menu.rs` (the tag
column), `app.rs` (`AppRequest::Confirm` with `fill`),
`engine/actions.rs` (resolve, re-probe), and the `CONFIG.md` /
`KEYBINDINGS.md` diffs. Nothing was built or run.

#### Fix-now requests 1–6

1. **Disabled rows: done, with one defect (new request 1 below).** The
   right column holds the fixed short reason (every one ≤ 19 cells,
   asserted), so `ffuf: common paths` keeps its label at 80×24. The row
   is selectable. Enter, a click or `RunEntry` open a non-destructive
   dialog with Copy selected and no accelerators, and nothing is
   prepared. The three variants match the spec. A missing tool shows
   the install command as a `$ ` block and copies the command without
   the `(…)` note. A missing wordlist shows the bare config line (no
   prompt), `docs/CONFIG.md › [wordlists]` and "Saving reloads the
   config and enables the row". Anything else shows `Can't run <label>`
   with the cleaned reason. The key line `Enter copies · Esc closes`
   matches the house dialogs. Not done: §15.11 #2 asked a disabled
   *intrusive* row's dialog to say it is intrusive. `info_dialog` takes
   no class. Folded as 15.12 F1.
2. **`! intrusive`: done.** It sits in the right column (`danger`, bold,
   `tagged` only when enabled) and the label no longer carries it. In
   the 200×60 snapshot it lines up with the reasons and the `▸`.
3. **Config reload: done.** `on_actions_config` asks for the rows again
   with the selection unchanged, and the menu shows `checking…` until
   the answer arrives. The app-level test proves that
   `ConfigEvent::Reloaded` reaches Target. Fold 12 rides on this: missing
   tools are re-probed whenever the rows are asked for.
4. **Hand-off toast: done.** It reads `Queued <label> · <key> shows it`
   when the label fits in 12 cells, otherwise `Job queued · …`. The key
   is the live label (`ToastWithKey`). When a rebound chord is too long,
   `toast::with_key` drops the key part, never the verb. `jobs.show` =
   `alt+shift+j` is global, has a palette entry ("Go to Tools",
   Navigation), and appears in the help overlay (+1 row in the help
   snapshots) and in `KEYBINDINGS.md`. `Not run · …` / `Not queued · …`
   cut the reason and keep the verb. **The deviation `Not run ·
   192.0.2.10 excluded from scope` is accepted.** It reads as a status
   line, the info dialog keeps the full sentence, and an IPv6 target is
   cut with `…` rather than overflowing.
5. **Confirm dialogs: done.**
   - The command is a `$ ` block with continuation rows hanging 2
     cells. It is cut by cells, not words, and hidden characters show as
     `\u{..}` (unit-tested).
   - The block draws in `http.header_value` style.
   - The lead is split into `Active action on 192.0.2.10:443/tcp.` /
     `This exact command runs:`, with no row breaking mid-phrase.
   - There is a blank row before the checkbox, `[ ]` is in `key`, and
     the key line names Space.
   - The override title `Out of scope · run nxc: spray?` and its
     `Intrusive action on …` lead close the gap where an intrusive
     out-of-scope run never said "Intrusive".
   - At 60×16 the long ffuf command fits whole, with the checkbox, key
     line and buttons. A forced 60-flag command shows `… N more rows ·
     widen the terminal` (muted) and keeps `[ Run ]`, the box and `Esc
     cancels` (asserted).
6. **Safety and evidence: done.** Every `Run ▸` row is `starts_tool`.
   A lone matching letter only highlights it, while ordinary menus
   still run a lone match (both tested). The service-menu snapshots
   exist at 80×24 and 200×60. At 80×24 the submenu cannot sit beside
   the parent, so it overlaps the parent's labels. The highlighted `▸
   Run` stays visible and the submenu's first row lines up with it,
   which is acceptable for a cascading menu. The dialog snapshots are
   now over Target › Services. Evidence gap: no submenu snapshot shows a
   `no wordlist` row, because the ffuf rows show `not installed` first.
   The wordlist dialog snapshot covers the path, so this is not
   blocking.

The new user-visible behaviour is right. Name-only hosts are resolved
and their addresses scope-checked. "Don't ask again" re-prompts once
when the binary or wordlist changes, and `CONFIG.md` says why. A scope
change while the dialog is open refuses with `Not queued`. The
`CONFIG.md` safety bullets were updated to match.

#### Requests

1. **Fix now: never fill placeholders in untrusted reason text.**
   `info_dialog` sets `d.fill = true` for every variant. In
   `app.rs` the `AppRequest::Confirm` path then runs `fill_keys` over
   `message`. For the `Can't run <label>` variant, `message` is the
   reason, and `UnsafeValue` embeds the raw value. That value is a host
   name taken from an imported scan (cert or PTR names are
   attacker-chosen). A host named `{config.dir}` therefore reads as your
   config path in the dialog, and one named `{proxy.toggle_intercept}`
   reads as `Ctrl+T` in key colour. The clipboard still gets the
   unfilled reason, so the dialog and the copy disagree. This breaks
   §15.5 (untrusted text is drawn as is) and `Dialog::fill`'s own doc
   comment ("never text that could hold braces from elsewhere").
   Set `fill` only for the `WordlistMissing` variant, or fill the fixed
   sentence before it is built and leave `fill` off. Add a regression
   test: an `UnsafeValue` whose value is `{config.dir}` (and one whose
   value is an action id) appears byte-for-byte in the shown dialog.

#### Folds (carried; add to the S3 follow-up list)

- §15.11 #7–10 are not done and remain folds as written.
- §15.11 #11 is partly done. The override title is done. Still open:
  the intrusive first-run sentence (`Intrusive actions can lock
  accounts or change data · hexe asks every time`), `{output_file}`
  drawn muted with its note, and the `No include rule · a adds this
  host` chip toast.
- §15.11 #12 is done.
- **F1.** The info dialog of a disabled intrusive row says so: a lead
  line `Intrusive action · <reason>` (pass the class to
  `info_dialog`).
- **F2.** Without a config directory the wordlist dialog reads `in the
  config directory/config.toml:`. Word the fallback as `in config.toml
  in your config directory:`. Add a test or snapshot with a real
  `--config-dir` so the path is shown. Today's snapshot only shows the
  fallback.
- **F3.** Give the command block its own background. The dialog body is
  `surface` too, so `on surface` (my wording in §15.11 #5) adds nothing.
  Because rows are cut by cells, a space at a row break is invisible:
  `-w /` + `home…` cannot be told from `-w / home…`. Use `bg` (or a
  `code_bg` token) behind the block, padded to the block width, so
  every cell of the command, including edge spaces, is visible in
  colour. The `$ `/hanging-indent frame still carries it in monochrome.
- **F4.** Resolving a name-only host can take up to 3 s with nothing on
  screen. Show `Resolving www.example…` in the status bar while
  `preparing` is pending (and `checking…`-style feedback if the row is
  activated again).
- **F5.** With several out-of-scope addresses (now up to 16 after
  resolution), the override body reads `192.0.2.10, 192.0.2.11 is not
  in scope`. Use `are` for more than one, and above 3 use
  `192.0.2.10 +N more are not in scope` with the full list in the job's
  log, like the scope toasts' `+1`.

Checklist: (1) Disabled rows now lead to the fix, and the reload makes
the wordlist fix one save. (2) Keyboard and mouse are equal: row
activation, Copy/Close, the checkbox and `Alt+Shift+J` all work both
ways. (3) Tools has a key and a palette entry. "Don't ask again" still
has no way back (fold #9). (4) The toast budget, the dialog rules and
the menu column now match the house patterns. (5) Verified at 60×16,
80×24 and 200×60. The cut path is asserted.

UX CHANGES REQUESTED [S3]: request 1 (no placeholder fill over
untrusted reason text, plus a regression test) is fix-now. Everything
else in §15.11 #1–6 is signed off. F1–F5 and the open parts of §15.11
#7–11 are folds. Once request 1 lands with its test, this is a
sign-off without another review round.

### 15.13 HTTP(S) actions (S5, as built; reviewed in §15.14)

Design: `docs/design/target-overhaul.md` §2, §4, §7. Evidence:
`tools/target/tests/s5.rs` (state, real app, snapshots
`target_services_s5_{tls,urls}` at 80×24 and 200×60) and
`crates/hexe-core/tests/s5_actions.rs` (fake `ffuf`/`sslscan` scripts on a
PATH built from scratch, a real loopback server for the replay).

**Menu.** A service menu gets a group after `Run ▸`:

| Row | Enabled | Disabled reason (≤ 19 cells, `explains()`) |
|---|---|---|
| `Send example request to Recast` (`^R`) | HTTP services | `not an HTTP service` |
| `Replay ffuf hits through hexe…` | the service has URLs | `no URLs yet`, `replaying…`, `results unavailable`, `loading…` |
| `Create finding from TLS result` (`Alt+F`) | the newest TLS result has an issue | `no TLS scan yet`, `nothing weak found`, `results unavailable`, `loading…` |

The disabled result rows stay reachable: activating one runs it, and its
toast says what to do (`No URLs to replay · run ffuf first`, `No TLS
scan yet · run sslscan first`, `Can't read this service's results ·
<why>`). Each row is a palette action (`target.services.example_request`,
`.replay_hits`, `.tls_finding`); no new keys. The example-request row is
built from **Send to Recast** (`Ctrl+R`, the example request in the
Services view; `^R recast` in the status bar on HTTP services), the
finding row from **Create finding from this** (`Alt+F`). `Run scan
profile` comes with the scanner (H1, §15.14 #2).

**Send example request.** Since L7 it goes through the session-template
builder (`Action::SendUrlToRecast` with the service's `scheme://name/`
and the host): with `[target] url_template = "session"` (default) the
newest same-origin, in-scope history request's headers are carried, else
the plain `GET /` with `Host`, `Accept: */*`, `Connection: close`; see
`recast.md` §10a. Opened in a new Recast tab; nothing is sent
(rule 9), the tool does not switch (Recast's usual toast). It
connects to the host's first address (the scope-checked one); `Host`
is the best validated name as for `{host}` (user, scan, certificate,
PTR), else the address (IPv6 bracketed), with `:port` unless it is the
scheme's default; `https` for TLS services and names starting
`https`, the name then also being the SNI. Values pass the S3
validators; a host with neither a valid address nor name toasts
`No example request · the host has no address…`.

**URLs row.** Under an expanded service: `URLs · 3` (label in text
colour) once ffuf found some, `URLs · 3 · replaying…` while a replay
runs, `URLs · loading…` while read, `URLs · unavailable` (warn) when
the read failed, else `URLs · none yet`; `Job runs · see Tools` and
`Findings · see Findings` until those groups are listed (F7). Its
detail: `URLs (N)`, then (L4, QA-176) when the newest ffuf run dropped
hits a warn line `Last run kept 2 of 16 hits · 10 invalid · 4 for another
host · 2 over the 10000 cap` (invalid: malformed entries or URLs that
fail validation; another host: a URL not on the service's address or
validated name and port; the cap: ffuf's report cap or the service's
10 000), shown under the empty state too when every hit was dropped; the
`[ Replay through hexe… ]` button (`[
Replaying… ]`, muted and inert, while one runs), the muted line `In-scope
URLs only · responses show in Logger` (wrapped), then one row per
URL in natural order (`/p2` before `/p10`): status (green 2xx, warn 5xx,
muted 4xx), length, the path and
query (the origin is the service's), `→ redirect` muted; all
escaped; at most 500 rows then `… N more`. The job's own Results list
dropped hits as one row (`drop   14 ffuf hits · malformed or not a valid
URL`), not counted as a result. The service detail adds
`URLs  N found by ffuf · in the URLs row`.

**TLS scan.** The service detail shows the newest sslscan result:
`TLS scan · job #7 · <time>`, Protocols (enabled ones), Ciphers
(`N accepted`, `(list cut)` at the cap), Subject, Issuer, Expires,
Signature, Key, then Issues (`Medium Weak cipher · DES-CBC3-SHA …`:
the severity word alone in its `severity.*` token, padded to the
widest, the kind in text, the detail muted) and the `[ Create finding ]`
button, or `Issues  none · no weak protocol, cipher or key` (ok).
Every value is tool or certificate text, escaped.

**Replay** (row, palette or button): with no URL in scope it toasts
`Nothing to replay · N not in scope` (the tools' reading: no include
rule, nothing in scope; no override is offered). Else an affirm dialog
`Replay N ffuf hits through hexe?`: `hexe sends a GET to each every
250 ms (about 2 min)` (n × interval), `Responses show in Logger as
tool:ffuf`, `Skipped: N not in scope, M excluded`, `Not sent: 9 500
over the 500 cap` (its own line: appended to Skipped it is cut at 80×24);
`Replay` / `Cancel`. Confirmed: toast
`Replaying ffuf hits · Logger shows them`; the engine plans again
against the live scope and checks each URL once more before sending;
done: `Replayed N · M failed · K skipped · Logger` (Success, Warn when
some failed); after 5 failures in a row the engine stops: `Replay
stopped · 5 failures in a row · sent N · Logger` (Warn). One replay per
service at a time (asking again while one runs toasts `Already
replaying this service's hits`). L7 (fold F1): while it runs, the menu
row is `Stop replaying ffuf hits` and the URLs row reads `Replaying…
[ Stop ]`; Stop toasts `Stopping the replay…` and the done toast is
`Stopped · sent N · Logger`. Quitting or switching projects cancels it
too. The confirm has a `[x] Send my session (Cookie/Authorization) with
each request` checkbox, ticked by default only when `[target]
url_template = "session"`, and a line `Real traffic with your session goes
to https://www.example` (`+N` for more origins):
each origin's requests then carry the headers of its best same-origin,
in-scope Proxy/Recast request (the L7 builder; without one they stay
bare), the toast reads `Replaying with session · Logger shows them` and
the done toast `Replayed N with session · …`. A host name connects to the
asset host's scanned addresses (or, without any, to what it resolves to
right then), each checked against the scope; redirects are not
followed.

**Create finding** (row, `Alt+F`, palette or button): no confirm, as
V3's Create finding from this. It goes through Findings' own create path
(`Created F-n …` toast, duplicate hints, no tool switch) with the title
`Weak TLS configuration on 192.0.2.10:443`, the worst issue's severity,
CWE-326/327 first, the description listing the issues (tool text made
Markdown-inert), generic remediation, the tag `tls`, the service as
asset (`service_ref`) and the job run as evidence. Without a weak
result `Alt+F` toasts `Nothing to record · the last TLS scan found
nothing weak` (or `no TLS scan yet · run sslscan first`).

**A finished job** on the service (its `JobChanged` notice) makes the
view read the service's URLs and TLS results again.

Open questions for UX: (1) the S5 rows sit at the top level next to
`Run ▸` rather than inside it; (2) `Run scan profile` is always shown
disabled on HTTP services until H1; (3) the replay has no progress or
cancel in the UI (it toasts when done).

### 15.14 Review of S5 at `95532b7` (implementation `0bf552b`): UX CHANGES REQUESTED [S5]

Reviewed from the code and the snapshots. Code:
`tools/target/services/{menu,mod,render}.rs`, `tools/target/mod.rs`
(`example_request`, `ask_replay`, `ask_tls_finding`, the replay reply,
`Pending::{Replay,TlsFinding}`), `tools/target/actions.rs`, `menu.rs`
(`mnemonic`, `explains`), `ui/menu.rs` (width and scroll), `theme/styles.rs`
(the `severity.*` tokens), `app.rs` (`findings_action`) and
`hexe-core/src/actions/replay.rs` (pacing and cancel). Snapshots:
`target_services_s5_{tls,urls}_{80x24,200x60}` and
`s3_qa__run_submenu_{80x24,200x60}`. Nothing was built or run.

What works. The example request does what rule 9 asks. It builds a
`GET /` from validated values only, uses SNI for names, leaves the
default port out of `Host`, opens a tab and never switches tools.
`Ctrl+R` reuses the global Send to Recast binding instead of adding a
new key, which is right. The URLs row follows the house group-row
pattern: the label is muted until something is found, then shown in
text colour, with a count. The URL list puts the path first, uses the
status colours, escapes everything (`\x1b[2J` in a redirect shows as
text in both sizes) and stops at 500 rows. The TLS block reads as a
field list in the same column as the service fields, and every value is
escaped (`www.example\x1b]52;…` in Subject). Both buttons work by mouse
(tested). A finished job makes the view read the results again. The
replay is manual, scope-checked twice and paced, and its confirm states
the rate, where the responses go and what was skipped.

#### Open questions (decided)

1. **Top level, not inside `Run ▸`. Kept.** S3 defines `Run ▸` as
   "start an external tool as a job". Every row in it is `starts_tool`
   (a letter only highlights it), its confirm shows the exact command,
   and its toast hands off to Tools. None of the S5 rows fits that
   contract. The example request sends nothing. Create finding is a
   local record. The replay uses hexe's own client and has its own
   confirm. Putting them in `Run ▸` would make the submenu mean two
   things and hide the most common HTTP verb (Send to Recast) one
   level down. Comparable tools also keep Send to Recast at the top of their
   menus. Keep the group directly after `Run ▸`, in this order: Send
   example request, Replay, Create finding.
2. **`Run scan profile`: remove it until H1** (fix-now 2). A disabled
   row is worth its space when its reason leads to a fix the user can
   make (S3's `not installed`, `no wordlist`). This row has no fix. Its
   reason is a checklist id (`(H1)`) that means nothing to a user, its
   palette entry can only toast "not built yet", and it costs the row
   that 80×24 no longer has (see 4 below). H1 adds the row back with a
   real action.
3. **Replay without cancel or progress: acceptable for now, with
   conditions** (fix-now 7). Responses show up in Logger as they
   arrive, so the user can follow the successes there. Two things are
   not acceptable. (a) A running replay is invisible in Target: the
   row, the button and the URLs row look exactly as they did before.
   (b) The run is not bounded in practice. `replay` is sequential with
   a 10 s timeout per request, so 500 URLs on a host that has stopped
   answering keep going for about 83 minutes, and nothing in the UI
   can stop them. The engine already holds a `CancellationToken`. A
   Stop control is a fold (F1). A stop after repeated failures is
   fix-now.

#### Evidence on the snapshots

- `s3_qa__run_submenu_80x24`: the root menu is now 21 rows high (rows
  3–23 of 24), so it uses the full height and has no room to spare. One
  more row, or one `ServiceMenuHook` group, makes it scroll. Removing
  `Run scan profile` gives one row back. The submenu still covers the
  parent's labels as accepted in §15.12 #6, and the S5 labels are cut to
  16 cells under it. That is acceptable for a cascading menu.
- Neither the menu snapshots nor any other snapshot shows the S5 rows in
  their most common state: no ffuf and no sslscan yet. Both snapshots
  show `loading…`. In that state the right column reads `no URLs found
  yet · run ffuf first` (34 cells) and `the last TLS scan found nothing
  weak` (36). `ui::menu::size` widens the menu to its widest row, so
  the root menu grows to about 72 cells, which is most of an 80-column
  screen. §15.12 #1 set a limit of 19 cells for every right-column
  reason, and these four break it (fix-now 1).
- `target_services_s5_tls_*`: the tree says `Job runs · none yet`
  while the detail pane says `TLS scan · job #7`. After Create finding,
  `Findings · none yet` would also be wrong. Both group notes are fixed
  strings (`group_note` returns `none yet` for every group except URLs).
  Before S5 nothing could fill them. Now S5's own screen contradicts
  them (fix-now 5).
- `target_services_s5_tls_*`: the issue severities use `danger` for
  Medium and above and `warn` below. Findings and the theme use
  `severity.high` (danger, bold), `severity.medium` (warn, bold),
  `severity.low` (info) and `severity.info` (muted). The same "Medium"
  would be red in Target and amber in Findings (fix-now 6).
- `target_services_s5_urls_80x24`: the line that explains the replay
  button is cut to `Sends each again from hexe (i…`. That line is the
  only explanation, so at the minimum size the button has none
  (fix-now 9). At 80×24 the TLS head line is cut to `TLS scan · job #7
  · 2026-11-01 …`. That is minor (F8).
- No snapshot shows either confirm dialog. Their layout at 80×24 is
  unverified (fix-now 10).

#### Fix-now requests

1. **Right-column reasons at most 19 cells; the full sentence goes in
   the toast.** Use `no URLs yet` (11), `no TLS scan yet` (15),
   `nothing weak found` (18), `results unavailable` (19, see 4) and
   `replaying…` (10, see 7). Mark the Replay and Create finding rows
   `explains()`, so activating a disabled row runs the action and its
   existing toast teaches the next step (`No URLs to replay · run ffuf
   first`, `No TLS scan yet · run sslscan first`, `The last TLS scan
   found nothing weak`). Extend the S3 test that asserts every reason
   is ≤ 19 cells to cover `result_rows`.
2. **Remove `Run scan profile`** from the service menu, from
   `TargetCmd::all()` (palette) and from `KEYBINDINGS.md`. Drop
   `NO_SCANNER` and `SCAN_PROFILE_LATER`. Record it on the H1 checklist
   line: "adds Services › Run scan profile". Update §15.13's table.
3. **Show `Ctrl+R` on the example-request row.** Build the row from
   `Action::SendToRecast` with the label `Send example request to
   Recast`, the same way `Copy URL` uses `Action::CopyUrl`, so the
   key column shows the live binding (`^R`). Keep
   `target.services.example_request` as a palette entry. On an HTTP
   service, add `^R recast` to the Services status-bar quick actions,
   before `M-M menu`.
4. **A failed results read must not look like "nothing found".** When
   `Results.error` is set, `urls` and `tls` are empty, so today the
   menu says `run ffuf first`, the URLs row says `· none yet`, and
   Replay toasts `No URLs to replay · run ffuf first`. All three are
   wrong. Use `results unavailable` (menu), `URLs · unavailable` in
   `warn` (row) and `Can't read this service's results · <why>`
   (toast). The detail pane already shows `Unavailable · …`. Add a
   test.
5. **Group notes must not claim "none yet" when they don't know.**
   Until Job runs and Findings are wired (F7), draw `Job runs` and
   `Findings` with no note, or with a muted `· see Tools` / `· see
   Findings`. Do not write `none yet`. If the jobs list for the service
   is already in the results load (`JobRecord` is linked by
   `service_id`), show its count, as URLs does. Update
   `target_services_s5_tls_*`.
6. **TLS issue severities use the theme's `severity.*` tokens**
   (`findings::render::severity_style`). Colour only the severity word.
   Draw the issue kind in `text` and the detail in muted. Pad the
   severity to a fixed width (`Medium`, 6 cells) so the kinds line up.
   Update §15.13 ("danger for Medium and up, warn below").
7. **Make a running replay visible, and bound it.**
   - While a replay runs, the URLs row reads `URLs · 2 · replaying…`.
     The menu row is disabled with `replaying…` and is `explains()`, so
     activating it gives today's `Already replaying this service's
     hits`. The detail button reads `[ Replaying… ]` in muted and is
     inert.
   - The confirm states the length and the cap. The first line is
     `hexe sends GET to each, one every 250 ms (about 1 min)`. The
     estimate is n × interval, rounded to `s` or `min`. When the plan
     hit `MAX_REPLAY`, the Skipped line adds `, 9 500 over the 500
     cap`. Today a service with 10 000 stored hits reads `Replay 500
     ffuf hits` and does not say that 9 500 are not sent.
   - The engine stops after 5 consecutive failures (connection, TLS or
     timeout). The toast is `Replay stopped · 5 failures in a row ·
     sent N · Logger` (Warn). Add a test with a loopback port that
     refuses connections.
8. **Create finding follows V3: no confirm, `Alt+F` works.** V3's
   "Create finding from this" (`findings.create_from`, `Alt+F`) creates
   the draft at once. Its toast is `Created F-n …` and duplicate hints
   handle repeats. Asking first only in Target is inconsistent, and the
   draft can be edited anyway. Today `Alt+F` in Services toasts
   `Nothing to record`, because Target has no `finding_source`.
   - Implement `ToolView::finding_source` for the Services view: the
     selected service's newest weak TLS result, else
     `Err("no weak TLS result on this service")`.
   - Build the menu row from `Action::Findings(FindingsCmd::CreateFrom)`
     with the label `Create finding from TLS result` (no `…`, because
     it no longer asks), so it shows `Alt+F`.
   - The `[ Create finding ]` button and the palette entry run the same
     path.
   - Drop `Pending::TlsFinding` and its dialog.
9. **The URL list's explanation must fit at 80×24.** Wrap it (give the
   `DLine` a hang, as field rows have) or shorten it to fit 32 cells.
   Use one term for where the responses go. The hint says "history",
   the dialog says "history as tool:ffuf (Logger)", and the toasts say
   "Logger". Proxy › HTTP history shows `source = proxy` only, so
   "history" sends the user to the wrong place. Suggested text:
   `In-scope URLs only · responses show in Logger`.
10. **Evidence.** Add snapshots at 80×24 of:
    - the service menu with no ffuf and no sslscan results (the common
      state, after 1 and 2);
    - the replay confirm with skipped and over-cap lines (after 7);
    - the URLs row and menu while a replay runs.

#### Folds (for an S5 follow-up line)

- **F1.** Stop a running replay. While one runs, the menu row becomes
  `Stop replaying ffuf hits` and the detail button becomes `[ Stop ]`
  (the engine's `CancellationToken`). The done toast reads `Stopped ·
  sent N · Logger`. Later, run replays as Tools jobs, so they get
  progress, a log and cancel for free.
- **F2.** Make URL rows actionable. `Enter` or a click on a row opens a
  `GET <path>` for that URL in Recast (same builder as the example
  request, nothing sent). The row's menu adds Copy URL and Show in Site
  map.
- **F3.** Add a muted column header to the URL list (`Status  Length
  Path`) and an `s` key to sort by status, for lists of hundreds of
  rows.
- **F4.** Show the weak accepted ciphers under `Ciphers` (`3 accepted ·
  1 weak: DES-CBC3-SHA`), not only the count.
- **F5.** Make `job #7` in the TLS head a button that opens that job in
  Tools (S4's open-results path).
- **F6.** `Nothing to replay · N not in scope` should teach the fix:
  `… · a adds this host`. Do this together with S3's open chip-toast
  fold.
- **F7.** Fill `Job runs` and `Findings` with counts and lists (the
  service's `JobRecord`s; findings whose asset `service_ref` is the
  service). Then fix-now 5's interim wording goes away.
- **F8.** At narrow widths, wrap the TLS head's time onto its own row
  instead of cutting it.
- **F9.** Draw `Expires` in warn within 30 days and in danger when past.
- **F10.** Since S5, typing `s` in the service menu only highlights
  `Send example request…`. Before, it ran `Show in Site map`, whose key
  column says `s`. This is accepted: mnemonics are type-ahead, and the
  key column shows the outside-menu binding. If it confuses testers,
  look at it again.

Checklist: (1) The example request and the result rows are easy to
find from the menu and the detail pane. Disabled reasons need to fit
and teach (1, 4). (2) Keyboard and mouse are equal for both buttons and
the menu. `Alt+F` is missing (8). (3) A running replay is hidden (7),
and `Run scan profile` is a dead end (2). (4) Severity colours (6), the
create-finding confirm (8) and "history" versus "Logger" (9) differ
from the rest of hexe. (5) At 80×24 the menu height is used up, the
reason widths break the layout, and the replay explanation is cut (1,
2, 9). 200×60 is fine.

UX CHANGES REQUESTED [S5]: fix-nows 1–10. F1–F10 are folds. Re-check
from the updated snapshots and tests; no full review round is needed
unless 7 or 8 changes shape.

### 15.15 Re-check of S5 at `400ccf1` (fix `ec46e6c`): UX CHANGES REQUESTED [S5]

Re-checked from `tools/target/tests/s5.rs`, its snapshots
(`target_services_s5_{tls,urls}_{80x24,200x60}` and the new
`_menu_empty_80x24`, `_replay_confirm_80x24`, `_replaying_80x24`,
`_replaying_menu_80x24`), `s3_qa__run_submenu_{80x24,200x60}`,
`services/{menu,render,mod}.rs`, `tools/target/mod.rs` (`ask_replay`,
`replay_estimate`, `tls_finding_source`, the replay reply, the hints),
`app.rs` (`build_menu`) and the KEYBINDINGS/checklist diffs. Nothing was
built or run.

#### Fix-now requests 1–10

1. **Done.** The reasons are `no URLs yet`, `no TLS scan yet`, `nothing
   weak found`, `results unavailable`, `replaying…`, all ≤ 19 cells
   (`every_result_row_reason_fits_19_cells` covers every state). Both rows
   are `explains()` and their toasts teach the next step (tested).
   `_menu_empty_80x24` shows the common state.
2. **Done.** The row, the palette entry and the KEYBINDINGS mention are
   gone (tested), and H1 records it. The root menu is 20 rows at 80×24.
3. **Done.** The row is `Action::SendToRecast` and shows `Ctrl+R`.
   At 200×60 the hints read `… · i import · ^R recast · M-M menu · …`.
   At 80×24 the bar keeps only the first three hints, so `^R recast`
   drops (F11).
4. **Done.** The menu says `results unavailable`, the row says `URLs ·
   unavailable` in warn, the toast says `Can't read this service's results
   · <why>`, and the detail pane says `Unavailable · …`. One test checks
   all four.
5. **Done in the tree, not in the detail pane** (new request 1). The
   rows read `Job runs · see Tools` and `Findings · see Findings`, in
   muted.
6. **Done.** Only the severity word uses its `severity.*` token. It is
   padded to the widest word, so `Medium Weak cipher` and `Low    Legacy
   protocol` line up at 200×60. The kind is in text and the detail in
   muted.
7. **Done.** While a replay runs, the row reads `URLs · 2 · replaying…`
   (`_replaying_80x24`), the menu row reads `replaying…` and stays
   reachable (`_replaying_menu_80x24`), and the button reads `[
   Replaying… ]`, muted and without a hit region (tested). The confirm
   gives the estimate (`about 2 min` for 500 × 250 ms). The engine gives
   up after 5 failures in a row (core test), and the toast says `Replay
   stopped · 5 failures in a row · sent N · Logger` (tested).
   **Deviation accepted:** the cap note is its own line, `Not sent: 9 500
   over the 500 cap`. Appended to Skipped, the line would be about 59
   cells, wider than the dialog's inner width at 80×24
   (`_replay_confirm_80x24` is 56 cells wide). Keeping "out of scope"
   (Skipped) apart from "over the cap" (Not sent) is also clearer. They
   are different reasons, and only the second one can be changed by
   running again.
8. **Done.** There is no confirm, `Pending::TlsFinding` is gone,
   `finding_source` comes from the Services view, and `Alt+F`, the row,
   the button and the palette entry all go through the same create path
   (tested). **Deviation accepted:** `build_menu` does not add its own
   pair when the tool's menu already holds a Create finding row. Without
   that check, `insert_after_sends` would now land right after the
   example-request row, because that row is a Send to Recast item.
   The menu would then show two Create finding rows with the same
   `Alt+F`, and `Add as evidence to…` would sit between Send and Replay.
   Before S5 the Services menu had no send group, so it never had the
   pair, and nothing is lost. `_menu_empty_80x24` goes through the app's
   `build_menu` and shows one row. `Add as evidence to…` works from the
   palette now that a finding source exists (F12).
9. **Done.** The explainer reads `In-scope URLs only · responses show in
   Logger` and wraps at its indent at 80×24. The dialog and the toasts
   also say Logger.
10. **Done.** All four snapshots exist, and each shows what it is meant
    to show.

#### Requests

1. **Fix now: the detail pane of `Job runs` and `Findings` still says
   "none yet".** `services/render.rs` `group_lines` falls back to
   `Group::empty()` for these two groups. It draws `No job runs yet ·
   Tools run on this service appear here` and `No findings yet ·
   Findings about this service appear here`. These are the claims #5
   removed from the tree, one `↓` away. The TLS detail on the same
   service says `job #7`, and after Create finding the Findings line is
   wrong too. "Appear here" also promises something that does not happen
   until F7. Until F7, draw the head (`Job runs` / `Findings`) and a
   muted `Not listed here yet · see Tools` / `Not listed here yet · see
   Findings` with a hang of 2, as in #9, so it wraps at 80×24 (the
   second line is 34 cells). Add a test: no group's detail lines contain
   `none yet`, `No job runs yet` or `No findings yet`.

#### Folds (add to F1–F10)

- **F11.** Put `^R recast` before `i import` in `HTTP_SERVICE_HINTS`
  so it stays at 80×24. On an HTTP service it is more often the next
  step than importing.
- **F12.** If a later group frees a row at 80×24, add `Add as evidence
  to…` right after `Create finding from TLS result`, as V3 pairs them
  elsewhere.
- **F13.** S3's `Run ▸` reason `the engine is starting` is 22 cells
  (`_menu_empty_80x24`), so the menu widens to 53. Shorten it to
  `engine starting` and add `run::NO_ENGINE` / `run::CHECKING` to the
  ≤ 19 cell test.
- **F14.** `alt_f_in_services_records_the_tls_result` only asserts
  that the toast is not `Nothing to record`. Assert the
  `CreateFinding` request, or `Created F-`.
- **F15.** The Skipped line prints `0 excluded`. Leave out a zero part
  (`Skipped: 1 not in scope`).

Checklist: (1) The next step is clear in every S5 state, including no
results yet, unreadable results and a running replay. (2) Keyboard and
mouse are equal, `Alt+F` works, and the button is inert while it runs.
(3) Nothing is hidden. `Run scan profile` is gone and the replay shows
that it is running. (4) Severity colours, the create path and Logger now
match the rest of hexe. The one exception is request 1. (5) 80×24 is
verified by four new snapshots, and the menu fits in 20 rows. 200×60 is
fine.

UX CHANGES REQUESTED [S5]: request 1 (the Job runs / Findings detail
empty state, plus a test) is fix-now. Fix-nows 1–10 of §15.14 are
signed off, including the two deviations in 7 and 8. F1–F15 are folds.
Once request 1 lands with its test, this is a sign-off without another
review round.

### 15.16 SMB actions (S7, as built; reviewed in §15.17, re-checked in §15.18)

Design: `docs/design/target-overhaul.md` §4, §6, §7. Evidence:
`tools/target/tests/s7.rs` (state, real app, snapshots
`target_services_s7_smb` at 80×24 and 200×60) and
`crates/hexe-core/tests/s7_smb.rs` (a fake `nxc` script on a PATH built
from scratch; nothing connects anywhere).

**Run ▸ rows** on SMB services (`microsoft-ds`, `netbios-ssn`, `smb`,
TCP 139/445), in definition order (§15.17 #1): `nxc: host info` (OS,
domain, signing, SMBv1), `nxc: signing check`, `nxc: null session`,
`nxc: guest session`, `nxc: shares (null session)`, `nxc: shares
(password)`, `nxc: shares (NTLM hash)`; the last two are each a submenu
of the project's credentials of that kind only (S6's picker). Without
one of the kind (or none at all) the row reads `needs a password` /
`needs NTLM hash`; its info dialog says `needs a stored NTLM hash
credential · add one in Target › Credentials` and its default button
`Add credential…` opens the form with Kind preset and Hosts prefilled. The secret goes to nxc as a 0600 file
(`-p`/`-H «cred-file:<label>»` in the shown command), never in argv.

**Menu.** After `Create finding from TLS result`, SMB services (and any
service with nxc results) get `Create finding from SMB result`; disabled
reasons (≤ 19 cells, `explains()`): `no SMB result yet`, `nothing risky
found`, `results unavailable`, `loading…`. Activating a disabled one
toasts `No SMB result yet · run an nxc action first` or `Nothing to
record · nxc found nothing risky`. Palette
`target.services.smb_finding`; `Alt+F` on an SMB service or one with nxc
results takes the SMB path with the same toasts (a weak TLS result still
wins over nxc results with nothing risky). The status bar adds `M-f
finding` when the selection's results can make one. No new keys.

**SMB block** in the service detail, after the TLS scan: `SMB · nxc` (`SMB
· N nxc runs` when several are folded), then ` · 1 High` (the worst
severity and its count, in its token), then `Last run    job #9 · <time>`
(a field that wraps; `TLS scan` + `Last run` likewise). Each field comes
from the newest run that reported it: OS, Name, Domain, Signing
(`required` ok / `not required` warn), SMBv1 (`enabled` warn / `disabled`
ok), `Sessions    null allowed · guest refused` (each value in its role, a
side never tested left out), then one Shares field per identity (null
session, guest, each `DOMAIN\user`; newest run of each, anonymous first):
`N listed · as null session`, then a table: name padded to the widest
(≤ 16 cells, `…`), `READ`/`READ,WRITE` (warn when writable)/`—` padded
to 10, remark muted and cut at the pane edge (dropped under 6 cells); at
most 200 then `… N more`; or `Shares  not listed · STATUS_ACCESS_DENIED`.
A run a parser cap cut shows `Output  (cut) · job #N hit a parser cap ·
its raw output is in Jobs` (QA-183). Then Issues as in the TLS block
(severity word in its token, kind, detail muted, wrapped rows hanging
under the kind: `High  Writable share · Public (as null session)`) and
`[ Create finding ]`, or `Issues  none · nothing risky reported` (ok).
Jobs › Results: `SMBv1 enabled · null session allowed · guest session
refused · 2 shares`. All host and tool text escaped.

**Create finding** (row, palette, `Alt+F`, button): one draft per
service, V3's path, no confirm: `<issue> on host:port` for one issue,
else `Weak SMB configuration on host:port`; the worst severity; CWEs
924 (signing), 327 (SMBv1), 287 (null/guest), 732 (writable share); the
service as asset (`smb` scheme); the description lists each issue with
its job; the worst issue's job as evidence. Writable shares are High when
listed by a null or guest session, Low with a credential.

### 15.17 Review of S7 at `679c8cd` (implementation `441155e`): UX CHANGES REQUESTED [S7]

Reviewed from the code and by running the app. Code:
`tools/target/services/{menu,render,text}.rs`, `tools/target/mod.rs`
(`smb_finding_source`, `finding_source`), `tools/jobs/render.rs`
(`result_text`), `hexe-core/src/actions/{registry,prepare}.rs` (row order,
`NoCredentialsOfKind`), `hexe-core/assets/actions.default.toml` (the
seven nxc rows) and `hexe-core/src/assets/smb.rs` (the fold). Snapshots:
`s7__target_services_s7_smb_{80x24,200x60}`. The app was built and driven
in a pty at 80×24 and 200×60, at 256, 16 and no colour, with the fake
`nxc` from `tests/s7_smb.rs` on a PATH holding only fakes, the memory
keychain, a scratch config/data dir and a 127.0.0.1-only nmap import. No
real tool ran and nothing left the box.

What works. The secret never reaches argv. The password run's dialog
reads `Credential: lab admin (CORP\admin) · passed in a 0600 file removed
when it ends`, and the command shows `-p '«cred-file:lab admin»'`. The
S6 credential submenu tags `for this host` correctly. Every host and tool
value in the SMB block is escaped (`\x1b]52;…` stays text at both sizes).
The block uses the house roles well. `not required`, `enabled`,
`allowed` and `READ,WRITE` are `warn`, `refused` is `ok`, remarks are
muted, and the severity words use the `severity.*` tokens. In 16
colours they map to yellow, bright green and bright red. With no colour,
every risky value is still a different word, so nothing depends on
colour alone. `Create finding` works from the row, the palette, `Alt+F`
and the button, by keyboard and mouse (right-click → row, click `[
Create finding ]` → `Created F-1 · Alt+Shift+F goes there`). The
disabled row explains itself (`no SMB result yet`, 17 cells) and, when
activated, toasts `No SMB result yet · run an nxc action first` (43).
The Jobs Results tab gives a one-line summary per run.

Seen on screen at 80×24 (the `Run ▸` submenu, no credentials):

```
▸ nxc: SMB signing check · nxc 1.2.0
  nxc: guest session · nxc 1.2.0
  nxc: host info · nxc 1.2.0
  nxc: null session · nxc 1.2.0
  nxc: share enumeration (NTLM ha…  needs credentials
  nxc: share enumeration (null session) · nxc 1.2.0
  nxc: share enumeration (passwor…  needs credentials
```

With a password credential stored, the hash row reads `nxc: share
enumeration (NTLM hash) · n…  cannot run` and the password row `nxc:
share enumeration (password) · nxc 1.2.0 w…  ▸`.

#### Must-fix

1. **`Run ▸` order and labels.** Rows are sorted by class, then by label
   byte order. Upper case sorts first, so `SMB signing check` is the
   first row and the Enter default, above `host info`. The order also
   breaks the workflow (look, then try anonymous, then use a
   credential). The long share labels are cut exactly where they differ
   (`(passwor…`, `(NTLM ha…`).
   - Within a class, keep definition order: built-ins in file order,
     then the user's `[[actions]]` in theirs. The SMB rows then read
     host info, signing check, null session, guest session, shares
     (null session), shares (password), shares (NTLM hash). Document
     this in CONFIG.md (`[[actions]]`: "rows keep the order you write
     them, grouped by class").
   - Labels: `nxc: host info`, `nxc: signing check` (SMB is implied:
     the rows only appear on SMB services), `nxc: null session`, `nxc:
     guest session`, `nxc: shares (null session)`, `nxc: shares
     (password)`, `nxc: shares (NTLM hash)`. The longest, with the
     version and ` with`, is 39 cells, so it fits the submenu at 80×24
     next to a reason. Dialog titles follow (`Run nxc: shares
     (password)?`). Update §15.16 and the comments in
     `actions.default.toml`.
   - Test: on an SMB service, the `Run ▸` row labels come in that order,
     and at 80×24 every label is drawn uncut, both with and without a
     stored credential.
2. **A credential of the wrong kind has a dead-end row.** With only a
   password stored, the hash row's reason is `cannot run`, and its info
   dialog offers only `Copy reason`. With no credentials at all, the row
   says `needs credentials`, and the info text is the generic `needs a
   stored credential` even though only an NTLM hash will do. This
   regresses S6 fix-now 5 (§16.1), where every `needs …` row leads to the
   form.
   - The short reason names the kind: `needs NTLM hash` (15 cells) or
     `needs a password` (16). For several kinds use `needs credentials`.
     When the project has no credentials, an action with `cred_kinds`
     still reports `NoCredentialsOfKind`, so the info text reads `needs a
     stored NTLM hash credential · add one in Target › Credentials`.
     Make the new reasons `run::` consts and add them to
     `every_result_row_reason_fits_19_cells`.
   - Its info dialog gets `Add credential…` as the default button, as
     `NoCredentials` has. The Add form opens with **Kind preset** to the
     first accepted kind and Hosts prefilled with the host. Saving toasts
     `Added <label> · Run ▸ on <host> can use it`.
   - Test: password stored → hash row reason `needs NTLM hash` → its
     button opens the form with Kind = NTLM hash and Hosts = the host.
3. **`Alt+F` on an SMB service points at sslscan.** With no nxc result,
   `Alt+F` on 445/tcp toasts `Nothing to record · no TLS scan yet · run
   sslscan first` (55 cells, also over the 48-cell budget). The SMB path
   is taken only once SMB results exist.
   - Take the SMB source when `is_smb(service)` **or** the service has
     SMB results, and the TLS source otherwise.
   - Copy, the same for `Alt+F`, the row and the palette: no result →
     `No SMB result yet · run an nxc action first` (43); nothing risky →
     `Nothing to record · nxc found nothing risky` (43); loading and
     unreadable as for TLS.
   - Test: SMB service with no results → `Alt+F` toasts the SMB text,
     and the text contains no `sslscan`.
4. **More testing must not downgrade a finding.** The fold keeps the
   newest share list whoever listed it. I ran `shares (null session)`,
   which listed `Public` as writable (High `Writable share · Public (as
   null session)`), then `shares (password)` as `CORP\admin`. The
   detail then shows only the credentialed list, the High issue becomes
   `Low Writable share · Public (as corp.example\admin)`, and `Create
   finding` drafts at Medium. The user loses an anonymous-write finding
   just by running a credentialed check, and nothing on screen says the
   anonymous listing existed.
   - Fold share lists **per identity** (null, guest, each
     `DOMAIN\user`), newest run per identity. Each identity gets its own
     `Shares` field, anonymous ones first, labelled as today (`2 listed ·
     as null session`, `2 listed · as CORP\admin`). The issues come from
     every listing, so the High anonymous write stays next to the Low
     credentialed one, and the draft keeps the worst.
   - The header count stays `N nxc runs`.
   - Test: null listing (writable) then credentialed listing → both
     `Shares` fields are drawn, the issues hold one High and one Low, and
     the draft's severity is High.
5. **Snapshots of the S7 surfaces.** There are two snapshots, both of
   the detail. The rows, reasons and dialogs above were only checked by
   running the app. Add `s7_run_submenu_80x24` (no credentials),
   `s7_run_submenu_creds_80x24` (a password stored, so the hash row is
   disabled with its reason and the password row is a submenu),
   `s7_needs_hash_info_80x24`, `s7_password_confirm_80x24` (credential
   line and command) and `s7_smb_issues_80x24` (detail scrolled to the
   Issues, with both identities from #4).

#### Should-fix (this round if cheap; otherwise carry as folds with the S7 follow-up)

6. **The header is cut at 80×24.** `SMB · 4 nxc runs · newest job #…`
   drops the job and time. Make the head `SMB · 4 nxc runs` (`SMB · nxc`
   for one run), then a field `Last run    job #4 · 2026-11-07 22:07`,
   which wraps like `Seen`. Do the same for `TLS scan · job #7 · <time>`,
   which is 36 cells and cut in the 34-cell pane.
7. **Shares as a table.** Rows are `name  perms  remark` with no
   alignment, so `READ` starts in a different column on each row, and
   remarks wrap under the name at 80×24 (`IPC$  READ  Remote` / `IPC`).
   Pad the name to the widest name (at most 16 cells, cut with `…`) and
   the permission to 10 (`READ,WRITE`). The remark is muted and cut with
   `…` at the pane edge, never wrapped, and dropped when fewer than 6
   cells are left.
8. **Hang wrapped issue lines under the kind.** At 80×24 `High
   Writable` / `share · Public (as` / `null session)` wraps back to the
   severity column, so the severity words stop forming a column. Indent
   continuation lines by the severity width + 1. The code is shared, so
   TLS benefits too.
9. **One word for sessions.** The menu says `null session` / `guest
   session`, the issues say `Null session allowed`, the detail says
   `Null login` / `Guest login`, Jobs says `null session ok` / `guest
   ok`, and §15.16 says `Null session` / `Guest`. Use:
   - Detail: one row `Sessions    null allowed · guest refused` (40
     cells; each value in its role; a side that was never tested is left
     out).
   - Jobs result: `null session allowed|refused`, `guest session
     allowed|refused`, `SMBv1 enabled` (not bare `SMBv1`).
   - §15.16 follows.
10. **A status hint for the quick action.** On a service whose results
    can make a finding, add `M-f finding` before `i import`. The status
    bar is where the house shows the quick actions for the selection,
    and today the SMB service shows only `/ filter · i import`. This
    applies to TLS as well.
11. **The command wrap splits a token into something else.** In the
    password dialog the command breaks as `… --` / `shares`, which reads
    as the end-of-options marker followed by a word. In the S3 command
    renderer, wrap at spaces and hard-break only a token longer than the
    line. This complements §15.12 F3 (edge spaces).

#### Fold-later

- **F1.** §15.11 #8 (drop the tool version from row labels) now costs 12
  cells on all seven SMB rows. Do it with the S3 follow-up.
- **F2.** Credentialed rows: put `1 login as CORP\admin · a failed login
  counts toward lockout` under the credential line in the dialog. It is
  one attempt, but it is an authentication, and the rest of the dialog
  does not say so.
- **F3.** `Sessions` (#9): append the status muted when refused (`guest
  refused · STATUS_ACCOUNT_DISABLED`). It tells a disabled guest apart
  from a wrong password.
- **F4.** Jobs › Output shows nxc's colour codes as `\x1b[1;34m[*]\x1b[0m`.
  Leave the raw output as is, but let the Output view drop SGR sequences
  (`CSI … m` only) from what it draws, with a toggle back to the escapes.
  This is Jobs-wide and applies to any tool that colours its output.
- **F5.** The `URLs · none yet` child row also appears on SMB (and any
  non-HTTP) service, where ffuf never runs. Show it only on HTTP
  services or when URLs exist.
- **F6.** Jobs' 15-cell Action column shows all three share runs as
  `nxc: share enu…`, and after #1 still as `nxc: shares (n…`. Cut long
  labels in the middle and keep the parenthesised tail (`nxc: s…
  (password)`).
- **F7.** Creating a finding twice from the same result silently makes
  F-2. V4's duplicate hint only shows inside Findings. Make the toast
  say it: `Created F-2 · looks like F-1` (≤ 48).
- **F8.** On 80×24 the Issues and the button are below the fold, under
  the port, scope and seen rows. Once #6 lands, show the count in the
  head (`SMB · 4 nxc runs · 1 High`) so the verdict is visible without
  scrolling.

Checklist: (1) What this is and what to do next: the block and the
finding are clear. The wrong-kind and `Alt+F` paths send the user to the
wrong place or nowhere (must-fix 2, 3). (2) Keyboard and mouse: equal.
Right-click → `Run ▸` → row → `[ Run ]`, the button and the disabled row
all work by mouse, and `Alt+M`, `Alt+F` and the palette work by keys. (3)
Hidden paths: the kind requirement is only in the info text (2). There
is no status hint for the quick action (10). (4) Consistency: the order,
the session wording and the cut labels do not match the rest (1, 9).
The dialogs, toasts and roles do. (5) Sizes: 200×60 holds. At 80×24 the
labels (1), the header (6) and the share rows (7) are cut or wrap badly.
Colour: 16-colour and no-colour hold.

UX CHANGES REQUESTED [S7]: must-fix 1–5. 6–11 are should-fix and may
ride with this round or the S7 follow-up. F1–F8 are folds. Once 1–5 land
with their tests and snapshots, a re-check of the new snapshots is
enough.

### 15.18 S7 re-check at `8c19e33b` (fix `cccc67ab`): UX SIGN-OFF [S7]

Checked against `tools/target/tests/s7_ux.rs`, the snapshots
`s7_ux__s7_{run_submenu,run_submenu_creds,needs_hash_info,password_confirm,smb_issues}_80x24`
and `s7__target_services_s7_smb_{80x24,200x60}`, and the code
(`run.rs` reasons and `blocked_dialog`, `services/render.rs`
`hang_wrap`/`issue_lines`, `mod.rs` hints, `jobs/render.rs`,
`actions.default.toml`, CONFIG.md). The 17 `s7` tests pass on main. No
tool ran.

1. **Order and labels: ok.** The rows come in definition order: host
   info, signing check, null session, guest session, then shares (null
   session), (password) and (NTLM hash). The short labels are uncut at
   80×24 with and without a credential, and a test covers both. CONFIG.md
   (`[[actions]]`) and the comments in `actions.default.toml` follow.
   *Leftover, accepted:* next to a reason the version is cut (`· nxc
   1.2…  needs a password`). The label itself is whole. See F10.
2. **Wrong kind: ok.** `needs a password` and `needs NTLM hash` are
   `run::` consts in the 19-cell test. They show with no credentials too,
   since `NoCredentialsOfKind` is reported. The info dialog says `needs a
   stored NTLM hash credential · add one in Target › Credentials`, and
   `Add credential…` is its default. The button opens the form with Kind
   = NTLM hash and Hosts = the host, which a test checks.
3. **`Alt+F` on SMB: ok.** `Alt+F`, the row and the palette toast `No
   SMB result yet · run an nxc action first` or `Nothing to record · nxc
   found nothing risky`. Both are ≤ 48 cells and neither mentions
   sslscan. Tested by key.
4. **No downgrade: ok.** There is one `Shares` field per identity, and
   the anonymous one comes first. The issues keep the High (null session)
   next to the Low (`CORP\admin`), and the draft is High. See
   `s7_smb_issues_80x24`.
5. **Snapshots: ok.** All five are present and read right.
6. **Heads: ok.** The head is `SMB · 2 nxc runs · 1 High`, and `Last
   run` is a field that wraps. `TLS scan` gets its own `Last run` field
   too, which is tested at 34 cells.
7. **Shares table: ok.** Names are padded and `READ` sits in one column.
   Remarks are muted and cut. At 80×24 they are dropped, since fewer than
   6 cells are left.
8. **Hanging issue rows: ok.** Continuation lines start under the kind.
   This is shared with TLS. See F9 for the 3-row cap.
9. **Session wording: ok.** The detail shows `Sessions    null allowed`
   and leaves out a side that was never tested. Jobs reads `SMBv1 enabled
   · null session allowed · guest session refused`. §15.16 follows.
10. **Status hint: ok.** The bar shows `M-F finding` before `i import`
    only when the results can make a finding, for TLS and SMB alike. The
    hint is generated from the live keymap, and `M-F` is the house
    compact form of `alt+f` (`^R`, `M-M`), so the `M-f` I wrote in
    §15.17 is superseded.
11. **Command wrap: ok.** The command breaks at spaces, and only a token
    longer than the line is hard-broken (`-noninteractive` now moves
    whole). The `--` / `shares` split is gone.

F5 (the URLs row only on HTTP services) and F8 (the verdict in the head)
landed, and both are tested. QA-183 (`Output  (cut) · …`) is tested.

New folds (not blocking):

- **F9.** A wrapped field keeps at most 3 rows (`FIELD_ROWS`). At 80×24
  the two writable-share issues end `Public (as n…` and `ADMIN$ (as
  C…`, so the identity that separates the High from the Low is cut. The
  `Shares` fields above it still show it. Shorten the detail to
  `Writable share · Public · null session`, or let issue rows take 4
  rows.
- **F10.** In a `Run ▸` row with a reason, drop the version rather than
  cut it. §15.11 #8 and F1 (no version in row labels) remove the problem
  entirely.
- **F11.** In command wrapping, prefer a break before a `-flag` so the
  flag and its value stay together (`-d CORP -u` / `admin` reads worse
  than `-d CORP` / `-u admin`).

F1–F4, F6 and F7 from §15.17 stay open as folds.

UX SIGN-OFF [S7]

### 15.19 Launch: wordlists that just work (L3, as built)

QA-189, QA-144, QA-145. Evidence: `tools/target/tests/l3.rs` (snapshots
`wordlist_found_{80x24,200x60}`, `wordlist_prompt_{80x24,200x60}`),
`tools/settings/tests/wordlists.rs` (`settings_wordlists*`),
`engine/actions_tests.rs` (`rows_notice_tools_installed_and_wordlists_fixed_later`),
`hexe_core::actions::wordlists`.

**Needs a wordlist.** A row blocked by a missing or unusable wordlist
(`no wordlist`) opens, on Enter or a click:

```
┏ ffuf: common paths needs a wordlist ━━━━━━━━━━━━━━━━━━━┓
┃  hexe ships no wordlists.                              ┃
┃  Found one on this system:                             ┃
┃  /usr/share/seclists/Discovery/Web-Content/common.t    ┃
┃    xt                                                  ┃
┃  It is saved as [wordlists] common in config.toml ·    ┃
┃  Settings › Wordlists lists them all.                  ┃
┃      Enter uses it · C chooses a file · Esc closes     ┃
┃    [ Use this list ]   [ Choose file… ]   [ Close ]    ┃
```

- The list shown is the first existing file of the usual SecLists and
  dirb locations (`docs/CONFIG.md › [wordlists]`), looked up by the engine
  with the rows (existence checks only, blocking pool).
- `Use this list` (default) writes `[wordlists] <name> = "<path>"` through
  the J5 writer (a missing key must still be missing; an unusable entry is
  replaced), toasts `Saved wordlist common · config.toml`, reloads, and the
  row is enabled without moving the selection.
- `Choose file…` (`c`, or the button) opens the path prompt `Choose a
  wordlist` (`~/wordlists/common.txt`; `A text file, one word per line ·
  ~ is your home`; `Enter saves it in config.toml · Esc cancels`). The
  engine expands `~` and checks the path off the UI thread; a refusal
  stays in the prompt (`Not a wordlist · it is a directory, not a file`).
- Nothing found: `None was found in the usual places (SecLists, dirb).
  Choose a file:` with `[ Choose file… ]` as the default.
- Unusable entry (QA-144): the first line reads `The [wordlists] entry
  common cannot be used: no file at that path.` The row was disabled by
  the check that runs whenever the rows are asked for.

**Extra dialog buttons** (`dialog.rs`, `DialogExtra`): a dialog may carry
buttons between Confirm and Cancel. Tab and ←/→ walk all of them; the
button's letter (shown in the key line) presses it even in destructive
dialogs, because it never runs anything: the dialog closes and the tool
takes the next step (`ToolView::on_dialog_extra`). A click on it works
like any button. A review dialog that does not fit still only cancels.

**Several wordlists.** With two or more usable lists the run confirm
reads `Wordlist: common · W picks another` above `This exact command
runs:` and has `[ Wordlist… ]` (`w`). It opens a menu of the configured
lists (`big · /lists/big.txt`, the current one ticked, unusable ones
disabled `not usable`); a pick prepares the run again with it and the
confirm comes back with the new command. Such a run always shows the
confirm (there is a choice to make), even when "don't ask again" was
given.

**Menu reopen (QA-145).** Opening the service menu (`M-M`, right click,
the palette's `Run action on service…`) asks for the `Run ▸` rows again;
the rows held stay on screen until the answer replaces them (no
`checking…` flash), and only one request is in flight. The engine keeps a
tool it found missing for 2 s (`MISSING_TTL`), so a burst of opens probes
once and an install is noticed on the next open after that.

### 15.20 Launch: the ffuf command a tester expects (L5, as built)

> Playtest G2 (2026-12-14): for an action with `[[actions.options]]`
> (ffuf, the per-service nmap actions) *Edit command…* is now the typed
> dialog of `map.md` §26; the list editor below stays for the rest.

QA-192, QA-142 (and QA-145, §15.19). Evidence:
`tools/target/tests/l5.rs` (snapshots `edit_command_{80x24,200x60}`,
`run_ffuf_confirm_{80x24,200x60}`), `tools/target/args.rs`,
`hexe_core::actions::tests::l5`, `hexe_core::actions::edits`.

**The command.** The built-in ffuf rows run `ffuf -u {origin}{path}FUZZ -w
{wordlist} -ac -t 40 -rate 100 -of json -o {output_file}
-noninteractive` (`{path}` is `/` unless the run starts from a folder,
playtest F3, `map.md` §29; until PT-G2.3 it was `{origin}/FUZZ`). `{origin}` leaves out the scheme's default port, so
ffuf's `Host` is `www.example`, not `www.example:443`.

**The confirm** (ffuf on `www.example`, 443/tcp):

```
┏ Run ffuf: common paths? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  Active action on www.example:443/tcp.                 ┃
┃  This exact command runs:                              ┃
┃  $ /usr/bin/ffuf -u https://www.example/FUZZ -w /home/ ┃
┃    …/common.txt -ac -t 40 -rate 100 -of json -o        ┃
┃    $TMPDIR/hexe-job-XXXXXX/output -noninteractive      ┃
┃  hexe-job-XXXXXX: the job's private folder, made when  ┃
┃  it starts                                             ┃
┃  [ ] Don't ask again for this action in this project   ┃
┃    Enter runs · E edits · Space ticks · Esc cancels    ┃
┃       [ Run ]   [ Edit command… ]   [ Cancel ]         ┃
```

- `{output_file}` is shown as the real path but for the job directory's
  random part (QA-192), with the note under the command.
- `[ Edit command… ]` (`e`) is on every run confirm (the destructive ones
  too; it runs nothing). With `[ Wordlist… ]` as well and a long Confirm
  label (`Run anyway`) it reads `Edit…` so the row fits 56 cells.
- An edited command adds `Edited command (kept for this project) · E
  edits or resets it` and never offers "don't ask again".

**Edit command…** (`args.rs`): a Target modal, `Edit command · <label>`:

```
┏ Edit command · ffuf: common paths ━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                              ┃
┃  Program  /usr/bin/ffuf · 1-10 of 15                         ┃
┃   1  -u                                                      ┃
┃   2  {origin}/FUZZ                                           ┃
┃   …                                                          ┃
┃  ↺ Reset to the action's command                             ┃
┃  One argument per field, no shell · {origin} {host} {ip} …   ┃
┃  Enter applies · Tab/↓ next · an empty field is dropped · …  ┃
┃                                                              ┃
┃                   [ Apply ]   [ Cancel ]                     ┃
```

- One field per argv element; the last one is empty (`add an argument`)
  and typing into it adds the next. Clearing a field drops it. Fields
  scroll with the focus (`3-12 of 15` in the head).
- `Tab`/`↓` next, `Shift+Tab`/`↑` previous (wrapping through the Reset
  row), `Enter` applies (on Reset: resets), `Esc` cancels. A click focuses
  a field; Reset and the buttons are clickable.
- Apply checks the list (`ActionDef::with_args`); a refusal stays in the
  editor with the reason in `danger` on the help row and the field's
  number in `danger` (`unknown placeholder {target} …`, `keep
  {wordlist}: this action runs with a [wordlists] list`, `name the
  target: use {host}, {ip} or {origin}`). Accepted, the engine remembers
  it for the project, prepares the run again and the confirm comes back
  with the new command (a typed host out of scope makes it the
  destructive `Out of scope · run …?`).
- Reset (or applying the unchanged list) prepares the action's own
  command and forgets the remembered edit.
- **What an edit may not add** (QA review, `hexe_core::actions::edit_rules`;
  an edit also travels in a shared `project.toml`, so it is untrusted):
  options that run commands, read or write local files or retarget from a
  file (ffuf `-input-cmd`/`-input-shell`/`-config`/`-request`/`-od`/
  `-debug-log`/`-cc`/`-ck`; nmap `-iL`/`-iR`/`--datadir`/`--resume`/
  `-oN`…, with the abbreviations nmap accepts; nxc `-x`/`-X`/`-M`/
  `--put-file`/`--sam`…; swaks `--pipe`/`--attach`; sslscan `--targets`),
  any new local path or `@file` (`/…`, `~…`, `./…`, `C:\…`, `file:`),
  `-w`/`-U` other than `{wordlist}`, ffuf `-o` other than
  `{output_file}`, nmap `-oX`/sslscan `--xml` other than `-`, and nmap
  scripts that are paths or intrusive categories (`exploit`, `vuln`,
  `all`, boolean expressions). The refusal names the argument like any
  other. A remembered edit the rules refuse is not used (logged): the
  action runs its own command.
- Every host the **rendered** edit names is a scope target: URLs anywhere
  (`{origin}@other`, `{host}.other` included), bare addresses, CIDR
  blocks (`{ip}/8`), `name:port`, and, for tools with positional targets,
  dotted names and `localhost`. A host the scope cannot read
  unambiguously (`%65vil`, `127.1`, `2130706433`, `\` in an authority)
  blocks the run.

**One spelling** (QA-192): the confirm lead, the Jobs Target column and
the service detail's `URL` use the name tools target
(`www.example:443/tcp`, `https://www.example/`), else the address. Send
example request to Recast connects to the scanned address with the name
in `Host`/SNI (user decision in the §15.21 fix).

### 15.21 L3/L5 UX review at `08030d5b` (L3 `35132266`, L5 `3894ad85`): UX CHANGES REQUESTED [L3] [L5]

Judged on the snapshots (`wordlist_found`, `wordlist_prompt`,
`settings_wordlists{,_adding}`, `run_ffuf_confirm`, `edit_command`, each
80×24 and 200×60) and the code (`dialog.rs`, `target/{args,run,mod,
render}.rs`, `services/{text,render}.rs`, `settings/`). §15.19/§15.20
describe what was built; this section is the verdict. (A later "L1/L4
review" takes §15.22.)

#### Answers

1. **Extra dialog buttons** follow shell.md §8: Confirm, extras, Cancel;
   destructive dialogs still select Cancel; the grace swallows letters;
   an extra only ever closes and hands over (`Outcome::Extra`), so its
   letter is safe in a destructive dialog. Conditions: should-fix 1 and 8.
2. **Argument editor without insert** is acceptable for launch (ffuf
   flags don't depend on order). Fold: insert above / move.
3. **Name in Jobs/Recast** is right (it is what the tool hits); the copy
   items must be named for what they copy (should-fix 2).
4. **Scope chip drops name-gap hosts**: acceptable for user/scan names
   (`a` fixes it); a dead end for PTR/certificate names (must-fix M1).
5. **ffuf defaults** are visible in the command but unexplained
   (should-fix 4).

#### Must-fix

- **M1 (L5).** A host whose addresses are in scope and whose tool name
  is a PTR or certificate name reads out of scope and `a` cannot fix it
  (`a` adds user/scan names only). Either `a` asks `Also put <name> in
  scope? From a PTR record · unverified · tools target it` (`[ Add both ]`
  / `[ Address only ]`) and the detail adds `· A adds it`, or `{host}`/
  `{origin}`/the spelling skip PTR names. Regression tests for PTR-only
  and cert-only hosts.
- **M2 (L5).** Edit command…: the placeholder row, the key line (`Esc
  cancels` lost) and refusal reasons are cut off with `…` at every
  size. Widen the modal with the terminal (up to about 100 cols), wrap
  the placeholder line and the reason to two rows, keys `Enter applies ·
  ↑↓ fields · empty = dropped · Esc cancels`.
- **M3 (L3).** Needs-a-wordlist: break the path after `/`, never inside
  the file name (`common.t`/`xt`); copy `Use this list saves it as
  [wordlists] common in config.toml`.

#### Should-fix

1. Esc in Edit command… or the Wordlist… menu returns to the same run
   confirm instead of dropping the run.
2. `Copy host`/`Copy host:port` → `Copy address`/`Copy address:port`;
   add `Copy name` when the host has a tool name.
3. Command blocks wrap between arguments, then after `/`, never
   mid-token (`Web-Conte`/`nt`).
4. A muted line under the ffuf command: `-ac filters soft 404s · 40
   threads · ≤ 100 req/s · E edits` (a definition `note`).
5. The status bar names Target modals: `Target › Choose a wordlist`,
   `Target › Edit command`.
6. Settings › Wordlists: footer follows the add step (name rule, then
   `A text file, one word per line · ~ is your home · Enter saves`);
   `used by` shows labels with ids.
7. An argument with a space warns on Apply (`argument 15 has a space ·
   one argument per field`) or offers a shell-word split.
8. Test plus `debug_assert`: an extra's letter is never `y`, `n` or a
   letter of the trigger chord.
9. The Jobs detail shows the address beside the name.
10. The output-path fallback reads `$TMPDIR/…` unquoted (not like the old
    `'{output_file}'`).
11. With the `scope` chip on, the list says how many hosts are hidden
    only by the name gap: `N hosts: address in scope, not the name tools
    target · a adds it`.

#### Folds

- Edit command…: insert an empty field above, move a field (`alt+↑/↓`).
- Settings › Wordlists empty state offers the lists found on this system
  (`Found SecLists · Enter adds common`).
- Rename wordlist (row menu, palette), as §4.6 of settings.md still says.

**Fixed in `2c22862d`** (`fix(target): L3/L5 review fixes`):

- **M1** (user decision): tools keep targeting the best name, PTR and
  certificate names included. `a` on a host whose tool name is a PTR or
  certificate name not yet in scope asks `Also put <name> in scope?`
  (`From a PTR record · unverified · tools target it`, or `From a
  certificate`) with `[ Add both ]` / `[ Address only ]` (`o`) / `[
  Cancel ]`; the detail reads `<name> not in scope · tools target it, so
  runs ask · a adds it`. Send example request to Recast pins the
  connection to the scanned, scope-checked address (`Target.host` is the
  IP literal), the name only in `Host` and the SNI: the name is never
  resolved at send time (`s5_actions::the_example_request_is_pinned_and_never_resolves_the_name`).
  Tests: `target::tests::l3l5_review::a_on_a_ptr_named_host_asks_and_add_both_takes_the_name_in`,
  `…::a_on_a_certificate_named_host_can_add_the_address_only`.
- **M2**: the Edit command modal widens with the terminal up to 100
  columns; the placeholder line, a refusal reason or the space warning
  wrap to two rows; keys `Enter applies · ↑↓ fields · empty = dropped ·
  Esc cancels`.
- **M3**: command blocks break a path after `/`
  (`…/seclists/` · `Discovery/Web-Content/common.txt`); copy `Use this
  list saves it as [wordlists] common in config.toml`.
- Should-fix 1: Esc in Edit command… or the Wordlist… menu shows the same
  confirm again (`RunRows::resume`, the menu's `on_close`). 2: `Copy
  address` / `Copy address:port` / `Copy name · <name>` (ids kept). 3:
  rows break between arguments, then after `/`. 4: definitions take a
  `note`; the built-in ffuf rows show `-ac filters soft 404s · 40 threads
  · ≤ 100 req/s · E edits` under the command (the note and the output
  line are dropped first on a small terminal, never the confirm). 5: the
  status bar reads `Target › Choose a wordlist` / `Target › Edit
  command`. 6: the add steps have their own footers; `used by ffuf:
  common paths (http.ffuf.common)`. 7: a new argument with a space warns
  `argument N has a space · one argument per field · Enter again keeps
  it`. 8: `Dialog::extras_clash` plus a `debug_assert` in `arm` and
  `with_extra`. 9: the Jobs detail bar ends with the target and, beside
  a name, the address (`www.example:443/tcp (192.0.2.10)`), dropped first
  when narrow. 10: `-o $TMPDIR/hexe-job-XXXXXX/output`, unquoted. 11:
  with the `scope` chip on, the list's last row reads `N hosts: address
  in scope, not the name tools target · a adds it`.
- Also in this round: QA-201 (the run confirm masks NSE `--script-args`
  secrets with the jobs' own `redact_spec`, and says `secrets shown as
  «redacted» · they still go to the tool`); QA minors: ffuf `-r` counts as
  retargeting, edit rules apply by the binary's file name as well as the
  tool id, and remembering an edit is one locked read-modify-write.
- Folds stay folds (L12 notes).

**L3/L5 sign-off at `baffa179` (fix `2c22862d`): UX SIGN-OFF [L3] [L5].** M1 (ask `Also put <name> in scope?` with `[ Add both ]`/`[ Address only ]` (`o`), `· a adds it`, Recast pinned to the IP), M2 (modal up to 100 columns, two-row help/refusal, full key line) and M3 (breaks after `/`, new copy) are fixed, and so are should-fixes 1–11. Note-dropping is accepted: optional notes (definition note, output path) go before any command row and the confirm always stays usable; the QA-201 secrets line is never dropped. Follow-ups, none blocking: a lone root `/` must not end a command row (`-w /` in `run_long_command_*`); drop `· E edits` from the ffuf note so it fits one row; the Settings › Wordlists add-step footer cuts off `Enter saves` at 80×24 (move it to the second row, snapshot the name step); add a test for `jobs::render::target_text`. Folds as listed in §15.21.

### 15.22 Review of L1/L4 at `743a5b8e` (c0e0bdb1, 8f1b24b5, 5b6cdef0): UX CHANGES REQUESTED [L1] [L4]

Checked: snapshots `target_l4_import_refused` (80×24, 200×24),
`target_l4_imports_skipped` and `target_l4_urls_tally` (80×24, 200×60),
`jobs_results_l1` (80×24, 200×40); toast texts measured against the
44-cell budget (42 after the glyph).

Good: the refusal wraps in full and the prompt grows to 100 columns; the
path keeps its tail visible; wrong files get advice instead of parser
noise; UTF-16 imports; skips are counted (toast `N skipped`, one warn row
per reason); `Imported · +5000 hosts · +5000 services`; OS errors read as
words; the URL tally (`Last run kept 2 of 16 hits · 10 invalid · 4 for
another host`) is warn-styled and wraps; URLs sort naturally; one end
toast per nmap job, named `job #N nmap` in Imports.

Must-fix
1. [L1] The import outcome is temporary. It exists only in the end toast. In a
   burst a refused import is counted as `done` (`3 jobs done`, Success).
   The job row stays `✓ done`. Store the outcome on the job. Show it in
   the Jobs › Results head: `Imported into Target › Services as job #N
   nmap · 2 new hosts · 9 services` (ok) / `Not imported · <full reason>`
   (warn, wrapped) / `Same output as an earlier import · nothing changed`
   (muted). Add a `[ Show in Services ]` button (click and Enter) and a status
   hint. A refused import in a burst makes the summary Warn
   (`Jobs: 2 done · 1 not imported`).
2. [L4] `Not imported · this is nmap's normal output` is 43 cells and gets
   cut. Toasts drop a leading `this is `. Add a test: every sniff advice's
   toast fits with no `…`.

Should-fix
1. Drop the `… in Target` job-toast phrases: at least 46 cells, they never fit.
2. Keep a refusal visible while the path is edited (muted) and keep the
   prompt's width until the next submit/Esc. Applies to the scope import too.
3. Services empty state: `Or run nmap from Tools · {key}: hosts land
   here` (interim until L9's `Scan with nmap…`).
4. Wrap the Imports counts line (hang 4) like the skip rows; do not cut it.
5. Shorter skip reasons: `(zoned link-local IPv6, e.g. fe80::1%eth0)`,
   `(bad port number or protocol)`.
6. `jobs_results_l1`: replace the ffuf drop row with real nmap results.
7. Refused prompt: put the blank row between the error and the keys line.

Answers: toast text accepted (`nmap done · 2 new hosts · 9 services`);
the ffuf JSON advice is right until L8, which must replace it with the
import and retitle the prompt `Import scan…`; zoned IPv6 skipped and
counted (agreed); the wrapping prompt is shared with the scope import
(agreed); empty state still file-only, tracked by L9 (interim:
should-fix 3).

**Fixed in `f07fef44`** (L1/L4 fix round). Must-fix 1: the outcome is a
`JobImport` kept on the job (`jobs.asset_import`, schema v7) and on its
final row; Jobs › Results shows it under the count (ok / `Not imported ·
<full reason>` warn, wrapped / `Same output as an earlier import ·
nothing changed` muted) with `[ Show in Services ]` (click, `Enter` on
Results, `s`, status hint `s Services`), which selects the import's
hosts in Target › Services; a refused import marks the row `! done` and
a burst `Jobs: 2 done · 1 not imported` (Warn). Must-fix 2: toasts drop
a leading `this is `; a test checks every sniff advice's toast fits
uncut. Should-fix 1–7 done (no `… in Target`; a refusal stays muted with
the width while the path is edited, scope import too; the empty-state
line; the counts line wraps at 4; shorter skip reasons; `jobs_results_l1`
renders the nmap fixture's results with the import head; a blank row
before the keys line). A refused job toast keeps the reason over the
key (`nmap not imported · nmap's normal output`). QA lows: Q1 (big
findings documents keep serde's reason without `not a findings
document`) and Q3 (`-oN` with no host up is normal output) fixed; Q2
stays an L12 follow-up.

### 15.23 Discovered-URL table (L6, as built)

Evidence: `tools/target/tests/l6.rs` (state, real app by keys and
mouse, snapshots `target_l6_urls{,_grouped,_no_match}` at 80×24, 120×40
and 200×60, `target_l6_urls_empty` at 80×24 and 200×60,
`target_l6_site_map_discovered_80x24`), `services/urls.rs` unit tests
(filter parsing, chips, grouping, sorts, jumps, marks), core
`sitemap::tests::discovered_*` and `assets::store::results::tests`.
Fixes QA-186.

```
┏ ▸ Services › 192.0.2.10:443 › URLs ━━━━━━━━━━━━┓┌ URL ───────────────────────┐
┃ URLs · 12 of 29 kept · 15 not on this service… ┃│ URL         https://www.ex │
┃ / filter…              2xx 3xx 401/403 5xx new ┃│             ample/.git/con │
┃     St       Size    Words  Path▾              ┃│             fig            │
┃ ▸ •403      1 234      176  /.git/config       ┃│ Status      403            │
┃   •301        169       24  /admin  → https:/… ┃│ Body        1 234 bytes ·  │
```

**Opening.** `Enter` (or a double click) on a service's `URLs · N` row
opens its table (`target.urls.open`, palette `Show discovered URLs`).
Below 160 columns it takes the tree's place (62 % beside the detail from
80 columns, stacked below 80) and the detail pane shows the selected URL;
from 160 columns it opens in the detail pane (60 %) beside the tree,
with the selected URL's details stacked under it (12 rows, with their
buttons, when the pane has 24 rows or more). The
pane title is the breadcrumb `Services › 192.0.2.10:443 › URLs`. `Esc`,
`←`/`h` or the menu's `Back to Services` closes it and selects the
`URLs` row again (`←` inside an open group closes the group first). In
the wide form Tab moves to the tree, whose keys are its own again; in
the narrow form both panes belong to the table, and the tree's own
keys (`a`, `e`, `u`, `*`, collapse every host) toast `Esc back to
Services first` instead of acting on the hidden tree.

**Rows.** `St  Size  Words  Lines  Type  Path  → redirect`, then one row
per URL: the selection `▸`, a mark `✓`, `•` for a URL new in the last
run (the newest job that filed URLs found it first), the status (2xx
`ok`, 3xx text, 401/403 `warn` bold, other 4xx muted, 5xx `danger`),
sizes grouped by thousands (`1 234`), the short type (`json`, `html`),
the path and query (the origin is the service's), `→ redirect` muted.
Columns drop as the pane narrows, Type first, then Lines, Words, Size;
the path keeps 16 cells. Every URL, type and redirect is escaped.

**Head.** `URLs · 37 of 52 kept` (warn) when the newest run dropped
hits, else `URLs · 52` (bold); then what the view does: `· 12 shown`
while the filter narrows (`· 0 shown` on no match), `· grouped`, `·
sort newest` (always); then the drop details `· 15 not on this service ·
2 invalid · 10 000 cap`, cut first when narrow; `N marked` on the right.
Group and sort changes have no toast, so the status bar keeps its hints.

**Filter.** `/` opens the field (`Enter` keeps, `Esc` restores, `x`
clears it and the chips). Words, all must match: `status:200,403`
(`4xx` ranges, `!` negates), `size:!1234` (or `length:`), `words:>10`,
`lines:<=3` (`>`, `>=`, `<`, `<=`, lists, `!`), `type:json` (a substring
of the content type), anything else a case-insensitive substring of the
URL or redirect; a field word whose value does not parse is searched as
text. Chips `2xx 3xx 401/403 5xx` add up, `new` narrows further; they
drop from the right when the bar is narrow.

**Grouping and sort.** `g` groups URLs with the same status and size
(two or more) into one row lined up with the URL rows: the status
under St, the size under Size, Words/Lines/Type when every member
agrees (else `–`), then `▶ 142 URLs  /a /b /c…` under Path; `Enter`/`→`
lists the members under it (`▼`), `←` closes. `s` steps the sort: path
(the default, natural), newest, status, size (each breaks ties by
path); a click on a column header, the menu's `Sort by ▸` (all seven,
the active one ticked) or the palette (`Sort URLs by words`, …, ids
`target.urls.sort_by.*`) picks any sort; the active header carries `▾`. `n`/`p` select the next or
previous row holding a new URL (`No new URL below`, `No URL is new in
the last run`).

**Marks and replay.** `Space` marks the row (a group: all its members;
again unmarks) and moves down. `Replay selected…` (menu, palette) asks
like S5's replay (`Replay 2 selected URLs through hexe?`, same pacing,
scope and cap lines) for the marked URLs, else the selected group's
members, else the selected URL; the engine replays only those ids.

**Row menu** (right click, `M-M`): Send to Recast, Send to Ritual · Copy
URL, Show in Site map, Create finding from this · Mark/Unmark, Replay
selected… · Group/Ungroup, Sort by ▸ · Back to Services. A group
row disables the per-URL rows (`select a URL`).

**Send.** `Enter`, `Ctrl+R` and a double click dispatch
`Action::SendUrlToRecast { url, host_id }`, which the app answers with
L7's session-template builder (§ L7, `recast.md`).
`Ctrl+I` opens the same request in Ritual with no payload position.
Nothing is sent (rule 9).

**Finding.** `Create finding from this` (`Alt+F`): title `Discovered
/admin (403)`, severity Info, the URL as asset with the service as
`service_ref`, a Markdown-inert description of what ffuf saw, tag
`ffuf`, the job as evidence (`ffuf run`), through Findings' create path
with no confirm.

**Site map.** Every URL a service's results bring in becomes a `◌`
"not requested" node of the site map (`SiteMap::discover`: no row is
counted, the count column reads `◌`, the label is muted), kept across
rebuilds (at most 50 000 URLs). Discovered nodes have a budget of
their own (100 000 nodes, 8 MiB of labels, paths up to 2 048 bytes):
they never count toward the 200 000-node cap or mark the map truncated
or clipped. The tree's title counts only origins with a request as
hosts, and a `◌` node's Contents read `Not requested yet · found by
ffuf`. `Show in Site map` on a URL (menu, palette,
the detail's button) adds its node if needed, opens its parents, clears
filters that hide it and selects it; a request on the path later counts
it as usual.

**Empty states.** `No URLs yet · Run ▸ ffuf: common paths finds them ·
r` (`r` opens the service's menu at `Run ▸`; the line breaks at ` · `
when narrow; the dropped-hits line under it when the last run dropped
everything); `No URL matches · x clears filters`; `Loading URLs…`;
`URLs unavailable` with the reason.

Keys: `[service_urls]` (`g`, `s`, `n`, `p`, `Space`, `r`) sits inside
`list`, so `g` (top) and `s` (Show in Site map) are shadowed there on
purpose; Home still goes to the top. Hints: `^R Recast · / filter · g
group · s sort · Space mark · Esc back`.

Open questions for UX: answered in §15.24.

### 15.24 L6 UX review
Verdict: sign-off. Checked at 80×24, 120×40 and 200×60 (snapshots) and against the keymap docs.
- Keys: `g` (top) and `s` (Show in Site map) are shadowed on purpose inside `[service_urls]`. Home still goes to the top, and Show in Site map stays in the row menu, the palette and the detail button.
- Sort cycle is path → newest → status → size. Words, Lines and Type sort by header click only.
- "New" means first found by the newest filing job. The `•` marker and the detail line say so.
- Layout: below 160 columns the table replaces the tree at 62%. From 160 columns it sits in the detail pane at 60% beside the tree.
- Follow-ups (should-fix):
  1. Group state belongs in the head or breadcrumb, not in the status-bar right slot, which now displaces the quick-action hints (grouped and no-match snapshots).
  2. In the wide form, stack the URL detail under the table.
  3. Show the active sort in the head, since "newest" has no column.
  4. Show "0 shown" in the head on no-match.
  5. Align the group row to the St, Size and Words columns.
  6. Make the Words, Lines and Type sorts keyboard-reachable (a "Sort by ▸" submenu plus palette entries).

**Fixed in `44a51384`** (L6 review fixes). 1: no group or sort toast; the
head reads `· grouped`. 2: the wide form stacks a 12-row URL box (with
its buttons) under the table. 3: `· sort <name>` is always in the head.
4: `· 0 shown` comes right after the count, before the drop details,
so it survives the cut at 80×24. 5: group rows put the status, size
and the agreed Words/Lines/Type in their columns, `▶ N URLs  /a /b…`
under Path. 6: `Sort by ▸` submenu (seven sorts, active ticked) and
palette entries `target.urls.sort_by.*`. QA follow-ups in the same
commit: `◌`-only origins are not hosts in the title; `◌` Contents say
`Not requested yet · found by ffuf`; discovered nodes have their own
budget (never the cap, never truncated/clipped, paths ≤ 2 048 bytes);
`a`/`e`/`u`/`*` do not act on the hidden tree in the narrow form.
QA-211 (whole-URL scope checks for every replay, with or without
session) is merged; regression `replay_with_session_never_sends_a_path_excluded_url`.

### 15.25 Scan with nmap… (L9, as built)

Evidence: `tools/target/tests/l9.rs` (state with a fake engine, the
real app by keys and mouse, snapshots `target_l9_empty`,
`target_l9_scan_form` (no scope), `target_l9_scan_form_scope`,
`target_l9_confirm` and `target_l9_rescan_menu` at 80×24 and 200×60),
core `actions::scan::tests` (profile argv, scope-derived targets, the
edit-rule interplay) and the engine test
`a_scan_with_nmap_runs_the_profile_and_imports_its_report` (a fake nmap
from `[tools.nmap] binary`; no real nmap). Implements the UX audit's P1
(the Services view started with a dead end).

```
┏ Scan with nmap ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                                            ┃
┃  Target   192.0.2.0/24 app.test                                            ┃
┃           From scope · 4 include rules · skipped *.corp.test (pattern),    ┃
┃           198.51.100.0/30 (has an excluded address)                        ┃
┃                                                                            ┃
┃    Quick (top 1000, versions)  -sV -T4 --top-ports 1000                    ┃
┃    All TCP ports               -p- -sV -T4                                 ┃
┃  ▸ Default scripts             -sC -sV                                     ┃
┃    UDP top 100 (needs root)    -sU --top-ports 100                         ┃
┃                                                                            ┃
┃  Runs as a job after you review the exact command · hosts land in          ┃
┃  Services                                                                  ┃
┃  Enter reviews the command · ↑↓ profile · Esc cancels                      ┃
┃                                                                            ┃
┃                          [ Review ]   [ Cancel ]                           ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

**Where it starts.** `n` in Services (`target.services.scan`; palette
`Scan with nmap…`, which from any tab opens Target › Services), the
empty state's `[ Scan with nmap… ]` beside `[ Import scan… ]`
(stacked when the pane is narrower than both), the menu with nothing
selected, and `Rescan host ▸` in a host's menu. The empty state's line
`Scan with nmap · n` replaces L1's interim Tools line (and with it the
repeated "hosts land here"). With no host yet the status hints are
`n scan · i import`.

**Target.** The field starts with the hosts and CIDR blocks of the
enabled include rules (`hexe_core::actions::scope_targets`), space
separated, without repeats; never from a rule that names no host
(path-only, port-only) or a pattern (`*.a.test`, `re:…`). A target the
gate would refuse is left out too: an excluded host, or a block with an
excluded address in it (`has an excluded address`: nmap would scan it).
So is one the gate would only run with an override: a host or block
an exclude limited to a port or protocol meets (`an exclude limits its
ports`, QA-311). nmap scans one address family per run, so IPv6 rules next to IPv4 ones
are left out (`IPv6, scan it on its own`). The line under the field says
where the target came from: `From scope · N include rules`, then `·
skipped <rule> (<why>), …` (two rows, muted); `No include rule · add
scope first, or type a target` (warn, empty field) or `No host or CIDR
in the include rules · type a target` (warn). Typed targets are
separated by spaces or commas and validated like the Tools form's (no
leading `-`, no nmap ranges or short forms, IPv4 and IPv6 not mixed). A
refusal shows in the form (danger, wrapped) and typing clears it.

**Profiles** (`SCAN_PROFILES`): each row is the name, then its exact
arguments; `↑`/`↓` or a click picks one. `Quick (top 1000, versions)`
`-sV -T4 --top-ports 1000` (the Tools form's nmap default; since §15.26 the names are `Quick (top 1000)`, `All TCP ports`, `Scripts + versions`, `UDP top 100 (root)`), `All TCP
ports` `-p- -sV -T4`, `Default scripts` `-sC -sV`, `UDP top 100 (needs
root)` `-sU --top-ports 100`. All are `active`. The command is `<nmap>
<args> -v --stats-every 2s -oX <file> <targets>` (`-6` first for IPv6), `<nmap>` being the binary
found (`[tools.nmap] binary`, else PATH).

**Run.** `Enter` (or `[ Review ]`) checks the targets and the scope
first: an excluded one stays in the form (`10.0.0.5 is excluded from
scope · will not run`). Then nmap is looked up (the `Run ▸` lookup,
cached; also asked when the form or a Services menu opens). While it
runs the form says `Checking for nmap…` and ignores typing (`Esc` still
closes). Missing: the form closes and the usual `nmap is not installed`
dialog offers `Copy command` (the install hint; `Or set [tools.nmap]
binary in config.toml`). Found: the form closes and the Tools form's
confirm opens (`jobs::run_dialog`, shared with Tools): `Run nmap:
<profile>?`, the exact command (drawn exactly, wrapped), `In scope:
<targets>` and `Enter runs it`; with any target out of scope it is
destructive (Cancel the default, no accelerators, `Not in scope: … ·
runs only if you confirm (recorded)`) and the override is stored with
the job. A root-only profile run by a non-root hexe adds the warn line
`! This profile needs root: hexe is not running as root, so nmap stops at
once (QUITTING!)`. The run is still allowed (`--privileged` and
capability setups exist) and fails with nmap's own message in Jobs ›
Output. Every run asks; there is no "don't ask again", since these scan
whole ranges. Once confirmed, the job goes to the engine, which checks the live
scope again (`submit_vetted`). The toast is `Queued nmap: … · M-Sh-J shows it` (or
`Queued nmap · …`); a refusal is `Not queued · …`. The job uses the nmap parser
(`action_id` `nmap.scan.<profile>`, label `nmap: <profile>`), so L1
imports it as `job #N nmap`, its end toast and the Jobs › Results head
say what it added, and `[ Show in Services ]` comes back here.

**Rescan host ▸** (host menu): the four profiles with their arguments in
the right column, run on the host's IPv4 addresses, else its IPv6 ones,
else the name tools target (`host_targets`). The menu is 56 cells wide,
so the first row reads `Quick (top 1000, version…`; the form shows it
whole. Rows are disabled with `not installed` while nmap is known to be
missing (choosing one still shows the install dialog), and with `no
address` on a host with neither. The same checks and confirm apply. An
excluded host toasts `192.0.2.20 is excluded from scope`. The job
carries the host id.

**Edit rules.** `-sC` is nmap's `default` script category. The built-in
profile vouches for its own arguments: `ScanProfile::edit_refused`
judges an edit with the profile's arguments as the definition. An edited
command of any action (L5) still may not add `-sC`, `-sCV` or `--script
default` unless its definition names it. Profiles have no edit UI.

Open questions for UX:
- The first profile's name is cut in the 56-cell menu. Widening every
  menu would move other signed-off snapshots.
- Should `Rescan host ▸` also appear in a service's menu?

### 15.26 L9 UX review (Scan with nmap…)
Verdict: UX SIGN-OFF [L9] with should-fixes.
- Empty state: two buttons, stacked when narrow; the hint line should
  use the same wording as the Import button (follow the L8 rename).
- Form: the target is prefilled from scope includes and the "left out"
  line gives a reason per item. Wanted: a leading count, and the word
  "wildcard" in place of "pattern".
- Profiles: four, with their exact args shown. Names stay under 24 cells.
  Rename "Default scripts" to "Scripts + versions".
- Open items:
  1. Fix the orphaned-word wrap in the form footer ("Runs as a job after you review the command").
  2. Show a focus cue for Target versus the profile list (caret, `Target ›`, dim `▸` while the field is focused).
  3. Anchor the rescan submenu so it does not hide the parent menu.
  4. Drop the duplicate "In scope" line in the confirm, or flag only
     out-of-scope targets.
  5. Size the rescan submenu to its content (cap about 70) rather than
     widening every menu; short names `Quick (top 1000)`, `All TCP ports`, `Scripts + versions`, `UDP top 100 (root)`.
  6. Pass: rename Import to "Import scan…" everywhere (L8) with the hint.
- Deferred: `Rescan this port…` in the service menu.
- Keys: `n` scans in Services; in the URL table `n` stays next-new.

**Fixed in the L9 review-fix commit** (`fix(target): L9 review fixes, scope gate QA-310`):
- Should-fix "left out": the line reads `From scope · 4 include rules · 2 left out: *.corp.test (wildcard), …`.
- Profile names: `Quick (top 1000)`, `All TCP ports`, `Scripts + versions` and `UDP top 100 (root)` are used everywhere (form, menu, confirm title, job label).
- 1: the footer is `Runs as a job after you review the command` on one row.
- 2: `Tab` (or `Shift+Tab`) moves the keys between the target field and the profile list, and a click on a profile gives them to the list.
  - Field focused: `Target ›`, the caret, and a dimmed `▸`.
  - List focused: a plain `Target`, no caret, and the selected row highlighted.
  - `↑`/`↓` pick a profile either way, and typing only reaches the field.
  - The keys line is `Enter reviews · ↑↓ profile · Tab target/profiles · Esc cancels`.
- 3: a submenu that fits on neither side of its parent now hangs below the row that opened it, so that row and the rows above stay in view (`ui::menu::place_sub`, all submenus).
- 4: the scope line no longer repeats the targets. It reads `Every target is in scope`, or `Not in scope: <only those> · runs only if you confirm (recorded)`.
- 5: with the short names the submenu fits the 56-cell menu width uncut, so the global width is unchanged.
- 6: left to L8.

QA fixes in the same commit:
- QA-310: tool scope ignores host-less includes that have a path, port or protocol limit (CONFIG.md, Scope).
- QA-312: the confirm warns above 4 096 addresses (`! Large scan: 10.0.0.0/8 · 16 777 216 addresses`, plus ` · All TCP ports probes many ports on each and takes very long` for the slow profiles).
- QA-313: the confirm warns `! 10.0.0.1: the include is limited to port 443 · this profile scans more` when an include limits a target to some ports or one protocol.
- QA-314: IPv4 CIDR prefixes over 32 are refused, as are IPv6 prefixes over 128.

## 16. Credentials (S6, as built; reviewed in §16.1, re-checked in §16.2)

**Where.** A fourth strip label, ` Credentials n ` after ` Scope `
(palette *Show credentials*). Not in Settings: Settings edits
`config.toml`, shared by every project, while credentials belong to one
project and are used by its service actions, so they sit beside
Services. Keymap context `[credentials]` (`global > target > credentials
> list`).

**List.** One pane. Line 1 is the keychain status: `Secrets in the OS
keychain (Secret Service) · the project keeps references only`, or, in
`danger`, `! Keychain unavailable: <reason>` (headless: `no D-Bus session
bus (headless session?), so no Secret Service; …`). Line 2 is the
toolbar `+ Add  Edit  Test unlock  Delete` (buttons; the last three
greyed without a selection). Then a header and one row per credential:
`Label  Kind  User  Secret  Hosts` (`User` is `DOMAIN\user` or `—`;
`Secret` is `stored` in `ok` or `none`; Hosts drop first below 70
columns, Kind below 54). Rows never show any part of a secret. Empty
state: `No credentials yet` / `a adds one · secrets go to the OS
keychain` / `Service actions that log in pick one when they run`.

**Keys and mouse.** `a` add, `Enter`/`F2`/double click edit, `t` test
unlock (`Asking the keychain · it may prompt`, then `Unlocked <label> ·
secret readable` or the reason), `Del` delete (destructive dialog,
Cancel default: `Delete credential?` naming label, kind and user, `Its
secret is removed from the OS keychain.`). Right click (and `M-M`):
Add…, Edit…, Test unlock, Delete…. Status bar hints `a add · F2 edit ·
t test · Del delete` (`a add` alone without a selection).

**Form** (`Add credential` / `Edit credential`, a Target modal like the
rule form): `Label`, `Kind` (`‹ Password ›`, `←`/`→`/`Space` or a second
click cycle Password, NTLM hash, Token, Key file), `User`, `Domain`,
`Key file` (key file kind only), `Hosts` (hints, comma or space
separated), and the secret (`Password` / `Hash` / `Token` /
`Passphrase`). The secret is drawn as one `•` per character; an edit
shows `••••••••` for the stored one (8 bullets whatever its length) and
an empty field keeps it. **A changed Kind never keeps it** (playtest A1,
QA-2906): the stored secret is a password, a hash, a token or a
passphrase and is not read as another kind. While the kind differs from
the stored one the secret field is empty and shows, in `warn`, `Kind
changed · enter the new password` / `NTLM hash` / `token` (for a key file,
whose passphrase is optional, `Kind changed · passphrase, may be empty`);
the field's help reads `The old kind's secret is not kept · OS keychain
only`. Save is refused with that line as the reason and the focus put on
the secret field until one is typed; a key file's own required field (the
path) is asked for as before, and saving it without a passphrase removes
the old secret from the keychain (the entry is keyed by the credential,
so nothing is left behind). Choosing the stored kind again before saving
brings `••••••••` back and keeps the stored secret. Keys and mouse run
the same code. Paste works; copy and cut in that field toast
`Secrets are never copied`. Errors name the field (label red, message
on the help line); `Saving to the keychain…` while the engine works; the
form closes on success (`Added <label> · secret in the keychain`).

**Run ▸.** An action that needs a credential (`{creds.*}` or
`secret_env`) is a submenu `<label> with ▸` listing the project's
credentials, `for this host` on those whose hints name the host (listed
first); a credential that lacks what the action uses (no user name for
`{creds.user}`) is disabled with `credential unusable`, its info dialog
saying why. Without credentials the row says `needs credentials` (info:
`add one in Target › Credentials`), without a keychain `no keychain`.
The run dialog adds `Credential: <label> (DOMAIN\user) · the secret is
passed in a 0600 file removed when it ends` (or `an environment
variable`, `its arguments`) and shows `«cred-file:<label>»` /
`«cred:<label>»` in the command. A `secret_in_argv` action adds the
warning `Warning: this tool takes the secret in its arguments; other
local users can read it in the process list while it runs. …` and never
offers "Don't ask again". Another credential is another trust key: the
first run with it asks again.

Snapshots: `creds_list_80x24`, `creds_list_60x16`,
`creds_form_80x24`, `creds_form_60x16`, `creds_unavailable_80x24`.

**L1/L4 sign-off** (re-checked at `1bc8721d`, fixes `f07fef44`): UX SIGN-OFF [L1] [L4]. Must-fix 1: the import outcome is kept on the job; Jobs › Results head is ok / warn wrapped / muted; `[ Show in Services ]` works by click, Enter and `s`, with the status hint; the row reads `! done`; the burst reads `Jobs: 2 done · 1 not imported` (Warn). Must-fix 2: the `this is ` prefix is dropped and every advice's toast fits uncut (tested). Should-fix 1–7 verified in `target_l4_*`, `s2__target_services_empty_80x24` and `jobs_results_l1_*`. Follow-ups, not blocking: a `<name> not imported` fallback over a cut reason; a refused-head snapshot; the `0 lines` vs `7 results` mismatch in the fixture; drop the repeated empty-state line when L9 lands.

### 16.1 Review of S6 at `7539092` (implementation `351c8ca`): UX CHANGES REQUESTED [S6]

Reviewed from the code and the snapshots. Code:
`tools/target/{creds,run,render,mod,actions}.rs`, `engine/creds.rs` (probe
and snapshot lifecycle), `hexe-core/src/creds/backend.rs` (reasons),
`hexe-core/src/actions/prepare.rs` (`BlockReason` text) and
`assets/keymap.default.toml` `[credentials]`. Snapshots:
`s6__target_creds_{list,empty,form}_{80x24,60x16}` and
`_unavailable_80x24`. Nothing was built or run.

What works. The list follows the Scope pattern: toolbar buttons that are
also palette actions, greyed with no hit region when nothing is
selected, `F2`/`Enter`/double click to edit, `Del` with a destructive
confirm where Cancel is the default, and a right-click menu with the
same four rows. `a`, `F2` and `Delete` match `[scope]`. Rows never show
a secret, and `stored` in `ok` against a muted `none` reads well. The
form is right where it matters most. The secret is bullets only, the
stored mask is a fixed 8 in muted so its length is never shown, the
caret sits at the end of the bullets, copy and cut are refused with a
clear toast and paste works. Errors name the field. `Debug` leaves the
inputs out. `Test unlock` warns that the keychain may prompt before it
asks. The submenu puts hinted credentials first and tags them, and a
credential that cannot be used is still reachable and explains itself.
The run dialog names the credential, uses `«cred:<label>»` in the
command and never offers "Don't ask again" for `secret_in_argv`.

#### Open questions (decided)

1. **Placement: Target, not Settings. Kept.** Settings edits
   `config.toml`, which every project shares. A credential belongs to
   one project, and its only consumer is `Run ▸` on a Target service, so
   one strip label away from Services is the shortest path. Comparable tools keep
   platform authentication under Settings, but there it is per user and
   per host, and it is used by the HTTP stack rather than by tool runs.
   People will still look in Settings first, so F1 adds a pointer.
2. **Copy.** The list, form, delete and test strings are good. Three
   need work. The ready status line is cut at both sizes, so the half
   that matters is lost (fix-now 3). The headless reason is cut at
   80×24, and its remedy is wrong (fix-now 2). The argv warning repeats
   the credential line (fix-now 4).
3. **80×24 and 60×16.** The list and the form fit at both sizes. The
   form with the key file kind (7 fields + 4 rows + frame = 13) exactly
   fills the 13-row body at 60×16. Below that it draws an empty frame
   (F4). At 60×16 Hosts narrows to 6 cells (`192.…`) instead of
   dropping as §16 says. The code is fine and the spec text is wrong
   (F5). The breadcrumb `Target › Credentials` drops when hints need
   room. That is house behaviour (Services does the same) and is not an
   S6 issue.
4. **Disabled reasons ≤ 19 cells: pass.** `no keychain` 11, `needs
   credentials` 17, `pick a credential` 17, `credential unusable` 19
   (at the limit). They are literals in `short_reason`, though, so the
   §15.15 F13 test does not cover them (F6).
5. **Discoverability: almost.** The strip label, `Show credentials` in
   the palette, the `[credentials]` context in `?` and the status hints
   all work. The gap is the path that most users will take: they find
   out about credentials from a disabled `needs credentials` row, and
   its info dialog offers only `Copy reason` (fix-now 5).
6. **Per-run argv warning: right policy, wrong form.** Asking on every
   run is correct. `secret_in_argv` is opt-in config, and the exposure
   is real every time. It does not nag: the dialog already appears
   every time because "Don't ask again" is off, so the warning adds one
   paragraph, not a step, and Enter still runs an active action. The
   problem is that it repeats itself and looks like body text (fix-now
   4).

#### Fix-now

1. **The unavailable state is a dead end.** In
   `_unavailable_80x24` the toolbar still shows `+ Add` bold with a hit
   region, the empty state says `a adds one · secrets go to the OS
   keychain`, and the status bar says `a add`. All three lead to the
   `Keychain unavailable` toast. The status is also probed only once per
   session (`loaded()`), and Add is blocked, so nothing in the UI probes
   again after the user starts or unlocks a keyring. This includes
   `the keychain did not answer (locked?)`, where unlocking is the fix.
   Required:
   - While `CredStatus::Unavailable`, `+ Add` is greyed with no hit
     region, and the status hints drop `a add`. Existing rows can still
     be edited for label and hosts if the engine allows it. Otherwise
     grey Edit and Test unlock as well.
   - Add a `Check again` toolbar button, a palette action `Check the
     keychain again` (`target.creds.recheck`, `r` in `[credentials]`) and
     a status hint `r check again`. It re-lists and probes. It is shown
     only while unavailable or locked.
   - Replace the empty state while unavailable with fix-now 2's
     teaching lines. With rows, put them under the table.
   - Test: unavailable → no Add hit region, `r` sends a list request,
     a `Ready` reply makes `+ Add` live again.
2. **Headless reason: short on line 1, the remedy in the body.** The
   core text `no D-Bus session bus (headless session?), so no Secret
   Service; start one (e.g. gnome-keyring or KeePassXC) to store
   credentials` is cut at 80×24, and "start one" mixes up the bus with
   the Secret Service provider. gnome-keyring does not start a session
   bus. Split it:
   - Status line (`danger`): `! Keychain unavailable · no D-Bus session
     bus` (45 cells).
   - Body (centred, as an empty state; each line ≤ 56 cells so it fits
     at 60×16):
     `No keychain, so credentials can't be stored`
     `No D-Bus session bus: headless, SSH or a bare tty?`
     `Run hexe in a desktop session, or: dbus-run-session -- hexe`
     `with gnome-keyring or KeePassXC (Secret Service on)`
     `r checks again`
   - Locked or timed-out: line 1 `! Keychain locked or not answering`.
     Body: `Unlock it (your keyring may be waiting for a password)` /
     `r checks again`.
   - Keep the full core sentence for the `no keychain` info dialog in
     `Run ▸`, where it wraps. Fix its wording the same way.
3. **Ready status line fits.** `Secrets in the OS keychain (Secret
   Service) · the project keeps references …` is cut at 80×24, and at
   60×16 it reads `the proje…`. Use `Keychain: <name>` in muted, then `
   · the project stores no secrets` only if the whole line fits.
   Otherwise drop the tail, never cut it. With Secret Service it is 56
   cells, so it fits at 60×16. Windows Credential Manager drops the
   tail at 60×16. Update both snapshot sizes.
4. **Argv warning: one statement, styled as a warning.** Today the
   credential line says `the secret is passed in its arguments.`, and
   the next line says `Warning: this tool takes the secret in its
   arguments; …` again in body text. "Stores it as «cred:…»" is also
   unclear (what stores what?). Use these:
   - `Credential: lab admin (CORP\admin) · passed on the command line`
     (the file and env variants keep `in a 0600 file removed when it
     ends` and `in an environment variable`).
   - `! Other local users can read the secret in the process list while
     this runs · hexe asks every run · the log shows «cred:lab admin»`.
     It goes in the `warn` token with the `! ` lead that Settings and
     Intercept already style, as its own paragraph directly above `This
     exact command runs:`.
   - Keep the buttons as they are: Run is the default for an active
     action, and Cancel for an intrusive one. Escalating further would
     be nagging.
   - Test: the warning line is drawn in `warn`, and the phrase `in its
     arguments` appears exactly once.
5. **`needs credentials` leads to the form.** The info dialog for
   `NoCredentials` gets `Add credential…` as its default button (`Esc`
   closes). It switches to Target › Credentials and opens the Add form
   with `Hosts` prefilled with the service's host address. When the form
   is saved, the user is back on Credentials with a toast `Added <label>
   · Run ▸ on <host> can use it`. The `no keychain` info dialog gets
   `Open Credentials` (it shows the fix-now 2 state) instead of `Copy
   reason`. `credential unusable` keeps its reason and gains `Edit
   credential…`, which opens that credential's form with the missing
   field focused (User for `no user name`). Test each button's action.
6. **Snapshots for the Run surfaces.** §16 lists none, and these are
   the screens where a secret's handling is decided. Add:
   `run_creds_submenu_{80x24,60x16}` (one hinted `for this host`, one
   plain, one unusable that is also hinted, to see how the tag and the
   reason share the right column; the reason wins), `run_creds_none_info_80x24`
   and `run_creds_argv_confirm_80x24`. Width check: the label (≤ 32) +
   ` · ` + who (≤ 24) + reason (19) must not push the submenu off a
   60-column screen. Truncate the label first.

#### Folds

- **F1.** Settings search: a row for `credential`, `password`,
  `keychain` and `authentication` that reads `Credentials are per
  project · Target › Credentials` and jumps there. Add the same words
  as palette keywords for `Show credentials`.
- **F2.** Form order: put the secret straight after `User`/`Domain`
  (or `Key file`), and `Hosts` last. User then password is the order
  every login form uses, and Hosts is an optional hint. Update the
  `FormField` index and the tests.
- **F3.** The stored mask differs from 8 typed bullets only by colour,
  which is weak in 16-colour themes. Append a muted ` stored · type to
  replace` after the mask (dropped when the field is narrow). There is
  no way to clear a stored key file passphrase, because empty keeps it.
  Add `ctrl+u` (or a `Clear stored` button) in the secret field, with
  the help line `Empty keeps it · ctrl+u clears`.
- **F4.** Below the form's minimum, draw `Window too small for the form
  · Esc cancels` inside the frame instead of leaving it empty.
- **F5.** §16: at 60×16 Hosts narrows to whatever is left (≥ 6 cells)
  rather than dropping. Say so, or drop it below 6, which the code
  already does.
- **F6.** Make the four S6 reasons `run::` consts and add them to
  `every_result_row_reason_fits_19_cells`. `credential unusable` is at
  the limit, so any edit breaks it.
- **F7.** `Deleted <label> · keychain entry stays` does not say why or
  what to do. Use `Deleted <label> · remove "hexe" in your keychain`
  (≤ 48 cells with a 24-cell label) and put the reason in the log.
- **F8.** For `secret_env`, name the variable in the run dialog (`in
  $NXC_PASSWORD`) so the user can check it against the tool's docs.
- **F9.** Add `target_creds_list_200x60` so the wide column widths
  (22/10/20/7/rest) are pinned.
- **F10.** Field errors are mapped to fields by matching message
  prefixes (`field_of`). Have `CredentialDraft::validate` return the
  field, so that changing a message cannot move the red label.

Checklist: (1) The list and the form make the next step clear. The
unavailable state does not (fix-now 1–2). (2) Keyboard and mouse are
equal in the view, the form and the menu. The unavailable state has no
retry by either (fix-now 1). (3) The palette, help and hints cover the
view. The way in from `Run ▸` is a dead end (fix-now 5). (4) The view
matches Scope's bindings, toolbar and menu. The argv warning does not
match the house warning style (fix-now 4). (5) 80×24 and 60×16 hold,
except the cut status line (fix-now 3). The Run surfaces are not
verified at any size (fix-now 6). 200×60 is not pinned (F9).

UX CHANGES REQUESTED [S6]: fix-now 1–6. F1–F10 are folds. Once 1–6 land
with their tests and snapshots, a re-check of the new snapshots is
enough.

**Landed (QA round, for re-check).** Fix-nows 1–6, plus F6 (the reason
consts are in the 19-cell test) and F8 (`in an environment variable
($NAME)`). Deviations: the third body line reads `Run it in a desktop
session or: dbus-run-session -- hexe` (the suggested wording is 59
cells, over the 56-cell limit); with rows, the teaching lines go under
the table only when they fit; a credential row's label + ` · who` are
capped at 32 cells together (`who` at 16). Snapshots:
`s6__target_creds_unavailable_80x24`, `s6__target_creds_{list,empty}_*`
and `s6__fixes__run_creds_{submenu_80x24,submenu_60x16,none_info_80x24,argv_confirm_80x24}`.

### 16.2 Re-check of S6 fix-nows at `3285556`: UX SIGN-OFF [S6]

Checked against `tests/s6/fixes.rs` and these snapshots:
`s6__fixes__run_creds_{submenu_80x24,submenu_60x16,none_info_80x24,argv_confirm_80x24}`
and `s6__target_creds_{unavailable_80x24,empty_*,list_*,form_*}`. Nothing
was built or run.

1. **Unavailable state: fixed.** The toolbar leads with `Check again`.
   `+ Add` has no hit region, and the test proves it by hit-testing the
   drawn text. The status hints read `r check again · M-M menu · ^P
   palette` with no `a add`, and the menu has Check again first and Add
   greyed. `r` sends one list request and toasts `Checking the
   keychain…`. A `Ready` reply makes `+ Add` live again and hides
   `Check again`. With rows, Test unlock makes no keychain call.
2. **Headless reason: fixed.** Line 1 is `! Keychain unavailable · no
   D-Bus session bus` in `danger`. The body has the five teaching lines,
   and the test checks each one against the 56-cell limit. The
   locked, timed-out and "did not answer" variants map to `! Keychain
   locked or not answering` plus the unlock lines, verified at 60×16.
   The `no keychain` info dialog keeps the full sentence, now with
   `dbus-run-session -- hexe`.
   *Deviation, accepted:* `Run it in a desktop session or:
   dbus-run-session -- hexe` is exactly 56 cells, where my wording was
   59. The command itself makes clear that "it" means hexe. If the line
   is ever edited, `Use a desktop session, or: dbus-run-session -- hexe`
   (51 cells) avoids the pronoun.
3. **Ready status line: fixed.** It reads `Keychain: Secret Service · the
   project stores no secrets` at 80×24 and 60×16. For Windows Credential
   Manager the tail is dropped whole at 56 cells and never cut, and a
   test pins this.
4. **Argv warning: fixed.** The credential line ends `· passed on the
   command line`, and its own `! ` paragraph sits directly above `This
   exact command runs:`. The test asserts the `warn` style on every
   warning line, that `on the command line` appears exactly once, and
   that `in its arguments` is gone. The buttons are unchanged. F8
   (`$NAME`) landed as well.
5. **Info dialogs lead to the fix: fixed.** `needs credentials` has
   `Add credential…` as its default, and the dialog says it fills in
   the host. The button opens the Add form on Credentials with Hosts
   prefilled. Saving toasts `Added lab admin · Run ▸ on 192.0.2.10 can
   use it`, and the secret is absent from every request. Esc leaves the
   view and modal alone. `no keychain` opens Credentials, and
   `credential unusable` opens that credential's form with User
   focused.
6. **Run snapshots: present and right.** In the submenu, the hinted
   usable row is tagged `for this host`. On the hinted unusable row the
   reason replaces the tag, as specified. The 56-cell submenu fits at 60
   columns.
   *Deviation, accepted:* label plus ` · who` is capped at 32 cells
   with who at 16, against my 32 + 24. Rows are built before layout, so
   the cap has to be fixed for every width, and only a cap this tight
   keeps label, who and the 19-cell reason inside 60 columns with the
   frame. The label still gets at least 13 cells and is truncated
   first, as asked. The full label and who appear in the run dialog.

Folds (new, not blocking):

- **F11.** At 60×16 the credential submenu is placed over the top of its
  parent menu and hides the `Run` row it came from. When the submenu
  cannot sit beside its parent, anchor it below the parent row so the
  path stays visible.
- **F12.** Unusable rows sort after usable ones even when they are
  hinted (`a rather long…` comes after `spare`). Keep that order, since
  usable rows first is the better rule, and amend §16's "listed first"
  to "usable, hinted first".
- **F13.** Wrapped `! ` warning lines in dialogs do not hang-indent
  (`process list…` starts under the `!`). Indent continuation lines by
  2 cells in `Dialog::warn` so the paragraph reads as one block. The
  same applies to Settings and Intercept.
- **F14.** The labels of the credential rows cap at 32 cells
  whatever the width. Revisit this if menus gain width-aware rows,
  since 200×60 could show full labels.

F1–F5, F7, F9 and F10 from §16.1 stay open as folds.

UX SIGN-OFF [S6]

### 15.27 Import scan…: ffuf JSON, batches, Tab (L8, as built)

- **Sniffing.** `Import scan…` recognises nmap XML, grepable output and
  ffuf's JSON report (a JSON document naming `commandline` and `results`
  in its first 64 KiB, UTF-16 decoded first); markup is XML whatever it
  quotes. Normal output (`-oN`) is refused with the L4 advice; other JSON
  reads `This is a JSON file · hexe reads ffuf's JSON report (-of json),
  nmap XML (-oX) or grepable (-oG) output`.
- **Filing.** Each hit's URL is validated again (the S5 rules) and filed
  under the TCP service whose host owns the URL's address or validated
  name on that port: the match job results use (the oldest service when
  a name is shared). The URL's detail reads `Found import #N · …`;
  "Create finding" on it says `an ffuf import found it · no job run to
  cite` (no job evidence to pin; follow-up).
- **Unknown origins.** Before anything is imported, origins that match no
  service are asked about, the biggest first (at most 32; the rest are
  skipped). One origin: a dialog titled `12 URLs on https://app.test:443
  match no service`, aligned lines `Add:  host app.test, service 443/tcp
  https (ffuf import)` / `Skip: leave its URLs out (counted on the
  import)`, keys `Enter adds it · Esc skips`, buttons `[ Add as service ]`
  `[ Skip ]`, status bar `⏎ add · Esc skip`; the Import prompt is hidden
  behind it. Several: one checklist `Add which origins as services?`, a
  row per origin (`[x] 12 URLs  https://app.test:443`, all checked; a
  click toggles a row), `Checked ones get a host and service (ffuf
  import); the rest are skipped`, keys `Space toggles · A all · Enter
  adds N · Esc skips all`, buttons `[ Add N ]` `[ Skip all ]`, status bar
  `⏎ add · Space toggle · A all · Esc skip all`; the prompt is set aside
  and comes back `Working…`. An origin out of scope or excluded is
  marked (`· out of scope` in warn, plus `! Marked origins are not in
  scope · adding them changes no scope`; in the dialog `! app.test is
  out of scope · adding it changes no scope; tools still ask`), never
  refused (QA-354). The mark respects the origin's scheme and port
  (QA-402). The dialogs size to their text, up to 100 columns (QA-403);
  their keys (and the checklist's, `Space · A · ⏎ · Esc` under 100
  columns) take the status bar ahead of any toast (QA-404). The
  checklist's cursor row starts with `▸`; a list that scrolls or is
  capped adds `1–12 of 32 ↓ · showing 32 of 5000 origins · the rest are
  skipped` (QA-405).
  Adding puts the service on the host that owns the address or name, else
  on a new host (an address, or a name stored validated with source
  `import`); the service is `open`, named by the scheme (`https` with
  `tunnel=ssl`), source `ffuf import`, and counts as seen in its host's
  last import. Then the import runs with the answers; the prompt says
  `Working…` throughout.
- **Import record.** One Imports row per file, format `ffuf-json`; ffuf's
  command line (its argv joined by spaces; at most 64 KiB read, cut at
  a word) is regrouped by ffuf's own flags (`-H=…`, `--H` too) and
  masked (QA-350): `-H` values whose name is a credential's (the
  shared list or a name holding `auth`, `token`, `key`, `secret`,
  `pass`, `session`, `cookie`, …), `-b`/`-cookie` whole, `-d` bodies
  by key (JSON/XML whole), credential query keys and URL passwords,
  then like a job's; never stored in clear. The same bytes twice: `Already
  imported · ffuf.json`: for an ffuf report a dialog with `[ Import
  again ]` (`R` or Enter) `[ Close ]` re-reads it under its own Imports
  row and asks about its origins again (a scan stays a toast). The row reads
  `37 URLs on 2 services · 1 new host · 1 new service`, then warn rows:
  `5 URLs skipped (no service: https://cdn.test:443 ×3, …)`, `1 hit
  skipped (malformed, or not a valid http(s) URL)`, `N hits skipped (over
  the 10000 cap)`.
- **Toast** (`ToastFit`, quiet on Target, else `· {target.show_services}
  shows them`): the first that fits of `Imported ffuf.json · 37 URLs on 2
  services · +1 service · 3 skipped`, `Imported ffuf.json · 37 URLs on 2
  services · 3 skipped`, `Imported · 37 URLs on 2 services · 3 skipped`,
  `Imported 37 URLs on 2 services · 3 skipped`, …; with nothing filed
  `Imported ffuf.json · no URL filed · 12 skipped` (Warn).
- **Batches.** A glob in the file name (`~/scans/*.xml`; `*`, `?`,
  `[a-z]`, `[!x]`; hidden files only for a pattern starting with `.`;
  regular files, naturally sorted, at most 64; `.nmap` files skipped with
  a note) or an `-oA` basename that is not a file itself (`.xml` +
  `.gnmap`, `.nmap` skipped) imports file by file, each in its own
  transaction, asking about ffuf origins once for the whole batch. One
  summary toast: `Imported 3 files · 2 new hosts · 9 new services · 37
  URLs · 1 skipped · 1 failed` (shorter forms after it; Warn when a file
  failed, Error when all did, `Already imported · 2 files` Info). Refused
  files keep the prompt open with `1 of 4 files not imported · late.xml:
  The scan file ends early · …`; otherwise it closes. Errors: `No file
  matches · <pattern>`, `70 files match · one import takes at most 64`,
  `Cannot use this pattern · wildcards work in the file name only`.
- **Tab completion.** Tab (or the `FocusNext` action) in the field asks
  the engine (blocking pool, at most 10 000 directory entries read, 200
  names returned): one name replaces the last component (a directory
  gets `/`), several extend it to their common prefix and are listed in
  the help line, muted (`scan1.xml  scan2.xml  scans/  +13 more`, as many
  as fit), none says `No file or folder starts with that`. A typed `~`
  stays `~`. An answer for text typed over since is dropped; any edit
  clears the list.
- **Job tally (L1/L4 UX request).** The URLs row's `Last run kept 2 of 16
  hits · 4 for another host (cdn.test:443, 192.0.2.11:80)` names up to 5
  hosts behind it, the biggest first, `, …` when there were more.
- Snapshots: `target_l8_completion`, `target_l8_origin_dialog`,
  `target_l8_ffuf_import` (80×24, 200×60).

### 15.28 L8 UX review (ffuf import, origin prompts, Tab)

UX SIGN-OFF [L8] (80x24 reviewed; 200x60 not opened).
1. Origin dialog stacks over the Import prompt (garbled left edge at 80x24); hide or dim the prompt behind it. Align the Add/Skip lines.
2. The status bar of the origin dialog gets key hints: `⏎ add · A skip all · Esc skip`.
3. More than one unknown origin: one checklist dialog "Add which origins as services?" (all checked, Space/A/Enter), replacing the sequential dialogs. A single origin keeps today's dialog.
4. "Already imported" offers `R` Import again, which re-asks about origins. Skip stays final otherwise.
5. Follow-up: "Create finding" on an imported URL cites the Imports row (file, sha256, masked command), labelled "from import, unverified".
6. The toast keeps dropping the file name only for width; the Imports row and failures keep it.
7. Nits: leading `…` on a clipped File field; completion help says typing narrows `+N more`.

**Fixed in the L8 fix round** (`fix(target): L8 review fixes [L8]`):
1. The Import prompt is hidden while the one-origin dialog is open; the
   checklist sets it aside and restores it `Working…`. The Add/Skip
   lines are padded to one width, so they start in the same column.
2. Dialogs can carry their own status-bar text (`Dialog::with_status`):
   `⏎ add · Esc skip`; the checklist's is `⏎ add · Space toggle · A all
   · Esc skip all`.
3. Two or more origins: one checklist `Add which origins as services?`
   (all checked; Space, A, Enter, Esc skips all; a click toggles a row;
   `[ Add N ]` `[ Skip all ]`). One origin keeps the dialog.
4. `Already imported` of an ffuf report: `[ Import again ]` (`R`)
   re-reads it under its own Imports row (`AssetStore::import_spec_again`)
   and asks about its origins again. Scans stay a toast.
5. Still a follow-up (not in this round): "Create finding" on an
   imported URL citing the Imports row.
6. Kept: toasts drop the file name only for width; the Imports row and
   batch failures name it.
7. A path scrolled past its start shows a leading `…`; the completion
   help reads `+N more · type to narrow`.
Also QA-354: out-of-scope and excluded origins are marked, never
refused. Snapshots: `target_l8_origin_dialog`, `target_l8_origin_checklist`,
`target_l8_completion`, `target_l4_import_refused` (80×24, 200×60).

### 15.29 Run an action on every matching service (L10, as built)

Evidence: `tools/target/tests/l10.rs` (state with a fake engine and
snapshots `target_l10_pick`, `target_l10_confirm`, `target_l10_running`
at 80×24 and 200×60), core `actions::batch::tests` (choices, refusals,
scope skips, retargeting arguments, trust) and the engine test
`a_batch_runs_every_in_scope_service_under_the_per_host_limit` (a fake
tool from `[tools.probe] binary`; two runs on one host never overlap).
Implements the UX audit's P5.

```
┏ Run ffuf: common paths on 5 services? ━━━━━━━━━━━━━━━━━┓
┃  Active action · each service runs as its own job,     ┃
┃  paced by the per-host limits                          ┃
┃  Targets: 192.0.2.10:80/tcp, 192.0.2.10:443/tcp,       ┃
┃  192.0.2.20:8080/tcp, 192.0.2.30:80/tcp,               ┃
┃  192.0.2.30:8000/tcp                                   ┃
┃  Skipped: 2 not in scope · a batch never overrides     ┃
┃  the scope                                             ┃
┃  First run of this action in this project · review     ┃
┃  the command before it runs on every target            ┃
┃  This exact command runs on 192.0.2.10:80/tcp, and     ┃
┃  the same on each target:                              ┃
┃  $ /usr/bin/ffuf -u http://192.0.2.10/FUZZ -w …        ┃
┃  [ ] Don't ask again for this action in this project   ┃
┃       Enter runs all · Space ticks · Esc cancels       ┃
┃                [ Run all ]   [ Cancel ]                ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

**Where it starts.**
- `Run action on matching services…` (`target.services.run_on_matching`,
  palette from any tab; no default key) and the same row in the
  Services menu with nothing selected. It takes the services the filter
  text and chips show, hosts collapsed or not
  (`Services::shown_services`): `name:http` with the `scope` chip is
  "the 7 shown".
- A host's menu: `Run on this host's HTTP services ▸` (after `Rescan
  host ▸`), its HTTP services only. The rows are asked for when the
  menu opens (`checking…` until the engine answers, then the menu is
  rebuilt); `no HTTP service` disables it on a host without one.

**Pick.** The actions that match at least one of the services, by class
then definition order (as `Run ▸`), each `<label> · N services` (N it
matches; the label cut to 26 cells). Disabled but explaining
themselves: `intrusive`, `needs a credential` and `secret in argv`
(never batched: `Not batched · …` toast, nothing prepared), `not
installed` (the usual install dialog), `no wordlist`, and on a host out
of scope `not in scope`.

**Empty states.** Nothing shown: `No service shown · x clears the
filter`. No shown service on an in-scope host: `No in-scope HTTP
service · a adds a host` (every service HTTP, and always in the host
flow), else `No in-scope service shown · a adds a host`. Nothing left to
run after preparing (the scope changed): `Nothing to run · 7 not in
scope`. More than 256 services (`MAX_BATCH`): `… narrow the filter`.

**Prepare and confirm.** The engine prepares the action on every
matching service exactly as a single run (validation, the project's
remembered edit through the edit rules, the scope gate on the connected
address and on names, a host without an address resolved and
checked, retargeting arguments) and splits them (`BatchPlan`): runs
with nothing to override, and skips (`not in scope` for out of scope
or excluded, `point elsewhere` for retargeting arguments, `no address`,
`unsafe value`, `blocked`). A batch never offers a scope override. One
confirm (`Run <label> on N services?`, a review dialog: confirmable only
shown in full): the class line, `Targets:` (five, then `+N more`),
`Skipped: …` by reason, `! Large batch: N services at once` (warn) above
20, the first-run review line while the action is not trusted (and
`Don't ask again…` when the action allows it; ticked, it is trusted
once, as a single run would be), `Edited command (kept for this
project)` for a remembered edit, then the first target's exact command
with the definition's note (its `· E edits` dropped: no editor here) and
the output folder line. `[ Run all ]` / `[ Cancel ]`.

**Running.** Each run is approved (command confirmed, no override) and
queued as its own job; the engine re-checks its scope and the job
manager's per-host limits pace them (`[jobs] per_host_concurrent`,
`per_host_min_interval`). Toast: `Queued <label> on N services · M-Sh-J
shows them` (else `Queued ffuf on …`). The Services title adds `·
ffuf 3/7` (ended of total) while it runs. The Jobs panel keeps the
batch's job ends quiet (`AppRequest::QuietJobEnds`, by action, host,
service and queue time; a refused submission is dropped from it) and one
summary toast tells the end: `ffuf done on 7 services · 214 URLs · 1
failed` when it fits the 44 cells, else `ffuf on 7 services · …`, `ffuf
done · …`, `ffuf · …` (results, then failed, cancelled, not queued).
One batch at a time (`ffuf runs on services · stop it first`).

**Stop.** `Stop action on matching services`
(`target.services.stop_batch`, `Sh-S` since §15.32; the Services menus
start with `Stop ffuf on services` while one runs) cancels every
job of the batch not ended (a job whose id is not known yet is cancelled
when it is): `Stopping ffuf · 4 jobs`, then `ffuf stopped on 7 services ·
… · 4 cancelled` (or `ffuf stopped · …`).

Open questions for UX:
- The summary toast cannot carry the spec's full `ffuf done on 7
  services · 214 URLs · 1 failed` (46 cells) inside the 44-cell budget;
  the shorter `ffuf on 7 services · 214 URLs · 1 failed` is shown.
- Should a service's own menu offer the batch too (`Run ▸ on every
  <name> service`)?
### 15.30 ffuf with your session (L11, as built)

**Where.** ffuf's run confirm (`Run ▸ ffuf: …`), when the Proxy or
Recast history has a same-origin, in-scope request with a `Cookie` or
`Authorization` for the service's `{origin}` (L7's builder, best row:
session and 2xx, then newest). Without one the option is not shown at
all. A template makes the confirm ask even for a trusted action (a
choice to make, as the L3 wordlist choice).

**Shape** (as fixed in §15.31). A toggle row above the checkbox, after
one blank row: `[ ] Send my session (Cookie/Authorization) with each
request · S`, wrapped under the box like the replay confirm's checkbox
(the box in the key colour, a click on any of its rows or `S` answers
it; not a button, so the button row keeps `[ Run ] [ Edit command… ] [
Cancel ]` at 80×24). The body names the template before `This exact
command runs:`: off, `Session in history: #1234 GET /account · not
sent`; on, `Session: #1234 GET /account` and, in `warn`, `Cookie,
Authorization sent to www.example with every request` (method cut at
10 cells, path at 32, the query cut to `?…` (QA-461), escaped).
Toggling prepares the run again and the confirm comes back with the
command that runs: `… -request '«session template #1234»' -w …
-request-proto https`, the `-u` gone. The dialog is anchored: its top
row stays where it was (a sixteenth of the screen down; what does not
fit below gives way, optional notes first). A session run never offers
`Don't ask again`: the box stays, greyed and inert, as `[ ] Don't ask
again for this action in this project (not offered with a session)`.
Keys: off `Enter runs · E edits · S sends session · Space ticks`, on
`Enter runs · E edits · S sends session · Esc cancels` (intrusive `Tab
to Run, then Enter · E edits · S sends session`, out of scope `Tab, then
Enter runs anyway · E edits · S sends session`). An edit without one `-u
{origin}/…` drops the session (the row disappears); `-request` typed in
an edit stays refused. At queue time a template that left the scope or
history refuses with `Not queued · session template: …`. Batch runs
(L10) refuse a session run (it carries a secret).

Snapshots: `l11_session_off`, `l11_session_on` (80×24).

### 15.31 L11 UX review (ffuf with your session)

Verdict: CHANGES REQUESTED. Structure, 80x24 fit, hidden-when-no-template,
always-confirm and no "Don't ask again" are right.
Must: (1) toggle label must say credentials are sent with each request,
matching L7's "Send my session (Cookie/Authorization) with each request";
(2) the on-state body line names the host that receives them, in `warn`.
Should: (3) keys line gains `S sends session` (on and off); (4) keep the
dialog top stable on toggle, and show the Don't-ask box greyed rather than
removed; (5) shell.md §8: toggle rows use a letter key plus a click, while
checkboxes use Space.
Mouse: a click on the row fires the letter (per code comment; not exercised).
Snapshots: l11_session_off, l11_session_on (80x24).

**Fixed in** `fix(target): L11 review fixes [L11]`:
(1) the toggle reads `Send my session (Cookie/Authorization) with each
request · S`, wrapped under the box (the long form fits 80×24, so the
short form was not needed); (2) ticked, the body adds `Cookie,
Authorization sent to www.example with every request` as the dialog's
`warn` line; (3) every session confirm's key line has `S sends session`
(`Esc cancels` gives way beside `Space ticks` to stay within 56 cells;
Esc and the Cancel button still cancel); (4) the confirm is anchored
(`Dialog::anchor_top`: its top row is fixed a sixteenth of the screen
down, and what does not fit below gives way, optional notes first) and
the Don't-ask box stays greyed and inert as `(not offered with a
session)` (`DialogCheck::disabled`); the `«session template»` note was
dropped, since the warn line says what leaves; (5) `shell.md` §8.1 has
the toggle-row rule. Mouse is now exercised: the test clicks the row
(the target covers its wrapped rows) and checks that the top row matches
in both snapshots, which were regenerated.

### 15.32 L10 UX review
Verdict: UX SIGN-OFF [L10] (80x24 snapshots read; 200x60 not read; app not run).
- The confirm names its targets (5, then +N more), the skips and one exact command, so the blast radius is clear.
- Disabled-with-reason rows and the Not batched toast are consistent with the single-run Run menu.
- Follow-ups (should-fix):
  1. While a batch runs, the status bar leads with a Stop hint and the Services menu carries the Stop row.
  2. The pick list gets a title naming the shown count and the filter.
  3. The running title keeps the filter text visible (drop the clear chip first).
  4. Pick rows truncate the label, never the "N services" count.
- Open questions: no default key (palette and menu only); keep the short toast form, full detail in Jobs.

**Fixed in the L10 review-fix commit** (`fix(target): L10 review fixes [L10]`):
1. While a batch runs the Services hints lead with `Sh-S stop batch`
   (`target.services.stop_batch` now defaults to `shift+s` in
   `[services]`), and every Services menu (host, service, nothing
   selected) starts with `Stop <tool> on services`.
2. The pick list's border names what it runs on: `Run on 7 shown ·
   filter name:http scope` (the filter text and the chips that are on;
   `Run on 8 shown` with no filter). Menus can carry a title
   (`Menu::title`); the root list widens to fit it.
3. While a batch runs and the filter text would be cut, the `clear`
   chip is dropped first (`x` still clears), so `Filter: name:http`
   stays whole.
4. Pick rows cut the label to what the widest menu leaves beside the
   reason, never the ` · N services` count.
Also QA-473: the batch's end sends `JobQuiet::End`; the Jobs panel
forgets its quiet entries after its own pass over that notice.
Open questions kept as decided: the summary toast keeps its short form
(detail in Jobs); Stop has `Sh-S`, Run stays palette and menu only.

### 15.33 L11b UX review (live recording)
Verdict: CHANGES REQUESTED. Toggle row follows L11 (letter L + click, off by default, fits 80x24).
Must: (1) when ticked, add a body line saying requests go out live, are recorded as sent, and only this
origin + live scope is kept; off-origin/out-of-scope dropped, never forwarded. Droppable first, like the optional notes.
(2) Snapshots for the ticked state, 80x24 and 200x60, incl. session+live and the «live recorder» marker in the command; test asserts the ticked row (today tests/l11.rs only asserts `[ ]`).
Should: (3) key line gains `L records live` (drop `Esc cancels` first, as L11 did); (4) space/separate the two toggles (what leaves = session; how captured = live); (5) no "safe"/"nothing leaves" claims — say "dropped, never forwarded".
Mouse: add click-on-row for L to l11.rs.

Fixed in L11b UX round: (1) the honest line is an optional note under the command (`Live: hits recorded as ffuf
sends them · only <host>:<port> + in-scope kept; off-origin/out-of-scope dropped, never forwarded`), so it gives
way first on a small terminal exactly like the other notes; shown only when the toggle is ticked; no
"safe"/"nothing leaves" wording. (2) snapshots `l11b_session_live_80x24`/`_200x60` cover the ticked session+live
case and the `«live recorder»` command marker; `the_live_option_ticks_shows_what_it_does_and_l_is_a_mouse_target`
asserts the `[x]` row, the note, the marker, the keys hint and the L click-target. (3) the keys line gains
`L records live`; the droppable tail (`Esc cancels`, then `Space ticks`) gives way first, then `E edits`, then the
`L`/`S` hints, so it always fits 56 cells (the toggle rows still show their letters). (4) a blank row separates the
two toggle rows (`what leaves` = session, above; `how captured` = live, below). Cost: the live toggle is one more
mandatory row on every ffuf confirm, so a deliberately long ffuf command no longer fits 60x16 — it refuses
gracefully with `Terminal too small to review this command` (never a silently cut command, buttons or keys).

## As built: second playtest fixes (2026-11-20)

- **Forms keep Tab** (QA-2358): in the Add credential and scope-rule forms (and every text-input-led chain) `Tab`/`Shift+Tab` cycle the fields and never hand focus to the lens rail; the secret field stays masked.
- **No Secret Service** (QA-2362): `! Keychain unavailable · no Secret Service is running` with lines naming gnome-keyring, KeePassXC (Secret Service on) or KWallet; a greyed `+ Add` still answers a click with the reason.
- **Service actions on a name in scope** (QA-2352): an argv that carries only the host name (`{host}`, `{origin}`) is checked against the name; the recorded address is a target only when the argv passes it (`{ip}`), and an excluded address still blocks.
- Tutorial checklist: none (the Map chapter does not run an action or open the credential form).

## As built: third playtest fixes (2026-11-21)

- **A greyed button is never dead** (QA-2403): QA-2362's "a greyed `+ Add` still answers a click" was not true on screen (the render pushed no hit region for a greyed toolbar button). Every Credentials toolbar button now keeps its hit region in every state; greyed ones are drawn in `text_disabled`; a click on the no-keychain `+ Add` toasts `Can't add a credential: <plain reason> · start a keychain (gnome-keyring, KeePassXC with Secret Service, KWallet), then r checks again` (whole reason, live key; no engine needed); the empty state ends `+ Add stays off until a keychain answers`. Edit/Delete/Test unlock without a selection say `Select a credential first`. Supersedes fix-now 1's "no hit region" above.


## As built: certificate names and the hosts file (playtest I2, I3; 2026-12-13)

Specified in `docs/ux/map.md` §21 (the Map card under the lens shell: name rows, their menu, the preview before an all-names copy, the name rule, tree schema, tutorial checklist); the classic Services detail gets no spec of its own (rule 11).
