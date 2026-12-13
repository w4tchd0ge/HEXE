# Scanner out-of-band checks: late hits, the `oast` profile, misses, smtp [SC3]

Spec for the UI side of SC3 (`docs/design/scanner-checks-plan.md` §3 SC3, §6; engine baseline
`docs/design/scanner-checks-sc3-baseline.md`, open question 5). Extends `scanner-issues.md`
(the Issues list, SC2) and `menu-layout.md` §5.1 (Scan tasks). Chords: **none chosen**; every
key is an `{action.id}` placeholder; the two new actions are listed in §8 and
`keybindings.md` §3.11. Under the lens shell the tool is **Jobs › `scans`**; classic keeps the
`Scanner` tab. Both shells get everything here; only widths differ. The tool the user knows is
**Oracle**; "OAST" appears only in the profile name and config keys.

## 1. Words the user sees

- **late**: the Oracle interaction arrived after the check stopped waiting
  (`oast_wait_secs`), so the scan had already ended. HEXE kept listening and it reopened the
  task. Never "delayed" or "async" (one word, everywhere).
- **no reply**: the Oracle saw nothing for the probe. It does **not** mean safe.
- The smtp channel is spelled `smtp`; dns and http as today.

## 2. Late hits

### 2.1 In Scan tasks
- A finished task whose out-of-band check is **still listening** reads
  `done · listening 2m` (muted; `text_muted`, glyph `…`), not plain `done`. The countdown is
  the remaining listen time (cap: the check's late window, default 10 min). It is shown only
  for out-of-band checks, so ordinary tasks look as before.
- A task whose probe got no reply in the window reads `? inconclusive` (existing §7 rule,
  never `ok`/clean) **while it listens**: `? inconclusive · listening 2m`. When the window
  closes with nothing, it stays `? inconclusive` and the card says `Listen window closed`.
- When a late hit arrives, the task **reopens**: state becomes `matched` (as any task with
  issues), the Issues column reads the count, and the row carries the chip `late` (`warn`,
  word + `!`: `! late`, so `color = "none"` and 16 colours carry it by the word, never by
  colour alone). The task keeps its original end time; the row gets `late +4m` (time after
  the end) in the time column.
- The reopen is **quiet on screen, loud in the status line**: one toast, once per issue:
  `Late hit · <check> on <target> · 4 min after the scan ended  <scanner.open_late key>`.
  The selection and scroll never move. If the Scanner is not on screen the status-line chip
  `scan: 1 late` stays until the issue is opened (click or `{scanner.open_late}`).
- The toast is **not** shown during the tutorial; the chip is.

### 2.2 In the Issues list
- A late issue is an ordinary row (`IssueBook` key unchanged) with `late` appended to its
  source chip: `act` becomes `act·late` (classic 80×24: `A!`, legend `late` in the pane
  title: `source: all · 1 late`). Severity and confidence are the check's own; a late hit
  never lowers or raises them.
- An occurrence child row reads `#txn · task #N · conf · <label> · late +4m`.
- Ordering unchanged (§1 of scanner-issues). A row with **only** late occurrences is not
  pinned; the chip is the signal.
- Filter: `scanner.source_next` cycles unchanged; there is no `late` filter in SC3 (see open
  point 3).

### 2.3 In the detail (the Ran card)
```
Ran  rendered-fetch · param.value comment · task #7 · 4 requests
Result  Matched · late · the Oracle was called 4 min 12 s after the scan ended
Evidence  dns  a1b2c3.oast.test  from 203.0.113.9   +4m12s
          http GET /a1b2c3                            +4m12s
          Probe #31 (the request that carried the label)   <scanner.open_traffic key>
```
- The verdict line says `late` and the gap; the interaction is shown with its **time after
  the probe**, so the user sees why it was not in-window.
- Evidence rows open the Oracle interaction (`{scanner.open_oracle}`, also a click on the
  row), which selects it in Oracle. The probe row opens the exchange as any evidence does.
- Honest caveat line (muted), always present on a late card: `Another request or a person may
  have fetched it. Late hits are leads.` (matches the checks' certain/firm grading; the card
  does not invent a lower confidence).
- A late hit whose task was **deleted** is dropped silently (engine rule); no toast, no row.

### 2.4 Themes and sizes
- 16-colour and `none`: `late` is the word plus `!`; `warn` is the only colour and is never
  the only carrier. The `listening` suffix uses `…` and the word. The focused row cue is the
  reverse bar already settled (SC2 re-judge): one reverse bar, the unfocused list keeps `▸`.
- **80×24:** the chip drops to `!` in the tasks list, with the word `late` in the title
  (`Scan tasks (3) · 1 late`); the time-after goes to the card. The `listening 2m` suffix
  sheds after the Issues column, never the state word.
- **≥ 150 lens:** the rail's Jobs block adds `late 1` after `passive 5 · active 2`.
- **200×60:** spelled-out `late +4m12s` in the occurrence rows.

## 3. The `oast` profile and when there is no backend

- The profile appears in the profile list (Run profile…, quick-scan menu) **only when an
  Oracle backend is configured and reachable-checked at startup** (config present; a failed
  ping shows it `disabled`, see below). Entries: `oast · 3 checks · needs Oracle`.
  Members: `oob-interaction`, `external-interaction`, `canary-oracle`. Intrusive members
  (`rendered-fetch`, `mail-interaction`) and `blind-injection-oast` (has a time member) are
  **not** in it; each is run alone and carries its own confirm.
- **No backend configured:** the profile is **not listed** (a hidden entry is a dead end).
  Where the user would look, one line teaches the way in:
  - the profile picker's last row, muted: `oast: needs an Oracle backend · <settings.oracle key>`
    (a click target that opens Settings › Oracle);
  - an out-of-band check picked from the insertion dropdown stays **listed but disabled**:
    `external-interaction · needs Oracle` with the same click target (not hidden: the
    dropdown join shows what exists);
  - running it anyway (palette, share string) is refused **before any request** with a
    toast: `Needs an Oracle backend: nothing was sent. <settings.oracle key>`.
- **Backend configured but down:** the profile is listed and runs; the tasks end
  `? inconclusive` with `Oracle unreachable: probes were sent, nothing could be checked`
  (see §4). It is never silently skipped.
- Settings › Oracle gets a muted line `Out-of-band scanner checks: on` / `off · needs a
  backend`, so the state is readable where it is set. Late listening is part of the same
  backend and needs no second switch.

## 4. Inconclusive misses (never clean)

An out-of-band task with no hit ends `? inconclusive`, never `done`. Ran-card verdicts:

| Reason | Verdict line |
|---|---|
| no reply in the window | `Inconclusive · the Oracle saw nothing for N probes in 10 s. This does not mean the target is safe: it may fetch later (HEXE keeps listening for 10 min), or not call out at all.` |
| Oracle down mid-scan | `Inconclusive · the Oracle could not be reached while waiting. Nothing was ruled out. <scanner.rerun key> when it is back.` |
| label not at the point | not user-visible (engine trap) |
| dns hit before the probe | `The Oracle saw this name before the probe was sent (a resolver pre-fetch), so it was not counted.` as a muted second line |

- Glyph `?` + the word `inconclusive`; colour `warn`; the Issues column reads `–` (§7
  of scanner-issues). While listening the word `listening` follows (§2.1).
- Copy never says `clean`, `no issues`, `passed`, or `not vulnerable` for an OAST task. The
  `listening` state ends only after the late window; an ended window then reads
  `Listen window closed · nothing arrived`.

## 5. The smtp channel in evidence

- Evidence rows show the channel word first: `dns`, `http`, `smtp`. An smtp row reads
  `smtp  RCPT TO:<a1b2c3@oast.test>  from 203.0.113.25  +2s`; the envelope sender and the
  first line of the body are shown (bounded, 200 cells, secrets masked); the full message is
  one `{scanner.open_oracle}` away. The text is escaped like any traffic (control and bidi
  made visible).
- `mail-interaction` is **intrusive** (sends mail through the target): off unless the user
  has switched on intrusive checks, and then still confirmed (`Send mail through the target?
  Run on <target>`, Cancel default, the existing confirm). Not in the `oast` profile.
- The DNS-MX-only case is **shown, not hidden**: `low · tentative` with the line
  `The address resolved, no mail arrived.` so the user can tell it from an smtp hit.
- Channel words are plain text, so 16 colours and `none` lose nothing.

## 6. Empty and edge states

| Where | Copy |
|---|---|
| Issues list, Oracle configured, nothing yet | existing SC2 rows, plus `Out-of-band checks listen for 10 min after a scan.` on the tasks pane when a task is listening |
| tasks pane, no backend, user opens quick-scan menu | the muted `oast: needs…` row of §3 |
| late issue whose probe row was pruned from history | the card says `The probe request is no longer in Traffic.`; evidence interactions remain |

## 7. Layout summary

| Surface | 80×24 | 120×40 / lens | 200×60 |
|---|---|---|---|
| task state | `?`/`!` glyph + word, suffix sheds | word + `listening 2m`, `! late +4m` | all spelled out |
| Issues chip | `A!` + title legend | `act·late` | `active · late` |
| Ran card | evidence one line per interaction | as spec | with `from` addresses and times |
| profile picker | `oast` row or the muted hint | same | same |

## 8. Actions and input (each an `Action`, palette-listed, none mouse-only)

| Action id | Does | Mouse |
|---|---|---|
| `scanner.open_late` | open the newest unseen late issue | click the toast or `scan: 1 late` chip |
| `scanner.open_oracle` | open the interaction under the evidence row in Oracle (`oast.*` tool) | click the evidence row; row menu |
| `settings.oracle` (existing destination action; if absent, `settings.show` focused on Oracle) | where the muted hints lead | click the hint |

Row context menu (Issues and evidence): add **Open interaction in Oracle**
(`scanner.open_oracle`), enabled only on rows with an interaction. Two new actions
(`scanner.open_late`, `scanner.open_oracle`) are added to `keybindings.md` §3.11 with
**no chord suggested** (palette, menus, toast and chip click reach them).

## 9. Honest limits (copy, not hidden)

- The listen window is bounded and stored with the task; after a restart a task still within
  its window resumes listening (the label is in the project), after the window it does not.
- A late hit proves the Oracle was called with that label, not who called it.
- Out-of-band checks send probes to the target even when nothing comes back; the confirm and
  scope rules are the ordinary ones.

## Open points (recommendation first)

1. **How long does HEXE keep listening?** Recommend the check's own wait x 60, capped at
   10 min, shown on the card and the task (`listening 2m`); configurable later.
2. **`late` as a chip on the existing source chip vs a new column.** Recommend the chip
   (`act·late`), no new column, so 80×24 keeps its columns.
3. **A `late` filter on the Issues list.** Recommend deferring; the chip, the toast and
   `scanner.open_late` cover it. Revisit if late hits are common.
4. **Show the profile greyed instead of hidden when there is no backend.** Plan says
   "offered only when configured": recommend hidden in the profile list plus the muted
   hint row, and **disabled-but-listed** only in the insertion dropdown (§3).
5. **Toast on a late hit during a tutorial chapter.** Recommend suppressed (chip only).
6. **Baseline Q1 (blind time member) and Q4 (rendered-fetch intrusive):** recommend
   `blind-injection-oast` stays outside the `oast` profile and `rendered-fetch` is
   intrusive, as the tests read them; the UI copy above assumes it.

## Review checklist
1. Obvious? State words `listening`, `late`, `inconclusive` and the muted hints (§2-4).
2. Keyboard = mouse: §8.
3. Hidden? Hint rows, disabled dropdown rows, palette and menus (§3, §8).
4. Consistent with SC2 chips, Ran card, §7 inconclusive rule, `warn` token only for state.
5. 80×24 / 200×60 / 16-colour / `none`: §2.4, §7.
6. Tutorial checklist: below.

## Tutorial checklist
- Main tutorial:  chapter 6 (Scan), after the Issues step (`row(issue)`), new optional card: `row(task)` · "This scan ended without a hit. It does not say 'clean': the target may call the Oracle later, and HEXE keeps listening. A late call reopens the scan." · Look (no completion action; `Next`). Only when an Oracle backend is configured in the demo project; otherwise the card is skipped. **Built as: none for now** (impl, SC3 UX round): the demo project has no Oracle backend, so the card would always be skipped, and chapter steps have no backend condition; the first-visit tour and the live tip carry the lesson.
- First visit:    **Built** (tour `scan-oast`, `when = "scan-oast"`: the Scanner shown with an out-of-band task listening or late). Scanner (Jobs › scans): the `listening` word · the `late` chip · the evidence row's channel (`dns`/`http`/`smtp`) and `{scanner.open_oracle}`
- Live tip:       first late hit while the Scanner is not on screen → `A scan you finished got a late reply from the Oracle. {scanner.open_late} opens it.` (harmless: navigation only; at most three showings; not during the tutorial)
- Practice:       none (a late hit needs a target that calls back; the demo shop does not)
- Last card/help: `scanner.open_oracle` — opens the Oracle interaction behind an out-of-band evidence row (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the build item adds the optional Look, the first-visit tour and the tip in the same item; the tutorial test must run with and without an Oracle backend)

## UX review (SC3)

Reviewed from the code and the `sc3_*` snapshots (no app run). Verdict: CHANGES REQUESTED.

Good: `listening Nm`, the `! late` word-plus-glyph chip, `inconclusive` keeping its verdict, the Ran-card caveat and Listen text, the toast keyed on `{scanner.open_late}` (no chord), smtp ordered `dns, http, smtp`, action ids registered without chords.

### Must-fix
1. **Tutorial checklist not built.** There are no tutorial steps in the data for SC3: the optional chapter 6 card, the Scanner first-visit tour, the live tip (`{scanner.open_late}`). The tutorial test cannot cover them. Build them, or amend the checklist to `none` with a reason.
2. **`listening` is invisible in the list at 120x30.** The tasks pane (58 cells) sheds the State column, so the row shows only `?` and the word appears on the Ran card alone. Spec §2.1 and the width table require `inconclusive · listening 2m` at 120. Shed Point or Requests before State/suffix, as the suffix width is already reserved for it.
3. **No `oast` profile or hint-row snapshot**, and no snapshot for 16-colour or `color = "none"`. The `oast` profile is not visible in the tui scanner code. Show the hidden profile and hint row, and pin them with snapshots.

### Should-fix
4. A late Ran card reads `Result  done · 2/10` where spec §2.3 says `Matched · late · …`. The task state should read `matched`.
5. The hint `Out-of-band checks listen for 10 min after a scan.` (spec §6, tasks pane while a task is listening) is not shown. Add it as a muted row.
6. The caveat wraps under the `Oracle` label with no hanging indent, and reuses the label. Indent the continuation lines and label the caveat `Note`.
7. The Issues empty state hard-codes `F9` (inherited from SC2). Make it a `{action.id}` placeholder.

### Nits
8. `sc3_listening_120x30` uses `<script>` as the point value, which `external-interaction`'s own precondition would refuse. Use a realistic value such as `q = widgets`, and the same in the late snapshots.
9. Add a 200x60 snapshot for the spelled-out `late +4m12s`.

### Tutorial checklist
Section above stands. Item 1 blocks sign-off.

UX CHANGES REQUESTED [SC3]

### Re-review (SC3 fix round)
- Item 2, 4, 5, 6, 8, 9 (ff294fa2): accepted from code; the hint row and `Matched · late` are pinned in `sc3_ux_tests.rs`.
- Item 7: accepted. `F9` comes from the live keymap placeholder, not a hard-coded chord.
- Item 3: **deferral accepted** for the `oast` profile hint (no profile picker exists to hold it). Keep it as a follow-up for the picker item. The 16-colour and `none` snapshots remain owed (should-fix).
- Item 1: chapter 6 card `none` is **accepted** (the demo has no Oracle). The live tip `LateHitElsewhere` is built (`tips.toml`, `app_live.rs`). The **first-visit Scanner tour is not built**, so the checklist is amended above: the First visit row now says deferred, and the card row says `none` (done). Needs a follow-up item before the checklist can read complete.

UX SIGN-OFF [SC3] with two follow-ups: the first-visit tour, and the 16-colour/`none` snapshots.
