# Variables (P0.2, QA-2431)

Short spec of what is built. The file format, the names and the limits are in
`docs/CONFIG.md` ("Variables"); keys are in `docs/ux/keybindings.md` §3.11
(`vars.show`, `vars.set_from_selection`, both unbound).

## What it is

A request names a variable as `{{name}}`. Recast fills it when it casts (the
pane keeps showing `{{name}}`; the attempt and the history row hold the bytes
sent), and a scan fills it into the request it scans. Values live in two
plain files, `variables.toml` beside `config.toml` (global) and in the
project directory (project).

## Only what the user wrote is a variable (QA-CAP-3)

A page can make the browser send `{{password}}`, and an answer can put it in
a cookie or a redirect. Those are plain bytes: a `{{name}}` is a variable only
when **the user wrote every byte of it**.

- **The user's:** typed, pasted, or put in with an external editor or find and
  replace; a pasted whole request or curl command. It stays the user's in the
  attempt, a duplicate, a group, a scan, Replay as and after a restart.
- **Text:** everything opened from Traffic, the Map, Hexglass, Held, the
  Logger, the Scanner, Ritual, a plugin or the Apprentice; cookies of a
  group's jar; the `Location` of a redirect; a request template built from an
  API description; what a decode, a recipe or another body format makes of
  recorded text. Undo and moving a line in vim mode keep it text. It is sent
  byte for byte.
- **How HEXE knows:** a request carries the spans the user wrote
  (`hexe_core::http::HttpMessage::typed_spans`). Nothing is written until an
  editor or a paste says so, so a new source of requests is text by itself.
  `recast.json` (version 3, written only when a request has a variable) and a
  scan task keep the variables' places. A file from before has none, so every
  `{{name}}` in it is text until the user says otherwise.
- **The note:** `{{password}} came with the request · sent as text` on the
  request's rule (`+2` for more names; after the notes of an attempt; the
  length cue goes first; a rule with no room says `names as text`, and
  `pretty` gives way to it). A click on it, the request menu and the palette run
  `recast.make_variable` (unbound): the name at the caret, else the first,
  becomes a variable. No byte changes, and undo takes it back.

## The three fill rules

1. **`[vars]` fill in-scope hosts only.** The project scope is read strictly:
   with no include rule nothing is in scope, so no `[vars]` value is filled
   anywhere.
2. **A `[target."origin"]` table fills its own origin**, in scope or not. The
   origin is matched exactly (a trailing dot or the server's IP address is
   another origin).
3. **The rule holds for the bytes sent.** When the filled request, a pre-send
   hook or a redirect moves a request out of a path-limited rule, it is built
   again from what the user wrote with the `[target]` tables only. Checks
   never read a user variable.

**The one exception is a hook's own value** (user decision 2026-11-27,
QA-2493): a `{{name}}` inside a pre-send hook with a `host` filter is filled
from every table, `[vars]` included, in scope or not, because naming the host
in the hook is the user's permission. The request's own `{{name}}`s still
follow the three rules.

A `{{name}}` that is not filled goes out as typed, and the request says so
(the note below). Nothing is ever asked: the user's only signal is the note.

## Variables… (`vars.show`)

A read-only dialog titled `Variables · <target>` (the focused request's
target; `Variables` with none), `[ Reload ]` (`r`) and `[ Close ]` (default,
`enter` and `esc`). Reached from the palette, Space ▸ App `variables…`, and a
click on the request's withheld note.

Rows, top to bottom:

| Row | When |
|---|---|
| `! <global or project> variables.toml did not load · <reason>`, then `Its variables are not used until it is fixed; then Reload.` | a file did not parse |
| `No include rule in scope yet, so [vars] fill nowhere. Add one in Scope, or use a [target] table.` | variables exist and the scope has no include rule (first, so it is read before the list) |
| `A request uses a variable as {{name}}; it is filled in on send.` | variables exist |
| `[vars] fill in-scope hosts only; [target] tables fill their own origin.` | variables exist |
| `name = value   (project · scope only)` | a `[vars]` variable (`global` likewise) |
| `name = value   (project · target · this origin)` | a `[target]` variable of the request's origin |
| `… · shadowed` on a row | a narrower scope defines the same name |
| `… N more` | more than 200 variables |

The long marker `in-scope hosts only` is not used: `scope only` fits every
width the dialog has.

Empty states: `No variables yet.` with how to make one (`Select text, then
Selection ▸ Set variable…`, or the file, with a two-line `[vars]` example);
`No variables loaded.` when a file failed and nothing else is defined.

## Set variable… (`vars.set_from_selection`)

In every editor menu's `Selection ▸` submenu and the palette. The selected
text becomes a **project** `[vars]` variable: a one-line name prompt (`enter`
sets, `esc` cancels; a bad name stays with the reason `letters, digits, _ - .
only` or `that name is HEXE's`), then the toast `Set {{name}} · project`
(`· this session only` with no project open). A value set this way is a
`[vars]` value, so rule 1 applies to it.

## The withheld note

Shown for the attempt on screen, from what the attempt recorded when it was
cast (never from today's scope). Classic shell: the request pane's bottom
border. Lens shell: the request rule. The widest form that fits wins:

| Form | Cells (`{{token}}`) | Meaning of the reason |
|---|---|---|
| `! {{token}} not filled · no scope rule` | 38 | the scope had no include rule |
| `! {{token}} not filled · host not in scope` | 42 | no rule named the host |
| `! {{token}} not filled · request not in scope` | 45 | a rule named the host, not this path (or an exclude rule covered it); also when the filled or hooked bytes left the scope |
| `! {{token}} not filled · not this origin` | 39 | only another origin's `[target]` table has the name |
| `! {{token}} not filled` | 22 | no room for the reason |
| `! vars not filled · scope` (`· [target]` for the last reason) | 26 | no room for the name |

Several names: `! {{a}} and 2 more not filled · …`. A name is cut at 20 cells
and drawn through the escape model. The names of every hop the attempt
followed itself are included.

Other notes of the same attempt stay: the withheld note comes first and the
other one follows in its short wording when both fit (`! {{token}} not filled
· host not in scope · sent as HTTP/1.1`, `· hook <id> applied`, `· vars
applied`); when they do not, `· +1 note` follows; when that does not fit
either, the withheld note stands alone.

Lens shell widths: the request rule is half the width from 80 columns, so
- at 60 columns (stacked, a 60-cell rule) the rule shows
  `! {{token}} not filled`, and at least `! vars not filled · scope` for a
  long name or several;
- at 80 columns (a 40-cell rule beside the view switch) no note fits and the
  rule's title says `vars not filled`;
- at 120 columns (a 60-cell rule) the rule shows `! {{token}} not filled`;
  the reason form needs a rule of about 70 cells (from about 140 columns).

The classic shell's border is wider: at 120 columns it shows the reason form
for one name and `! {{a}} and 2 more not filled` for several.

## The status-line detail (lens shell)

While the Recast request pane has the focus, the status line's editor segment
says what to do, widest whole form that fits (never cut mid-word; the rule's
forms follow as the last resort):

1. `{{token}} not filled: add a scope include rule, or move it to a [target] table`
2. `{{token}} not filled · add a scope rule or a [target] table`
3. `{{token}} not filled · add a scope rule`

(`them` for several names. For a name only another origin's table has:
`{{token}} not filled: only another origin's [target] table has it`, then
`{{token}} not filled · not this origin`.)

This advice has no other place, so it takes its room before the tool hints
(`EditorSegment::advice`); the pinned hints (cast, palette, menu) always keep
theirs (`shell.md` L12). As built: the whole sentence at 200 columns, the
third form at 120. **At 80 and 60 columns the pinned hints leave about 17
cells, so no form fits and the status line shows none**: there the rule says
`vars not filled` / `! {{token}} not filled`, a click on it opens Variables…
(whose first lines say what to do), and the one-time notice named the reason.
Showing a form at 80 columns would mean dropping pinned hints, which is the
shell spec's call, not this feature's.

## The one-time notice

The first cast of a session that leaves a name as typed toasts once (warning,
≤48 cells, the name cut to fit): `{{token}} not filled: host not in scope`
(`no scope rule`, `request not in scope`, `not this origin`).

## Mouse

A click on the withheld note (the border note, the rule note, or the rule's
`vars not filled` title) runs `vars.show`, the same action as the palette row.
A click on the note for a recorded name runs `recast.make_variable`.
In Variables… the buttons are click targets and the wheel scrolls the rows.
The status-line detail is text only.

## Tutorial checklist
- Main tutorial:  none (variables are files an engagement brings; no chapter writes one, and the tutorial never writes the user's settings)
- First visit:    Recast, when the shown attempt left a variable as typed: cast a request with `{{token}}` (the user's own cast; the card never casts) · read the note on the request (lit: `button:vars.show`) · open `{vars.show}` or click the note. **Built:** tour `recast-withheld` (`when = "recast-withheld"`) in `assets/tutorial/tours.toml`, one card.
- Live tip:       the first cast of a session that leaves a `{{name}}` as typed → "Variables fill only in-scope hosts. Add a scope rule or use a [target] table." (short: "Variables fill in-scope hosts only, or a [target] table."). **Built:** tip `vars-withheld` (moment `vars-withheld`) in `assets/tutorial/tips.toml`; the first time the first-visit card shows instead, the tip is the reminder of later sessions (never both at once).
- Practice:       Make a withheld variable fill · hint: Add a scope include rule. · done when: `a withheld variable fills` (a new fixed check: the shown Recast item has an attempt that left a name as typed and a later one that filled its variables and left none). **Built:** task `variable` in `assets/tutorial/practice.toml`.
- Last card/help: `vars.show` — lists the variables that apply to the request. Help route only: the palette and Space ▸ App `variables…` list it with its live binding. It is **not** on the last card: the last card lists only keys a chapter taught (`tutorial::playtest_tests::the_last_card_lists_only_taught_keys_each_once`) and no chapter teaches variables (Main tutorial: none).
- Data and test:  the steps are in the tutorial data and the tutorial test passes (`tutorial::live_tests::the_first_withheld_cast_brings_its_tip_once`, `tutorial::headless_tests::every_tour_and_practice_anchor_resolves`, `tutorial::headless_tests::the_withheld_variable_card_tip_and_task_work_in_the_example_project`, the tip in `every_tip_fits_one_line_at_80_columns_and_its_keys_resolve`)
