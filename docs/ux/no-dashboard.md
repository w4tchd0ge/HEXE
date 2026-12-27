# No Dashboard: the way back, the waiting line and the messages

Status: built (phase 1), 2026-12-22. Design round `design/dashboard-layouts`,
layout C, picked by the user. The Dashboard tab was a stub: its tasks pane never
showed a task and its event log only a welcome text. What it stood for is now
where it is needed.

| Dashboard had | Now |
|---|---|
| a place to start | the project opens where it was left (§1) |
| "what is going on" | the waiting line, when there is something (§2) |
| Event log | the Messages panel, from any view (§3) |
| Tasks | Jobs |
| Welcome text, listen address, certificate | Traffic's empty state (§4) |

## 1. A project opens where it was left

- `left.json` in the project folder holds the view's name, when the last session
  began and ended, and the newest Oracle hit seen. The engine writes it off the UI
  thread, atomically. It is read once, bounded; a missing, damaged or newer file,
  or a view this build does not have, opens Traffic without a word.
- Restored: the lens and its view, or the tool. Not restored: selection, filter,
  scroll. Held and Ritual come back empty after a restart, so they open Traffic. A
  plugin tab opens Traffic (it may not be there next time).
- Opening runs the view's own navigation action. **It sends nothing and starts
  nothing** (architecture rule 9).
- The example project neither writes nor reads it.

## 2. The waiting line

One row under the top bar, over the full width. It takes a row of the layout, so
it covers nothing, and it never takes the focus.

```text
 Waiting for you   1 new finding   1 payload called back   2 jobs stopped               ✕     100 columns and more
 1 new finding   1 called back   2 stopped                                              ✕     under 100
 ← Recast 3   1 new finding   1 payload called back                                     ✕     after following a word
```

| Word | Counts | Leads to | Leaves when |
|---|---|---|---|
| new finding | finding drafts recorded before this start (not the Scanner's own issues) | Findings: its list, the newest of them selected | decided |
| payload called back | payloads whose Oracle hits arrived after the newest one seen, by arrival number, never by a clock | Signals, on the newest of these hits; the user's filter stays, and a toast says what it hides | the user has been there |
| job stopped | tools and scans of the last session its end stopped | Jobs › tools, or `scans` when only scans are left | the user has been at both; each is seen on its own |

- It is for coming back, not a permanent bar: hits and jobs of this session are
  never counted. Hits that arrived while HEXE was closed come with the first poll
  that works and are counted then.
- `new finding` is the word Findings has for a draft (`new_word!` in
  `tools/findings/actions.rs`, the one place to rename it). It opens the list at every
  width, also with the left bar hidden, and selects the finding the preview names. The
  user's filter stays: when it hides that finding, the one shown stays and a toast says
  `The filter hides 2 new findings · {findings.filter.clear} clears it`.
- Nothing is started again. The word opens the place; restarting is the user's
  press there.
- `✕` puts it away for the session; `{waiting.show}` brings it back.
- `←` names where the user was before the first word, in HEXE's own words (`Recast
  3`, never a tab's name, which a target can write).
- With the pointer on a word, the newest one's name shows at the end of the row if
  18 cells are free. It can be a target's text: escaped, cut, untrusted.
- It stays away while the first start's cards are on (safety note, Your setup and
  what it opens, tutorial offer), during the tutorial and in the example. A card
  reopened later, or left for the palette, does not keep it away.

## 3. The Messages panel

Every warning and error a toast says is also kept, in order, for this session only:
200 at most, 600 characters each; a repeat raises the count of the one above it.
Tokens, passwords, cookies and keys are masked before the text is kept; control
characters are escaped when drawn. The mask knows common forms, not every secret.

While some are unread, the status line starts with `✗ 3 messages` (`✗ 3` on a short
row; `!` when there are only warnings) in every view. A press opens the panel, a
sheet above the status line. Opening it counts as reading; one that comes in while
the list is scrolled down stays unread until the top shows. The selection stays on its
message.

- `↑ ↓ PgUp PgDn Home End` and the wheel move, `{editor.copy}` or `[Copy]` copies the
  selected one, `Esc`, a click outside or `✕` closes.
- `[Show log file]` names the log file written last and copies its path. Nothing is
  opened and no program is started. From the palette it opens the panel first.

## 4. Traffic with nothing in it

`No traffic yet`, the button `[ Open HEXE's browser ]`, `or point your own at
<listener>`, `certificate: <url>`, `CA file: <path>`. The browser starts only on the
press. While the proxy is stopped the lines say why and there is no button (on screen
or in the tree); the certificate's URL needs the proxy, so only its file is named.

## 5. What named the Dashboard

| Saved | Reads as |
|---|---|
| `tab.select.1` in a keymap | `messages.show`, silently |
| the tab key `dashboard` | `proxy` (Traffic) |
| `[layout.dashboard]` | read, ignored, no warning |
| tab slot 0 | empty for good: `tab.select.2` … `9` and plugin tabs keep their numbers |

The menu rows `Dashboard` are `Messages` (same letters, provisional) and, while
something waits, `What waits`.

## 6. Tree schema

```text
Region "Waiting"                                             #waiting          while the line shows
├─ Button "Back to <place>" {waiting.back navigation agent=read}      #back
├─ Button "new finding" = "1" {waiting.findings navigation agent=read}  #findings
│     description: the newest one's name (untrusted)
├─ Button "payload called back" = "1" {waiting.signals …}    #signals
├─ Button "jobs stopped" = "2" {waiting.jobs …}              #jobs
└─ Button "Close" {waiting.close secondary agent=never}      #close
Region "Messages"                                            #messages-panel   while the panel is open
├─ List of rows: the text (untrusted), its time and count
├─ Button "Show log file" {messages.show_log agent=never}
├─ Button "Copy" {messages.copy agent=never}
└─ Button "Close" {messages.close agent=never}
Status
└─ Button "Messages" = "3" {messages.show navigation agent=read}     #messages  while some are unread
Table (Traffic, empty)
└─ Button "Open HEXE's browser" {browser.launch primary agent=never}  #open-browser
```

Target-controlled: the previews and the messages' text. Nothing here that an agent
may do sends traffic, starts a program or changes the scope.

## 7. Actions

`messages.show`, `messages.show_log`, `messages.copy`, `messages.close`;
`waiting.show`, `waiting.back`, `waiting.findings`, `waiting.signals`,
`waiting.jobs`, `waiting.close`. All are in the palette. No new chord ships;
suggestions are in `keybindings.md` §3.11.

## 8. Open questions (built as the design recommends)

1. Always reopen where it was left, or only in some views? Built: always, but Held,
   Ritual and plugin tabs open Traffic.
2. Do warnings count, or errors only? Built: both.
3. The first start's cards come before the line. Built: "Your setup"
   (`first-run.md`) counts as one of them only at the first start.

## Tutorial checklist
- Main tutorial:  none (the line and the panel need a project that was left; both stay away during the tutorial)
- First visit:    none
- Live tip:       `waiting-line`: the line shows → "The line under the top bar says what waits here. Each word leads there." · `message-kept`: the session's first error or warning → "Errors and warnings are kept for this session: {messages.show}"
- Practice:       none
- Last card/help: `messages.show` — this session's errors and warnings; `waiting.show` — what waits
- Data and test:  `tips.toml`, `Moment::WaitingLine`, `Moment::MessageKept`; the tutorial test covers the data
