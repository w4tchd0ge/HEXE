---
title: Read messages and evidence
description: The brief view of a message, evidence panes with highlighted bytes, and how panes share space on small terminals.
sidebar:
  order: 100
---

You will read a request in the brief view, recognise an evidence pane, and know what happens to panes on a small terminal.

![Request 6 in the brief view: the start line GET /search?q=hexe&sort=name&page=1, the Cookie header, and one fold line +4 Host, User-Agent, Accept, Proxy-Connection; the response stays in its raw view.](../../assets/shots/an-brief.svg)

## Steps

1. Open an exchange, for example <kbd>Enter</kbd> on a Traffic row.
2. Click `brief` in the message pane's title. The pane shows the start line, the headers that matter, one fold line that names the headers it hides (`+4 Host · User-Agent · Accept · Proxy-Connection`) and the body.
3. Click `raw` to see every byte again.

The headers the brief view folds are listed in `config.toml` under `[ui] brief_fold_headers`. The Map card's request preview uses the same view.

## Evidence panes

Wherever HEXE shows a stored exchange as proof (a scan issue's `Issue detail`, a Canary `Hit detail`, a finding's evidence), the pane is read-only, opens scrolled to the bytes that matter and highlights them. You can move the caret, select and scroll as in any message pane, switch between request and response with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>→</kbd> / <kbd>Alt</kbd>+<kbd>←</kbd>), and send its request to Recast (<kbd>Ctrl</kbd>+<kbd>R</kbd>) or Ritual (<kbd>Ctrl</kbd>+<kbd>I</kbd>). See [Run a scan](/docs/guides/analysis/scanner) and [Track input with Canary](/docs/guides/analysis/canary) for examples.

## Decks on small terminals

Below 80 columns, or when stacked panes would get fewer than 4 rows each, HEXE puts panes into a deck: they share one slot, and their titles sit side by side in the border. Click a title to show that pane. <kbd>Tab</kbd> still visits every pane.

![Findings in a 70 by 20 terminal: the list at the top, and below it one slot whose header rule reads Detail · F-1 · v1 │ Description, showing the Detail pane.](../../assets/shots/an-deck.svg)
*Detail and Description share one slot; click Description to show it.*

## Result

You can switch a message between brief and raw, read an evidence pane, and reach every pane of a deck.

## Next

- [Record a finding](/docs/guides/analysis/findings)
- [Interface tour](/docs/get-started/interface-tour)

<!-- covers: display.* -->
