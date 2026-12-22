---
title: Add an extension
description: Load, enable and manage plugins in the Extensions tool, and what a plugin can add to HEXE.
sidebar:
  order: 60
---

You will load plugins into HEXE from the Extensions tool, turn them on and off, and know what a plugin can and cannot do.

![The Extensions tool after Load plugins: three plugins, Demo, Demo (Rhai) and Demo HTTP (Rhai), all ENABLED. The Details pane for Demo shows its id hexe.demo, version 1.0, API 1.3, source native, its surfaces, the view Hosts seen, two suggested keys and the operation plugin.hexe.demo.rot-n.](../../assets/shots/cfg-extensions.svg)

## Before you start

- A plugin script: a `.rhai` file. HEXE ships seven to copy in `docs/examples/plugins/` of its source tree: `server-header.rhai`, `csp-note.rhai`, `selection-menu.rhai`, `bearer-insertion.rhai`, `header-tally.rhai` (a tab), `xor-key.rhai` (a Transmuter operation) and `graph-risk.rhai` (Map data).
- The example project (`hexe --example`) loads only HEXE's three built-in sample plugins, never scripts from your plugins directory. Use your own project to load your scripts.

## Steps

1. Copy the script into the `plugins/` folder of your config directory (`~/.config/hexe/plugins/` on Linux, or `plugins/` under `--config-dir`):

   ```sh
   mkdir -p ~/.config/hexe/plugins
   cp docs/examples/plugins/server-header.rhai ~/.config/hexe/plugins/
   ```

   ![Terminal output of cat docs/examples/plugins/server-header.rhai: a comment explaining where to copy it, then fn inspect(msg), which returns a finding titled "Server header discloses software" when the response has a Server header.](../../assets/shots/cfg-plugin-script.svg)

   *A whole passive-check plugin: one function.*

2. Open Extensions: <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>x</kbd> (or <kbd>Space</kbd> then <kbd>e</kbd>, or **Go to Extensions** in the palette). Until you load anything it says **No plugins loaded**.

   ![The Extensions tool with nothing loaded: "No plugins loaded · l loads plugins · scripts live in the plugins dir", and "No plugin selected" in Details.](../../assets/shots/cfg-extensions-empty.svg)

3. Press <kbd>l</kbd> (**Load plugins**, also in the palette on every tab). HEXE loads its built-in samples and every `.rhai` file in the plugins folder. Each script becomes a plugin named `script.<file name>`, for example `script.server-header`. Plugins already loaded are skipped.
4. Select a plugin in the list. **Details** shows its id, version, the API version it was built for, its source (`native` or `Rhai`), state, the surfaces it registered, its views, its Transmuter operations, keys it suggested (and any that lost to another key), and why it faulted, if it did.
5. Manage it with these keys on the selected row, or right-click the row for the same menu:

   | Key | Action |
   |---|---|
   | <kbd>e</kbd> | **Enable plugin**, or start it again after a fault. A double-click toggles on and off. |
   | <kbd>d</kbd> | **Disable plugin**: its hooks stop and its tabs disappear; it stays loaded. |
   | <kbd>r</kbd> | **Reload plugin**: reads the script file again, so your edit takes effect. |
   | <kbd>x</kbd> | **Unload plugin**: removes it entirely. |

   ![The right-click menu on a plugin row: Load plugins l, Enable plugin (already enabled), Disable plugin d, Reload plugin (re-read scripts), Unload plugin x.](../../assets/shots/cfg-extensions-menu.svg)

   *The row menu offers the same lifecycle actions.*

   The palette commands work on every tab: on a plugin's own tab they act on that plugin; elsewhere HEXE opens Extensions and asks you to select a plugin first.

6. To change a script, edit the file and press <kbd>r</kbd> on its row.

Nothing loads at startup and HEXE does not remember the loaded set: press <kbd>l</kbd> in each session.

## What a plugin can add

| Surface | What it does | Script functions |
|---|---|---|
| Passive check | Looks at each recorded exchange and reports finding drafts; on in-scope rows they also appear as Scanner passive issues. Never sends. | `inspect(msg)` |
| HTTP handler | Observes proxied requests and responses and adds notes or byte-range annotations. Cannot rewrite them. | `on_request(req)`, `on_response(req, resp)` |
| Context menu items | Adds up to 64 items to the right-click menu. An item can show a notice, copy to the clipboard, send to the Transmuter, or draft a finding. | `context_menu(cx)`, `invoke(item_id, cx)` |
| Insertion points | Adds insertion points (up to 1024) for Ritual and the Scanner, checked and merged with HEXE's own. | `detect(req)` |
| Transmuter operation | A bytes-to-bytes operation listed in the Transmuter under Plugins as `plugin.<plugin id>.<name>`. | `operations()`, `run_operation(name, input, args)` |
| Map data | Components, relation kinds, reactions to changes, and pivots in the Map's entity graph (up to 64 components, 32 relation kinds, 8 systems and 8 pivot providers per plugin). | `graph()`, `graph_set`, `graph_get`, `graph_relate`, `on_graph_change(changes)`, `graph_pivots(entity)`, `graph_invoke(item, key)` |
| A tab of its own | A plugin view. See [Plugin views](/docs/guides/tools/plugin-views). | `views()`, `view(id)`, `on_view_event(id, ev)` |
| A tool an engine caller runs as a job | Engine-only pure-data computation (plugin API 1.8): lines stream into job scrollback and findings become drafts. Never auto-run, no external process or capability, no hidden settings/store/state or callbacks. Declared args are validated data; a scope policy is mandatory and the default asks for confirmation. No Jobs-tab row or Action exists yet. | `tools()`, `tool_run(id, input, args)` |
| Scan matcher | A matcher for scan checks. Native plugins only; not available to scripts. | |

Hook functions other than the pure PC10 tool functions also get a small store kept between calls, `state_get(key)` and `state_set(key, value)` (64 keys, 256 KiB, cleared on reload or unload), and the helpers `header(msg, name)`, `finding(title, severity[, side, start, end])` and `find_bytes(blob, text)`. `tools()` and `tool_run(id, input, args)` deliberately receive none of the hidden settings, secrets, stores or state: their values come only from explicit `input` and validated `args`.

A plugin never creates a finding by itself. What it reports is a draft in the **Activity** log of the Extensions tool (the last 100 entries), which you turn into a finding with **Create finding from this**.

## Plugins in a folder: plugin.toml and consent

A plugin can also be a **folder** under `plugins/` with a `plugin.toml` that says, before any of its code runs, what the plugin is, what it asks to be allowed to do (for example read your history, read its own secrets from the keychain, act as your Oracle backend, or have HEXE send requests to named hosts) and which settings it has. Extensions lists each such folder as one row; a folder with scripts and no `plugin.toml` shows as `INVALID` with the reason.

- A plugin that asks for nothing sensitive is enabled like a script, with no question.
- Otherwise enabling it opens **Enable &lt;plugin&gt;?**, which lists every request in plain words. `[ Cancel ]` is focused first and changes nothing; `[ Enable without these ]` loads it with none of them; `[ Grant and enable ]` loads it with all of them. The answer is remembered for the exact files of the plugin: change a file and HEXE asks again.
- The detail pane shows what was allowed (`approved · N of N allowed`) and an `autoload` row: turn it on and the plugin loads at start, pinned to the same files. Answers live in `<state dir>/plugins/grants.toml`, never in `config.toml`.
- A bare `.rhai` script keeps working as before and can hold none of these permissions.

## Safety and limits

- **Sandboxed scripts.** Each call runs in a fresh, sandboxed Rhai engine: no file, network or process access, no `eval`, no modules. `print` and `debug` do nothing; `sleep` is an error.
- **A budget per call:** 500,000 operations, 250 ms, strings up to 256 KiB, arrays and maps up to 10,000 entries. A script file may be up to 256 KiB, and HEXE loads at most 64 scripts per pass.
- **Faults stay contained.** An error, a panic, a malformed answer or a budget overrun disables only that plugin, marked `FAULTED` with the reason in Details. Reload (<kbd>r</kbd>) or unload (<kbd>x</kbd>) it. A script that does not compile loads as a `FAULTED` row. A plugin whose start-up is slow shows `LOADING`; Enable, Disable and Reload answer busy until it is ready.
- **Versioned API.** HEXE's plugin API is version 1.3; a plugin built for another major version is refused at load.
- **Native plugins** use the same interface but are compiled into HEXE. You cannot add one without rebuilding HEXE. The built-in **Demo** is one.

:::caution[Experimental]
This is not finished. What works today: everything above. Not yet available: active scan checks from plugins (reserved, no engine), plugin settings sections and stored secrets, plugin commands in the palette or Space menu, `plugin.toml` folder plugins with a consent prompt and autoload, out-of-process plugins, and any way for a plugin to send a request.
:::

## The built-in samples

**Load plugins** always loads three samples, also in the example project:

- **Demo** (native): a cookie-flag annotation, a passive check for a missing `nosniff` header, a **Copy selection as base64** menu item, the **Hosts seen** tab and the operation `plugin.hexe.demo.rot-n`.
- **Demo (Rhai)**: a passive check for the `Server` header and a `swap-case` operation.
- **Demo HTTP (Rhai)**: an HTTP handler that notes a missing Content-Security-Policy.

To see how HEXE shows a misbehaving plugin (the error pane, the waiting state, a `LOADING` row), start HEXE with `HEXE_DEMO_PLUGINS=faulty` in the environment and press <kbd>l</kbd>.

Plugin authors can find a frozen conformance corpus of the example and demo plugins, with pinned surfaces and view snapshots, under `crates/hexe-core/tests/plugin_corpus/` in the source tree.

## Result

Your plugin is listed as `ENABLED` in Extensions, and what it reports shows in the Activity log as traffic arrives.

## Next

- [Plugin views](/docs/guides/tools/plugin-views)
- [Hooks](/docs/guides/tools/hooks)

<!-- covers: extensions.* -->
