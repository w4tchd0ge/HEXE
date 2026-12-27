# Findings spec (V2 tab, V3 create-from actions)

**§3–§6 were rewritten on 2026-12-22 for layout "B, Page"** (the user's
pick; design `docs/design/findings-layouts.md`). The reviews in §13–§19 speak
of the three-pane layout before it.

Owner: ux-engineer. Status: **built** (V2 `3f13fac`, V3 `46f3419`);
**UX review 2026-11-02: changes requested (§13)**; fix round
`958ffcf` re-checked in §14: requests 1–7 done, one new request (§7
Recast evidence) before the box is ticked. The decisions in §7,
§8 and §13 replace the implementer's open chord notes. Design background: `docs/design/findings.md`
§4–§6. Interaction rules: `interaction.md`; shell rules (focus, hints,
toasts, empty states): `shell.md`; colours: `theme.md`. This file records
only what is specific to Findings.

## 1. Purpose and vocabulary

A **finding** is a tester's curated statement about a vulnerability
(`F-12 · Stored XSS in /profile bio · High`). It is not a scanner
**issue** (automated, H1) and not a tool **discovery** (nmap, ffuf).
Findings live in the project (`findings.sqlite`) and their evidence bytes
are copied, so pruning history never breaks one.

Words used in the UI: *finding*, *evidence* (an exchange, a note, an
attachment), *highlight* (a marked byte range in an exchange), *asset*,
*reference*. The tool is titled `Findings`.

## 2. Place in the shell

- `ToolId::Findings` sits **after Logger** (the natural organizer
  slot), so `tab.select.1…9` keep their tools (`shell.md` §2: the order is
  frozen for the first nine). Findings is tool 10; it is reached with
  **`Alt+Shift+F`** (`Go to Findings`), the palette or the tab bar. All
  14 tools fit from 138 columns; below that the overflow window applies.
- Tool context `[findings]`; pane-kind contexts `[finding_list]` and
  `[finding_detail]` hold the bare-letter keys (`interaction.md` §3 rule 2:
  never a bare letter in a tool context).

## 3. Layout

```
 ← Places              / filter │ SQL error when code holds a quote      Copy as Markdown
                                │ F-11 · High ▾ · 14:02                   Looks like F-3
 High              1 new ·   3  │
▸  SQL error when code…    new  │  ✓ Confirmed    Not real    Retest    Fixed     Details…
   Orders of other acc… 2×  ✓   │
                                │ The value of code is put into the statement as it was sent.
 Medium                      2  │
   Reflected input in q     ✓   │─ Note ───────────────────────────────────────────────────
                                │ One quote is enough.
                                │
 2 not real  show               │─ Places · 2 ─────────────────────────────────────────────
                                │▸ POST shop.localhost/coupon   500  → Recast  Traffic  Map
                                │     12 code=x'              │  8 unrecognized token: "'"
```

- **The list is the left bar's page** (bar slots, `shell.md`): the entries
  `findings-back` (top: `← Places` and the filter), `findings-list`
  (middle) and `findings-rest` (bottom: `2 not real  show`). `← Places`
  (`findings.places`) puts the bar's places back; `findings.list` returns
  to the list. The page asks for 46 cells; the shell caps it at a third.
- **The body shows the open finding** in one of three ways: the **page**
  (§5), its **details** (§5.2: the rare fields over the Viewer) or the
  **whole message** of a place (the Viewer alone). `Esc` goes one step
  back: message or details → page → list.
- **Without the left bar** (under 100 columns, or hidden) the list and the
  content share the body, one at a time: `Enter` opens, `Esc` returns.
- **Details** stand over the Viewer (55 %, the divider drags). Under 44
  columns or 18 rows the two share one deck slot.
- `Tab` goes list → places → note → list; in Details list → Detail →
  Viewer.
- The width of the list was a divider of this view; it is the bar's now.
  A saved `[layout.findings]` keeps its two numbers.

## 4. The list

- **By severity**, most severe first, each with a heading: its count and,
  while there are some, how many are new (`1 new · 3`). Inside a severity
  the sort applies (newest first by default). The engine counts
  (`FindingsReply::Page::tally`), so a heading is right for rows that are
  not loaded. From 30 rows the severities are set apart by a blank row.
- **A row** is the title, bold while the finding is new; `2×` when it was
  seen at more than one place; and its state: `new`, `✓` (confirmed),
  `✗` (not real), `fixed`, `retest`.
- **What is not real is not listed**; the last line counts it and lists it
  again (`findings.show_rejected`). A status filter, a jump to a finding
  that is hidden, and a search for that status show it as well.
- **Words.** Draft reads `New` and False positive reads `Not real` in
  this view. The stored values, the exports and the ids keep their names.
- **From the waiting line** (`no-dashboard.md` §2) the list opens with the
  newest undecided finding selected, wherever it stands in the list. A
  note being typed is saved first. The filter is not cleared: a toast
  says how many new findings it hides.
- **Filter and sort** have no chips and no headers: `/` types a filter
  (`host:` and `tag:` terms as before; the note is searched too), the
  list's menu has `Filter`, `Sort` and `Clear finding filters`, and the
  palette has every one. A filter that is on says `3 of 12  clear` over
  the rows.
- **Virtualised**: a window of at most 256 rows around the viewport.
- **The finding shown stays** when its row leaves the list (`Not real`, a
  filter it no longer matches): no row is selected until the user goes to
  one, and `↓` goes to the row that took its place. A new finding, or a
  jump to one, whose row is not in the first window opens without its row.
- **After `← Places`** the list comes back with `findings.list`, with
  Findings picked again among the places, and with a change of view.

## 5. The finding's page

Top to bottom, at most 122 cells wide:

1. **Title**, and `Copy as Markdown` (`findings.copy_markdown`): the
   finding, its note and its places as Markdown, credentials masked as in
   an export. It waits until the last edit is stored, Markdown text in the
   Viewer too; when that failed it copies nothing and says so.
2. **Facts**: number, severity (a menu; no arrow while it follows CVSS),
   CVSS score, author, time (the day when it is not today). A possible
   duplicate stands at the right (`Looks like F-3`: lists them).
3. **The decision**: `Confirm`, `Not real`, `Retest`, `Fixed`, each at a
   fixed place. The one that is set has a `✓`; pressing it again opens the
   status menu, so a double click never undoes it. `Details…` at the right
   opens §5.2.
4. **The description**, 6 rows at most (2 under 34 rows, none under 24):
   a look at it, all of it stands in Details.
5. **The note** (§6.1).
6. **The places**: every exchange the finding holds, oldest first.

### 5.1 A place

Method, address, status, then `→ Recast` (`recast.send_to`, never sent),
`Traffic` (`findings.show_in_traffic`), `Map` (`findings.show_on_map`) and
`whole message` (`findings.whole_message`). The host gives way in its
middle before the path does. Under it the lines around the proof, cut out by
the engine (`hexe_core::findings::cutout`, 8 KiB a side at most) with
their line numbers and the mark:

- from 100 cells and 34 rows both sides, request left, five lines each;
- smaller, the side with the proof alone, three lines;
- a single place gets the room the others would have;
- a long line is moved left until its mark is in sight;
- `No response was recorded`, or `The recorded bytes cannot be read any
  more` where that is so.

`↑`/`↓` and the wheel choose a place (it stays in view), `Enter` opens the
whole message at the mark, `Del` removes the place after a question.
Notes, files and jobs are evidence but no place; the rule counts them
(`2 other items in Details`).

All of it is a target's text: controls and bidi characters are drawn as
escapes, and every length is capped.

### 5.2 Details


Rows, top to bottom (each is one selectable row; `↑`/`↓`, `j`/`k`,
`Home`/`End` move; the wheel scrolls):

| Row | Shows | Enter | ←/→ | Del | Mouse |
|---|---|---|---|---|---|
| Title | the title | edit inline | – | – | click selects; double click edits |
| Status | five chips, the current one `[bracketed]` | status menu | previous / next status | – | click a chip sets it |
| Severity | six chips; with a CVSS vector `follows CVSS (High)` muted | – | previous / next severity | – | click a chip |
| CVSS 4.0 | `8.7 High  CVSS:4.0/…` or `not set · Enter sets one` | open / close the metric pickers (creates a zero-impact base vector when none is set) | – | clears the vector (severity stays) | click toggles |
| ↳ metric | `  AV  [N] A  L  P   Attack Vector` (review: value chips first at a fixed column, the name after them in `text_muted`, cut with `…`) | – | previous / next value | clears the vector | click a value sets it |
| ↳ More metrics | shows Threat, Environmental, Supplemental | toggle | – | – | click |
| Asset | `host:port url param` | edit inline | – | removes | |
| + add asset | | input (`https://host/path param` or `host[:port]`) | | | |
| Reference | `CWE-79`, `CVE-…`, `A03:2021`, a URL | edit inline | – | removes | |
| + add reference | | input | | | |
| Tags | `auth sqli` | edit inline (comma or space separated) | – | clears | |
| Description / Risk / Remediation | first line, `· 12 lines` | opens it in the viewer and focuses it | – | – | click shows it |
| Evidence n | `1 Exchange GET /login → 302 · 2 highlights`, `2 Attachment poc.png image/png 12 KiB`, `3 Note …` | opens it in the viewer | an exchange: shows its request / response in the viewer (as built in `958ffcf`; no row hint, the viewer's own hints name `M-Left`/`M-Right`) | removes (asks) | click shows it |
| Possible duplicate | `Possible duplicate of F-7 (same host, CWE-79)` (`warn`; `F-7` is a link: `accent`, underlined) | goes to F-7 | – | dismisses | a click on `F-7` opens it; a click elsewhere on the row selects it; a double click anywhere opens |
| + n more possible duplicates | after the first three duplicate rows (strongest, then newest first; QA-131), a link (`accent`, underlined) | lists every hint in a centred menu; choosing one goes there | – | dismisses all | a click on the link lists them |
| Version notice | `F-3 changed elsewhere · reloaded` (`warn`) | – | – | dismisses | – |

- **[review] Metric rows align.** The label column holds the metric key
  (`AV`). The value chips start at the content column in every metric
  row, so the values line up down the block. The metric's long name
  follows them in `text_muted` and is cut with `…`. As built, the name
  comes first and is cut differently per row, so the chips are ragged
  (`Attack Vec… [N]`, `Attack Complexity [L]`). While a metric row is
  selected, the Detail pane's **bottom border** names the metric and
  its value in full, left-aligned: `AV Attack Vector: Network`. This is
  the C3 viewer's status-in-border pattern. Single-letter values are
  then never the only label.
- **[review] Scroll cue.** When Detail has rows above or below the
  viewport, its bottom border shows `↑ n above · ↓ n more` at the right
  (the help overlay's wording, `shell.md` §7). Opening the pickers at
  80×24 pushes Assets, Description and Evidence out of view, and nothing
  says so.
- **[review] CVSS row.** The vector is cut with `…`, never mid-token
  without a mark. When the full vector does not fit, the `CVSS:4.0/`
  prefix is dropped first, since the row label already says it.
- **[review] Chip runs that do not fit** (Status at 80×24 shows only
  `[Draft] Confirmed`) end in a clickable `…` that opens the same menu as
  `s` (Severity: the Set severity submenu). This way a mouse user can
  reach `Fixed` without knowing about right click.
- **[review] Empty values teach.** `Tags` with none reads `none · Enter
  adds` in `text_muted`, like `Risk  empty · Enter writes it`.
- **CVSS is computed, never typed.** The vector string and the score are
  read-only text; metrics change through the pickers (catalogue order of
  `hexe_core::findings::cvss::METRICS`). A pasted vector on the CVSS row
  (the terminal's paste or `Ctrl+V`) is parsed and validated; a bad one
  toasts why (`Bad CVSS vector · …`) and changes nothing.
- While a vector is set, severity follows the score and its chips are
  disabled (`follows CVSS`); clearing the vector unlocks them.
- Single-line edits use a `[text_input]` field in the row (`Enter` saves,
  `Esc` cancels). Bad input (`Not a URL or host`) is refused with a toast;
  the field stays open.
- Saves are immediate and serialised: the UI shows the edit at once and
  sends one update at a time with the finding's version; an edit made
  while one is in flight is sent when the reply arrives (`saving…` in the
  title).

## 6. The note and the Viewer

### 6.1 The note

The user's own text on a finding (`FindingDraft::note`, store v4).

- **Saved without a thought**: 0.8 s after the last key, when the keys
  leave it, when another finding is opened, and on quit.
- **A failed save is shown** in the note's rule: `not saved · <reason>`
  with `Try again` (`findings.note_keep`). The text stays in the editor,
  and comes back with its finding when that was left meanwhile (a toast
  says `F-3: note not saved · open it again`).
- **Changed elsewhere**: when only this side wrote, it is saved on the new
  version; until the finding could be read again it counts as not saved,
  also when it is left or the reading fails. Two different texts wait: `Keep mine` or `Take theirs`
  (`findings.note_take`, only then).
- **On quit** every note and edit without an answer goes to the engine in
  one call its shutdown waits for (`engine/findings_keep.rs`). Two
  different texts are joined, theirs first. What the store does not take
  (locked, finding deleted) goes to `unsaved-findings-….md` in the
  project's folder, and the terminal says where once HEXE has closed; if
  that fails too, or the project is a temporary one, it prints the text.
- **Private**: the tree, the graph, the Apprentice and plugins do not get
  it, nor what is selected in it (`EditorOptions::private`). The Markdown
  copy and the exports contain it.
- `Enter` is a new line, `Esc` leaves it, `Ctrl+E` opens `$EDITOR`.

### 6.2 The Viewer

- **Markdown text** (Description, Risk, Remediation) opens in the built-in
  editor in Text mode (no HTTP parsing; Markdown is shown as source, never
  rendered). `•` after the title marks unsaved text. The text is saved
  when focus leaves the viewer, with `Ctrl+S`, when another finding or
  field is opened, and before hexe exits. `Ctrl+E` round-trips through
  `$EDITOR` (C4) as one undo step.
- **Exchange evidence** opens in the read-only C3 viewer (the Proxy
  history viewer: wrap on, no line numbers, status in the bottom border).
  Its highlights for the shown side are drawn as `insertion`-style
  overlays over the syntax; the bytes are never changed. `Alt+→` /
  `Alt+←` (and a click on the title) switch Request and Response
  (`interaction.md` §3: the pair steps the tool's main sequence). Bytes
  come from the findings store (`blob`), not from history.
- **Evidence out** [UA2]: `Ctrl+R` / the Ritual key on an Evidence row,
  in the viewer, or on a list row (the finding's first exchange) open the
  pinned request, as pinned, in a new Recast / Ritual tab (never sent; the
  viewer's request selection becomes Ritual's position); its blob is read
  first when it is not at hand. The list, Evidence-row and viewer menus
  carry `Send to Recast`, `Send to Ritual`, `Send to Scry` and `Show in
  Traffic` (`findings.show_in_traffic`, no default key: the pinned history
  row selected in Traffic, the shown side's first highlight marked); each is
  disabled with its reason (`no request`, `no history row`, `loading…`).
  The Evidence-row and viewer footers show `^R recast`. A finding without
  an exchange toasts `No request in this finding`.
- **Attachment**: name, media type (sniffed), size and caption as text
  (rendering through R3 comes with Phase R). **Note**: its text, read-only.
- Empty: `Nothing open` / `Select text or evidence in Detail`.

## 7. Create finding from this (V3)

- **One action from anywhere:** `findings.create_from` (`Create finding
  from this`, category Message). Default chord **`Alt+F`** (global), and
  **only** `Alt+F`. `Ctrl+Shift+F` is **not** a default (§8, decision 1). Sources: Proxy HTTP
  history rows and their Request/Response panes, the Proxy › Intercept
  message (requests only), Recast (**a sent exchange**, see below),
  Ritual results, Oracle HTTP interactions, and
  Logger rows. Later: H1 issues, S-phase services and jobs.
- What it records: a **Draft** finding, severity Info, titled
  `<METHOD> <path>` (query and fragment dropped, cut to 120 characters,
  hidden characters shown as `·`), one asset (host, port, scheme, URL),
  the origin (`Proxy #12`, `Recast #3`, `Ritual #2 · 17`,
  `Oracle #5`, `Logger #40`) and one exchange as evidence. History rows
  are pinned by id (the engine copies the full bytes from the store);
  other sources hand over their bytes. **Oversized sources are never
  refused (QA-136):** a message over the 32 MiB blob cap is pinned as its
  first 32 MiB with its truncated flag set (the evidence row and the
  viewer title say `truncated`, highlights past the cut are dropped), and
  an asset URL over the 8 KiB line cap is cut with `…`.
- **[review §14] Recast evidence is an exchange that happened.**
  Evidence goes into reports, so its request must be the one that
  produced its response. As built (V3), Recast pins the request *as
  edited* with the last response. After an edit that pair never
  happened. Decision: pin the request as sent; do not drop the
  response.
  - The tab shows a history entry, or its draft is a fork of one (the
    response pane shows that entry's response): pin that entry's
    `HistoryItem.request` (the bytes actually sent), its `target` and
    its response. If redirects were followed, the response pane shows
    the final hop. Pin the final hop's request, target and response,
    so the pair matches what the user saw and the response highlight
    stays valid. With no edit this gives the same bytes as today.
  - Nothing was sent yet (a fresh draft, no response): pin the draft
    request alone. This is a request-only exchange, as from Proxy ›
    Intercept.
  - Dropping the response was rejected. The response is usually the
    proof (the reflected payload, the SQL error, the 200 on an admin
    URL), and an edited request without it proves nothing.
  - If the draft differs from the pinned request, the success toast
    says so: `Created F-12 · as sent, not as edited` (≤ 44 cells; it
    replaces `· Alt+Shift+F goes there` only in this case). `Add as
    evidence to…` does the same: `Added to F-7 · as sent, not as
    edited`. A selection in the edited request editor gives no
    highlight, because its bytes are not the evidence's bytes (the
    rule below).
- **A selection becomes the first highlight** when the focused pane is the
  source's request or response editor and its bytes are the evidence's
  bytes (equal, or a prefix of them for a cut view). A decoded or
  otherwise different view gives no highlight, never a wrong one.
- **Never switches tools** (Send-to rule): the toast says
  `Created F-12 · Alt+Shift+F goes there` (Success, ≤ 44 cells). In
  Findings itself the action is `New finding`.
- **Add as evidence to…** (`findings.add_evidence`, menu label `Add as
  evidence to…`, no default key): a picker (a centred menu) of the 12
  most recently updated findings, `F-7  High  Reflected XSS in /search`,
  recent first. Choosing one pins the same evidence and toasts
  `Added to F-7 · Alt+Shift+F goes there`. **[review]** With no findings
  the menu row is disabled with the reason `no findings yet` (menus say
  why, rather than toast after a click). Run from the palette, it still
  toasts `No findings yet · Alt+F creates one`. Keys in every toast and
  empty state come from the live keymap, never literals.
- **Context menus:** every message or row menu that offers Send to
  Recast gets both rows right after the send group (Send to Recast,
  Ritual, Transmuter, Scry, **Create finding from this**, **Add as
  evidence to…**). Disabled rows say why (`no request selected`,
  `loading`, `response only`, `not HTTP`). **[review, decision 3]** The
  two rows stay flat in every menu, with no submenu. Create finding is
  the action users will reach for most often from a message, and it
  belongs beside Send to Recast with its key visible, as in every other
  menu. Proxy › Intercept's editor menu is then 25 entries (27 rows) and
  is clamped to 24 at 80×24, hiding the last rows (Line wrap, Line
  numbers). That is accepted **only with the menu overflow cue** that
  was folded into J1 in the E3 review (`interaction.md` §9 #6) and is
  not built. A clamped menu list shows `▾ n more` in its bottom border,
  and `▴ n above` in its top border once scrolled. A click on a cue
  scrolls one page. This review promotes it to fix now. Without the cue, rows are hidden with no
  discoverable path (review checklist item 3). The hidden rows also
  have keys (`Alt+Z`, `Alt+L`) and palette entries.
- **Duplicate hint (V4-lite):** after a create, the engine is asked for
  possible duplicates (same host and CWE, or a similar title on a shared
  host). A hit adds the non-blocking `Possible duplicate of F-7 (…)` row to
  the new finding's detail. Nothing is merged without a click; Merge
  evidence and Dismiss came with V4 (§15).

## 8. Keys

| Action id | Title | Default | Context |
|---|---|---|---|
| `findings.create_from` | Create finding from this | `Alt+F` (only; **never** `Ctrl+Shift+F`, decision 1) | global |
| `findings.add_evidence` | Add as evidence to finding | (menu, palette) | global |
| `findings.show` | Go to Findings | `Alt+Shift+F` | global |
| `findings.new` | New finding | `n` (`[finding_list]`), `Ctrl+N` (`[findings]`) | |
| `findings.delete` | Delete finding… | `Del` (`[finding_list]`; asks, Cancel by default, `Del` again or `y` deletes) | |
| `findings.set_status` | Set finding status… | `s` (`[finding_list]`, `[finding_detail]`) | opens the status menu |
| `findings.status.<s>` / `findings.severity.<s>` | Set status: Draft … / Set severity: High … | (palette) | |
| `findings.filter.<s>` | Filter findings: High … / Draft … | (palette, chips) | |
| `findings.filter.clear` | Clear finding filters | `x` (`[finding_list]`) | |
| `findings.sort.<col>` / `findings.toggle_sort_dir` | Sort findings by … / Reverse finding sort order | (palette, headers) / `Shift+S` (`[finding_list]`) | |
| `findings.remove` | Remove selected item | `Del` (`[finding_detail]`) | |
| `findings.save` | Save finding text | `Ctrl+S` (`[findings]`) | |
| `findings.view_next` / `findings.view_prev` | Show evidence response / request | `Alt+→` / `Alt+←` (`[findings]`) | |
| `findings.dismiss_hint` | Dismiss notice or duplicate hint (§16 req. 5) | `Del` on the row, palette | on a possible-duplicate row: that pair, for good; on `+ n more`: all of them; elsewhere: the version notice only (V4, §16) |
| `findings.merge_duplicate` | Merge evidence into duplicate… | `m` (`[finding_detail]`) | V4, §15 |
| `findings.places` / `findings.list` | the left bar's places / the findings list | (button, palette) | 2026-12-22 |
| `findings.show_rejected` | List what is not real too | (button, menu, palette) | 2026-12-22 |
| `findings.note` / `findings.note_keep` / `findings.note_take` | Write the note / keep this text / take the other | (click, `Tab`, palette) | §6.1 |
| `findings.copy_markdown` | Copy as Markdown | (button, menus, palette) | §5 |
| `findings.details` / `findings.whole_message` | Details / the place's whole message, again: back | (buttons, menu, palette; `Enter` on a place) | §5 |
| `findings.show_on_map` | The place's host on the Map | (button, menus, palette) | §5.1 |
| `findings.set_severity` | Set finding severity… | (click, palette) | §5 |
| `findings.export` / `findings.import` | Export findings… / Import findings… | (palette, menus) | V5, §15 |
| `findings.step_next` / `findings.step_prev` | Next / Previous value of the detail row | `→` / `←` (`[finding_detail]`) | bound so the hints can name them (§9) |

**Chord decisions (UX review 2026-11-02; these replace the open notes).**

1. **Create finding is `Alt+F` only. `Ctrl+Shift+F` is never a default
   chord, in any context.** Without the kitty protocol (legacy terminals,
   tmux, screen, mosh, many SSH sessions, and the moment the flags are
   popped around `$EDITOR`), `Ctrl+Shift+F` arrives as the byte `0x06`,
   which is `Ctrl+F` (Forward). In Proxy › Intercept that would send a
   held request the user meant to file as a finding. That outcome
   cannot be undone, and hexe must never risk it. Listing `Alt+F`
   first in help and palette does not help: users learn the chord from
   docs, from habit ("Ctrl+Shift+…"), or from a colleague's kitty
   setup. `Ctrl+Shift+R` → `Ctrl+R` is kept because Send to Recast
   sends nothing and only opens a tab. Forward is in a different class.
   Required for implementation:
   - `keymap.default.toml` and the built-in defaults:
     `"findings.create_from" = "alt+f"`. Fix the comment above it too.
   - With kitty, `Ctrl+Shift+F` stays **unbound**: it does nothing and is
     not given to anything else. A user can bind it in their own keymap
     (decision 4 warns them).
   - **Guard test** in `keymap` (regression for this decision):
     collapse every default chord that needs kitty (`KeyChord::needs_kitty`)
     to what a legacy terminal delivers: `ctrl+shift+<letter>` →
     `ctrl+<letter>`, `ctrl+enter` → `enter`, `ctrl+i` → `tab`,
     `ctrl+shift+<punct>` → its legacy byte if any. In every chain of
     `KNOWN_CHAINS`, the collapsed chord must not resolve to a
     **consequential** action: `proxy.forward`, `proxy.drop`, Forward
     all, `recast.cast`, Ritual start attack, or any delete/clear
     that asks. Today's accepted collapses (`Ctrl+Shift+R`→Send to
     Recast, `Ctrl+Shift+P`→palette, `Ctrl+Shift+Z`→undo,
     `Ctrl+Enter`→newline in the template) all pass. `Ctrl+Shift+F` would
     fail.
   - Help, palette, KEYBINDINGS.md, the empty state and the toasts name
     `Alt+F` (the templates already read the live keymap).
   - `Alt+F` is eaten by a few terminals' menu mnemonics (Xfce Terminal
     with the menubar shown, GNOME Terminal with "Enable mnemonics" on)
     and needs "Option as Meta" on macOS. This is the same class as
     `Alt+E`/`Alt+H` in Transmuter and is accepted. The context menu and
     the palette are always there, and the empty state teaches the menu
     path (§10).
2. **Editor find moves to `Alt+/`**, with `F3` / `Shift+F3` for find next
   / previous (inside the find bar also `Enter` / `Shift+Enter`). `/` is
   already find in read-only panes, and `Alt+/` is the same key "while
   typing". It is legacy-safe (`ESC /` is not a CSI/SS3/OSC prefix),
   unbound today, and on layouts where `/` is shifted it still matches,
   because chords store the produced character. F3 is layout-independent
   and is the find-next key on Windows and in VS Code. Create finding
   keeps `Alt+F` in `[editor]` too. Shadowing it there would remove the
   action exactly where a selection makes it most useful. **When find is
   built** (fold into its item): `Ctrl+F` pressed in an editor outside
   Proxy › Intercept toasts `Ctrl+F forwards · find is Alt+/` (≤ 44),
   instead of the generic where-to-go toast, so the Ctrl+F habit is
   taught rather than punished. `interaction.md` §3, `editor.md` and
   `intercept.md` §7 are updated to say `Alt+/`.
3. `Alt+Shift+F` follows the `Alt+Shift+<letter>` "go to" family (R, I,
   H, C). It is not `ESC O`/`ESC [`/`ESC ]` and is legacy-safe. Kept.
4. **User keymaps (fold):** loading a user keymap that binds a
   kitty-only chord whose legacy collapse hits a consequential action
   (decision 1's list) adds a startup diagnostic. It uses the same
   channel as conflicts and shadows: `ctrl+shift+f arrives as ctrl+f
   (Forward) without the kitty protocol`. When kitty is not negotiated,
   help marks the binding `(kitty · arrives as Ctrl+F)`.

## 9. Hints (status bar)

| Tool › pane | Hints, highest priority first |
|---|---|
| Findings › Findings | `/ filter` · `n new` · `s status` |
| Findings › Finding (the page) | `Esc back` · `s status` · `^R recast` · `note` |
| Findings › Note | `Esc done` · `^E $EDITOR` |
| Findings › Findings, field open | `Enter apply` · `Esc cancel` |
| Findings › Detail | **[review] by the selected row** (rule 6: no hint for a key that does nothing there), always followed by `s status`: |
| … Title, Asset, Reference, Tags | `Enter edit` · `Del remove` (Asset, Reference, Tags with a value) |
| … + add asset / + add reference | `Enter add` |
| … Status, Severity (no vector) | `Enter menu` (Status) · `Right next` · `Left prev` |
| … Severity (follows CVSS) | (no row hint) |
| … CVSS 4.0 | `Enter metrics` (`Enter close` when open) · `Del clear` (with a vector) |
| … a metric | `Right next` · `Left prev` · `Del clear` |
| … Description, Risk, Remediation | `Enter write` (`Enter open` when not empty) |
| … Evidence | `Enter open` · `Del remove` |
| … Possible duplicate | `Enter open` · `Del dismiss` |
| … + n more possible duplicates | `Enter list` · `Del dismiss` |
| … Version notice | `Del dismiss` |
| Findings › Detail, field open | `Enter save` · `Esc cancel` |
| Findings › Description / Risk / Remediation | `^S save` · `^E $EDITOR` |
| Findings › Evidence | `M-Right response` · `M-Left request` |
| any message pane elsewhere | unchanged (Create finding is in the menu and the palette; it never pushes a send hint out) |

## 10. Empty states

| Pane | Headline | Teaching lines |
|---|---|---|
| Findings (the page beside an empty list, or the list without the bar) | No findings yet | Right-click a request › Create finding / or press {findings.new} for a blank one |
| Findings, all not real | Nothing open: every finding is not real | the line `2 not real  show` |
| Places, none | No request yet | right-click one › Add as evidence |
| Findings, no match | No matching findings | {findings.filter.clear} clears the filters |
| Detail | No finding selected | Select one in Findings |
| Viewer | Nothing open | Select text or evidence in Detail |

## 11. Concurrency

Every update carries the version it was based on. When the store answers
**Conflict** (someone else saved meanwhile: Coven later, a second view
now), nothing is overwritten: the finding is reloaded, the detail shows
the `warn` row `F-3 changed elsewhere · reloaded`, a Warn toast says
`F-3 changed elsewhere · edit again`, and unsaved Markdown text stays in
the viewer marked `•` so it can be saved on top deliberately.

## 12. Snapshots

`findings_page_{80x24,100x30,120x40,200x60}`, `findings_details_80x24`,
`findings_details_200x60`, `findings_list_60x16`, `findings_detail_60x16`,
`findings_empty_80x24`, `findings_cvss_80x24` (metric pickers open),
`findings_evidence_200x60` (an exchange with a highlight overlay), plus
the history row menu that gained rows. Tree: `tree__findings__page`.

## 13. UX review 2026-11-02 (V2 `3f13fac`, V3 `46f3419`)

Reviewed from the snapshots (list, empty and CVSS at 80×24; list and
evidence at 200×60; the E3 menu snapshots that gained rows), the tests
and the code paths for hints, clicks and menu placement. No 60×16
snapshot exists.

**What works.** One focused pane, always obvious (thick border plus
`▸` in the title); the status bar names `Findings › Detail` and gives
way by the shell order. Severity words are always written, so colour
is never the only signal. `follows CVSS (Critical)` explains why the
severity chips are gone. Disabled menu rows say why. The empty states
name the next step, and their keys come from the live keymap. The
toasts `Created F-n · Alt+Shift+F goes there` respect the never-switch
rule and the 44-cell limit. Exchange evidence reuses the C3 viewer and
its bottom-border status; `truncated` is spelled out on the evidence
row.

**Checklist.** (1) What to do next: yes in List and Viewer; not on
metric rows (requests 3, 4). (2) Mouse parity: chips, headers and
values are clickable; gaps are the cut chip runs (10) and the
duplicate link style (7). (3) Hidden paths: overflowing menus and
Detail rows have no cue (3, 6). (4) Consistency: hints break shell
rule 6 (2); the filter bar gives one group's chip to the other (4).
(5) Sizes: 200×60 fine; 80×24 fine apart from the CVSS block; 60×16
breaks the shell's 5-row rule (5).

**Decisions on the open questions.** 1: §8 decision 1. 2: §8
decision 2. 3: §7, flat rows plus the menu overflow cue. 4: a single
click on the `F-n` link opens it (the Button hit is pushed after the
row hit, so the last-pushed lookup already finds it; style and test
it). A single click elsewhere on the row only selects, because opening
leaves the finding being worked on. A double click or Enter anywhere
on the row opens. 5: below.

### Requests

1. **fix now: drop `Ctrl+Shift+F`.** `findings.create_from = "alt+f"` in
   `keymap.default.toml` and the built-in defaults, plus the guard test
   from §8 decision 1. Update KEYBINDINGS.md (done in this review) and
   the keymap comment.
2. **fix now: Detail hints follow the row** (§9 table). As built,
   `Enter edit` shows on metric rows, where Enter does nothing, and on
   the duplicate row, where it opens another finding. `←/→` is never
   taught, and it is the only keyboard path through the CVSS pickers.
3. **fix now: CVSS metric rows** as in §5. Value chips go at a fixed
   column, the long name after them in `text_muted`, and the selected
   metric's full name and value in Detail's bottom border. Detail also
   gets the `↑ n above · ↓ n more` scroll cue. Re-record
   `findings_cvss_80x24`.
4. **fix now: filter bar groups** as in §4. A group never breaks across
   rows; on one row the groups are separated by `│`; there is no blank
   second row at 200×60. Re-record the list snapshots.
5. **fix now: 60×16.** Below 80 columns the list is on top and Detail
   and Viewer share a deck slot (§3). Below 24 rows the chip rows are
   hidden (§4). Add `findings_list_60x16` and
   `findings_detail_60x16` snapshots.
6. **fix now: menu overflow cue** (§7; promoted from the J1 fold in
   `interaction.md` §9 #6). A clamped menu list shows `▾ n more` /
   `▴ n above` in its border, and a click there scrolls a page. Add a snapshot of Proxy › Intercept's editor menu at 80×24.
   This is a shell-level change, made now because V3 creates the first
   menu that overflows at the 80×24 design target.
7. **fix now: duplicate link.** `F-n` is drawn in `accent` and
   underlined. Add a test that a single click on it runs Open, a single
   click elsewhere on the row only selects, and a double click opens.
8. **fold (editor-find item): editor find on `Alt+/`, `F3` /
   `Shift+F3`,** with the `Ctrl+F forwards · find is Alt+/` toast in
   editors (§8 decision 2).
9. **fold: empty-state copy** (§10) teaches the right-click path, and
   the chip rows are hidden with no findings at all.
10. **fold: cut chip runs** end in a clickable `…` that opens the
    status menu or the severity submenu (§5).
11. **fold: CVSS row** cuts with `…` and drops the `CVSS:4.0/` prefix
    first (§5). **Tags** with none reads `none · Enter adds`.
12. **fold: Add as evidence to…** is a disabled menu row with the
    reason `no findings yet` when there are no findings; the palette
    keeps the toast (§7).
13. **fold: user-keymap lint** for kitty-only chords whose legacy
    collapse is consequential (§8 decision 4).

**UX CHANGES REQUESTED [V2][V3]**: requests 1–7 must be fixed before
the box is ticked; 8–13 are folded into the named items or the next
polish round.

## 14. Fix-round re-check (at `9d19bc5`)

Commit `958ffcf` (QA review + requests 1–7, fold 9). Checked: the diff,
`findings_cvss_80x24`, `findings_list_80x24`, `findings_list_200x60`,
`findings_evidence_200x60`, `findings_empty_80x24`, the new
`findings_list_60x16` and `findings_detail_60x16`, the menu snapshots
(`menu_intercept_editor_80x24`, `menu_editor_80x24`,
`menu_convert_submenu_80x24` and its c16 / no-colour twins),
`findings/tests.rs`, the keymap guard tests in `keymap/mod.rs`,
`ui/menu.rs` / `menu.rs`, `keymap.default.toml`, KEYBINDINGS.md. No
build (review constraint).

| # | Request | Result |
|---|---|---|
| 1 | `Alt+F` only + guard | done. `findings.create_from = "alt+f"`, with the comment explaining why. `no_default_chord_collapses_into_a_consequential_action` collapses every kitty-only default (letters → `ctrl+<l>`, `i`/`m` → Tab/Enter, `\ ] ^ /` → `ctrl+4..7`, other punctuation → the bare char, super/Menu → nothing) and looks it up in every `KNOWN_CHAINS` chain against Forward/Drop/Forward all/restart, `recast.cast`, `ritual.start` and every delete/remove/clear except filter clears. `the_guard_catches_ctrl_shift_f` proves the guard would have failed on the old binding |
| 2 | Hints follow the row | done, exactly the §9 table: Title `edit`, Status `menu next prev`, Severity following CVSS shows only `status`, CVSS `metrics`/`close` + `clear`, metric `next prev clear`, Tags with none has no `remove`, text `open`/`write`, Evidence `open remove`. `step_next/prev` on `right/left` in `[finding_detail]`; a test presses `right` and reads `AV Attack Vector: Adjacent` |
| 3 | CVSS rows | done: `[N] A  L  P` start at the content column in every metric row, the muted name follows and is cut with `…`, and the bottom border reads `AV Attack Vector: Network ━━ ↓16` (tight form). Unpinned Detail shows `↓ 3 more` |
| 4 | Chip groups | done: 200×60 is one row with `│` and no blank row; 80×24 is filter / severity / status, so `none` no longer sits next to `draft`. Hidden at 60×16 (title `· filtered` when a chip is on, tested) and in the empty state |
| 5 | 60×16 | done: list on top, Detail and Viewer share a deck slot titled `Detail · F-3 · v1 │ Description`, with the other card a button. Enter on a text row flips to `│ ▸ Description`; Esc flips back (tested) |
| 6 | Menu overflow cue | done in the shared renderer (`ui/menu.rs`), so every clamped menu gets it: Intercept editor `▾ 2 more`, Recast editor `▾ 1 more`, the convert submenu at 80×24 in truecolor, c16 and no-colour. `text_muted` on `surface`; a click on the cue runs `MenuPage` (a page, nearest enabled row); the test clicks it and sees `▴ n above`. Menus that fit draw no cue |
| 7 | Duplicate link | done: `F-n` is `accent` + `UNDERLINED` over the `warn` row, with a Button hit only when the link is fully visible. Tests: a click on the row selects (F-3 stays), a click on the link opens F-2, a double click on the row opens |
| 9 | Empty state | done: `Right-click a request in any tool` / `› Create finding from this (Alt+F)` / `n starts a blank one`, 34 of 36 cells, no chip rows |

Checklist: (1) every Detail row now teaches its own keys, and
`←/→` is discoverable; (2) mouse parity holds for chips, metric
values, the deck title, the link and the menu cue; (3) clamped menus
and scrolled Detail now say what is hidden; (4) the hints use the
shell spelling (`Right next`), and the scroll cue uses the help
overlay's wording; (5) 200×60, 80×24 and 60×16 all hold.

**Open QA note: Recast evidence, decided in §7.** Pin the request
as sent, with its response and target (the final hop when redirects
were followed). Never pair the edited draft with a response it did
not produce, and keep the response. A request-only exchange is used
only when nothing was sent.

### Requests

1. **fix before the box is ticked: Recast evidence as sent** (§7).
   `Recast::finding_source` takes the request, target and response
   from the shown or forked-from `HistoryItem` (the final hop with
   redirects), and the draft alone when nothing was sent. When the draft
   differs from the pinned request, the toast is `Created F-n · as sent,
   not as edited` (and `Added to F-n · …`). Regression tests: (a) send,
   edit, create → the evidence request equals `HistoryItem.request`
   with that response; (b) a redirect-following send → the final hop's
   pair; (c) a never-sent draft → request only; (d) a selection in an
   edited request editor → no highlight; (e) no edit → no `as sent`
   toast.

Fold (polish round or the named item):

8, 10–13: unchanged from §13 (not built).

14. **Menu cue: trailing disabled rows.** The menu's scroll offset is
    derived from the selection (`scroll_offset`), and selection skips
    disabled rows. Disabled rows after the last enabled row can
    therefore never be scrolled into view, and a `▾ n more` cue over
    them does nothing when clicked. Keep the offset as menu state so
    that the cue (and wheel / `PgDn`) can reveal them. Also, a clamped
    list should not end on a separator right above the cue (Intercept
    editor at 80×24): show one row less, or the next row instead.
15. **Duplicate-link test:** check the style of the `F-n` cells
    (`accent` + underline) rather than `styled.contains("accent")`,
    which other cells also satisfy.

**UX CHANGES REQUESTED [V2][V3]**: request 1 only. Requests 1–7 of
§13 are signed off as built. Re-check request 1 from its test diff; no
new snapshots are needed.

## 15. V4 duplicate hints and V5 export / import (as built at `f9de3a8`; reviewed in §16)

Implementer's description of the built surfaces, for the UX review; the
file format and the escaping rules are in `docs/FINDINGS.md`.

**Duplicate hints (V4).** Asked for on open, on create and after edits:
400 ms after a finding is opened in Detail (so arrowing through the list
does not probe every row; a hint cached this session shows meanwhile)
and after the last title, asset or reference edit (debounced; removing
an asset or a reference counts). An import drops every cached hint (the
open finding asks again), a delete drops the deleted id's. Probes use
`[findings] duplicate_title_similarity` (default 0.75) as the title
threshold. The `Possible duplicate of F-7 (…)` row
keeps its `F-7` link and, when the row has room after its text, two more
links at its right edge: `merge` and `dismiss` (accent, underlined). Row
hints: `Enter open` · `m merge` · `Del dismiss` · `s status`. The Detail
menu has `Merge evidence into F-7…` (off a duplicate row `Merge
evidence…`, disabled: `select a possible duplicate`) and a dismiss row named for what it does
there: `Don't suggest F-7 again`, `Don't suggest these 4 again` or
`Dismiss notice` (§16 request 5).

- **Merge evidence into F-7** copies this finding's evidence (new
  evidence ids, the same pinned bytes, highlights and captions) to the end
  of F-7's list; items F-7 already holds are skipped. Toast `Copied 2
  evidence items to F-7` (or `F-7 already has this evidence`), then the
  destructive dialog `Delete F-12 now?` / `Its evidence is in F-7 now ·
  F-7 stays as it is`, Cancel by default (`Del or Y deletes · Esc keeps
  it`). Nothing is merged or deleted without that click.
- **Dismiss** on a duplicate row forgets that pair for good (stored in
  the project; neither finding suggests the other again until one is
  deleted). On `+ n more` it dismisses every hint; on the version notice
  it dismisses the notice. Toast `F-7 is no longer suggested here`.

**Export findings… (V5).** Palette, list menu and Detail menu. A modal
drawn by Findings (as Run a tool), title `Export findings`:

```
Format     [Markdown]  Markdown folder   JSON
Findings   [All 5]  Filtered   Selected F-3
Status     [draft] [conf]  fp  [fixed] [retest]
Evidence  [x] include exchanges and attachments
Redact    [x] mask credential headers
Path       ~/hexe-findings.md
<help for the focused row, or the error in danger (wraps over the key line)>
Enter exports · Space toggles · ←→ change · Esc cancels
            [ Export ]   [ Cancel ]
```

- Defaults: Markdown; Filtered while a filter is set, else All; every
  status but False positive; bytes included; **redaction on for Markdown
  and Markdown folder, off for JSON** (following the format until
  toggled, §16 request 3); the path
  prefilled and selected (typing replaces it, Enter keeps it) and
  following the format (`.md`, folder, `.json`) until typed.
- Keys: `↑`/`↓`/`Tab` rows, `←`/`→` change a choice (Status: move the
  underlined chip cursor), `Space` toggles, `Enter` exports, `Esc`
  cancels. Mouse: every chip, box, the path and both buttons. An
  unavailable scope says why (`No filter is set`, `No finding is
  selected`).
- While the engine works the help line reads `Exporting…` and further
  Enters do nothing. Success closes the dialog with `Exported 3 findings ·
  ~/hexe-findings.md` (the path cut from the left to the toast budget).
  An existing file asks `Replace hexe-findings.md?` (destructive, Cancel
  default, `Y replaces it · Esc keeps it`); the dialog stays open behind
  it. Errors stay in the dialog: `Not exported · … is a symbolic link ·
  not written`.
- At 60×16 the blank rows are kept (13 rows) and the key line drops to
  `Enter exports · Esc cancels`. Snapshots `findings_export_80x24`,
  `findings_export_60x16`.

**Import findings… (V5).** Palette and list menu; the same modal with the
Path row only (`~/hexe-findings.json` prefilled and selected, §16
request 8; `A hexe.findings/v1 JSON export · ~ is your home`). Success:
`Imported 3 findings · 1 renumbered`; refusals stay in the dialog (`Not
imported · F-1 is already in this project · nothing changed`, §16
request 1).

**Open for the review.** (1) The merge/dismiss links only fit when Detail is
about 64 cells wide (not at 80×24); below that the row relies on `m`, Del
and the menu.
(2) Whether `Dismiss finding notice` should be retitled now that it also
dismisses a pair for good. (3) The scope chips show no count for
Filtered while no filter is set.

## 16. UX review 2026-11-04 (V4 + V5 at `f9de3a8`)

Reviewed from the code (`tools/findings/transfer.rs`, `mod.rs`,
`render.rs`), `docs/FINDINGS.md`, core `findings::export` / `store`, and
the snapshots `findings_export_80x24` and `findings_export_60x16`. I did
not build or run the app (the machine is memory-bound). Every request
below can be checked from snapshots and tests.

**What holds.** The dialog has a clear hierarchy: one thick `border_focus`
frame over a dimmed tool, a label column at 11 cells, chip brackets
aligned with the `[x]` boxes, then a blank row, help, keys and buttons.
`[on]` means included everywhere, and the chip names match the list's
status chips. "Findings" is the right label for the row (not "Scope",
which already means target scope in hexe). At 60×16, which is the global
minimum, the dialog keeps its rhythm and only the key line shortens.
Every control is a hit target, and keys and mouse reach the same result.
The confirm for an existing file stacks over the dialog, and Cancel goes
back to it. An Esc while the export runs still delivers the result as a
toast. Merge never deletes without a second, Cancel-default click.

### Decisions

- **Open question 1: links below ~64 cells.** Accepted as built for now.
  At 80×24 the selected row's status hints (`Enter open · m merge ·
  Del dismiss`), the explicitly labelled menu row (`Merge evidence into
  F-7…`) and the `F-7` link together leave no action hidden. A compact
  row that fits the links at 80×24 is folded (request 11).
- **Open question 2: retitle.** Yes. The palette title becomes
  `Dismiss notice or duplicate hint`. The Detail menu labels the row by
  what it will do: `Don't suggest F-7 again` (duplicate row), `Don't
  suggest these 4 again` (`+ n more`), `Dismiss notice` (version notice).
  See request 5.
- **Open question 3: no count on Filtered.** It is right to show no
  count. Without one, though, an unavailable chip looks the same as an
  available one that is just off. Request 4 fixes this.
- **Redact default.** Redact is **on for Markdown and Markdown folder, off
  for JSON**. It follows the format until the user toggles it, the same
  rule the path already uses. Markdown is the report that leaves the
  machine, and a live session cookie in a client PDF is a real leak.
  JSON is the backup and hand-over format that Import reads back, so
  redacting it by default would quietly put masked evidence into the
  receiving project. Request 3.
- **Filtered as the default while a filter is set.** Kept. The chips show
  both counts (`All 5  [Filtered 3]`), so the choice is visible before
  Enter. What is missing is confirmation afterwards (request 13, fold).
- **Palette dismiss away from a hint row.** This is too broad. Pairs
  dismissed there are remembered permanently and nothing can bring them
  back. A palette command run on whatever row happens to be selected
  must not do that in bulk. Request 5.
- **Import collision: "import as new copies".** Do not offer it. Copies
  break the rule that an id names one finding, which Coven sync relies
  on. A second import would also double every finding, and the V4 hints
  would then flag every one of them. If a softer path is needed later,
  it should be **"Skip findings already here"**: import only the new ids
  and report the rest (request 15, fold).

### Requests

**Fix now**

1. **Errors must be readable in full.** The help line is cut to one line
   (66 cells at 80×24, 41 at 60×16). Today
   `Not imported · F-1 in the file is already in this project (same
   finding id) · nothing imported` (93 cells) loses its reason. A long
   path in `… is a symbolic link · not written` loses its reason too.
   While an error is shown:
   - it wraps over the help and key lines (2 rows; the key line returns
     once the error clears);
   - paths in it are cut **from the left**, the same way the success
     toast does it, so the reason stays.

   Shorter core copy:
   - `Not imported · F-1 is already in this project · nothing changed`
     (collision; `(same evidence id)` only when it is evidence);
   - `Not imported · F-1 has no evidence bytes · re-export with Evidence on`.

   Test: an import-collision render at 80×24 that shows the whole
   reason.
2. **JSON without evidence bytes is a trap.** It writes successfully, but
   Import refuses it later. With Format = JSON and Evidence off, show
   `Without bytes this JSON cannot be imported back` in `warn` in place
   of the help line, whichever row has focus. Then the user sees it
   before Enter, not weeks later. With JSON and Redact on, the Redact
   help reads `Masked values stay masked if imported`.
3. **Redact follows the format** (see Decisions): on for both Markdown
   formats and off for JSON, until the user toggles it. Update the
   dialog test, the `docs/FINDINGS.md` table (`Default` column) and the
   §15 sketch.
4. **Unavailable scope chips look unavailable.** Draw `Filtered` with no
   filter set, and `Selected` with no finding open, in `text_disabled`,
   not `text_muted` (which means "off"). With focus on the row, the help
   line says why (`No filter is set · All exports every finding`, or
   `No finding is open`) instead of the generic `Filtered: what the list
   shows now`. Keyboard skipping and the click explanation stay as built.
5. **Dismiss scope.**
   - Palette and menu away from a duplicate row dismiss **only the
     version notice**. That notice is session state and costs nothing to
     lose. If there is no notice, the item is disabled (`select a
     possible duplicate`).
   - Persisted pair dismissals happen only from a duplicate row (that
     pair) or from `+ n more` (all of them; the toast names the count, as
     built).
   - Use the contextual menu labels and the palette title from the
     Decisions.
   - Update the §8 row (done in this commit) and the `dismiss()` doc
     comment.
6. **The delete-after-merge confirm must say what is lost.** Merge copies
   only evidence. Body line 2, `Its evidence is in F-7 now · F-7 stays as
   it is`, makes deleting sound free. When F-12 has any description,
   risk, remediation, assets, references, tags or CVSS vector, line 2
   reads `Only evidence was copied · its text, 2 assets and CVSS go with
   it`. List the non-empty parts and cap the line at 60 cells; `its
   details` is the fallback. When nothing else is set, keep today's
   line. Test both cases.
7. **Replace confirm for a folder export.** Today the dialog is titled
   with the first taken file (`Replace index.md?`), but the user chose a
   folder and several files may be replaced. For Markdown folder, use
   the title `Replace files in hexe-findings/?` and the body `index.md
   and other files exist · other files in the folder stay`. Stale
   `F-n-*.md` files from earlier exports are left in place, and the body
   should not imply otherwise.
8. **Make Import consistent with Export.**
   - Prefill `~/hexe-findings.json` as **selected** text, the same way
     Export does, instead of a placeholder that looks like a value and
     then answers Enter with `Type a path`.
   - Drop `Tab next` from Import's key line: with one row it does nothing
     (rule 6). The line becomes `Enter imports · Esc cancels`.
9. **Status chips name themselves.** `conf` and `fp` are cryptic in a
   dialog people open rarely. With the Status row focused, the help line
   names the chip under the cursor and its state: `False positive · not
   exported · Space includes it`. Full labels are request 17 (fold).
10. **Snapshots** for the new surfaces:
    - `findings_duplicate_80x24` (row selected, no links, status hints
      visible);
    - `findings_duplicate_200x60` (the `merge` / `dismiss` links), with
      the link cells' style asserted as in §14 request 15;
    - `findings_import_error_80x24` (request 1).

**Fold** (polish round, or the named item)

11. **Compact duplicate row** for narrow Detail panes, so the links fit
    at 80×24. Drop the `(reason)` first, then shorten the lead to
    `Duplicate?`: `Duplicate? F-7  merge  dismiss` is 30 cells. The
    reason moves to the row's help/hint line when selected.
12. **A way back from dismissals.** Add Detail menu `Suggest dismissed
    duplicates again` (core: clear this finding's rows in
    `duplicate_dismissals`), enabled when the finding has any. Today a
    misclick on `dismiss`, which sits 2 cells from `merge`, is
    permanent.
13. **Toast states the subset.** Use `Exported 3 of 5 findings · …` when
    the scope or status filter left findings out, and append ` · redacted`
    when Redact was on (`ExportWritten.redacted` > 0).
14. **Explain empty results, and disable Export when there is nothing to
    export.** For example, `Selected F-3` with F-3 marked False positive
    currently reports `no findings to export`. It should say `F-3 is
    False positive · turn fp on`. With an empty project, `Export
    findings…` in menus and the palette is disabled (`no findings yet`).
15. **Import collisions:** count them in the copy (`3 of 5 findings are
    already here (F-1, F-2, …)`). A later item may add `Skip findings
    already here`, never "import as new copies".
16. **Dialog polish.**
    - A click on a checkbox label (`Evidence`, `Redact`) toggles it.
    - The key line names `←→ change` before `Tab next`.
    - Use `Tab next field` to match Run a tool.
    - Use one term for attachments (the row says `files`, the help says
      `attachments`); follow the Detail's evidence term.
17. **Full status labels** (`[Draft] [Confirmed] False positive …`, 53
    cells) when they fit (they do at 80 wide), and the short chips
    otherwise.

**UX CHANGES REQUESTED [V5][V4]**: requests 1–10 are fix now, and
11–17 fold. Re-check 1–10 from the test diff and the three new
snapshots. Nothing else needs a re-review.

## 17. Re-check (fixes `0f03791`, merged `71a532d`)

Checked from the diff, the tests and the snapshots
`findings_duplicate_80x24`, `findings_duplicate_200x60`,
`findings_import_error_80x24`, `findings_export_80x24` and
`findings_export_60x16`. I did not build or run the app.

**Requests 1–10: all met.**

1. The collision and no-bytes copy is shorter in core (tests pin the
   exact strings). Errors wrap over the help and key lines.
   `error_lines` cuts the path from the left (bisection, never a third
   line). The sent path reads `~`. At 80×24 the collision error reads in
   full on one line (snapshot). At 60×16 a long symbolic-link path keeps
   `is a symbolic link · not written` (test).
2. The `warn` line `Without bytes this JSON cannot be imported back`
   shows on every row (asserted per field and by colour). With Redact on,
   the Redact help reads `Masked values stay masked if imported`.
3. Redact follows the format until it is toggled (test). The
   `docs/FINDINGS.md` table and the §15 sketch are updated, and the
   snapshots show `[x] mask credential headers`.
4. `Filtered` and `Selected` draw `text_disabled` and `fp` stays
   `text_muted` (cells asserted). The help gives all four reasons.
5. Dismiss is scoped by the row: the notice, `Don't suggest F-2 again`,
   or `Don't suggest these 4 again`. A Title row with no notice gives a
   disabled item and a toast, and no pair is touched. The palette title
   is updated.
6. `lost_on_delete` works and both cases are tested. Grammar: see
   request 21.
7. The folder Replace title and body are as specified, with Cancel as
   the default.
8. Import prefills the path selected, Enter keeps it, and the key line
   is `Enter imports · Esc cancels`.
9. The Status help names the chip under the cursor in full.
10. The three snapshots exist. At 200×60 the `merge` and `dismiss`
    cells are asserted as `accent` and underlined, and the gap is not
    part of the link.

Folds 13 and 16 are also done. The export key line now has three
widths, and at 80×24 it keeps `←→ change`.

**The implementer's choices.**

- **(a) A one-line error leaves the key line visible below it:
  confirmed.** The key line tells the user how to retry or leave. A
  two-line error takes that row, and the buttons still show both
  choices.
- **(b) In the delete-after-merge confirm, the 60-cell cap applies only
  to the list, and the line wraps: confirmed.** In a destructive
  confirm, the specific loss (`its text, 1 asset, 1 reference and CVSS`)
  is worth a second row. `its details` remains the fallback for long
  lists.

**Fold 11 (still open, re-specified).** A shorter lead does not make
room at 80×24. The Detail value column there is 25 cells, and
`Duplicate? F-2  merge  dismiss` needs 30. A reason cut to
`(same ho…` also tells the user nothing. Revised plan: use the label
column, as every other Detail row does. The label becomes `Duplicate?`
(10 cells, which fits the 11-cell column) in place of `Notice`. The
value becomes `F-2 · same host, CWE-79` with `merge  dismiss` at the
right edge. When the row is narrow, the reason goes first:
`F-2  merge  dismiss` is 19 cells, so it fits at 80×24. Never show a
cut reason. While the row is selected, the full reason goes into its
status hint (`F-2: same host, CWE-79 · m merge · Del dismiss`). Use the
same form at every width. This stays a fold, because the keys, the
status hints and the menu already reach every action.

**QA-163 to QA-169.**

| Issue | Class | Note |
|---|---|---|
| QA-163 blob error cut | **fix now**, request 18 | Request 1 asked for readable errors, and this one is not readable |
| QA-164 serde position, no field | fold, request 23 | |
| QA-165 `~user`, relative paths | **fix now**, request 19 | A report with evidence can land in an unknown directory |
| QA-166 Replace path cut from the right | **fix now**, request 20 | Breaks the documented left-cut rule in a destructive confirm |
| QA-167 raw OS error text | fold, request 24 | |
| QA-168 plurals, cut menu label | **fix now**, request 21 | The test currently pins `1 tag go with it` |
| QA-169 no hints after import or restart | **fix now** (open), request 22; fold (import summary), request 25 | See below |

**QA-169: is it acceptable? No.** Today hints exist only in the
session's memory and only after a create or an edit. After a restart,
every project shows no hints at all, so V4 works only within one
session. It also misses the case where duplicates most often arise: a
hand-over file imported from a colleague. Hints must be asked for when a
finding is opened. A bulk pass at import time is not needed for this.

### Requests

**Fix now**

18. **Blob errors name the blob briefly and keep the reason.** Write the
    hash as 12 hex digits plus `…` (`blob 937395ef0c1a…`). Where the
    evidence is known, name it (`F-3 evidence 2`). Put the reason first
    after the lead: `Not imported · blob 937395ef0c1a… does not match
    its hash`, `… is not used by any evidence`, `… is over 32 MiB`. Add
    the 32 MiB per-blob cap to `docs/FINDINGS.md`. Test: each of the
    three reasons is fully readable at 60×16.
19. **Show where the file actually went, and refuse `~name`.**
    - Before sending, resolve the typed path to an absolute path
      (`std::path::absolute`, which does no file-system I/O). Relative
      paths still start in the launch directory, as they do in every
      other hexe path field.
    - The success toast, the errors and the Replace confirm show the
      resolved path (`~/…` under home, otherwise absolute).
    - Refuse a leading `~name/` in the dialog, before anything is sent:
      `~name/ is not supported · use ~/ or a full path`. A literal `~root`
      directory is never what the user meant.
    - The Path help names the launch directory when the typed path is
      relative: `Relative to ~/src/app · ~ is your home`.
    - Test: exporting to `rel.md` gives a toast with the absolute path,
      and `~root/x.md` is refused.
20. **The Replace confirm cuts its path from the left.** Use the same
    `~` display and the same left cut as the errors and the toast, so the
    file or folder name stays visible (both the file case and the folder
    case). Test: a home path over 60 cells keeps `hexe-findings.md`.
21. **Wording (QA-168).**
    - Write `goes` when the list is a single singular item (`its text`,
      `1 tag`, `CVSS`), and `go` otherwise. Fix the test that pins
      `1 tag go with it`.
    - Write `+ 1 more possible duplicate` in the singular.
    - Off a duplicate row, label the menu item `Merge evidence…`
      (disabled, `select a possible duplicate`) so that the label and
      the reason both fit in full.
22. **Ask for hints when a finding is opened** in Detail, not only on
    create and edit.
    - Send the same `DuplicateProbe` the edit path sends, with the same
      400 ms debounce, so arrowing through the list does not probe every
      row.
    - Drop a reply for a finding that is no longer open, or keep it in
      the session cache.
    - Clear the cache for the affected ids on import and on delete.
    - Stored dismissals still apply.
    - Update §15 to `Asked for on open, on create and after edits`.
    - Test: a fresh `Findings` loaded over a store with a near-duplicate
      pair shows the duplicate row when the finding is opened, with no
      edit.

**Fold**

23. **Import data errors** name the field and value when serde can
    (`finding 0: severity "ultra" is not one of critical, high, …`).
    Skip a leading UTF-8 BOM.
24. **Plain OS error text** from one shared helper used by every file
    dialog (Findings, Scope, Project): `no such file`, `permission
    denied`, `name too long`. Never `entity not found` or `(os error
    13)`.
25. **Import reports duplicates:** `Imported 3 findings · 2 look like
    duplicates`, from a probe over the imported ids after the
    transaction. Selecting each finding then shows its hints
    (request 22).

Folds 11 (as re-specified above), 12, 14, 15 and 17 remain from §16.

**UX CHANGES REQUESTED [V5][V4]**: requests 1–10 are signed off.
Requests 18–22 are fix now. Re-check them from the tests and from one
new snapshot, `findings_import_error_blob_60x16` (request 18). Requests
23–25 and the §16 folds go to the polish round.

## 18. Re-check 18–22 (fixes `5d92e82`)

I checked the diff, its tests and the new snapshot
`findings_import_error_blob_60x16`. I did not build or run the app.

**Requests 18–22: all met.**

18. Core pins `blob <12 hex>… <reason>` for the hash, unused-blob and
    SHA-256-key cases. The 32 MiB string is tied to `MAX_BLOB_BYTES` by an
    assertion. The TUI test checks that all three reasons read in full at
    60×16. In the snapshot the error wraps to two lines with nothing cut
    (`…does not match its` / `hash`). The buttons stay, and the key line
    gives way to the error, as agreed in §17 (a). `docs/FINDINGS.md`
    documents the 32 MiB cap and the error form.
19. The typed path goes through `std::path::absolute` before it is sent,
    and the toast, the errors and the confirm show that resolved path.
    `~root/x.md` is refused before anything is sent, with the specified
    text. A relative path gets the help `Relative to ~/src/app · ~ is your
    home`, and a `~/` path keeps the plain help. Tested.
20. The Replace confirm (file and folder) shows `~` and is cut from the
    left to 60 cells. The test checks that a 70-plus cell home path ends
    in `/final/hexe-findings.md`.
21. `goes` is used for one singular item and `go` for plurals and lists.
    `2 tags`, `CVSS` and `its text` are pinned, and `10 …` correctly gets
    `go`. `+ 1 more possible duplicate` is checked on screen at 200×60.
    The menu item off a duplicate row is `Merge evidence…` (disabled,
    with the full reason).
22. Opening a finding probes after 400 ms, and only the finding where
    arrowing stops is probed (tested with a fresh tool and no edit).
    Delete drops the deleted id's own hints and removes it from the
    other lists. §15 is updated.

**The implementer's choices.**

- **(a) Import clears the whole hint cache: confirmed. It is more correct
  than the request.** An imported finding can be a duplicate of any
  existing finding, so "the affected ids" means every cached list. The
  only cost is one debounced probe the next time each finding is opened.
- **(b) The blob error does not name the evidence (`F-3 evidence 2`):
  accepted, and moved to a fold.** Blobs are checked before any evidence
  maps to them, and an unused blob has no evidence by definition. Import
  is all-or-nothing, and the fix is the same either way (export the file
  again). The short key plus the reason already tells tampering from an
  oversized blob, which was the point of QA-163.

**New folds (polish round)**

26. Name the evidence in a blob error where it is known (`F-3 evidence
    2 · blob 937395ef0c1a… is over 32 MiB`), from a reverse index built
    after the findings are validated.
27. After an import, keep the open finding's hint rows on screen until
    its new probe replies, so Detail rows do not disappear for 400 ms
    and then come back (a cursor on a duplicate row would move).

Folds 11 (as re-specified in §17), 12, 14, 15, 17 and 23–25 remain.

**UX SIGN-OFF [V5][V4]**

## 19. As built: third playtest (2026-11-21, QA-2404)

- **Create finding from this always answers.** It already toasted
  `✓ Created F-3 · {findings.show} goes there` (or `Nothing to record · …`
  when the focused pane has nothing to record), but during the tutorial its
  own status line covered every toast, so the playtest's third "finding"
  looked created and was not. A live toast now takes the tutorial line's
  label place (`Tutorial │ ✓ Created F-3 · …`) until it expires.
- The Map endpoint's Findings badge follows within its 500 ms debounce.
  Traffic rows have no finding marker yet (left, QA-2404: it needs a
  findings→history-row index pushed to the list).

## 20. Tutorial checklist: a scan-issue finding reaches its request (UA1, FINDINGS-01, 2026-11-26)

- Behaviour: the pivot menu (`.`) of a finding made from a scan issue now lists `→ the request behind this finding` (and the Graph its `finding of` edge): the graph falls back to the first pinned exchange's source row when the origin (the scan's `origin_ref`) names none.
- Main tutorial:  none. First visit: none. Live tip: none. Practice: none.
- Last card/help: none.
- Data and test:  none needed; regression `graph::tests::a_scan_issue_finding_reaches_its_request_through_its_evidence`.

## 21. Tree schema [ST5, built]

Findings' semantic tree (`docs/arch/semantic-tree.md`, D13, WP-T5; builder
`crates/hexe-tui/src/tools/findings/tree.rs`, pinned by the
`tree__findings__<scenario>` snapshots in `tools/findings/snapshots/` and
the captures `docs/design/captures/tree__findings__<state>.txt`). Ported as
the lens is (user, 2026-12-17: ST5 ports lenses as they are). Keys after
`#`, actions in `{}` (keymap ids; `agent=read` marks the only agent-exposed
ones), `«…»` is text a finding holds (`Origin::Target`: a finding may come
from a scan, an import or a target's bytes). Size-independent: the columns
a narrow list drops, the deck below 80 columns and the chip rows a short
pane hides are layout, never nodes taken away.

```text
Window "HEXE"                                                       #root
└─ Lens(findings) "Findings" ctx=findings {findings.new, findings.export, findings.import}   #findings
   ├─ Region "List" ctx=finding_list                                #list   (body without the left bar; else the bar's entry `findings-list`)
   │  ├─ Status "Filtered" = "3 of 12" · Button "Clear filters" {findings.filter.clear (agent=read)}   #filtered, #clear   (while a filter is on)
   │  ├─ Heading "High" = "1 new · 3" per severity                  #<sev>
   │  ├─ List "Findings" ctx=list count={total, first on screen} [focusable, focused?] {mouse.findings_scroll}   #rows
   │  │  ├─ Button "Filter" = «text» {nav.search (agent=read)}       #filter   (TextInput [focused] ctx=text_input while typed)
   │  │  ├─ ListItem "F-3" = «title» — «severity · status · 2 places · host · CVSS 7.1» [selected?]
   │  │  │    {mouse.findings_open (agent=read)}                    #finding:<id>   (`ListItem "Loading"` #ordinal:i above the window)
   │  │  └─ Paragraph "Empty" = why there are none                  #empty
   │  └─ Button "Show not real" | "Hide not real" = n {findings.show_rejected (agent=read)}   #rest   (left bar: `findings-rest`)
   ├─ Region "Finding"                                              #page   (one of #page · #detail + #viewer · #viewer)
   │  ├─ Heading "Title" = «title» · Paragraph "Facts" = «F-3 · author»   #title, #facts
   │  ├─ Button "Copy as Markdown" {findings.copy_markdown} · Button "Severity" = "High" {findings.set_severity}   #copy, #severity
   │  ├─ Toolbar "Decision" → Button per decision [selected: current] {findings.status.<s>; the current one findings.set_status}   #decision/confirmed, /not-real, /retest, /fixed
   │  ├─ Button "Details…" {findings.details (agent=read)} · Button "Possible duplicate" = "F-3" {mouse.findings_duplicates (agent=read)}   #details, #duplicates
   │  ├─ Paragraph "Description" = «first line» count=lines         #description
   │  ├─ MultilineTextInput "Note" — "saved" | "not saved" | "not saved · changed elsewhere" ctx=editor count=lines [focusable, focused?] {findings.note}   #note   (**never its text**)
   │  ├─ Button "Try again" | "Keep mine" {findings.note_keep} · Button "Take theirs" {findings.note_take}   #note-keep, #note-take   (while not saved)
   │  └─ Region "Places" ctx=finding_detail                         #places
   │     └─ List "Places" ctx=list count=n [focusable, focused?]    #rows
   │        └─ ListItem "Place" = «POST host/path» — "500" [selected?] {mouse.findings_place (agent=read)}   #ordinal:i   (256 at most)
   │             └─ Button "→ Recast" · "Traffic" · "Map" {mouse.findings_place…} · "whole message" (agent=read)   #recast, #traffic, #map, #whole
   ├─ Region "Detail" = "F-3 · v2 · saving…" ctx=finding_detail     #detail
   │  └─ List "Rows" ctx=list count=n [focusable, focused?]         #rows
   │     ├─ ListItem "Notice" = version-conflict text               #notice
   │     ├─ ListItem "Possible duplicate" = "F-2 (same host, CWE-79)" — «its title»   #finding:<other id>
   │     │    └─ Button "Open" {mouse.findings_open (agent=read)} · Button "Merge" {mouse.findings_merge} · Button "Dismiss" {mouse.findings_dismiss}   #open, #merge, #dismiss
   │     ├─ ListItem "More duplicates" = n → Button "List them" {mouse.findings_duplicates (agent=read)}   #more-duplicates/list
   │     ├─ ListItem "Title" = «title» [selected?]                   #title
   │     │    └─ TextInput "Edit" = «text» [focused] ctx=text_input  #input   (any row being edited)
   │     ├─ ListItem "Status" = "Draft" → Button per status [selected: current] {findings.status.<s>}   #status/<chip>
   │     ├─ ListItem "Severity" = "High" | "follows CVSS (High)" → Button per severity {findings.severity.<s>}   #severity/<chip>
   │     ├─ ListItem "CVSS 4.0" = "8.7 High CVSS:4.0/…" | "not set" [expanded | collapsed]   #cvss
   │     ├─ ListItem "<metric name>" = "<value name>" → Button per value [selected] {mouse.findings_cvss}   #metric-<key>/<value key>   (pickers open)
   │     ├─ ListItem "More metrics" [expanded | collapsed]           #more-metrics
   │     ├─ Group "Assets" → ListItem "Asset" = «host / URL» #ordinal:i, ListItem "Add asset" #add   #assets
   │     ├─ Group "References" → ListItem "Reference" = «ref» #ordinal:i, ListItem "Add reference" #add   #references
   │     ├─ ListItem "Tags" = «tags»                                 #tags
   │     ├─ ListItem "Description" | "Risk" | "Remediation" = «first line» count=lines   #description, #risk, #remediation
   │     ├─ Group "Evidence" → ListItem "Evidence" = «1 Exchange GET /login · 1 highlight»   #evidence/ordinal:i
   │     └─ Paragraph "Empty" = "No finding selected" | "Loading finding…"   #empty   (none open)
   ├─ Region "Viewer" ctx=editor [focusable, focused?]              #viewer
   │  ├─ MultilineTextInput "Description" | "Risk" | "Remediation" = «first line» — "unsaved"? count=lines {findings.save}   #text
   │  ├─ TabList "Side" → Tab "Request" {findings.view_prev (agent=read)} | Tab "Response" {findings.view_next (agent=read)} [selected: shown]   #side/request, #side/response   (an exchange)
   │  ├─ Document "Request" | "Response" | "Note" | "Attachment" | "Job" = «first line» — "Evidence 2" [read-only] count=lines   #evidence
   │  └─ Paragraph "Empty" = "Nothing open"                         #empty
   └─ Dialog "Export findings" | "Import findings" [modal, focused] ctx=text_input   #transfer
      ├─ Field(choice) "Format" = "Markdown" → ListBoxOption "Markdown" | "Markdown folder" | "JSON" [selected] {mouse.findings_transfer}   #format/<format>
      ├─ Field(choice) "Findings" → ListBoxOption "All" = n | "Filtered" = n | "Selected" = "F-3" [selected, disabled when unavailable] {mouse.findings_transfer}   #scope/<scope>
      ├─ Group "Status" → CheckBox per status [selected while included] {mouse.findings_transfer}   #statuses/<chip>
      ├─ Field(bool) "Evidence" | "Redact" = on|off {mouse.findings_transfer}   #bytes, #redact
      ├─ Field(text) "Path" = «path» {mouse.findings_transfer}       #path   (import: the only row)
      ├─ Alert "Error" = «why it failed» · Status "Waiting" = "Exporting…"   #error, #waiting
      └─ Toolbar "Buttons" → Button "Export" | "Import" {nav.confirm (primary)} · Button "Cancel" {nav.cancel}   #buttons/submit, #buttons/cancel
```

The focused pane's node (`List "Findings"`, the page's `List "Places"` or
its note, Detail's `List "Rows"`, the
Viewer's `Region`), a typed field under it, or the open dialog is the
focus, so the dispatcher's chain is the lens's as before: `text_input`
(typing) · `list` · `finding_list` | `finding_detail` · `findings`, the
Viewer `editor` · `findings`, the dialog `text_input` · `findings`. A test
over every tree scenario pins chain-from-tree = the lens's own chain and
every chord's dispatched action = the keymap's.

**Keys.** Finding rows and possible duplicates are keyed by the finding
(`NodeKey::Finding`), so a row keeps its id when the list re-sorts,
scrolls or refetches. Detail rows are named slots; a CVSS metric is
`metric-<key>`; assets, references and evidence items have no id in the
tree vocabulary and are `Ordinal`s inside their group (an `Evidence`
key is a request to the D13 lane).

**Agent exposure** (`Read`): Clear filters, the filter field's focus, the
places and Details, what is not real, opening a finding (a row, a duplicate's link,
the duplicates list), an exchange's Request | Response. **Never**: New,
Export, Import, Save, every status / severity / CVSS change, Merge,
Dismiss, every dialog control and its buttons (they write a finding or a
file).

**Mouse (ST5).** Every click region the lens draws is placed as its node
(`HitMap::place_node`, rule 10): the chips, the filter field, the detail
chips and links, the viewer's side labels and the dialog's controls press
their node's action as the tree resolves it; the panes keep the press
they had (focus, the editor's gestures). **The list** is drawn by `side.rs` on the bar and
in the body alike; a loaded row keeps `HitTarget::Row` (select, double
click opens) beside its node.

### Tutorial checklist: the Findings tree (ST5, 2026-12-19)
- Main tutorial:  none (no new behaviour; the lens is the same on screen and under the keys)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (help and the palette now group the Findings keys by node: `Findings`, `Findings · List`, `Findings · Detail`, from the same bindings)
- Data and test:  not needed; tests `tools/findings/tree_tests.rs` (tree snapshots per scenario, chain and key parity, every click region a node, a header click sorts through its node)

### Tutorial checklist: the finding's page (2026-12-22)
- Main tutorial:  none new; the scan chapter still makes a finding and goes to the view (`finding count is +1 and view is findings`), which now shows the page
- First visit:    the `findings` tour's words, rewritten for the page, the note and `Copy as Markdown`
- Live tip:       none
- Practice:       none
- Last card/help: none (help and the palette list the new actions by node)
- Data and test:  not needed; the tutorial's headless test covers the chapter
