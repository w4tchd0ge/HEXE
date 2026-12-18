---
title: Start the Apprentice
description: Start HEXE's local-first assistant at the tier you choose, ask it about your project and see what it reads and sends.
sidebar:
  order: 50
---

You will start the Apprentice, HEXE's local-first assistant, at the tier you choose, ask it a question about your project, and know what it can read, what it can send and where its traffic shows up.

![The Apprentice window over Traffic in the example project, marked "off · local". It says the Apprentice is off, that it lets an MCP client or a local model read this project and hand work back, that it is read-only and local by default with nothing sent to any target, that Start starts it at Tier 1, that Tier 2 is started from the palette only and Tier 3 from the Tier 3 run panel. The prompt line at the bottom says how to start it.](../../assets/shots/tools-apprentice-window.svg)

The Apprentice is off until you start it. It can work two ways, and you can use both: an MCP client of your choice (another LLM application) connects to HEXE, or HEXE calls a model you configure and you type questions in the window's prompt line. Either way, the agent reads the project only through HEXE's tools, and everything it hands back waits for a key press from you.

## Before you start

- Your own project. The example project refuses to start the Apprentice (`The Apprentice is unavailable in the example project`); its window and lens only show their off states.
- For the prompt line: a model configured. See [Connect a model to the Apprentice](/docs/guides/tools/apprentice-setup). An MCP client needs nothing more.

## Steps

1. Choose a tier. Each tier adds to the one before:

   | Tier | Shown as | What the agent can do |
   |---|---|---|
   | 1 | `Tier 1 read-only` | Read the project through bounded digests (never raw history bytes): `query_history`, `get_entity`, `list_insertion_points`, read Oracle, Canary and scanner state; write quarantined notes (`add_note`); propose Transmuter recipes (`cook_recipe`) and casts (`propose_cast`). It touches the target zero times. |
   | 2 | `Tier 2 scope-caged send` | Also `send_request` and `run_check`, against hosts in your scope only. |
   | 3 | Tier 3 run | An autonomous run toward goals you set. Experimental: see [Tier 3 runs](/docs/guides/tools/apprentice-tier3). |

2. To start at Tier 1, press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> to open the window and click **[ Start ]**, or run **Start the Apprentice (Tier 1, read-only)** from the command palette. There is no default key.
3. To start at Tier 2, run **Start the Apprentice (Tier 2, scope-caged send)** from the command palette. It is never on a key. Every time, HEXE asks **Start the Apprentice at Tier 2?** ("It can send requests to in-scope hosts."), with **Cancel** selected: press <kbd>y</kbd> or choose **Start at Tier 2**. <kbd>Enter</kbd> or <kbd>Esc</kbd> cancels.
4. Connect an MCP client, if you use one, to `127.0.0.1:8072`. HEXE serves MCP (JSON-RPC 2.0, one message per line; `initialize`, `tools/list`, `tools/call`, `ping`) as server `hexe-apprentice`, on the loopback address only; the port has no setting. `tools/list` returns the tools of the running tier.
5. To ask the built-in model, open the window (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd>), type your question in the prompt line and press <kbd>Enter</kbd>. <kbd>Shift</kbd>+<kbd>Enter</kbd> (or <kbd>Alt</kbd>+<kbd>Enter</kbd>) adds a line; <kbd>Up</kbd> and <kbd>Down</kbd> recall earlier prompts.
6. Choose what the question is about with the window's `about` line (click it, or run **Attach the selection**, **Attach the request only** or **Attach nothing** from the command palette).
7. Press <kbd>Esc</kbd> to stop an answer while it runs (or click **[ Stop ]**). <kbd>Esc</kbd> again hides the window. Hiding the window denies every send that is still waiting for you.
8. To stop the Apprentice from anywhere, press <kbd>Shift</kbd>+<kbd>F9</kbd>. It halts the MCP server and any run at once.

## Result

The status bar shows a chip with the Apprentice's tier and state while it runs; click it to open the window. What the agent hands over appears as cards in the window. See [Review what the Apprentice hands over](/docs/guides/tools/apprentice-handoffs).

What the Apprentice can and cannot reach:

- **The scope cage.** At Tier 2 and 3, every request the agent wants to send is checked against your project scope in code and dropped before it leaves your machine if it is out of scope, whatever the model says and whatever `confirm` is set to. Dropped requests appear as refusal cards and in the Apprentice lens's `cage` view.
- **Your approval.** By default every in-scope request that changes something, and every `run_check`, waits for you to press <kbd>y</kbd> (approve) or <kbd>n</kbd> (deny). See [Connect a model to the Apprentice](/docs/guides/tools/apprentice-setup) for the `confirm` setting.
- **Where its traffic is tagged.** Every request the Apprentice sends is recorded in Traffic with the source `apprentice` (the exchange title reads `#<n> · apprentice · <time>`), so you can tell it from your own proxy and Recast traffic and filter it.
- **Local first.** A model endpoint has no default. A model on another machine is refused unless you allow it, and then HEXE asks once per session before anything is uploaded.

![The Apprentice lens, cage view, in the example project: tier off, no tools while off, the tools it gets when started (query_history, get_entity, list_insertion_points, add_note, cook_recipe, propose_cast and 5 more), the scope include rule for 127.0.0.1 port 9000, and "Dropped 0".](../../assets/shots/tools-apprentice-cage.svg)

## Next

- [Review what the Apprentice hands over](/docs/guides/tools/apprentice-handoffs)
- [Connect a model to the Apprentice](/docs/guides/tools/apprentice-setup)
- [Tier 3 runs](/docs/guides/tools/apprentice-tier3)

<!-- covers: apprentice.window, apprentice.start-tier1, apprentice.start-tier2, apprentice.halt, apprentice.mcp-server, apprentice.tools.tier1, apprentice.tools.tier2, apprentice.cage, apprentice.prompt, apprentice.prompt.stop, apprentice.prompt.attach, apprentice.status-chip -->
