---
title: Watch the Signals lens
description: "The Signals lens gathers what comes back to you from outside a request: Oracle interactions and Canary hits."
sidebar:
  order: 90
---

You will open the Signals lens and switch between its two views: Oracle, for out-of-band interactions, and Canary, for your own tokens found in traffic.

![The Signals lens on its canary view: the lens bar reads Signals, oracle, canary; the Canaries pane says No canaries yet, n makes one; the Forms, Hits and Hit detail panes are empty.](../../assets/shots/an-signals.svg)

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>s</kbd> (or <kbd>s</kbd> in the <kbd>Space</kbd> menu). Signals opens on its `oracle` view.
2. Click `canary` in the lens bar, or press <kbd>Alt</kbd>+<kbd>V</kbd> and choose it, to switch views. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> goes straight to the canary view from anywhere.

| View | What it shows | Guide |
|---|---|---|
| `oracle` | DNS, HTTP and SMTP callbacks to Oracle payloads you placed. While no backend is set, it says `Oracle is off` and how to turn it on. | [Oracle](/docs/guides/tools/oracle) |
| `canary` | Your Canary tokens and every stored request or response that carries one. | [Track input with Canary](/docs/guides/analysis/canary) |

In the [example project](/docs/guides/workspace/example-project), Signals opens and Canary works fully; Oracle payloads are refused because the example project stays offline.

## Result

You can switch between the Oracle and Canary views of Signals, and you know where each one is explained.

## Next

- [Track input with Canary](/docs/guides/analysis/canary)
- [Oracle](/docs/guides/tools/oracle)

<!-- covers: signals.lens -->
