---
title: The example project
description: Open the offline example project with its demo shop, and leave it again.
sidebar:
  order: 20
---

You will open the example project, a throwaway project in which a small demo shop runs on your own machine and a browsing session of 20 requests is already recorded, and you will leave it again. It is the place to try HEXE without a target and without anything leaving your machine.

![The navigation menu inside the example project: the lenses and tools, and the Learn block with k Start the tutorial, b Practice tasks and y Close example project.](../../assets/shots/start-example-menu.svg)

## Before you start

- HEXE is installed ([Install HEXE](/docs/get-started/install)).
- No network is needed. The example project needs a data directory, which HEXE has by default.

## Steps

1. Start HEXE in the example project:

   ```sh
   hexe --example
   ```

   Or, from inside any other project, press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>w</kbd> (**Open example project**), or run **Open example project** from the command palette. HEXE asks **Open the example project?** and says that your project is closed and comes back afterwards; <kbd>Enter</kbd> restarts HEXE into the example project, <kbd>Esc</kbd> stays.

2. Wait a moment while the bottom line says `Recording the example session…`. HEXE starts the demo shop and records the session through its own proxy. Traffic then lists rows `#1` to `#20`.

3. Work as you like: open requests, send them to Recast, run checks, write findings. The bottom line reminds you `Example project · changes are not kept`.

4. To leave, press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>y</kbd> (**Close example project**), or run **Close example project** from the palette. HEXE asks **Close the example project?** and says `The example project and its traffic are discarded.` <kbd>Enter</kbd> closes it.

   ![The Close the example project? dialog over Traffic: The example project and its traffic are discarded, HEXE closes, Enter closes it, Esc stays.](../../assets/shots/start-example-close.svg)

## Result

If you came from another project, HEXE restarts into it, as you left it (a temporary project included). If you started with `hexe --example`, HEXE closes. Quitting with <kbd>Ctrl</kbd>+<kbd>Q</kbd> leaves the example project the same way. The example project is deleted either way and never appears in your recent projects; the next `hexe --example` starts fresh.

## What is in it

- **The demo shop** ("Acme demo shop"): a small web shop on `127.0.0.1`, port 9000 or the next free one, with four deliberate, harmless flaws to find. The tutorial asks you to find three of them; the fourth is left for practice.
- **The recorded session**: 20 requests, from `#1 GET /` to `#20 GET /search?q=shoes&sort=name&page=2`, recorded as real proxy rows. Landmarks: `#4 POST /login` is the only redirect, `#11 POST /api/v1/cart` takes a quantity, `#12 GET /api/v1/export` is the only 500.
- **A path nobody requested**: `/backup`, found by a bundled ffuf report, so the Map shows an `unseen` row.
- **Scope** set to the shop's address only.
- **A practice recipe**, `url-encode`, in the project's Transmuter recipe library.
- **HEXE's own proxy**, on `127.0.0.1:8080` or the next free port.

## What is refused inside it

Nothing leaves your machine: every connection HEXE makes in the example project may reach only the demo shop. Actions that could reach anything else do not run, and HEXE says why:

| Action | What you see |
|---|---|
| Start the Apprentice, or send from it | `The Apprentice is unavailable in the example project` |
| Copy or insert an Oracle payload | `Oracle is unavailable in the example project` |
| Run an external tool, or run one again (Jobs) | `External tools are unavailable in the example project` |
| **Save project as…** | `Save project as… · not in the example project` |

Plugins from your config directory are not loaded in the example project. A request to any host other than the shop fails with `<host>: the example project reaches only the demo shop (unavailable in the example project for anything else)`.

![Traffic in the example project after Save project as… was chosen from the palette: the bottom line reads Save project as…, not in the example project.](../../assets/shots/start-example-refused.svg)

## Next

- [Your first ten minutes](/docs/get-started/first-10-minutes)
- [Learn with the tutorial](/docs/guides/workspace/tutorial)
- [Work in projects](/docs/guides/workspace/projects)

<!-- covers: example.cli, example.open, example.close, example.shop, example.seed, example.found-path, example.scope, example.loopback-only, example.blocked, example.recipe, example.discard, example.offline_guard, cli.example -->
