---
title: Run the Apprentice toward a goal (Tier 3)
description: Give the Apprentice goals and let it plan and work through them in an autonomous run, approving what it parks.
sidebar:
  order: 57
---

You will give the Apprentice one or more goals, start an autonomous Tier 3 run that plans and works toward them, and approve or deny the requests and tool runs it parks for you.

![The Tier 3 run panel over Traffic in the example project, marked "Tier 3 · off": the model endpoint is not configured (Settings › Apprentice sets it), the views Run, Plan, Activity, Facts, Coverage and Approvals, no goals queued (add one with Goal, then Start), facts 0, findings 0, coverage 0, and the Start and Goal buttons.](../../assets/shots/tools-apprentice-tier3.svg)

:::caution[Experimental]
This is not finished, and all its keys may still change. What works today: the panel, goals, an autonomous planner and worker run (one at a time, resumable from the project), parked approvals that fail closed, and the remote-model gate.
:::

## Before you start

- A model configured: **Model endpoint** and **Model** in Settings › Apprentice. See [Connect a model to the Apprentice](/docs/guides/tools/apprentice-setup).
- Your own project with a scope. The example project refuses to run Tier 3.

## Steps

1. Run **Tier 3 run panel** from the command palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>). The Apprentice window switches to the run panel.
2. Press <kbd>g</kbd> (or click **[ Goal ]**), type what the run should work toward and confirm. Add more goals the same way; <kbd>Shift</kbd>+<kbd>G</kbd> clears the queued goals.
3. Press <kbd>s</kbd> (or click **[ Start ]**). Nothing starts without a goal and a configured model. With a model on another machine, the run is refused unless **Allow remote** is on, and then HEXE asks first: a banner says what an autonomous run uploads and where (prompts, traffic digests, tool output, what it learned, your goals), and a yes only records your consent; press <kbd>s</kbd> again to start.
4. Watch the views. <kbd>Right</kbd> and <kbd>Left</kbd> (or <kbd>l</kbd> and <kbd>h</kbd>) step through **Run**, **Plan**, **Activity**, **Facts**, **Coverage** and **Approvals**; <kbd>Down</kbd> and <kbd>Up</kbd> (or <kbd>j</kbd> and <kbd>k</kbd>) move the selection. Each view also has a palette action (**Tier 3 run: plan**, and so on).
5. Answer parked work in **Approvals**. Sends, checks and tool runs the run wants wait here:

   | Key | What it does |
   |---|---|
   | <kbd>Enter</kbd> | Reads the parked request in full. |
   | <kbd>y</kbd> / <kbd>n</kbd> | Approves or denies the selected one. |
   | <kbd>Shift</kbd>+<kbd>N</kbd> | Denies every parked one. |
   | <kbd>Shift</kbd>+<kbd>A</kbd> | Allow always: stop asking for this kind for the rest of the run. **Tier 3 run: clear allow always (ask again)** in the palette undoes it. |

   By default safe requests go out by themselves and requests that change something are parked. Hiding the window, halting the Apprentice or quitting HEXE denies whatever is still waiting.
6. Steer the run: <kbd>p</kbd> pauses, <kbd>r</kbd> resumes, <kbd>m</kbd> sends the run a message, <kbd>x</kbd> cancels the selected work item, <kbd>Shift</kbd>+<kbd>S</kbd> stops the run. <kbd>Shift</kbd>+<kbd>F9</kbd> halts it from anywhere.

## Result

The run works through its goals one item at a time. Every request it sends passes the scope cage, is recorded in Traffic with the source `apprentice`, and what it learned shows under **Facts**, **Coverage** and the findings count. A stopped or interrupted run is kept in the project and can be resumed.

More you can set:

- **External tools.** At Tier 2, the run's worker can ask to run an external tool (`run_tool`); every such run parks for your approval.
- **Hunt prompts.** The run uses a built-in prompt per kind of weakness. To override one, put a Markdown file in `prompts/` in your config directory (for all projects) or in the project folder (for one project). The built-in prompts are not copied there for you.

## Next

- [Start the Apprentice](/docs/guides/tools/apprentice)
- [Review what the Apprentice hands over](/docs/guides/tools/apprentice-handoffs)

<!-- covers: apprentice.tier3.* -->
