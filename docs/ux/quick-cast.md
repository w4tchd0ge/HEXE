# Quick Cast — short spec (QC1–QC4)

A **Cast** is a saved fuzz definition (TOML): payload source + insert mode +
encoding + encode chain + run options. It compiles to an ordinary Ritual
attack; **Quick Cast** fires one at the selection in any request editor and
starts it at once in a new Ritual tab `Quick Cast: <name>` (scope checked by
Ritual's own Start; out of scope asks "Fire a Quick Cast out of scope?" naming
the Cast, the request count and the host). Keys below are action ids; the live
binding is shown wherever a key is named (`{scan.quick_cast}` etc.).

Quick Cast is the P0.1 **selection verb** `scan.quick_cast` (`crate::verbs`):
one action, offered wherever a request editor is focused. It has **no global
chord** (the lens line's rule): the Space menu's Act row `quick cast…`
(provisional letter `z`), the editor menu (not the Intercept editor's, which
must fit 24 rows) and the palette. QC1's provisional `ctrl+f9` / `alt+q` for
the never-shipped `cast.quick` id were dropped on the merge.

## Flow

1. Select bytes (or leave a caret) in a request editor: Recast request, Proxy
   history detail / Intercept request, Logger request, Ritual template. The
   status bar offers `{scan.quick_cast} quick cast` while a request selection
   exists and the verb has a key (none by default).
2. The Space menu's `quick cast…`, the editor menu row `Quick Cast…`, or the
   palette (`Quick Cast… (fuzz or scan the selection)`).
3. Pick a row. **Enter starts at once** (the menu footer says so); a typed
   letter only highlights a row.

Refusals are one toast pattern, `Quick Cast · <why>`: `focus a request first`,
`select the bytes to fuzz first`, `this request has no target — set one in …`,
`Quick Cast · <compile error>`. The disabled menu row uses the same reason.

A selection that holds a line break of the request line or headers, or
reaches from them into the body, is refused before anything is sent (Casts
and checks alike): `Quick Cast · the selection crosses a line break — select
within one line` (QA-2419: no payload there keeps the request well framed).
One that splits a CRLF or a UTF-8 character is refused too (`splits a
character or line break`). Inside the body multi-line selections are fine.

## Results (QC3)

A Quick Cast's results are Ritual's one results table (`ritual.md` §8.2):
the Cast's options turn the **baseline row** on (the unmodified template
sent first, row `0`, not counted in `256/256`), and every row gets `W`,
`L`, `Δ` against the baseline (`=` `~` `≠`, `?` when the baseline got no
response), `◆` (`◆` Canary hit, `r` payload reflected), outlier marks
(`▌` + bold, `· N outliers`, `{ritual.outlier_next}`; when the attack ends
the first outlier is selected and scrolled into view unless the operator
moved the selection or the sort during the run, and the toast says `N
outliers · {ritual.outlier_next} next · {ritual.compare_baseline} vs
baseline`), the `differs` /
`refl` / `outliers` chips, Send to Recast from any recorded row (it loads
the row first), and Scry: `{ritual.mark}` two rows, or
`{ritual.compare_baseline}` for a row against the baseline. A
`bytes-00-ff` run reads at a glance: sort by `Δ` and the bytes the server
treats differently lead.

## Ask Apprentice… (QC4)

The Quick Cast menu's last row, `Ask Apprentice…` (`{cast.ask_apprentice}`,
also in the palette), asks the built-in Apprentice for a Cast suited to the
selection.

- **Disabled with the reason** (still reachable; Enter says it in full):
  `the Apprentice is off` (the row reads `off · {apprentice.start} opens it`,
  `{apprentice.toggle}` while start has no key; Enter's toast is as short,
  `Ask Apprentice · Apprentice off · {key} opens it`, so the fix fits 80
  columns), `no model
  endpoint is configured`, `the model endpoint is refused` (the refusal
  text), `confirm the remote endpoint first`, `tasks are off (max_tasks is
  0)`, `task limit reached · close a task`, `an ask is already running`
  (`asking · {cast.ask_cancel} stops it` when that has a key).
- **Enter** starts an operator **task** (`Cast for <taxonomy>`, shown in the
  Apprentice window's tabs) whose prompt is HEXE's own: what was selected,
  the classified context and its encoding, the host, and "call
  `propose_cast` once". `about` is the history row (`request:N`) when the
  request has one; the selection goes in the usual 256-byte field. Nothing
  else of the request is sent.
- **Waiting:** a toast saying how to stop it, `Drafting a Cast ·
  {cast.ask_cancel} stops it`, or `Stop: {app.palette} › Cancel Cast ask` while
  that has no key (the default); the window shows the task (its Esc / Stop
  stops it too). The status chip reads `Apprentice ● T1 · asking for a Cast`
  (`● T1 · asking for a Cast` at 80 columns) and stays beside the toast: the
  middle segment gives way first. The operator keeps working.
  `{cast.ask_cancel}` (palette `Cancel Cast ask`) stops it: `Stopped asking
  the Apprentice · no Cast`.
- **The Cast arrives** (the task's `propose_cast` card): if the operator is
  still on the tool they asked from and nothing is open over it, the
  configurator opens **prefilled** (`Proposed Cast → host`, focus on Name);
  otherwise a toast `Apprentice proposed a Cast · {apprentice.toggle} reviews
  it` and the card waits in the Apprentice window.
- **No Cast:** `Apprentice proposed no Cast` (prose only), `· <why>` when the
  answer stopped (unreachable, refused, round limit, halted).

**The Cast card** (window and lens): `Cast "name"   N requests`, `payloads`,
`insert … · encoding … · encode …`, `first … last …` (escaped, computed by
HEXE after the encode chain only: the card knows no point, so with
`encoding context` a muted line says `before the point's own encoding
(preview adds it)` — `%27` on the card can read `%2527` in the
configurator), `why …` (the model's rationale, as data), `Nothing runs until you press Run in
Quick Cast.`, `[ Open as Quick Cast ]` (default) `[ Dismiss ]`. Open fires at
the request the ask was about (kept for the last 8 asks), else at the focused
request editor's selection, else it is disabled: `Open as Quick Cast needs a
request · focus a request editor first`. Opening from the window hides it
(the window's Esc rule). The card then reads `opened`. Run and Save are the
configurator's own (scope confirm, overwrite confirm): nothing runs or is
saved without the operator's key.

## Menu sections (one builder for both entry points)

Casts are primary (QC2 review U4). Both entry points read the same, top to
bottom:

1. muted `Saved Casts` header; the Cast rows (`name · N requests`, the
   first is Enter's default), or `No saved Casts — add TOML to ~/…/casts`;
2. separator; `New Cast from file…` (`{cast.from_file}`), `New Cast…`
   (`{cast.new}`), `Ask Apprentice…` (`{cast.ask_apprentice}`, QC4);
3. separator; **one** row `Checks for <taxonomy> · N ▸` (a submenu) holding
   the matching checks by name, severity-tagged (no `Quick scan for`
   prefix: the row says it). On a selection: the checks for its classified
   context, else (P0.1) every loaded check under `Any check (no context
   match) · N ▸` — none at a caret; the check run last leads. On a point:
   the engine join; no match is a disabled `No checks match` row.

**Suggested checks (SC8.a).** A check whose scan hints (`[check.hints]`: the
name and value shapes it suits) hold at the point is listed first and its row
says `suggested`, in `accent`, two cells left of the severity tag (`Open
redirect to a tester-cho…  suggested  med`). The word is the cue, so it reads
in 16 colours and without colour; a highlighted row keeps its one style. The
label gives way to it (cut with `…`); a row left with under 12 label cells
drops the cue. Hints only reorder: no check is hidden, nothing is sent to rank
them. Not shown on the tutorial's flat rows, on a `needs Oracle` row or in
the any-check list.

Checks fire through the scope-attached quick scan, intrusive gating
unchanged, the scan task naming the history row the request came from; in
insertion mode `{insertion.quick_scan}` still repeats the last check. On a
point the Cast rows fire at the hot point's span and the pane's target,
`encoding = "context"` using the point's own encoding; without a target the
Cast and "new" rows say `no target`.

**Tutorial exception:** while the tutorial runs, the insertion dropdown
keeps its checks flat at the top (`Quick scan for …` rows) and nothing else:
its Scan step names a check row and its callout needs the room at 80×24.

Title (manual): `Quick Cast · N bytes: <preview> → host[:port]` (at most 72
cells, so it fits an 80-column screen; preview cut first, never the host;
caret: `inserts at the caret`); a point: `<taxonomy> · N checks match`.
Footer `Enter starts at once · scope checked` on both. The body shows at
most 14 rows and scrolls (`▾ n more`), so the title and footer always show.

## New Cast from file…

Fields: **File** (prefilled with the last path used this session, selected
so typing replaces it; otherwise empty, the muted placeholder
`~/wordlists/words.txt`; `~` expanded, must be absolute), **Save as** (empty:
run once; a name also saves it to `<config>/casts`). Before any Run the
preview line is a muted prompt (`type the path of a wordlist`), never a
warning. Enter runs: the file is checked off the UI thread (exists, regular,
not empty), then a one-off Cast `{ file, replace, context }` fires.

## New Cast… (configurator)

Fields (Tab / Shift+Tab move, ←/→/Space cycle a choice, Enter moves on and runs
from the last field, `[ Run ]` runs, Esc cancels; every field and button is
clickable):

- **Name** (prefilled `New Cast`; id = its slug). Its help line reads
  `Shown in the Quick Cast menu · saved as its slug` only when Save is not
  `don't save` (else `Names the Ritual tab · Save below keeps it`)
- **Payloads** `bytes | numbers | chars | list | file` and per kind:
  bytes From/To/Step (`0x41`, `%41` or `65`); numbers From/To/Step, Base
  `dec|hex|HEX`, Min digits; chars Characters; list Items (comma-separated,
  `\,` is a literal comma, `\\` a backslash); file File (absolute or `~/…`)
- **Insert** `replace | append | prepend | wrap`
- **Encoding** `context | none`
- **Encode** chain of Transmuter transform ids: ←/→ picks the candidate,
  Space or `+` adds it, Backspace removes the last (`‹ + id ›` / `[−]` clickable)
- **Save** `don't save | config | project`

A live muted line shows `N requests · first: <escaped> · last: <escaped>` (encode
chain + point encoding applied; a wordlist is never read for it), or the core
validation message (`cast.payloads.step: must be at least 1`): muted, as a
prompt, until Run was tried once, then `! …` in `warn` (a proposed Cast's
counts as tried). The keys line names the focused field's keys (the form's
own): a text field `Enter next field · Shift+Tab back · Esc cancels`, a
choice `←/→ or Space changes · Enter next · Esc cancels`, Encode `Space adds
· Backspace removes · Enter next · Esc cancels`, Save (last) `←/→ changes ·
Enter runs · Shift+Tab back · Esc cancels`.

## Saving and file trust

Saved as `<dir>/<id>.toml`, atomically, 0600 in a 0700 folder, off the UI
thread; the registry reloads so the Cast is listed at once. An existing file of
that id asks **Overwrite the saved Cast?** (Cancel default, keeps the form). A
built-in id is never overwritten: the saved copy shadows it (the toast says so).

| Where the `file` path comes from | Allowed |
|---|---|
| `<project>/casts/*.toml` (shareable) | relative, inside the folder, symlinks resolved; absolute refused |
| `<config>/casts/*.toml` (operator's own) | relative as above, or absolute (resolved, must be a file) |
| typed in a form | absolute only, taken as typed (Ritual reads it when it runs) |

A Cast naming an absolute path can only be saved to `<config>/casts`.

## Cast TOML

```toml
[cast]
id = "bytes-00-ff"          # a-z 0-9 - _
name = "Byte range %00–%ff"
description = "…"           # optional
insert = "replace"          # replace | append | prepend | wrap
encoding = "none"           # context | none
encode = ["url-encode-all"] # Transmuter ids, in order
recipe = "prefs-dark"       # optional: a saved recipe (library name), after encode
[cast.payloads]
kind = "bytes"              # bytes | numbers | chars | list | file
from = 0
to = 255
[cast.options]              # optional
concurrency = 8
delay_ms = 0
```

Load order: built-ins → `<config>/casts/` → `<project>/casts/` (a later id
shadows an earlier one in place). Unknown keys are refused with a position.
A cast file that is a link out of its folder is not read (`is a link pointing
outside the casts folder; not read`, the log naming only the link); a link to
a file inside the folder loads. Parse errors are `line L, column C: <what>`,
never a line of the file (QA-2417; the checks folder follows the same rules).
`encoding = "context"` on a span with no known context is framing-safe (space,
control and non-ASCII percent-encoded in the request line, CR/LF in headers);
`none` sends exactly the bytes.
`recipe` (TX-T9, `transmuter-recipe.md` §14.3) is read from the recipe
library when the Cast fires and built for payloads: a recipe renamed or
deleted, or one with a loop or key derivation, refuses the run with the
step named; a payload the recipe fails on is an error row, never sent.

## Tutorial checklist

(QC3, the results view; proposed by the implementer, for UX to confirm.)

- Main tutorial:  none
- First visit:    none
- Live tip:       none (the end toast of an attack with outliers says it every time: `N outliers · {ritual.outlier_next} next · {ritual.compare_baseline} vs baseline`)
- Practice:       none
- Last card/help: none
- Data and test:  not needed

### Tutorial checklist (suggested checks, SC8.a)

(Proposed by the implementer, for UX to confirm.)

- Main tutorial:  none (the tutorial's dropdown is flat and carries no cue)
- First visit:    none
- Live tip:       none (the row says `suggested` itself)
- Practice:       none
- Last card/help: none
- Data and test:  not needed

## Manual scope enforcement for quick scans (SCOPE-MAN, built)

User decision 2026-12-06 (`docs/design/decisions.md`; setting `[scope]
manual_enforcement`, `docs/CONFIG.md`). A quick scan the operator fires —
a check picked in the insertion-mode dropdown, a check row of this menu,
the Scanner's Rerun, Run as it was and Rerun with changes… `[ Run ]` — is
read against the scope as the scanner reads it (nothing without an include
rule):

- **In scope:** runs as before.
- **Excluded** by a rule: refused without a question, `Not scanned ·
  <host> is excluded from the scope` (`Rerun refused · …` in the Scanner);
  nothing widens past an exclude.
- **Out of scope, enforcement on:** `<host> is out of scope` with `[ Send
  once ]` `[ Turn enforcement off ]` `[ Cancel ]` (Cancel the default,
  Enter and Esc keep; `Y` sends once, `T` turns it off; every button a
  click target), body `Nothing is sent unless you choose.` / `Send once runs
  this scan, held to this one host.` / `Turn enforcement off sends this too and stops asking
  (Settings › Scope).`. Cancel says `Not scanned · nothing was sent` (`Rerun
  cancelled · …`); a Rerun with changes… form comes back as it was.
- **Out of scope, enforcement off, or Send once:** the scan runs through
  the same scope-gated runner, its scope widened by exactly that target
  (scheme, host, port) for that run only; the project scope is unchanged
  and every probe is still checked. The Rerun with changes… form shows the
  Target's `out of scope` state but no longer blocks `[ Run ]` on it.

### Tutorial checklist (manual scope enforcement for quick scans)

- Main tutorial:  none (the example shop is in scope).
- First visit:    none.
- Live tip:       none.
- Practice:       none.
- Last card/help: none.
- Data and test:  not needed.
