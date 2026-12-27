---
title: Record a finding
description: Create a finding from a request or a scan issue, fill in its detail and evidence, then export it.
sidebar:
  order: 40
---

You will turn a request or a scan issue into a finding, set its status, severity and text, check its evidence and export it for your report.

![The Findings lens: the list shows F-1, Low, Draft, Error text in a response; the Detail pane shows its title, status chips with Draft selected, severity chips with Low selected, CVSS not set, the asset, the tags disclosure and passive, the description, remediation and one exchange of evidence.](../../assets/shots/an-findings-detail.svg)

Findings are the project's own record of what you have confirmed. They are kept in the project database (`<project>/history.sqlite`) together with the bytes of their evidence, so they stay even when you delete the history rows they came from.

## Steps

1. Select the request that shows the problem, anywhere: a Traffic row, a Recast request, an issue in the Scanner, a Canary hit, a node in the Map. To point at the exact bytes, select them in the message first.
2. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> (or <kbd>Alt</kbd>+<kbd>F</kbd>), `Create finding from this`. You stay where you are; a toast says `Created F-1 · …`. The exchange is pinned as evidence, the title is prefilled (`GET /login` for a request), the target becomes the asset and your selection becomes the first highlight. From a scan issue, the title, severity, tags, description and remediation come from the check.
3. Press <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> to go to Findings. The list stands on the left bar, the worst findings first; the new one is selected and its page is open.
4. On the page, decide: `Confirm`, `Not real`, `Retest` or `Fixed`. Click into `Note` and write what you saw; it saves itself. Under `Places` you see every request of the finding with the lines that prove it.
5. Press `Details…` for the rare fields, then move to a row (<kbd>Esc</kbd> returns to the page):
   - `Title`: <kbd>Enter</kbd> edits it inline, <kbd>Enter</kbd> saves.
   - `Status`: <kbd>←</kbd> / <kbd>→</kbd> step through `New`, `Confirmed`, `Not real`, `Fixed`, `Retest`; <kbd>s</kbd> opens the status menu.
   - `Severity`: <kbd>←</kbd> / <kbd>→</kbd> step through `None`, `Info`, `Low`, `Medium`, `High`, `Critical`.
   - `CVSS 4.0`: <kbd>Enter</kbd> opens the metric pickers (see below).
   - `Asset`, `+ add asset`, `+ add reference`: <kbd>Enter</kbd> edits or adds one, <kbd>Delete</kbd> removes it.
   - `Tags`: <kbd>Enter</kbd> edits them.
   - `Description`, `Risk`, `Remediation`: <kbd>Enter</kbd> opens the Markdown text in the Viewer below. <kbd>Ctrl</kbd>+<kbd>E</kbd> opens it in your external editor (`$EDITOR`) instead. <kbd>Ctrl</kbd>+<kbd>S</kbd> saves; leaving the field saves too.
6. Move to the `Evidence` row and press <kbd>Enter</kbd>. The pinned exchange opens read-only with its highlights drawn over it. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd> (or <kbd>Alt</kbd>+<kbd>→</kbd>) shows the response, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>←</kbd>) the request.

   ![The evidence of F-1 opened below the Detail pane on its Response side: HTTP/1.1 500 Internal Server Error and the start of a stack trace from the demo shop.](../../assets/shots/an-findings-evidence.svg)
   *The evidence pane: the finding's exchange, switched to the response.*

7. Press `Copy as Markdown` on the page to take one finding along, or run `Export findings…` from the command palette or the list's menu. Choose the format and options, then press <kbd>Enter</kbd>.

   ![The Export findings dialog: Format Markdown, Findings All 1, Status draft, conf, fixed and retest selected and fp not, Evidence included, Redact on, Path ~/hexe-findings.md, and the Export and Cancel buttons.](../../assets/shots/an-findings-export.svg)
   *Export: one Markdown file, what is not real is left out by default.*

Every edit saves as you make it. Only the Markdown text in the Viewer waits for <kbd>Ctrl</kbd>+<kbd>S</kbd> or for you to leave it; elsewhere <kbd>Ctrl</kbd>+<kbd>S</kbd> says `Nothing to save · edits save as you go`.

## The list

The list is on the left bar, grouped by severity; `← Places` puts the bar's own places back. A row shows the title (bold while the finding is new), `2×` when it was seen at more than one place, and its state: `new`, `✓` confirmed, `fixed` or `retest`. Findings that are not real are left out; the last line counts them and `show` lists them. On a terminal under 100 columns the list and the page take turns: <kbd>Enter</kbd> opens, <kbd>Esc</kbd> returns.

- `Filter` and `Sort` are in the list's right-click menu and in the command palette; several filters can be on at once. <kbd>Shift</kbd>+<kbd>S</kbd> reverses the sort.
- Press <kbd>/</kbd> to filter by text in the title, description, note and tags. `host:` and `tag:` terms narrow it further.
- Press <kbd>x</kbd> to clear every filter.
- Press <kbd>n</kbd> in the list (or <kbd>Ctrl</kbd>+<kbd>N</kbd> anywhere in Findings) for a blank finding titled `New finding`.
- Press <kbd>Delete</kbd> to delete the selected finding. HEXE asks `Delete F-n?`: its evidence and pinned bytes go for good.

## CVSS 4.0

<kbd>Enter</kbd> on the `CVSS 4.0` row opens the Base and Threat metrics; the `more` row adds Environmental and Supplemental. Each metric changes with <kbd>←</kbd> / <kbd>→</kbd> or a click. The pickers start from an all-None vector as a preview that writes nothing until you pick a value. A typed vector is checked (`Bad CVSS vector`). <kbd>Delete</kbd> clears the vector. While a vector is set, the severity follows its score; to set the severity by hand, clear the vector first.

## Evidence

- Add the selected request as evidence to an existing finding with `Add as evidence to finding` (context menu or command palette): a picker lists up to 12 findings, and a toast says `Added to F-n`.
- On an evidence row, <kbd>Ctrl</kbd>+<kbd>R</kbd> sends its request to Recast, <kbd>Ctrl</kbd>+<kbd>I</kbd> to Ritual, `Send to Scry` to Scry. Nothing is sent.
- `Show evidence in Traffic` (row menu) selects the exchange's row in Traffic; from the list it uses the finding's first exchange. Evidence pinned from bytes alone says `Pinned without a history row`.
- <kbd>Delete</kbd> on an evidence row removes it after a confirm (`Remove this evidence?`).
- A finding holds up to 200 evidence items; a message over 32 MiB is kept as its first 32 MiB and marked `truncated`.

:::caution[Experimental]
Not every kind of evidence can be added yet. What works today: HEXE adds exchanges and job runs as evidence. Notes and attachments are shown when they come in through a JSON import (an attachment as its metadata only), but you cannot add a note, attach a file or add a highlight after the finding exists.
:::

## Duplicates and conflicts

When you create or open a finding, or change its title, assets or references, HEXE looks for possible duplicates: the same host and CWE, or a similar title. The page names the closest one (`Looks like F-n`); up to three hints show at the top of Details (`+ n more` lists the rest). On a hint:

- <kbd>Enter</kbd> opens that finding (filters are cleared: `Showing F-n · filters cleared`).
- <kbd>m</kbd> merges: `Merge evidence into F-n?` copies this finding's evidence into the other, then HEXE offers `Delete F-n now?` (Cancel is the default). Only evidence is copied.
- <kbd>Delete</kbd> dismisses the pair for good (`Don't suggest F-n again`).

The title similarity threshold is `[findings] duplicate_title_similarity` (0.0 to 1.0, default 0.75; Settings › Findings).

A note that could not be saved says `not saved` over its text and stays there; `Try again` repeats it. When it was changed elsewhere meanwhile, choose `Keep mine` or `Take theirs`.

If a save is based on an older version of the finding (it changed elsewhere meanwhile), HEXE reloads it and says so in a notice; nothing is overwritten. You can dismiss the notice.

## Export and import

| Format | Default path | Notes |
|---|---|---|
| `Markdown` | `~/hexe-findings.md` | One file; each message shows its first 64 KiB. |
| `Markdown folder` | `~/hexe-findings` | One file per finding. |
| `JSON` | `~/hexe-findings.json` | Schema `hexe.findings/v1`, evidence bytes in base64. |

The options: which findings (`All`, `Filtered`, `Selected`), which statuses (all but `Not real` by default), whether to include evidence, and whether to mask credential headers (`authorization`, `proxy-authorization`, `cookie`, `set-cookie`, `x-api-key`, `api-key`, `x-auth-token`; on for Markdown, off for JSON until you switch it on). `~` in the path expands. HEXE asks before it replaces a file, and writes files readable by you only.

`Import findings…` (command palette or list menu) reads a `hexe.findings/v1` JSON file: all of it or nothing. It refuses finding numbers the project already has. A toast says `Imported N findings`.

From a finding, <kbd>.</kbd> opens the pivot menu: see [Map](/docs/guides/analysis/map).

## Result

The finding is in the list with its status and severity, its evidence opens on the bytes that prove it, and the export file is on disk.

## Next

- [Map](/docs/guides/analysis/map): see the finding next to the host and path it belongs to.
- [Canary](/docs/guides/analysis/canary): follow your own input through the application.

<!-- covers: findings.show, findings.create_from, findings.add_evidence, findings.new, findings.list.*, findings.detail.*, findings.show_in_traffic, findings.delete, findings.conflict_notice, findings.duplicates.*, findings.export.*, findings.import.json, findings.pivot, findings.config.similarity, findings.storage, scanner.issue.to_finding -->
