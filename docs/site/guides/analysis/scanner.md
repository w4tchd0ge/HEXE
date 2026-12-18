---
title: Run a scan
description: Scan one insertion point of a request with a check, then read the scan task and its issues.
sidebar:
  order: 10
---

You will run one active check against one parameter of a recorded request, then read the scan task, the issue it raised and the evidence behind it.

![The Scanner after a scan: Scan tasks lists task 1, Reflected input on the q parameter, 4 of 40 requests and 1 INFO issue; Issues lists four passive issues and the new active one; the Ran card below shows the request, point, check and target.](../../assets/shots/an-scan-3.svg)

A scan in HEXE is always one check at one insertion point. There is no scan form to fill in before a first scan: you pick the point in the request, then the check, and the scan starts at once. Passive checks need no action at all: they read the traffic as it is recorded (see [Passive checks](/docs/guides/analysis/passive-checks)).

## Before you start

- A recorded request in Traffic, Recast or a Proxy detail. The [example project](/docs/guides/workspace/example-project) has twenty.
- The target in scope. See [Scope](/docs/guides/proxy/scope).

## Steps

1. Select a request in Traffic. In the example project, select row 6, `GET /search?q=hexe&sort=name&page=1`.
2. Press <kbd>F9</kbd> (or <kbd>Alt</kbd>+<kbd>G</kbd>). Insertion mode starts: every place HEXE can put a test value (path segments, query, form and multipart values, JSON leaves, cookies, header values, the Host header) is drawn as an overlay. The status line reads `INSERTION 1/9 path.segment`.
3. Press <kbd>Tab</kbd> to move to the next point (<kbd>Shift</kbd>+<kbd>Tab</kbd> goes back, <kbd>↓</kbd> and <kbd>↑</kbd> jump to the nearest point on the next or previous line). You can also click a point. Stop on `param.value q=hexe`.

   ![Insertion mode on request 6: the q parameter is the hot point; the bottom line reads param.value q=hexe 2/9 and the status line lists Tab next, Enter checks, s repeat, m mark, Esc leave.](../../assets/shots/an-scan-1.svg)
   *The hot point is the `q` query value, point 2 of 9.*

4. Press <kbd>Enter</kbd> (or <kbd>Space</kbd>). A menu opens, titled `param.value · 12 checks match`. It holds the saved Casts and a `Checks for param.value` submenu with only the checks that fit this kind of point, most severe first.
5. Open `Checks for param.value` and choose `Reflected input`. The scan starts in the background, insertion mode ends, and a toast says `Scanning…` with the key that shows the results.

   ![The checks menu for the q parameter: the submenu lists twelve checks with their severity, from Time-based blind injection (template), high, down to Unhandled boundary input (server error), info.](../../assets/shots/an-scan-2.svg)
   *Only checks whose contexts match the point are offered.*

6. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> (or <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd>) to go to the Scanner, the `scans` view of the Jobs lens. The task is in `Scan tasks`; when it ends the `Ran · #1` card below it shows what ran.
7. Press <kbd>Enter</kbd> on the task (or double-click it). HEXE opens the issue it raised in `Issue detail`, scrolled to the matched bytes, with the payload on the last line.

   ![Issue detail for the active Reflected input issue: the response line Results for hexe followed by the test marker is highlighted, and the last line shows the payload.](../../assets/shots/an-scan-4.svg)
   *The evidence: the marker came back unencoded in the response body.*

8. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> (or <kbd>Alt</kbd>+<kbd>F</kbd>) on the issue to turn it into a finding. See [Findings](/docs/guides/analysis/findings).

## Read the scan tasks

The `Scan tasks` pane has the columns `#`, `Check`, `Point`, `Requests` (sent of the budget, for example `4/40`), `Issues` and a state. Its title counts running tasks (`Scan tasks · 1 running`). A task the Apprentice started carries an `Apprentice` mark. The states you can see:

| State | Meaning |
|---|---|
| running | Probes are still being sent. |
| issue (for example `1 INFO`) or clean | The check finished; it found something, or nothing. |
| `Scan refused` | The scope check refused the target. |
| `Inconclusive` | The check could not decide; the Ran card says why and what to change. |
| `Not applicable` | The check does not apply to this point. |
| `Cancelled` | You cancelled it. Probes already sent stay in history. |
| `Interrupted` | HEXE was closed while it ran. |

The `Ran · #n` card lists Result, Request, Point, Check, Recipe, Max requests, Calibrate (with the number of control samples), Shared cookies, Target, Started by and, for a rerun, Rerun of.

Each check has a request budget (`Max requests`): 200 when the check sets none, between 4 and 40 for the built-in checks. Calibration sends up to 8 control samples first, so the check can tell a real change from normal variation. There is no scanner-wide rate or concurrency setting.

Tasks are saved in the project (`<project>/scanner/tasks.jsonl`) with a copy of the base request up to 1 MiB, so they survive a restart. HEXE keeps the last 200 tasks.

Keys in the Scan tasks pane:

| Key | Action |
|---|---|
| <kbd>Enter</kbd> | Open the scan detail |
| <kbd>r</kbd> | Rerun the task as it was (scope is checked again) |
| <kbd>Shift</kbd>+<kbd>R</kbd> | Rerun with changes… |
| <kbd>t</kbd> | Open the task's own probes in Traffic (filter `scan:<id>`); on an issue, its evidence row is selected |
| <kbd>Delete</kbd> | Cancel the running scan, after a confirm (`Cancel scan "name"?`) |
| <kbd>x</kbd> | Clear finished scans and their active issues (passive issues and running tasks stay) |
| <kbd>m</kbd> | Mark the row as A, then another as B, to compare them in Scry (<kbd>Ctrl</kbd>+<kbd>F12</kbd>) |
| <kbd>Ctrl</kbd>+<kbd>R</kbd>, <kbd>Ctrl</kbd>+<kbd>I</kbd> | Send the task's base request, or an issue's probe with its payload in place, to Recast or Ritual. Nothing is sent. |

`Go to the scan it reran` (command palette, task menu) jumps from a rerun to its first run.

## Rerun with changes

<kbd>Shift</kbd>+<kbd>R</kbd> opens `Rerun scan` on a copy of the task. Change the `Check`, `Point` or `Recipe` from their lists, `Max requests` (up to 1000), `Calibrate`, `Shared cookies` or the `Target` (the form shows its scope state live). Changed fields are marked with the old value. `[ Run ]` runs the changed copy, `[ Run as it was ]` ignores the changes. The first run stays listed.

![The Rerun scan form over the Scanner: Check Reflected input, Point param.value q = hexe, Recipe none, Max requests 40, Calibrate on with 2 control samples, Shared cookies on, Target in scope, and the buttons Run, Run as it was, Cancel.](../../assets/shots/an-scan-rerun.svg)

## Read the issues

The `Issues` pane has one row per flaw, not one per request:

| Column | Meaning |
|---|---|
| `sev` | `CRIT`, `HIGH`, `MED`, `LOW` or `INFO` |
| `conf` | Confidence from 0 to 100. Check descriptions call 90 and above certain, 60 to 89 firm, below 60 tentative. |
| `src` | `A` / `act` / `active` for a scan, `P` / `pas` / `passive` for a passive check (the width of the pane decides the word) |
| `×` | How often it was seen: `·` for once, up to `99+` |
| `check`, `target`, `point` | What found it, where |

Rows are sorted by severity, then confidence, then first seen. HEXE merges repeats: the same check on the same scheme, host, port, method, path template and point counts as one issue, and a repeat (from a rerun, another task or passive traffic) adds an occurrence. The highest severity and confidence win. Issues are saved in `<project>/scanner/issues.jsonl`.

In `Issue detail`, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd> (or <kbd>Alt</kbd>+<kbd>→</kbd>) and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>←</kbd>) switch between request and response. The last line shows the payload, or the check's `verify · …` hint on how to confirm the issue by hand.

## Other ways to start a scan

- <kbd>s</kbd> in insertion mode repeats the last check on the hot point (the first time it opens the menu).
- The menu's last row, `Transmute with recipe…`, arms a saved Transmuter recipe: every payload of the next quick scans passes through it first. If the payloads cannot take the recipe, the row says why.
- `Quick Cast… (fuzz or scan the selection)` (command palette, editor context menu, <kbd>Space</kbd> menu <kbd>z</kbd>) scans a free selection or the caret position: it offers the checks for the selection's context, or every loaded active check when none matches. See [Quick Cast](/docs/guides/requests/quick-cast).

:::caution[Experimental]
Marking points is not finished. What works today: <kbd>m</kbd> in insertion mode marks or unmarks the hot point and <kbd>x</kbd> clears the marks; the marks are drawn and counted (`N marked (no scan-all yet)`). A scan still runs on the hot point only.
:::

## Scope

HEXE checks scope before a scan and again on every probe. A target in scope runs. An excluded target is refused with a toast. A target out of scope asks first while manual enforcement is on (`[scope] manual_enforcement = true`, Settings › Scope): `[ Send once ]` runs the scan widened by exactly that target, `[ Turn enforcement off ]` stops asking, `[ Cancel ]` (the default) does nothing. The same question guards single Recast casts. While enforcement is off, a muted marker shows on the Recast bar and the status line.

## Result

The Scanner lists your task with its request count and state, and the issue it raised sits in `Issues` with `A` in the source column, next to the passive issues the recorded traffic already produced.

## Next

- [Active checks](/docs/guides/analysis/active-checks): what each check looks for.
- [Findings](/docs/guides/analysis/findings): turn an issue into a finding for the report.

<!-- covers: scanner.show, scanner.insertion.*, scanner.start.*, scanner.scope_gate, scanner.tasks.*, scanner.issues.list, scanner.issues.severity_confidence, scanner.issues.dedup, scanner.issue.detail, scanner.issue.views, scanner.issue.send_to, scanner.scry_marks, scanner.limits.budget, scope.manual_enforcement -->
