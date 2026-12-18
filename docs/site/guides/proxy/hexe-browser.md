---
title: Open HEXE's own browser
description: Let HEXE start a Chromium with its own profile, proxy and CA, ready to test without changing your browser.
sidebar:
  order: 15
---

You will start a Chromium that HEXE sets up for you, with its own profile, its own proxy listener and its own trusted CA, so you can test without touching your everyday browser's settings.

![The command palette filtered to "HEXE's browser": Proxy: Open HEXE's browser… (selected), Close HEXE's browser, Reset HEXE's browser profile…, Go to HEXE's browser status, and Show hosts HEXE's browser refused….](../../assets/shots/proxy-browser-palette.svg)

:::caution[Experimental]
This is not finished. What works today: on Linux, with a display, not as root, and with a Chromium already installed, HEXE opens it with a separate profile, a separate listener and a CA trusted for that profile only.
:::

## Before you start

- Linux with a graphical session, a user other than root, and Chromium installed (or its path in `[browser] binary`).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>, type `HEXE's browser` and choose **Open HEXE's browser…**.
2. Read the confirmation: it shows the exact command HEXE will run. Confirm it.
3. Browse in the window that opens. Its requests go to a listener of its own on `127.0.0.1` with a free port, and appear in Traffic as ordinary proxy rows, tagged with that port. Its CA is made for this project (in the project's `browser/ca/`) and is not the CA of the main proxy.
4. To keep the browser inside your scope, turn on **Refuse out of scope** in Settings › Browser (`[browser] block_out_of_scope = true`; it is off by default). Then, once the scope has an include rule, the browser refuses sites outside it: they get a block page, and nothing is sent to them. Run **Show hosts HEXE's browser refused…** to list them and add one to the scope. To allow every site, set `[browser] block_out_of_scope = false`.
5. Run **Close HEXE's browser** when you are done. **Reset HEXE's browser profile…** starts the next one with an empty profile; **Go to HEXE's browser status** shows how it runs.

## Result

You test in a browser that only HEXE uses, with nothing to set up by hand. Other `[browser]` settings: `profile`, `extra_flags` and `extra_disable_features`.

## Next

- [Read the Traffic list](/docs/guides/proxy/traffic)
- [Define the scope](/docs/guides/proxy/scope)

<!-- covers: proxy.browser.launch, proxy.browser.block -->
