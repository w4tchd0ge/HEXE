---
title: Review what the Apprentice hands over
description: Approve or deny the Apprentice's sends, import its recipes, accept its notes and keep its threads in order.
sidebar:
  order: 52
---

You will go through what the Apprentice hands back (requests to send, checks to run, recipes, notes and refusals), approve or deny each one, and keep its conversation threads in order.

![The Apprentice lens, inbox view, in the example project: "No handoffs yet", with the lines that recipes, notes and requests the Apprentice hands over land here, that Ctrl+Shift+A opens the window, and that autonomous runs are in the palette's Tier 3 run panel. The views inbox, thread, activity, cage and memory are listed at the top.](../../assets/shots/tools-apprentice-inbox.svg)

Everything the agent hands over is a typed card that HEXE builds from the tool result, never from the model's text. Nothing on a card is imported, applied or sent until you press a key.

## Before you start

- The Apprentice started. See [Start the Apprentice](/docs/guides/tools/apprentice).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd>. The window shows the cards. <kbd>Up</kbd> and <kbd>Down</kbd> (or <kbd>k</kbd> and <kbd>j</kbd>) move between cards; <kbd>Left</kbd> and <kbd>Right</kbd> (or <kbd>h</kbd> and <kbd>l</kbd>) move the filled button; <kbd>Enter</kbd> presses it.
2. For a **send** or **check** card waiting for you, read the request, then press <kbd>y</kbd> to approve or <kbd>n</kbd> to deny. An approved send goes out through HEXE and is recorded in Traffic with the source `apprentice`.
3. For a **recipe** card (a Transmuter recipe the agent cooked), press <kbd>i</kbd> to import it (HEXE asks once), <kbd>c</kbd> to copy its share string, or <kbd>o</kbd> to open it in Transmuter.
4. For a **note** card: agent notes are born quarantined and marked as the Apprentice's. Press <kbd>a</kbd> to accept a note into the project, or <kbd>d</kbd> to discard it.
5. A **refusal** card tells you the scope cage dropped a request. It needs no answer.
6. Press <kbd>x</kbd> to delete a finished handoff. **Delete finished handoffs** in the command palette deletes all of them after asking.
7. For more room, press <kbd>z</kbd> in the window (<kbd>Alt</kbd>+<kbd>z</kbd> from the prompt line), or <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>a</kbd>, to open the Apprentice lens. Its views are `inbox`, `thread`, `activity`, `cage` and `memory`; <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd> and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>Right</kbd> and <kbd>Alt</kbd>+<kbd>Left</kbd>) step through them.
8. In `inbox`, press <kbd>Enter</kbd> to open a handoff, or <kbd>v</kbd> to peek at it in a window narrower than 100 columns. <kbd>Tab</kbd> moves between the list and the detail card, <kbd>Esc</kbd> goes back.

### Threads

The prompt line talks to a main thread. A task thread is a separate conversation in a tab beside it: run **Start an Apprentice task with the prompt** from the command palette. The prompt goes to the thread you are looking at. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>PageDown</kbd> and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>PageUp</kbd> to switch threads; **Close the Apprentice task**, **Delete the Apprentice task** and **Start a new main thread** are in the palette. `[apprentice] max_tasks` sets how many task threads may be open (default 2, 0 to 8, 0 turns tasks off). Threads are kept per project in `<project>/apprentice/threads/`.

## Result

Every card has an answer: sends approved or denied, recipes imported, notes accepted or discarded. The `activity` view lists the agent's tool calls, and the `cage` view counts what the scope cage dropped.

## Next

- [Connect a model to the Apprentice](/docs/guides/tools/apprentice-setup)
- [Start the Apprentice](/docs/guides/tools/apprentice)

<!-- covers: apprentice.handoff-cards, apprentice.approve-send, apprentice.recipe-card, apprentice.notes, apprentice.clear-finished, apprentice.lens, apprentice.lens.inbox, apprentice.threads -->
