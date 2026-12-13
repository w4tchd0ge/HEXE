# UX spec: scan parameters, original steps, nonces and pairs (SC5)

Status: spec, 2026-12-07. Milestone SC5 of `docs/design/scanner-checks-plan.md` (§3, §7).
Engine baseline: `docs/design/scanner-checks-sc5-baseline.md` (decisions 1–8). Extends
the dropdown of `menu-layout.md` §4, the Rerun form of §5.1, the issue evidence of
`scanner-issues.md` and the Check card of `apprentice.md`. Keys are action ids only;
new ones go to `keybindings.md` §3.11 with no chord chosen. Works in the lens shell and
in classic; only widths differ, and every dialog is the same component in both.

## 1. What this is

SC5 gives a check four new things the user can see:

1. **Parameters** (`[check.params]`): values the check cannot know, asked when the scan
   starts (`read_url`, a cache buster, a login name). Read in the check as
   `{{params.<name>}}`.
2. **Nonces** (`{{nonce}}`): a fresh marker per probe, filled by HEXE; never asked.
3. **`original` steps**: a step that re-sends the request under test; the evidence says so.
4. **Pairs** (`[[check.pair]]`): two payloads judged against each other.

Nothing here adds a tab. The params form is one dialog; the rest is wording and one
extra viewer mode in the Issue detail.

## 2. The params form

### 2.1 When it opens

- The check's dropdown row (and the Quick scan / Quick Cast row for it) carries a trailing
  `…` when the check declares params: `stored-reflection…`. Choosing it opens the form
  **instead of** starting the scan. A check with no `[check.params]` is unchanged: no form.
- It opens **even when every param has a default or a remembered value** (the values
  change what is sent; one Enter confirms). It never opens twice for one scan.
- Order of dialogs: params form → the existing scope confirm → the intrusive confirm
  (`Run <check> (changes server state)?`, Cancel default). The form's foot shows
  `intrusive · asks again` in `warn` when the check is intrusive, so the second dialog is
  never a surprise.
- The reveal's `s` (repeat) and `insertion.quick_scan` on a check with params reopen the
  form filled with the last values; they never reuse them silently.

### 2.2 Layout

Modal, ` <Check name> · parameters `, `surface`, thick `border_focus` frame, bold accent
title, the screen dimmed (the Rerun form's component, `menu-layout.md` §5.1). Width 62,
centred; height = 6 + one row per field (+ one `danger` row under a field with an error),
at most 6 fields visible (the list scrolls, `▲/▼` on the frame). At 80×24 a 3-field form
is 9 rows; the form fits 60×16 with 5 fields. Below 60×16 the too-small state.

```
┏━ stored-reflection · parameters ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Reads the marker back from a second page.                    ┃   muted: the check's one-line text
┃                                                              ┃
┃ ▸ Read URL *     http://127.0.0.1:9000/profile_              ┃
┃   Label          (none)               default: none          ┃
┃                                                              ┃
┃   Target http://127.0.0.1:9000 · in scope                    ┃
┃   [ Scan ]   [ Defaults ]   [ Cancel ]                       ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Field label = the param's `label` (else its name), `text_muted`; a required one ends
  with `*` and, below 70 columns of dialog, nothing else; at full width the word
  `required` follows the field in `text_muted` while it is empty.
- Value = a one-line text field (`text`), the caret `_`. An empty optional field reads
  `(none)` (muted, not text) and, when the check has a default, `default: <value>` in
  `text_muted` right-aligned (cut first when narrow). The default is a **placeholder**
  until typed over; `Defaults` restores it.
- The one-line check text (from `CheckInfo`) and the `Target` line are `text_muted`; the
  target's scope state uses the Rerun form's words (`in scope` / `out of scope`).
- **Buttons:** `[ Scan ]` default (filled, `button(false, true)`), `[ Defaults ]` (every
  field back to the check's declared default; remembered values are kept until a scan
  runs), `[ Cancel ]`. Nothing is sent by opening or cancelling.

### 2.3 Validation (live, per field, before `[ Scan ]` can run)

A message sits on its own row under the field, `danger`, lowercase, never wrapped past
the dialog (the field name is not repeated):

| Condition | Message | Run |
|---|---|---|
| required and empty | `required` (shown after the first edit or a Run attempt, not on open) | disabled |
| contains CR, LF or NUL (typed or pasted; a paste is shown with the break as `⏎`) | `no line breaks · a value cannot add a header line` | disabled |
| value starts with `http://` or `https://` and its host is out of scope | `out of scope · add it in Map › scope` (the same words as Rerun's Target) | disabled |
| value is a URL that does not parse | `not a URL` | disabled |
| longer than the engine cap (recommend 2048 bytes) | `too long · 2048 bytes at most` | disabled |
| a value the check marks as a number or choice (not in SC5) | reserved | |

- The URL rule is by value, not by name: any param whose value looks like `scheme://`
  gets a live scope state under it (`in scope` `ok` / `out of scope` `danger`). The engine
  re-checks at run time and a refusal there reads as a `rejected` task with the same
  words (the form is a convenience; the engine is the gate).
- A `[ Scan ]` attempt with an error moves focus to the first field in error and keeps
  the dialog; the status line says `1 field needs attention`.
- The label of a disabled `[ Scan ]` gives its reason in the status line, never a silent
  grey button.

### 2.4 Keyboard and mouse

Keys are the live bindings of `focus.next` / `focus.prev` (field to field), `confirm`
(Enter: next field; on the **last** field, or on a button, it runs when valid), and
`cancel` (Esc, discards the edits and returns to the dropdown's caller). Typing edits;
the usual text-entry editing keys apply. The status line names the form like a window
(`Scan options │ Intercept off   Tab next field · Enter run · Esc cancel`, the cancel
hint kept at every width). Mouse: a click on a field selects it and places the caret; a
click on a button runs it on release; wheel scrolls a long list; clicking outside the
dialog does nothing (it does not cancel, so a stray click never loses typing). Every
action is equally good by key and mouse; no field is mouse-only.

### 2.5 Remembered values

- **Per project, per check id and param name**, the last value of a scan that **ran**
  (cancel remembers nothing). Kept in `<project>/scanner-params.toml` (0600, written
  atomically off the UI thread), never in `config.toml`, never in a share string
  (`hexe:check:v1:`) and never in a checkpoint of the check file.
- A remembered value that is now out of scope or breaks a rule is shown with its error
  (it is never silently dropped or sent).
- A param whose name contains `token`, `password` or `secret` is shown as `•••` and is not remembered (open point 2).
- Palette row `scanner.params_forget` ("Forget remembered scan parameters") clears this
  project's remembered values, after a confirm.

### 2.6 16-colour, `none`, tokens

Tokens (semantic only): frame `border_focus`, title `accent`, labels and placeholders
`text_muted`, values `text`, errors `danger`, `intrusive` note `warn`, the selected field
the selected-row band (`selection`) with `▸`. 16-colour: selected field reverse; errors
bold. `none`: the selected field is marked `▸` and a reverse band; the required mark is
`*`; error rows start with `!`; the default button is filled (reverse); nothing relies on
colour alone.

## 3. A scan task shows its params; Rerun carries them

- **Ran card** (`menu-layout.md` §5.1) gains one line after `Check`, only when the check
  declares params: `Params read_url = http://127.0.0.1:9000/profile · label = (none)`.
  Values are escaped like payloads (control bytes as `\xNN`), each cut with `…` at 40
  cells, the whole line wraps on the card; `text` for names, `text` for values, `(none)`
  `text_muted`. A param for a secret-looking name is shown `•••`. Loaded from the task
  record: tasks keep their params with the request and options they ran (Q5).
- **Rerun** (`scanner.rerun`) repeats the scan **with the params it ran with**, after the
  usual scope check; no form. Disabled with a reason when: a param's URL is now out of
  scope (`read_url is out of scope · add it in Map › scope`), or the check now declares a
  required param the task never had (`needs a new parameter · use Rerun with changes…`).
  A param the check no longer declares is dropped and the task's Ran card notes
  `dropped: label`.
- **Rerun with changes…** (`scanner.rerun_edit`) adds **one row** to the form, after Recipe:
  `Parameters  read_url = http://… +1 ▾` (only for a check with params). Enter, click or
  `▾` opens the params form of §2 above the Rerun form (same dialog, filled with the
  task's values; `Defaults` restores declared defaults). `Done` equivalent: `[ Scan ]` is
  renamed `[ Done ]` here and returns to the Rerun form. The row follows the changed-field
  convention (`▎ was read_url = …` in `text_muted`, `* was` in the plain glyph set). One
  row keeps the Rerun form at 15 rows at 80×24 and 62 wide.
- The new task's Ran card shows its own params; the parent's are on the parent. Changing
  the check to one without params drops the row; to one with params opens the row empty
  with the declared defaults.
- Mark rows: Rerun across marked tasks reruns each with its own params; a task whose
  params fail the rules above is skipped and named in the toast
  (`Rerun 2 of 3 · #5 needs a new parameter`).

## 4. A `[[check.pair]]` issue: both payloads and the diff

The engine records, per pair, three exchanges: the baseline, probe **a** (should look like
the baseline) and probe **b** (should diverge). The issue names `b`; the hit names all
three transactions.

- **Issue row** (`scanner-issues.md` §2): the payload cell reads `a hexeTRUE · b hexeFALSE`
  (escaped, cut with `…`; `b` is kept whole before `a`), and the chip word `pair`
  (`text_muted`; plain `P`) sits with the source word. Expanded occurrences name each
  pair the same way.
- **Pair strip** (new, one row, above the Issue detail viewer and below its title):

```
 a  hexeTRUE   200 · 4.1 KB · same as baseline     b  hexeFALSE  200 · 1.2 KB · differs      ▸ diff
```

  `a` is `text`, `b` is `text` with `accent` marker `▸` while shown; `same as baseline`
  `ok`, `differs` `warn`; at 80 columns the sizes drop first, then the status words
  (`≈` / `≠`, plain `=` / `!=`), never the payloads. A click on `a`, `b` or `baseline`
  shows that probe.
- **Probe walk.** The existing Issue-detail probe switch (Alt+← / Alt+→; the existing
  request/response switch) walks **baseline, a, b**, each with its request and response,
  six stops in all; the viewer title names it (`b response · hexeFALSE · #44`) and the
  footer names the next stop. The payload bytes are marked in each request as today.
- **Diff evidence.** New action `scanner.evidence_diff` ("Diff b against a") toggles the
  viewer between the response of the shown probe and a read-only line diff of **b's response
  against a's** (budgeted Myers, the Comparer's; a response over the cap says
  `too large to diff · showing the response`). The diff:
  - added/removed lines use `diff.add` / `diff.remove` backgrounds with a `+`/`-` gutter
    (the Comparer vocabulary, so `none` and 16 colours lose nothing);
  - **calibrated noise** (lines that changed between the baseline and its control copies)
    is drawn muted with a `~` gutter and never counted, so `dynamic` pages do not look like
    findings; a footer reads `3 lines differ · 2 ignored as dynamic`;
  - the matched evidence span keeps the `match` overlay on b's side;
  - it is a view, never an edit buffer (raw bytes stay authoritative); `Esc` returns to
    the response.
- The Seen/Ran cards say `Pair 2 of 4` when a check ran several pairs, and the verdict line
  for a pair cut by the budget is `Inconclusive · budget exhausted after a, before b`
  (never `safe`), in the existing Inconclusive style (`scanner-issues.md` §7).
- Boolean/time checks do **not** show a diff for a **timing** pair; the strip shows
  the two durations instead (`a 0.2 s · b 5.2 s`).

## 5. `original` steps and `{{nonce}}` in the evidence

A sequence issue (stored-reflection, cache-poisoning-confirm, persistent-mass-assignment)
reads from a later step. The evidence must say **which request planted what**.

- **Step strip** (same row as the pair strip, one or the other): `step 1 plant · #41  ▸
  step 2 original · #42  ▸ step 3 read · #43`, the shown step in bold `text`, others
  `text_muted`; labels are the check's step ids, the words `plant`/`read` appear only if the
  check names its step so. The source of a step is spelled out in its viewer title:
  `step 2 of 2 · original · the request under test, re-sent`, or `template` / `insertion`
  (`step 1 · insertion · param.value q`).
- **Marker.** The probe's nonce is shown as the filled value (`hexeN7q3kd9x`), never the
  literal `{{nonce}}` (nothing on the wire carries the braces; the Ran card shows the check's
  template as written). In the **planting** step's request the marker is drawn with the
  insertion overlay (the payload mark); in the **reading** step's response it is drawn with
  the `match` overlay. A one-line **thread** under the strip ties them:

  `marker hexeN7q3kd9x  planted by #41 (step 1, param.value q)  ▸ found in #42 response`

  `#41` and `#42` are click targets (show that step); `Alt+←/→` walks the steps in order. The
  thread drops its right half first at 80 columns, never the marker.
- **Original step requests** show what differs from the task's base request (the payload
  and any `rewrite`), marked like a probe's payload, with the line
  `same request as the one under test · changed: q`.
- **Order rule:** a nonce is per probe, so two issues of one check never share a marker; the
  Issues pane's occurrences differ by marker, which is why the payload cell shows it.
- The planting step's response is **not** the evidence unless detect names it; when a check
  says only step 2, the thread still names step 1 so the user can open the planting request.
  Evidence for `stored-reflection` therefore always lists two transactions.
- Budget: original steps count toward `Requests`; the Ran card reads `Requests 4 of 4 ·
  2 original`.

## 6. The Apprentice

- `run_check` takes `params` (an object of strings). The **Check card** (built from the tool
  result, never model text) adds a `params` block under `request`, same format as the Ran
  card, before `[ Approve ]`: `params  read_url = http://… · label = (none)`. Approval is of
  the request **and** the params the card shows (one hash covers both); a card cannot be
  approved with other values than the ones displayed.
- **Refusals are Refusal cards**, made before any confirm and never queued:
  - missing required: `Refused · stored-reflection needs read_url` (lists declared names);
  - line break: `Refused · read_url contains a line break`;
  - out of scope: `Refused · read_url is out of scope · http://203.0.113.9/` (the caged host
    named; nothing was contacted);
  - undeclared name: `Refused · stored-reflection has no parameter token`.
  Each appears in the Apprentice window/lens inbox (`apprentice.md`) with the usual
  `[ Dismiss ]`, in `warn`, and is logged in the activity list as `run_check · refused`.
  The agent receives the same reason as an `isError` result (so it can retry), never a
  stack of reasons.
- The operator cannot edit an agent's params in the card (open point 4); Deny and let the
  agent retry.
- The agent can read a check's declared params from the check metadata it already lists
  (name, label, required, default); no values the operator remembered are ever returned.
- Intrusive checks stay refused to the Apprentice (SC5 adds `stored-reflection`,
  `cache-poisoning-confirm`, `persistent-mass-assignment`, all intrusive).

## 7. Lens and classic

- The params form and the diff mode are the same in both shells. Lens: the form dims the
  rail-and-columns screen; classic dims the tab. The pair strip and step strip sit
  between the pane's header rule (lens) / top border (classic) and the viewer text.
- Lens rule of the viewer: `Issue · b response · #44` (`a header never repeats the bytes
  under it`: the status code is not repeated there). The step strip counts as the
  exchange header.
- 200×60: the form stays 62 wide; the pair strip shows sizes and statuses. 80×24: as
  above; below 60×16 the too-small state. 100–149 (list│exchange): the strip is one row.

## 8. Empty and edge states

- Check declares params but the user cancels: nothing runs, no toast.
- Remembered values from a check whose param was renamed: ignored, the form shows defaults.
- More than 6 params: the list scrolls; `▲/▼` on the frame.
- A pair with the same payload twice never loads (engine); nothing to show.
- Diff with no differing lines (calibrated away): the viewer says `no lines differ after
  ignoring dynamic content` and keeps the response.
- Hostile values: control bytes in a saved task's params are escaped on every surface.

## 9. Discoverability

- The `…` on the check row says a form follows. Palette and `?` help list
  `scanner.evidence_diff` and `scanner.params_forget`, generated from the live keymap. The
  viewer's status hint adds `{scanner.evidence_diff} diff` only when a pair issue is shown.
- The pair strip's `▸ diff` is a click target.

## 10. Open points (recommendation first)

1. **Remember values per project?** Yes, per check and name, in `scanner-params.toml`,
   never in the check file or share string.
2. **Secret-looking params:** SC5 has no `secret` flag on `ParamSpec`. Recommend adding
   `secret = true` in the check grammar (value masked in the form, Ran card and Check card,
   never remembered), instead of guessing from names; until then show everything and remember
   nothing for names containing `token`/`password`/`secret`.
3. **One dialog or two for an intrusive check?** Recommend two (form, then the existing
   confirm) as above; merging would hide the server-state warning inside a form.
4. **Edit agent params in the card?** Recommend no; Deny and retry.
5. **Rerun as it was with a param now out of scope:** disable (as above) rather than send.
6. **Open the form even with all defaults set?** Recommend yes (one Enter).
7. **Diff against a, or against baseline?** Recommend b vs a (the pair's own contrast),
   with the baseline reachable through the probe walk.
8. **Engine questions for the build:** a length cap for a param (2048 bytes), whether
   `ScanError::MissingParams` lists all missing names at once (recommend yes), and a
   `params` echo in the task record.
9. **Multi-derivation grammar** (baseline open question 1) is a check-author matter; one
   pair shows as one pair in the UI whichever grammar the engine picks.

## Tutorial checklist
- Main tutorial:  none (coordinator, 2026-12-07): every check that declares parameters (`stored-reflection`, `persistent-mass-assignment`) is intrusive, so the dropdown hides it while `[scanner] intrusive_checks` is off (the default) and the step could not be played. The state check `scan params form is open` is not added.
- First visit:    built. Tour `params-check-row` (`TourWhen::ParamsCheckRow`): after an insertion dropdown has listed a check row ending in `…`, shown once the menu is closed (a tour never covers an overlay): the `…` means a form follows · `*` marks required fields and the red words say what to fix · Defaults and `{nav.cancel}` send nothing. Anchor: the status line.
- Live tip:       built. `pair-issue` (`Moment::PairIssueOpened`): the first time a pair issue's strip is on screen → `a and b are judged together: {scanner.evidence_diff} shows how b differs.` (harmless: switches the viewer; at most three showings; `tip.dismiss_forever` applies)
- Practice:       none (coordinator, 2026-12-07): the check is intrusive and hidden by default (see Main tutorial). The demo shop's `/recent` page (it shows the last search again) stays, so `stored-reflection` with `read_url = /recent` has a true positive when intrusive checks are on.
- Last card/help: built. `scanner.evidence_diff` · "pair: b against a" (never a hard-coded key)
- Data and test:  the tour, tip and last-card row are in the tutorial data; the exhaustive tutorial tests gain their arms in QA's follow-up (`model.rs` `listed`/`every_moment`, `headless_tests.rs` tour match, and the last card's "taught" rule in `playtest_tests.rs`).

## UX review (SC5)

Reviewed 2026-12-07 from bd4cdefe4, c79fb0cce, the four `scan_params_form` snapshots
(80×24, 160×45, c16, none) and `docs/qa/ISSUES.md` QA-2642..2647. Read-only; nothing was run.

**Verdict: UX CHANGES REQUESTED [SC5]** (the form conforms; three deferrals must be built here).

Conforms: the form (title, centred frame, label `*`, `(none)`/`default:` placeholder, scope
line under a URL, Target line, `[ Scan ] [ Defaults ] [ Cancel ]`, status line with the
cancel hint) matches §2 at 80×24 and 160×45; c16 and `none` carry no colour-only cue; the
Ran card Params line and secret masking follow §3; the Apprentice refusal reasons follow §6.

### Deferrals
- **QA-2642 pair strip, b-vs-a diff, step strip: must build.** It is the whole point of
  `[[check.pair]]` and of `original` steps (the baseline's decision 1 exists for it); without
  it the user cannot see why a pair or stored issue fired or which request planted the
  marker. Until it lands, `scanner.evidence_diff` must not be offered: a palette row whose
  only effect is a "not available yet" toast breaks "no hidden or dead actions". Hide it (or
  show it disabled with a reason) when the issue is not a pair.
- **QA-2645 Check card params block: must build** (Approval must bind to what is shown;
  §6). The commit says the held `run_check` shows its params; the block must be on the card
  itself, same format as the Ran card, before `[ Approve ]`.
- **QA-2646 tutorial items: must build** (tutorial gate): the checklist's step, tour, tip,
  practice, last-card row and the test. The tip and the diff-dependent practice may follow
  QA-2642 in the same item.
- **QA-2647 Parameters row in Rerun with changes…: must build.** Without it Rerun carries
  params but cannot change them (§3); small, reuses the form.
- **QA-2643 session-only memory: accept**, as a follow-up (per-project file); the form's
  `Forget remembered scan parameters` row must then say "this session".
- **QA-2644 name order: accept as a trivial fix**, but do it in this item if touched (declared
  order is the author's intent).

UX SIGN-OFF withheld until QA-2642, 2645, 2646 and 2647 are built.
