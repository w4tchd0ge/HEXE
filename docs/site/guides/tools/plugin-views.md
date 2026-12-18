---
title: Plugin views
description: Open the tab a plugin adds, use its actions, rebind its keys, and what a view can show.
sidebar:
  order: 65
---

You will open a tab that a plugin adds to HEXE, use its actions, and rebind the keys it suggests.

![The Hosts seen tab of the built-in Demo plugin, marked with a diamond and the plugin id hexe.demo: "0 hosts, 0 requests", buttons Note this host, Send to Recast, Record as a finding and a more-actions button; the Hosts pane says "Nothing to show", and the About pane explains that every request the proxy records is counted under its Host header.](../../assets/shots/cfg-plugin-view.svg)

## Before you start

- A plugin with a view, loaded in [Extensions](/docs/guides/tools/extensions). The built-in **Demo** plugin has one, **Hosts seen**, and loads in every project, the example project included. The script `docs/examples/plugins/header-tally.rhai` adds another, **Header tally**.

## Steps

1. Open Extensions (<kbd>Ctrl</kbd>+<kbd>G</kbd>, <kbd>x</kbd>) and press <kbd>l</kbd> to load plugins. Each view gets its tab at once; you stay where you are.
2. Open the view. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>: plugin views are listed under **Plugins**, marked `◇` with the plugin id. You can also run **Go to Hosts seen** from the palette, or select the view's row in the Details pane of Extensions and press <kbd>Enter</kbd>.

   ![The navigation menu (Go to) with Lenses, Tools and pages, and a Plugins group listing "◇ Hosts seen hexe.demo".](../../assets/shots/cfg-plugin-nav.svg)

   *Plugin views have their own group in the navigation menu.*

3. Use the tab like any list: select rows, press <kbd>Enter</kbd> or double-click to activate one. The plugin is told about each selection and activation and can answer.
4. Run an action from the buttons in the tab's top row, from the actions menu (`[ ⋯ ]`, or **Plugin actions** in the palette), from the head of a row's right-click menu, from the palette, or from the Space menu (<kbd>Space</kbd>).

**Hosts seen** counts the requests the proxy records after the plugin was loaded, so it starts empty: browse through the proxy and the hosts appear.

## What a view can show and do

- **Panes.** A view is a tab with one to four panes, side by side or stacked. Each pane is a `List`, `Table`, `Text` or `KeyValue`. A pane of a kind this HEXE does not know says `Unsupported widget · needs a newer hexe`; the other panes still work. A plugin can have at most 8 views, and HEXE at most 32 plugin views in all.
- **Limits HEXE enforces.** 5000 rows per pane, 16 table columns, 512 bytes per cell, 256 KiB of text per pane, 32 styled spans per line and 32 actions. When a pane is cut, it says so (`! first 5000 rows shown`).
- **What an answer can do.** Show a toast (`◇ <plugin>: <text>`), open a Recast tab preloaded with a request (it never sends it), open an exchange, or draft a finding. At most 8 of these per answer. A view has no network, file or process access and cannot make HEXE send anything.
- **Placement.** A view can ask to be listed in a lens's view switcher (Traffic, Held, Map, Findings, Signals, Jobs or Apprentice); its tab then shows `in <Lens>`. An unknown lens is reported in Extensions.
- **Layout.** Drag the line between panes, or use the layout keys, to resize them. HEXE saves the split in `config.toml` under `[layout.plugin-<plugin>-<view>]` and restores it.
- **Narrow screens.** Below 100 columns the panes stack; if they would be too short, one pane shows at a time and <kbd>Tab</kbd> moves to the next.
- **Plugin text is untrusted.** Characters HEXE uses for its own frame (`│`, `›`, `◇` and others) are replaced by spaces in plugin titles, and every plugin toast carries the `◇` mark and the plugin id.

## When a plugin misbehaves

If a call fails, the tab shows `✗ <plugin> failed` with `[ Reload plugin ]` and `[ Open Extensions ]`. If the plugin is slow, the tab says `waiting for <plugin>…` and marks old content `stale` after 2 seconds, and after 30 seconds it points you to Extensions. **Reload this plugin** in the palette reloads it from its own tab. To see these states on purpose, start HEXE with `HEXE_DEMO_PLUGINS=faulty` and load plugins.

## Rebind a view's keys

A plugin may suggest keys for its actions. A suggestion is bound only when nothing else uses the key; one that loses is listed in Extensions and the help overlay. The **Demo** view suggests <kbd>n</kbd> (Note this host) and <kbd>s</kbd> (Send to Recast).

To change them, add a table to `keymap.toml` named `plugin-` plus the plugin id (with each `.` written `-`), a `-`, and the view id:

```toml
[plugin-hexe-demo-hosts]
"note" = "f7"         # the action "note" on F7
"to_recast" = []      # unbind the suggested key
```

Your binding wins on that tab, even over a global key. Plugin views are not yet listed in the Settings › Keymap context picker: edit `keymap.toml` by hand.

## Write a view in a script

A Rhai script declares its views in `views()`, returns what a view shows in `view(id)`, and may answer events in `on_view_event(id, ev)`. The declaration (title, panes, suggested keys) is fixed while the plugin is loaded. Start from `docs/examples/plugins/header-tally.rhai`, which counts response header names in a table beside a details pane.

:::caution[Experimental]
This is not finished. What works today: list, table, text and key-value panes with actions. Forms, inputs, trees, sub-views, dialogs, message panes and card or status-line slots are not available to plugin views yet.
:::

## Result

The plugin's tab is open, its actions run from buttons, menus or your own keys, and it updates as traffic arrives.

## Next

- [Add an extension](/docs/guides/tools/extensions)
- [Rebind a key](/docs/guides/workspace/keymap)

<!-- covers: plugin-views.* -->
