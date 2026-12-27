---
title: The example project
description: Open the offline example project with its demo shop, and leave it again.
sidebar:
  order: 20
---

You will open the example project, a throwaway project in which a small demo shop runs on your own machine and a small made-up engagement is already under way: recorded traffic, scanned hosts, file shares, scans and findings. You will also leave it again. It is the place to try HEXE without a target and without anything leaving your machine.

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

2. Wait a moment while the bottom line says `Recording the example session…`. HEXE starts the demo shop and records the session through its own proxy. Traffic then lists about 300 requests, and the scans and findings follow within a few seconds.

3. Work as you like: open requests, send them to Recast, run checks, write findings. The bottom line reminds you `Example project · changes are not kept`.

4. To leave, press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>y</kbd> (**Close example project**), or run **Close example project** from the palette. HEXE asks **Close the example project?** and says `The example project and its traffic are discarded.` <kbd>Enter</kbd> closes it.

   ![The Close the example project? dialog over Traffic: The example project and its traffic are discarded, HEXE closes, Enter closes it, Esc stays.](../../assets/shots/start-example-close.svg)

## Result

If you came from another project, HEXE restarts into it, as you left it (a temporary project included). If you started with `hexe --example`, HEXE closes. Quitting with <kbd>Ctrl</kbd>+<kbd>Q</kbd> leaves the example project the same way. The example project is deleted either way and never appears in your recent projects; the next `hexe --example` starts fresh.

## What is in it

- **The demo shop** ("Acme demo shop"): a small web shop on `127.0.0.1`, port 9000 or the next free one, with deliberate, harmless flaws to find.
- **Recorded traffic**: about 300 requests and one WebSocket chat, recorded as real proxy rows, some marked and with a note. Landmarks: `#4 POST /login` is the sign-in, `#11 POST /api/v1/cart` takes a quantity, `#12 GET /api/v1/export` answers with a stack trace.
- **A made-up network** in the Map: a web front, a file server, a mail server, a NAS, a database, a printer and a name server, with open, closed and filtered ports. The names end in `.example` and the addresses are reserved for documentation.
- **File shares**: SMB shares, NFS exports and an FTP server with folders to open, files worth a look, refused folders, and marks for what changed since the earlier listing. Listing a folder or downloading a file works, but no tool is started: HEXE answers from made-up data, and every file says that it is an example.
- **Paths nobody requested**, such as `/backup`, found by an ffuf report, so the Map shows `unseen` rows.
- **Scans and issues** from HEXE's real checks against the demo shop, **findings**, **jobs**, a **canary** with a sighting, and **Oracle** callbacks from a server inside HEXE.
- **Recast tabs** with a `login flow` group, and a Ritual tab. Nothing in them has been sent.
- **Scope** set to the shop and the made-up network.
- **A practice recipe**, `url-encode`, in the project's Transmuter recipe library.
- **HEXE's own proxy**, on `127.0.0.1:8080` or the next free port.

## What is refused inside it

Nothing leaves your machine: every connection HEXE makes in the example project may reach only the demo shop. Actions that could reach anything else do not run, and HEXE says why:

| Action | What you see |
|---|---|
| Start the Apprentice, or send from it | `The Apprentice is unavailable in the example project` |
| Run an external tool, or run one again (Jobs) | `External tools are unavailable in the example project` |
| **Save project as…** | `Save project as… · not in the example project` |

Plugins from your config directory are not loaded in the example project. A request to any host other than the shop fails with `<host>: the example project reaches only the demo shop (unavailable in the example project for anything else)`.

![Traffic in the example project after Save project as… was chosen from the palette: the bottom line reads Save project as…, not in the example project.](../../assets/shots/start-example-refused.svg)

## The tutorial's example project

The tutorial runs in a smaller example project with 20 recorded requests, because its steps name them. If you start the tutorial from the full example project, HEXE asks and restarts into the small one; **Open example project** brings you back to the full one. There, Oracle is off as well.

## Next

- [Your first ten minutes](/docs/get-started/first-10-minutes)
- [Learn with the tutorial](/docs/guides/workspace/tutorial)
- [Work in projects](/docs/guides/workspace/projects)

<!-- covers: example.cli, example.open, example.close, example.shop, example.seed, example.found-path, example.scope, example.loopback-only, example.blocked, example.recipe, example.discard, example.offline_guard, cli.example -->
