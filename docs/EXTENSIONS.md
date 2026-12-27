# Extensions

> **Status: the plugin boundary (I1) and the Extensions tab (I2) are built.**
> The versioned boundary lives in `hexe_core::plugin`: the [`Plugin`] trait, the
> [`PluginRegistry`] registry-with-handles, the [`PluginHost`], the Rhai bridge,
> the launch surfaces (HTTP handler, context-menu contributor, passive check,
> insertion detector), and the built-in demo/sample plugins (native + Rhai). The
> Rhai bridge reaches all four of those surfaces. I2 adds the
> Extensions tab (load / list / enable / disable / unload / reload) and wires
> the surfaces into the live proxy flow and the context-menu build. The
> scanner **Detector** and active-check surfaces are *reserved* (metadata
> defined, engine post-launch). Sections below mark what is **built** versus
> **reserved/not yet implemented**. The boundary is versioned ([`ApiVersion`],
> current `1.9`) and meant to stay small and additive.

## The Extensions tab (I2)

The **Extensions** tab lists every loaded plugin — name, version, source
(`native` / `Rhai`), the boundary version it declares, its state
(`ENABLED` / `DISABLED` / `FAULTED`, or `LOADING` while its `register` has
not returned) and the surfaces it registered — with a
detail pane for the selected plugin (id, surfaces, description, and the fault
reason when it faulted) and a short **activity log** of what plugins reported
for recent proxied exchanges.

Keys (all rebindable, see [KEYBINDINGS.md](KEYBINDINGS.md)):

| Key | Action | What it does |
|---|---|---|
| `l` | `extensions.load` | Discover and load the built-in samples plus every `.rhai` script in the plugins directory (already-loaded plugins are skipped). |
| `e` | `extensions.enable` | Enable (or re-enable after a fault) the selected plugin, re-registering its hooks live. |
| `d` | `extensions.disable` | Disable the selected plugin: drops its `Registration` handles so its hooks stop dispatching, keeping it loaded. |
| `r` | `extensions.reload` | Reload the selected plugin: clears a fault, drops its registrations and registers it again. A script is read again from its file first, so an edited script takes effect. |
| `x` | `extensions.unload` | Unload the selected plugin entirely. |

A **double-click** on a plugin row toggles it on or off; a **right-click** (or
`M-m`) opens the same actions as a context menu. Every action is also in the
command palette (`Ctrl+Shift+P`) with its live binding, **on every tab**:
`Load plugins` runs where you are; on a plugin's own tab the other four act on
the plugin that owns the tab; anywhere else they open this tab and act on the
selected row.

A plugin's **views** (the tabs it adds, see [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md))
are listed in the detail pane. A click on a view's row, or `Enter` on the
plugin, goes to its tab. Loading, enabling, disabling, reloading and unloading
add and remove those tabs at once; nothing needs a restart.

**Nothing waits for plugin code.** A plugin's `register` runs on a thread of
its own. While it has not returned the plugin reads `LOADING`: Enable, Disable
and Reload of it answer `busy`, Unload takes it off the list, and every other
plugin (and the rest of hexe) keeps working.

**Enable / disable / unload drive the host.** The tab holds no plugin logic: it
asks the engine (`EngineHandle::plugins()`), which owns the one
[`PluginHost`]. Disable drops the plugin's `Registration` handles (rule 8) so
its hooks are deregistered without destroying the plugin; enable re-runs its
`register`; unload drops everything. A plugin a contained hook panic disabled
shows **FAULTED** with its reason and can be reloaded or unloaded; the fault
never trips the terminal-restore panic hook (rule 6).

## Discovery (I2)

Plugins come from two places, loaded by `extensions.load`:

- **Built-in native samples** — compiled into hexe (`plugin::demo`).
- **Rhai scripts** — `*.rhai` files in the **plugins directory**,
  `<config>/plugins/` (e.g. `~/.config/hexe/plugins/` on Linux). Each file
  becomes a plugin with id `script.<file-stem>`; a script that fails to compile
  loads as a **FAULTED** row with the parse error, never crashing the tab.
  Files are capped (≤ 256 KiB each, ≤ 64 per pass) and read off the UI thread.

Loading is **never automatic**: a plugin acts on your traffic, so nothing runs
until you press `extensions.load`, with one exception you choose per plugin:
[autoload](#autoload), pinned to the plugin's exact files.

A **directory plugin** (PC6) is a folder `<config>/plugins/<dir>/` with a
`plugin.toml` ([Manifest](#manifest)). Extensions lists it, from its manifest,
**before any of its code runs** (`UNLOADED`), with what it asks for. A folder
that holds `*.rhai` files and no `plugin.toml` is listed `INVALID` (`no
plugin.toml`), so a script dropped into a folder does not vanish silently;
other folders are ignored. The folder is scanned (manifests read, files
hashed, never on the UI thread) at start, when Extensions is shown, after
`extensions.load` and on `extensions.rescan`; there is no file watcher.
`extensions.load` loads the samples, the scripts and every directory plugin
that asks for nothing or whose answer for its current files is on record; one
that still asks waits for you to enable it.

## Installing from a ZIP archive (PC11)

> **Engine built; the Extensions action (`Install from ZIP…`) waits for the
> semantic-tree redesign (ST5).** Until then the engine call is
> `EngineHandle::plugins().install_zip(path, overwrite)`
> (`hexe_core::plugin::install`).

A directory plugin can be installed from a `.zip` file. Installing only
**puts files in the plugins folder**: it runs no plugin code, grants
nothing and loads nothing. The new folder is exactly like one copied in by
hand, so it lists `UNLOADED`, and enabling it opens the consent dialog
when it asks for anything. Autoload is never turned on by an install.

**Layout.** `plugin.toml` at the top of the archive, or inside one folder
that holds everything (`acme-oast/plugin.toml`, the usual result of
zipping a folder). A macOS `__MACOSX/` folder is left out. The plugin is
installed as `<config>/plugins/<id>`, named by its manifest's id, or into
the folder that already holds that id.

**What is refused** (the reason names the entry, escaped):

- a path that is absolute, holds `..`, `.`, an empty part or `\`, is not
  printable ASCII, holds `< > : " | ? *`, has a part that starts with a space
  or ends with `.` or a space, uses a Windows device name (`con`, `nul.txt`,
  `com1`) or is more than 8 folders deep;
- two entries naming one path, also when they differ only in case, and a
  file that is also a folder;
- a symlink, FIFO, device or socket entry (nothing but files and folders
  is ever created);
- an encrypted entry, or any compression but stored and deflate;
- an archive over 5 MiB or with more than 256 entries; an entry or all of
  them together over 4 MiB **as inflated** (headers are not trusted), an
  entry over 64 KiB that inflates more than 200 times, an entry whose size
  or CRC does not match its header;
- anything the plugin folder rules refuse ([Manifest](#manifest): the
  manifest, the entry, 64 files, 64 folders), checked on the archive's
  files **before anything is written**.

**Where it is written.** The files go into a fresh staging folder next to
the plugins folder (`<config>/.plugin-install/`, never inside it, so no
scan sees a half-written plugin), are read back and hashed, and the folder
is renamed into place. Any failure removes the staging folder: a refused
or failed install leaves no trace.

**Reinstalling.** A plugin that is already installed (its id, or a folder
of that name, even a file or a symlink) is replaced only when the caller
says `overwrite`; otherwise the install is refused (`acme.oast: folder
acme.oast is already there`). On a replace the two folders are swapped in
one step where the system can (Linux), else the old folder is moved aside
and put back if the new one cannot be moved in. A plugin loaded from the
replaced folder is then **unloaded** (every `Registration` dropped): it ran
from the bytes it was loaded with, never from the new files, and a failed
install leaves it running. A symlinked plugins folder is staged beside its
target; staging leftovers of a crashed run (over an hour old) are removed
by the next install. The new files hash
differently, so their grants and autoload start over: enabling asks again.
Replacing a plugin with identical files keeps its answer.

## Manifest

`<config>/plugins/<dir>/plugin.toml` (plugin API **1.6**) says what the
plugin is, which file runs, what it asks to be allowed to do and which
settings it has. HEXE reads it without running anything. Example:
[`docs/examples/plugins/token-echo/`](examples/plugins/token-echo/plugin.toml).

```toml
[plugin]
id           = "acme.oast"            # a-z 0-9 . _ -, up to 64; not script.* or hexe.*
name         = "Acme OAST"
version      = "0.3.0"
api          = "1.6"                  # major 1; minor at most this build's
description  = "Oracle provider for Acme's interaction server"
runtime      = "rhai"                 # "process" is reserved (later)
entry        = "main.rhai"            # inside the folder, no "..", no symlink
capabilities = ["oracle.provider", "net:oast.acme.example"]

[settings]                            # optional: the same fields as `fn settings()`
title = "Acme OAST"
[[settings.field]]
key = "token"
label = "Token"
kind = "text"
secret = true

[[oracle]]                            # optional: declared Oracle providers (PC7)
name = "acme"
title = "Acme OAST"
```

**Rules.** At most 64 KiB, UTF-8, TOML; an unknown key anywhere is refused
(a typo must not silently mean "none"). The folder holds at most 64 files, 64
folders and 4 MiB, at most 8 levels deep. An invalid manifest lists the folder `INVALID`
with one exact reason (`plugin.toml line 3: …`, `missing "entry"`, `unknown
capability "histroy.read"`, `id "acme.oast" is also used by acme-old`, …);
plugin text in a reason is escaped and cut. When two folders claim one id,
the later folder by name is `INVALID`.

**Settings.** A `[settings]` table is the plugin's settings section, written
as `fn settings()` would return it (fields as `[[settings.field]]`). Settings
shows it, **editable**, while the plugin is not loaded (`not loaded · applies
when it is enabled`), so a server or a token can be set before the first run.
Once loaded, what the code registers must be a **subset** of it: a field the
manifest did not declare is refused (`not declared in plugin.toml`). A Rhai
plugin without `fn settings()` gets the manifest's section registered for it.

**The hash.** HEXE hashes the folder: SHA-256 over every file (including
hidden ones), sorted by relative path, each as its kind, path and bytes. A
renamed, added or edited file changes it. **Symlinks are never followed**: a
symlink inside the folder is hashed by its target text, never read through;
a symlinked `plugin.toml` or entry is refused (`is outside the folder`);
FIFOs, sockets and devices are refused unread. The plugin is loaded from
**exactly the bytes that were hashed**, so a file swapped between the check
and the load cannot run unreviewed.

## Capabilities

A capability is a sensitive power a manifest plugin must ask for and you must
grant. Requested in `capabilities`; anything unlisted is refused at
registration, recorded and counted, **never a fault** (the plugin's other
surfaces stand and it stays `ENABLED`).

| Name | Lets the plugin | Built |
|---|---|---|
| `history.read` | read past exchanges from your history, beyond what its hooks saw | gate ready, surface with PC7 |
| `secrets` | read its own `secret` settings from the keychain | **yes** (`setting_secret`, `SettingsHandle::secret`) |
| `oracle.provider` | be your Oracle backend (sees every payload and interaction) | **yes** ([Oracle providers](#oracle-providers)) |
| `net:<host>` | have HEXE send requests to `<host>` (exact lower-case name, no wildcard, port or path; at most 8) | **yes** (an Oracle provider's requests) |
| `send` | ask HEXE to send one request, after HEXE's own confirm | not available yet (PC9) |
| `exec` | run as a program of its own | not available yet (PC8) |

**Consent.** Enabling a directory plugin that asks opens HEXE's own dialog
(never the plugin's): one plain sentence per capability, `[ Cancel ]` focused
and the default, then `[ Enable without these ]` and `[ Grant and enable ]`
(both ignore presses for 400 ms after the dialog opens; a button fires on
release). The answer is stored **against the plugin's hash**: change any byte
of any file and it asks again. `Enable without these` records an empty grant
(not asked again for those files). A plugin that asks for nothing is enabled
with no dialog. The dialog never opens at start, from a plugin, a timer or the
tutorial.

**In Extensions** the detail pane's `access` block shows each requested
capability as `– requested`, `✓ granted` (`[ Revoke ]`), `✗ refused`
(`[ Grant… ]`) or `✗ not available`, with how many registrations this load
tried without it. **Revoke** (`extensions.revoke`) withdraws at once and never
unloads or faults the plugin: later gated calls answer empty and are counted.
**Grant…** (`extensions.review_access`) asks for the ungranted ones.

**Bare scripts** (`<config>/plugins/<stem>.rhai`) hold no capability and
never get a dialog (`access none · a script cannot hold access`). That
includes `secrets`: `setting_secret(key)` answers `()` in a bare script, and
a `secret: true` field in its `fn settings()` is left out of its section (the
other fields work; a section with only secret fields is refused). Both are
counted in Extensions as `refused · needs a plugin.toml` and are never a
fault. A script that needs a secret becomes a directory plugin: move it into a
folder with a `plugin.toml` that requests `secrets` (the example in
`docs/examples/plugins/token-echo/`).

**Native plugins** (compiled into hexe) declare what they need with
`Plugin::capabilities()`. One that declares `secrets` holds it without a
dialog, because it is part of the hexe binary you already run; Extensions
lists it (`access ✓ secrets built in`). One that does not declare it and
reads a secret gets nothing, counted as `needs secrets · not granted`. No
other gated capability is granted to a native in this build (`✗ … not
granted`).

**Native.**

```rust
use hexe_core::plugin::{Capability, Plugin};

impl Plugin for MyPlugin {
    // …
    fn capabilities(&self) -> Vec<Capability> {
        vec![Capability::Secrets]
    }
}
```

## Autoload

Autoload loads a plugin at start **by itself**, and only if it is a directory
plugin whose entry says `autoload = true` **and** whose files still hash to
the pinned value. Nothing else loads at start, ever: a plugin dropped into
the folder, or edited, waits for you.

- **Turn on** (`extensions.autoload`, `[ Turn on ]` in the detail pane): only
  while the plugin is `ENABLED` and its files are the ones running. No extra
  dialog; the toast states the pin (`autoload on · pinned 9f3c1a2b`).
  **Turn off**: the same action.
- **Changed files.** At the next start the hash no longer matches: the plugin
  is not loaded, the grants stop counting, the row reads `files changed ·
  autoload off · enable to review`, and one Warn toast says so for all of
  them (`N plugins changed · autoload off`). No dialog opens; enabling asks
  again.
- **Where it lives.** `<state dir>/plugins/grants.toml` (see
  [CONFIG.md](CONFIG.md)): per plugin id, the hash, the granted capabilities
  and `autoload`, 0600, written atomically, at most 256 entries and 1 MiB.
  **Never** `config.toml` (a shared dotfile must not load code) or
  `project.toml`. An entry for a folder HEXE cannot see is kept untouched.
- **Unreadable file** (wrong format tag, bad TOML, too big): nothing counts as
  granted, autoload is off, the file is left untouched, Extensions says
  `grants.toml unreadable · nothing granted`, and every enable that would
  write an entry is refused (`grants not saved · not enabled`): fail closed.

## Live dispatch (I2)

The three built surfaces fire in the live flow, all **off the UI thread and off
the proxy path** (rule 5), each hook contained (rule 6):

- **`HttpHandler`** — every proxied request/response is dispatched to the loaded
  handlers (`on_request` / `on_response`); their byte-range annotations and
  notes feed the Extensions activity log. Observe/annotate only — no rewrite.
- **`PassiveCheck`** — each observed exchange is inspected; the findings a check
  raises are surfaced as drafts in the activity log (a tester promotes them with
  "Create finding from this" — a plugin never writes findings directly).
  Since SC2 its hits are also scanner **passive issues** (Scanner › Issues,
  source `passive`). A check runs **once per row**: on an in-scope row with
  passive checks on, the scanner's passive runner runs it (`observe`) and its
  result feeds both the issue book and the activity log; any other proxied
  exchange (out of scope, or `[scanner] passive = false`) is inspected by the
  hook dispatcher for the activity log only. A sweep over old history books
  issues but does not repeat log lines.
- **`ContextMenuContributor`** — loaded contributors add items to the
  right-click / keyboard context menu (built from the current selection); an
  item's `invoke` returns `PluginEffect`s (notice / clipboard / open-Transmuter
  / finding draft) the app carries out.
- **`InsertionDetector`** — loaded detectors add insertion points to Ritual /
  the scanner's discovery; their points are validated (bounds, boundaries,
  non-overlap — rule 7) and merged with the built-ins.

Native plugins and Rhai scripts register through the one boundary, so a Rhai
contributor's items and a Rhai detector's points appear exactly like a native
one's (see the Rhai contract below).

A plugin whose hook panics is disabled on the spot (only that plugin), and the
tab is refreshed to show it FAULTED.

[`Plugin`]: ../crates/hexe-core/src/plugin/mod.rs
[`PluginRegistry`]: ../crates/hexe-core/src/plugin/registry.rs
[`PluginHost`]: ../crates/hexe-core/src/plugin/host.rs
[`ApiVersion`]: ../crates/hexe-core/src/plugin/mod.rs

## The model (designed)

HEXE's plugin boundary is **a native Rust trait API as the base, plus
[Rhai](https://rhai.rs) as a sandboxed scripting bridge** (decided
2026-11-10; built in I1). The two produce indistinguishable plugins to the
engine:

- **Native plugins** are Rust that implements the extension traits directly —
  the most power, compiled in or loaded as the project decides.
- **Rhai scripts** implement the same contracts through a thin adapter. Rhai
  is pure Rust, sandboxed by default, and runs under an operation/time budget,
  so a script cannot spin forever or escape its sandbox. Lua was rejected
  (it vendors C); WASM was deferred (heavier, aimed at later third-party
  distribution).

Why these constraints exist is the same reason the rest of HEXE is shaped the
way it is — see [ARCHITECTURE.md](ARCHITECTURE.md):

- Plugins act on the **core model** (raw bytes, parsed fields with byte
  spans, `findings`) and only *declare* UI surfaces. The engine ⟂ TUI split
  (architecture rule 1) holds for extensions too: a plugin never draws and
  never touches the terminal.
- Plugins never get a raw `net::Client` or OAST handle. They request sends
  and payload tokens through a context object, so a plugin cannot bypass
  scope, rate limits or the request budget — and a Rhai script never sees
  tokio.

## Lifecycle (designed)

Every plugin follows the same four-step lifecycle, and the registration step
uses the **registry-with-handles** pattern (architecture rule 8):

1. **load** — the host reads the plugin (native library or Rhai script) and
   constructs it.
2. **initialize(api)** — the plugin is handed a versioned host API and does
   its one-time setup.
3. **register** — the plugin registers handlers on the surfaces it wants.
   *Each registration returns a `Registration` handle.* The handle
   deregisters the handler when it is dropped.
4. **unload** — the host drops all of the plugin's `Registration` handles,
   which removes every handler it added, then drops the plugin. There are no
   lingering callbacks.

**Panic containment.** A hook that panics is caught at the boundary; it never
trips HEXE's terminal-restore panic hook (architecture rule 6) and never
takes down the app. A misbehaving plugin disables its failing hook, not the
workbench.

**Versioning.** The boundary carries an `ApiVersion` (`plugin::API_VERSION`,
currently **`1.9`**) that is **independent of the crate semver** — it is bumped
only when the boundary types change (major on a breaking change, minor on an
additive one). **1.3** (SC2) added `PassiveCheck::observe` (a defaulted method:
a plugin that only implements `inspect` has each finding filed as a firm hit,
confidence 0.7) with `PassiveInput` and `PassiveHit`; a 1.0–1.2 plugin loads
unchanged. The host refuses a plugin whose required major differs, or whose
required minor is newer than the host's, with a clear
`PluginError::IncompatibleApi` at load time (`PluginHost::load`), rather than
letting it misbehave later. The same check runs per surface in the registry.
**1.4** (PC2) added settings and the two stores; **1.5** (PC3) added global
[commands](#commands) (`Registrar::command`, Rhai `commands()` and
`run_command(id, cx)`). Both are additive: an older plugin loads unchanged.
**1.6** (PC6) added the [manifest](#manifest), [capabilities](#capabilities)
(`Plugin::capabilities`, defaulted to none) and [autoload](#autoload). A bare
`.rhai` script cannot declare an API and is treated as **1.2**.
**1.7** (PC7) added [Oracle providers](#oracle-providers)
(`Registrar::oracle_provider`, Rhai `oracle_*`) and the host-performed fetch.
**1.8** (PC10) added [plugin tools](#plugin-tools) (`Registrar::tool`, Rhai
`tools()` and `tool_run(id, input, args)`): additive, so a 1.0 to 1.7 plugin
loads and behaves as before.
**1.9** (ST6) added the view kit's `Rows` pane (`PaneKind::Rows`,
`PaneModel::Rows(RowsPane)`, `RowDecl`: rows with your key, an entity ref and
row actions) and the row events `RowSelect`, `RowActivate` and `RowInvoke`,
sent only about a `Rows` pane; Rhai `kind: "rows"` and event kinds
`row_select`, `row_activate`, `row_invoke` (see `docs/PLUGIN_VIEWS.md`).
Additive: a 1.0 to 1.8 plugin loads and behaves as before, and a process
plugin's answers are read by the same Rhai readers.

**Compatibility corpus.** The plugins that loaded at API 1.2 are kept frozen in
`crates/hexe-core/tests/plugin_corpus/` with pins of what they register and how
their views look; every later minor of major 1 must pass them unedited. Later
entries are added beside them and frozen the same way (`rows-v2.rhai`,
`limits-v2.rhai`: API 1.9, the `Rows` pane).

**Budgets (Rhai).** Every Rhai hook runs under a `rhai_bridge::Budget`:
`max_operations` (deterministic op cap), `max_time` (a wall-clock deadline
enforced via `Engine::on_progress`), and string/array/map size caps. The engine
is built from a sandboxed template per call (`eval` disabled, a dummy module
resolver so `import` cannot reach the filesystem, `max_modules = 0`). A script
that exceeds its budget or errors aborts the hook; the boundary's panic
containment then disables the plugin — a runaway script never hangs the engine.

## Registration surfaces

The **Rhai** column says whether the Rhai bridge exposes the surface (every
surface is available to native plugins).

| Surface | Status | Rhai | What it does |
|---|---|---|---|
| HTTP handler (`HttpHandler`) | **built** | `on_request` / `on_response` | Observe/annotate requests and responses on the core model (read-only on the bytes; returns byte-range annotations/notes). |
| Context-menu contributor (`ContextMenuContributor`) | **built** | `context_menu` / `invoke` | Declare context-menu items against the core model; `invoke` returns declared `PluginEffect`s (notice / clipboard / open-Transmuter / finding). |
| Insertion detector (`InsertionDetector`) | **built (F3)** | `detect` | Emit extra insertion points (`{start, end, context}`) for Ritual / the scanner; the dispatcher validates and merges them with the built-ins (rule 7). |
| Passive check (`PassiveCheck`) | **built** | `inspect` | Inspect one observed exchange, emit `PluginFinding`s. Never sends. |
| Scan **matcher** (`matcher::Matcher`) | **built (M4)** | native only | The scanner's detection primitive — `evaluate(&MatchCtx) -> Verdict` over the flat 6-matcher model (reflect/signature/diff/time/callback/anomaly). Registers via `PluginRegistry::register_matcher`; built-ins and plugins load the same way. Named **matcher**, never "Oracle" (that word is the OAST tool). The scan runner that drives it is M5/M6. |
| Transmutation operation (`ops::OpDef`) | **built (TX-T10)** | `operations` / `run_operation` | A byte → byte operation for the Transmuter's recipes, listed as `plugin.<plugin-id>.<name>` under Plugins. See [Transmutation operations](#transmutation-operations). |
| Active scan check (`CheckMeta`) | **reserved (post-launch)** | — | A passive/active scanner check that emits Issues. Metadata defined; the M5/M6 scan runner is unbuilt. |
| Settings section (`SettingsSection`) | **built (PC2, core)** | `settings` / `setting` / `on_settings_changed` | One section of typed fields per plugin; hexe draws, validates and stores them, the plugin reads the values. See [Settings](#settings). |
| Storage (`PluginStore`) | **built (PC2, core)** | `store_get` / `store_set` | A small JSON store per plugin, for the project or for the user, that survives reload and restart. See [Storage](#storage). |
| Global command (`CommandProvider`) | **built (PC3)** | `commands` / `run_command` | Actions the user runs from the palette, the Space menu, Extensions or a key they bind; never bound or run by hexe. See [Commands](#commands). |
| Plugin tool (`ToolProvider`) | **built (PC10, engine)** | `tools` / `tool_run` | Isolated pure-data computation an explicit engine caller runs as a job: lines stream into job scrollback, findings become drafts. No external process, capability, hidden state or auto-run; scope policy is mandatory. See [Plugin tools](#plugin-tools). |
| Custom editor | **not yet specified** | — | Named in the design; no trait yet. |

The built surfaces live in `hexe_core::plugin::surface`; the reserved scanner
surfaces in `hexe_core::plugin::scanner`. All carry a `SurfaceMeta`/`*Meta` with
the `ApiVersion`, so the boundary version already covers the reserved shapes and
I1 freezes one contract. The scanner's fuller trait sketch (`Check`,
`PassiveCheck`/`ActiveCheck`, the driven detector state object, the structured
`Verdict`, the `ScanRegistry`) is in
[`docs/design/scanner.md`](design/scanner.md) — its "Oracle" wording is renamed
**Detector** here.

A plugin never receives a raw `net` client or `oast` handle; the engine owns all
sending, so a plugin (native or Rhai) cannot bypass scope, rate limits or the
request budget.

## The Rhai contract

A Rhai script implements a surface by defining a function; it registers the
matching surface automatically. Each hook runs in a fresh sandboxed engine under
the operation/time/size `Budget`; a hook that exceeds its budget, errors or
returns the wrong shape faults (and so disables) only that plugin. All output is
bounded and malformed entries are skipped, never faked. The PC10 `tools()` and
`tool_run(id, input, args)` functions are the strict purity exception to the
other hooks' settings/store/state API: they receive an empty scope and no hidden
links or view callbacks, so every value must be explicit in `input` or `args`.

| Function | Surface | Returns |
|---|---|---|
| `inspect(msg)` | passive check | array of finding maps `#{ title, severity, detail, side, start?, end? }` |
| `on_request(req)` / `on_response(req, resp)` | HTTP handler | outcome map `#{ notes, annotations }` |
| `context_menu(cx)` | context menu | array of item maps `#{ id, label }` (≤ 64) |
| `invoke(item_id, cx)` | context menu | array of effect maps (≤ 32), each `#{ effect, … }` |
| `detect(req)` | insertion detector | array of point maps `#{ start, end, context, name? }` (≤ 1024) |
| `views()` with `view(id)` and optionally `on_view_event(id, ev)` | view (a tab) | view maps, a model map, a response map: see [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md#a-rhai-example) |
| `settings()` and optionally `on_settings_changed(keys)` | settings section | a section map `#{ title, fields }`: see [Settings](#settings) |
| `tools()` with `tool_run(id, input, args)` | plugin tool | `[ #{ id, title, hint, input, args } ]` and `#{ lines: [...], findings: [...] }`: see [Plugin tools](#plugin-tools) |

- **Message map** (`msg` / `req` / `resp`): `method`, `path`, `status`,
  `headers` (lower-cased, first wins), `body` (lossy, size-capped). A `detect`'s
  `req` also carries `raw`, the raw request as a **blob**, so a detector can
  compute byte offsets exactly.
- **Menu context** (`cx`): `surface` (`"request"` / `"response"` /
  `"list_row"`), and `selection` (present only when text is selected)
  `#{ text, start, end }` — `text` is the lossy, capped selected bytes.
- **Effect maps** (from `invoke`): `#{ effect: "notice", text }`,
  `#{ effect: "clipboard", text }`, `#{ effect: "transmuter", text }`, or
  `#{ effect: "finding", title, severity, detail, side, start?, end? }`. An
  unknown effect is skipped.
- **Point maps** (from `detect`): `context` is a taxonomy label validated
  against `insertion::Context` (e.g. `param.value`, `header.value:custom`,
  `jwt.claim`, or a vendor `vendor.thing`); an invalid label skips that point.
  Spans are validated (bounds, boundaries, non-overlap) and merged with the
  built-ins by the dispatcher — a bad point is dropped, not fatal.
- **Helpers** every script has (script API v1, shared with hook scripts):
  `header(msg, name)`, `finding(title, severity)`,
  `finding(title, severity, side, start, end)`, `find_bytes(blob, text)`.
  `print` / `debug` do nothing (they would write on the terminal) and `sleep`
  is an error (it would block past the time budget).
- **The store** (plugin scripts only): `state_get(key)` and
  `state_set(key, value)` keep a small map per loaded script between calls
  (64 keys, 256 KiB; `state_set(key, ())` removes a key). A script's functions
  share it, so a traffic hook can count what a view shows. It is gone when the
  script is unloaded or reloaded.

**Hook scripts (P0.5) and plugin scripts.** A `[[hook]]` in `hooks.toml` can
name a script in the `scripts/` folder beside it (`fn post_receive(ex)`,
returning findings that become hook flags): same sandboxed engine, same
message maps and helpers, but loaded and toggled with the hooks, not here; see
CONFIG.md "Script hooks". A plugin script is the other way round: loaded from
`<config>/plugins/` in this tab, registering surfaces (passive check, HTTP
handler, menu, detector) rather than one hook. The decision for Rhai (over Lua
and WASM) above holds for both.

## Built-in sample plugins

`extensions.load` loads these benign hygiene samples (no working exploit), one
working sample per launch surface:

- **`plugin::demo::demo_plugin()`** (native) exercises all three surfaces: a
  cookie-flag **HTTP annotation** (`Set-Cookie` without `Secure`), a
  header-hygiene **passive check** (missing `X-Content-Type-Options: nosniff`),
  and a "Copy selection as base64" **context-menu item**.
- **`plugin::demo::rhai_demo_plugin()`** (Rhai) is a sandboxed **passive check**
  (`Server`-header disclosure).
- **`plugin::demo::rhai_http_demo_plugin()`** (Rhai) is an **HTTP handler** that
  notes responses with no `Content-Security-Policy`.

The native demo also has a **view**, the `Hosts seen` tab, and a
**transmutation operation**, `plugin.hexe.demo.rot-n` (ROT-n over ASCII
letters). The Rhai passive-check demo also declares `swap-case`
(`plugin.hexe.demo.rhai.swap-case`). The faulty demo
(`HEXE_DEMO_PLUGINS=faulty`) has `plugin.hexe.demo.faulty.misbehave`, whose
`mode` panics, spins past the plugin time or returns too much, to show each
containment.

`plugin::demo::panicking_demo_plugin()` is a deliberately panicking passive
check used by the tests to show fault containment; it is not loaded by the tab.

Two more plugins misbehave on purpose (`plugin::faulty`: a view that panics or
stalls when asked to, and a plugin that is slow to register). They are loaded
only when hexe is started with `HEXE_DEMO_PLUGINS=faulty` in its environment,
never by default; see [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md#testing-the-failure-states).

Sample `.rhai` scripts you can copy into `<config>/plugins/` live in
[`docs/examples/plugins/`](examples/plugins/): `server-header.rhai` (passive
check), `csp-note.rhai` (HTTP handler), `selection-menu.rhai` (context-menu
contributor), `bearer-insertion.rhai` (insertion detector),
`header-tally.rhai` (a view: a tab with a table and a detail pane) and
`xor-key.rhai` (a transmutation operation).

## What is not yet implemented

- **Scanner Detector / active-check engine is reserved** (Phase H); only the
  metadata and marker traits exist.
- **Custom editor / settings-panel surfaces** are named but have no trait.
  Custom **tabs** exist: [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md).
- **Scan matchers are native-only.** The Rhai bridge covers passive checks,
  HTTP handlers, context-menu contributors, insertion detectors and views; a
  `Matcher` is still native Rust.
- **Graph pivots from plugins** are offered with the graph's own pivots;
  they show in the pivot menu once that menu reads them from the graph
  (the Graph view work that follows).

## Transmutation operations

A plugin can add operations to the Transmuter's recipe engine (TX-T10, plugin
API **1.2**; additive, so a 1.0 or 1.1 plugin loads unchanged). They are listed
in the recipe view's picker under **Plugins**, marked `◇ <plugin-id>` (`~` with `[ui] glyphs = "plain"`), have an
`Add step: …` palette row while the recipe view is shown, and are named in
recipes, share strings and the Apprentice's `cook_recipe` as
`plugin.<plugin-id>.<name>` (the plugin id with `_` written `-`).

**Registration.** `Registrar::operation(Arc<dyn OpDef>)` (native) or
`fn operations()` (Rhai) per operation; the handle deregisters on unload,
disable and reload (rule 8). Refused, with the reason in the Extensions tab's
`ops` block (the plugin keeps loading): a name that is not lower-case words
joined by `-` or is longer than 48 bytes, an other name (alias) with a dot
(aliases are plain words, so one can never stand for another plugin's
`plugin.<id>.<name>`), a name or id that already resolves to an operation (a
built-in can never be replaced), a flow-control operation, a missing title,
help line or argument help line, more than 64 operations, and two plugin ids
that share a namespace (`v.my_tool` and `v.my-tool`, named in the refusal).
An argument with `secret: true` is shown masked in recipe rows and cards and
withheld from share strings and exports. A native operation's
`Operation::cost` declares its work and memory per call (the default is
linear in the input); it is charged before the call.

**What runs where.** Arguments reach the plugin only after the same strict
parse as a built-in's (types, ranges, choices; unknown keys refused). The
recipe view (`Profile::Workbench`) runs them with 5 s of plugin time per bake
and a 64 MiB output cap per step; payload runs cap each step at 1 MiB (or the
consumer's smaller cap), samples at 1 MiB.
Where a recipe runs unattended (scanner checks, Ritual, Casts: `Payload`; the
Apprentice's sample: `Sample`) they are **refused** when the recipe is built
(a step built at run from a register reference included) unless the operator
set `[transmutations] plugin_ops_outside_workbench = true` in `config.toml`
([CONFIG.md](CONFIG.md)), which a recipe, check or share string can never do;
then each such run has 250 ms of plugin time. A recipe keeps the setting it
was built under (a check built before the change keeps it until checks are
loaded again). A plugin operation never runs inline on the UI thread.

**Containment.** Every `build` and call runs contained: a panic fails that step
(`plugin <id>: panicked: …`), disables the plugin (`FAULTED`, surface
`operation`) and never trips the terminal-restore hook. Output past the step's
cap is refused (`output exceeds …`). Wall time is charged against the run's
plugin time (`plugin time (ms): … over the budget of …`); a native call is
given the time left as `OpCx::deadline` and must call `cx.check()` in a long
loop: native plugins are trusted code compiled into hexe, and a native
operation that never calls `cx.check()` can hang the thread of its bake or
scan (it is charged afterwards, never stopped). A native `OpDef::build` runs
on the UI thread (the recipe view builds the recipe after every edit, and
again when a plugin comes or goes): keep it cheap and bounded. **Liveness**: a built operation (a check's cached recipe, a bake in
flight) checks its registration before and after each call; once the plugin is
unloaded, disabled or faulted it fails with `plugin <id>: plugin unloaded` and
never calls the plugin again. A panic in any of `build`, a call, `cost` or
`warning` makes the plugin FAULTED in Extensions with the reason (the same
row and re-enable as any hook fault), and its steps then read `plugin <id>
panicked: … · it is off until you reload it in Extensions`.

**Recipes naming a plugin that is not loaded** load: the step is kept, marked
`◇ <plugin-id>` and `plugin <plugin-id> not loaded or off · load it in
Extensions`, never run (a build refuses it
unless it is off), and saved, shared and exported as it is (a share string or
export withholds all its arguments, since which are secret cannot be told).

**Magic checks** (TX-T17). A native operation may declare `OpMeta::checks`:
what an input it decodes looks like (`MagicCheck { pattern, args, … }`, design
`transmutations-engine.md` §16). At registration each pattern must start with
`^` and compile under Magic's caps (Unicode off, ≤ 1 KiB), or the check is
entropy-only (`MagicCheck::entropy`: no pattern, a range within 0–8), and each `args` must
be a JSON object the operation's argument specs accept; at most 8. Magic lists
a plugin operation whose check matches as a possible next step, but never runs
it (only built-in operations run inside a Magic search). Rhai operations
declare none yet.

Minimal native operation:

```rust
use std::sync::Arc;
use hexe_core::ops::{ArgKind, ArgSpec, Args, ArgsError, OpDef, OpError, OpGroup, OpMeta, Operation};

const ARGS: &[ArgSpec<'static>] = &[ArgSpec {
    key: "n", label: "Shift", help: "Places each letter moves",
    secret: false, required: false, random_len: None,
    kind: ArgKind::Int { min: 1, max: 25, default: 13 },
}];

struct Rot;
impl OpDef for Rot {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "rot-n", // filed as plugin.<plugin-id>.rot-n
            title: "ROT-n", group: OpGroup::Plugins,
            help: "Shift ASCII letters by n places", description: "",
            names: &[], keywords: &["caesar"], args: ARGS, flow: false, plugin: true, checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(RotOp(args.int("n") as u8))) // validated: 1..=25
    }
}

#[derive(Debug)]
struct RotOp(u8);
impl Operation for RotOp {
    fn id(&self) -> &str { "rot-n" }
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if input.len() > limit { return Err(OpError::OutputTooLarge { limit }); }
        Ok(input.iter().map(|&b| match b {
            b'a'..=b'z' => (b - b'a' + self.0) % 26 + b'a',
            b'A'..=b'Z' => (b - b'A' + self.0) % 26 + b'A',
            b => b,
        }).collect())
    }
}

// In Plugin::register:
// registrar.operation(Arc::new(Rot))?;
```

Minimal Rhai operation (bytes in, bytes out; a `for` loop over a blob yields
bytes of a type Rhai does not compare with numbers, so index it):

```rhai
fn operations() {
    [#{
        name: "xor-key",
        title: "XOR with a byte",
        help: "XOR every byte with k",
        args: [#{ key: "k", label: "Key", help: "The byte", kind: "int",
                  min: 0, max: 255, "default": 32 }],
    }]
}

fn run_operation(name, input, args) {
    let out = blob();
    for i in 0..input.len() { out.push(input[i] ^ args.k); }
    out // a blob, or a string (its UTF-8 bytes)
}
```

`input` is a blob (bytes; index it, `input[i]` is an integer 0 to 255); `args`
is a map by key: `text` and `choice` arguments arrive as strings, `int` as
integers, `bool` as booleans.

An argument map is `#{ key, label, help, kind, "default" }` (`default` is a
reserved word in Rhai: quote it) with `kind` `"text"` (`max`, at most 64 KiB),
`"bool"`, `"int"` (`min`, `max`) or `"choice"` (`choices`, an array of
strings), optionally `secret: true` (a key or passphrase: shown masked in
recipe rows and cards, withheld from share strings and exports, never in an
error or a log) and `required: true` (no usable default: the step says `fill
in` and does not build until it is given); an operation map may add
`description`, `cost` (work per 64 bytes, 1 to 1024), `names` (other names
it resolves by, an array of plain words with no dot: aliases can never spell
another operation's `plugin.<id>.<name>`) and `keywords` (search words that
never resolve). Any other key in an operation or argument map is refused at
registration with the key named, never ignored. Each call runs in a fresh sandboxed engine under the
plugin's `Budget` (operation count; its time cut to the plugin time left),
with no `state_get` / `state_set` (an operation is a pure function of its
input and arguments). A `throw` or any script error is that step's error and
does not disable the plugin; running out of operations is a `cost` error.
**Memory:** every value a script builds (an array, counted in elements, a
blob or a string, nested values included) is at most 256 KiB and never more
than the step's cap, so a Rhai operation's output is at most 256 KiB; each
call is charged its input plus 6 MiB against the run's per-call memory budget
(256 MiB in the recipe view, 8 MiB in payloads). A value over the limit fails
the step (`a script value is over 256 KiB`).

## Settings

A plugin may declare **one settings section**: a title and up to 32 typed
fields (plugin API **1.4**; additive, so a 1.0 to 1.3 plugin loads and behaves
as before). hexe draws the fields, checks what the user enters and stores the
values; the plugin **reads** them and is told which changed. It has no write
call, never draws a setting and never sees a key press.

> Status: the engine half is built (`hexe_core::field`,
> `hexe_core::plugin::settings`). The Settings tab rows, the `config.toml`
> reader and writer and the keychain for secrets are the next step of PC2;
> until then every field reads as its default.

**Where the values live.** `config.toml`, table `[plugins.<key>]`, where
`<key>` is the plugin id with every `.` written `-` (`script.tagger` →
`[plugins.script-tagger]`). Two ids that fold to one key (`a.b`, `a-b`): the
second plugin's section is refused (`config key taken by a.b`). A field key
is `[a-z0-9_]{1,32}`: no dot, so a field can never name a key outside the
plugin's own table.

**Fields.** One vocabulary for settings, operation arguments and (later) form
panes, `hexe_core::field::FieldSpec { key, label, help, secret, required,
kind }`:

| Kind | Value | Rhai keys besides `key`, `label`, `help` |
|---|---|---|
| `text` | a string | `max` (bytes, at most 4096), `"default"`, `hint` |
| `bool` | true / false | `"default"` |
| `int` | a whole number in `min..=max` | `min`, `max`, `step`, `unit`, `"default"` |
| `float` | a number in `min..=max` | `min`, `max`, `step`, `"default"` |
| `choice` | one of a list | `choices` (strings, or `#{ value, label }`), `"default"` |
| `path` | a path, as text (hexe never opens it for the plugin) | `dir` (a folder), `"default"` |
| `list` | up to 64 plain values | `item` (`"text"`, `"int"`, `"path"`, or a map such as `#{ kind: "choice", choices: [...] }`), `max_items` |
| `map` | up to 64 entries, text keys | `value` (`"text"`, `"int"`, `"bool"`), `max_entries` |

`default` is a reserved word in Rhai: write the key quoted, `"default": 50`.
An unknown key in a field map is refused, not ignored.

**Caps.** 32 fields, text 4 KiB, 64 choices, 64 list items, 64 map entries,
one level of nesting (a list of lists is refused), label 64 and help 120
characters, title 48. A declaration that breaks a rule (a bad key, a key
used twice, a second section, a taken config key, more than 32 fields) is
**refused with its reason**, listed in the Extensions tab; it is not a fault
and the plugin's other surfaces stand. What is merely too long is cut.

**Values.** A value in the config that does not fit its field (a number out
of range, text where a number belongs) reads as the field's **default** and
is listed as a problem; the message never repeats the value.

**Secrets.** A field with `secret: true` is kept in the OS keychain (service
`hexe`, account `plugin/<plugin id>/<field>`: the id, never the folded
config key, so `a.b` and `a-b` never share a secret), shown masked, never written to
`config.toml`, never logged. There is no plain-text fallback: a secret found
in the config table is ignored and reported. hexe reads the keychain off
the UI thread when the section registers and when the user saves or removes
a secret; `SettingsHandle::secret` and `setting_secret(key)` answer what it
holds, or nothing when it is unset or there is no keychain. The plugin is
told the key changed, never the value. Reading a secret needs the `secrets`
capability (see *Capabilities*): a directory plugin asks for it in its
`plugin.toml`, a native plugin declares it in `Plugin::capabilities()`, and
a bare script cannot hold it (its secret fields are left out and
`setting_secret` answers `()`).

**Project values.** A field with `project: true` may be set by the open
project (`project.toml`, `[settings.plugins.<key>]`); that value wins while
the project is open. A secret can never be a project field (the section is
refused: `a secret cannot be set by a project`).

**Native.**

```rust
use hexe_core::field::{FieldKind, FieldSpec};
use hexe_core::plugin::{Plugin, Registrar, SettingsSection};

// in Plugin::register:
let settings = registrar.settings(SettingsSection::new("Tagger", vec![
    FieldSpec {
        key: "limit".into(), label: "Rows kept".into(), help: String::new(),
        secret: false, required: false,
        kind: FieldKind::Int { min: 10, max: 5000, step: 1, unit: "rows".into(), default: 200 },
    },
]))?;                       // Err = refused, with the reason; safe to ignore
settings.get("limit");      // Some(FieldValue::Int(200)): the user's value, else the default
settings.all();             // every field that is not a secret
settings.secret("token");   // the keychain's text; None unless `capabilities()` declares `secrets`
```

`SettingsHandle` is cheap to clone and usable from any thread. After the
user changed a setting, hexe calls `Plugin::on_settings_changed(&self, keys)`
(defaulted, API 1.4) on the plugin's worker thread, contained like every
hook: a panic there disables the plugin.

**Rhai.**

| Function | What |
|---|---|
| `fn settings()` | read once when the script registers; returns `#{ title, fields: [ #{ key, label, kind, … } ] }`. A malformed answer is a refused section |
| `setting(key)` | the field's value (the user's, else the default), or `()` for a key the section does not declare and for a secret |
| `setting_secret(key)` | the secret's text, or `()` when it is unset, there is no keychain, or the plugin does not hold `secrets` (always `()` in a bare script: `needs a plugin.toml`) |
| `fn on_settings_changed(keys)` | optional; called with the array of changed field keys. hexe asks the script's views for their models afterwards |

`settings()` alone is not a plugin: a script still needs one of the surface
functions. A script that defines its own `setting` or `store_get` function
keeps its own: a script's functions win over hexe's.

## Storage

Every plugin has two small **JSON stores** that survive reload, unload and
restart (plugin API 1.4):

| Scope | Lives in | For |
|---|---|---|
| `project` | `<project>/plugins/<key>/store.json` | what belongs to the engagement; refused while no project is open |
| `user` | `<data dir>/plugins/<key>/store.json` | what follows the user across projects |

`<data dir>` is hexe's data directory, the one that holds the CA and the
projects: `--data-dir` when given, else the platform default. `<key>` is the
plugin's config key (see [Settings](#settings)). Files are
written atomically, owner-only (0600), by hexe, off the UI thread. The format
is `{ "format": "hexe.plugin-store/v1", "plugin": "<id>", "entries": {…} }`.

A store is **read when the plugin registers** (on the loader's thread), so a
store call never touches a file wherever the plugin's code runs; a Rhai
script is handed its stores only if its source names `store_get`,
`store_set` or `store_available`.

**Caps.** 256 keys; a key is 1 to 64 bytes; a value is at most 64 KiB as
JSON text and 16 levels deep; a store holds at most 1 MiB. A write over a cap
is an **error** to the plugin and changes nothing; nothing is ever cut.

**Native.**

```rust
use hexe_core::plugin::StoreScope;

// in Plugin::register:
let store = registrar.store(StoreScope::User)?;   // Err = refused (no project open, …)
store.set("tags", Some(serde_json::json!(["a", "b"])))?;   // None removes the key
store.get("tags");                                // Option<serde_json::Value>
store.keys();                                     // sorted
```

`PluginStore` is cheap to clone and usable from any thread, but the first
call may read the file: never use it on the UI thread.

**Rhai.** The scope is `"project"` or `"user"`.

| Function | What |
|---|---|
| `store_get(scope, key)` | the value, or `()` (also when the store cannot be used) |
| `store_set(scope, key, value)` | keeps text, numbers, true/false, arrays and maps; `()` removes the key. An error (over a cap, no project open, an unreadable store file) is a script error with the reason: catch it with `try { … } catch (e) { … }` or the hook fails |
| `store_available(scope)` | whether the store can be used now |

As with `state_set`, `store_set` is refused inside `view(id)`; after any
other call that wrote to a store, hexe asks the script's views again.
`state_get` / `state_set` are unchanged: the session store, emptied on
reload.

**What a plugin cannot do.** It gets no path and no file handle: it cannot
read or write anything but its own two stores, and cannot reach another
plugin's. A store is **owned by the plugin id**, not the folded key: a store
file that names another plugin id is left alone, never read, written or
deleted for this one, so `a.b` and `a-b` never share data. A store
file with another format tag, that does not parse or is over 1 MiB is **left
alone**: the plugin sees an empty store, every write is refused, hexe never
writes over a file it could not read, and the Extensions tab says why. A
store whose plugin is not loaded is never touched. Nothing deletes stored
data except the user, from the Extensions tab.

[`docs/examples/plugins/tagger.rhai`](examples/plugins/tagger.rhai) uses two
settings and the store: a list of tags that survives a restart.

## Commands

A plugin may offer **global commands** (plugin API **1.5**; additive): actions
with no menu or view of their own that the user runs from the command palette
(`Extensions: ◇ <plugin>: <title>`), the Space menu's `◇ Plugins` group, the
Extensions tab, or a key **the user** binds. hexe never binds a command and
never runs one by itself: each run is one user action.

**What a command is.** An id (`[a-z0-9_]`, 1 to 32), a title (cleaned, 32
cells), an optional hint (cleaned, 80 cells) and an optional suggested key.
The key is only shown (`suggests F5`) when no `[global]` key has it; it is
never bound. Caps: **16 commands a plugin, 128 in all**. A command over a cap,
with a bad or a duplicate id, is **refused** (the plugin still loads; the
Extensions tab lists it with why, and one toast says how many).

**How it runs.** On the plugin's own worker thread, never the UI thread; one
command per plugin at a time (a second is refused with `busy · still
running`, not queued). It gets what is selected in the tab on screen (the same
`MenuContext` a context menu gets) and answers like a view action: a
`ViewResponse` whose effects (a toast, a Recast tab, a finding draft, an
exchange to open) are clamped and carried out the way a view's are; no effect
says `◇ <plugin>: <title> · done`. A panic or a script over its budget faults
the plugin like any other surface. Past 250 ms the status line says the
command is running; past 2 s that hexe is waiting for it.

**Keys.** A command is bound in `keymap.toml`, in a table named after the
plugin id with every `.` written `-`:

```toml
[plugincmd-script-tagger]
clear_tags = "F7"
```

The table is read for the plugin's commands while it is loaded and kept, inert,
while it is not. A chord a built-in `[global]` key already has does nothing for
the command; the keymap warns about it at load. `Copy keymap line` (action
`extensions.copy_command_key`, unbound) in the Extensions tab copies the two
lines for the selected command.

**Native.**

```rust
use hexe_core::plugin::{CommandDecl, CommandProvider, MenuContext, ViewResponse};

struct Cmds;
impl CommandProvider for Cmds {
    fn commands(&self) -> Vec<CommandDecl> {
        vec![CommandDecl::new("clear_tags", "Clear tags").hint("Empty the tag list").key("F7")]
    }
    fn run(&self, id: &str, cx: &MenuContext) -> ViewResponse {
        ViewResponse::default()
    }
}
// in Plugin::register:
registrar.command(std::sync::Arc::new(Cmds))?;
```

**Rhai.** `commands()` returns `[ #{ id, title, hint, key } ]`;
`run_command(id, cx)` gets the same `cx` as `invoke` and returns
`#{ effects: [...] }` (or `()`). A script that defines `commands()` must define
`run_command(id, cx)`. Commands alone make a script a plugin.
[`docs/examples/plugins/tagger.rhai`](examples/plugins/tagger.rhai) has two.

## Graph

A plugin can add its own data to the entity graph (the hosts, ports,
endpoints, params, credentials and findings HEXE derives from the project),
react when the graph changes, and offer actions on entities. Plugin API
version **1.1** added these surfaces; a 1.0 plugin loads unchanged.

### The four surfaces

All four are registered through the same `Registrar` as every other
surface, each returns a handle, and unloading the plugin drops them all.

| Surface | Native (`Registrar`) | Rhai |
|---|---|---|
| Component | `graph_component::<T>("risk", Some("Risk"))` → `GraphComponent<T>` | `components` in `fn graph()`, then `graph_set` / `graph_get` |
| Relation kind | `graph_relation("linked")` → `GraphRelation` | `relations` in `fn graph()`, then `graph_relate` |
| System | `graph_system(Arc<dyn GraphSystem>)` | `fn on_graph_change(changes)` |
| Pivot provider | `graph_pivot_provider(Arc<dyn GraphPivotProvider>)` | `fn graph_pivots(entity)` and `fn graph_invoke(item, key)` |

- A **component** is JSON stored under `plugin.<plugin id>.<name>`. A native
  plugin reads and writes it as its own serde type `T`; the title, if given,
  names the component in the UI.
- A **relation kind** is `plugin.<plugin id>.<name>`, from one entity to
  another.
- A **system** says what it reacts to (`GraphInterest`: component names,
  relation kinds, entity events), receives the coalesced changes since its
  last run as `PluginChange`s, and answers with writes in a `GraphOps`.
- A **pivot provider** names the components an entity must carry
  (`requires`), returns rows (`PivotItem { id, label, group }`) for such an
  entity, and answers a selected row with effects (`invoke`): the same
  effects a context-menu item can return (a notice, the clipboard, the
  Transmuter, a finding draft).

### Keys

A plugin names entities by the text of their key, never by an internal id.
One form per kind:

```text
host:ip:10.0.0.5
host:name:shop.example
port:ip:10.0.0.5/tcp/443
endpoint:ip:10.0.0.5/tcp/443/GET /admin/
param:ip:10.0.0.5/tcp/443/GET /admin/?query:id
cred:<credential id>
finding:<uuid>
```

Only the canonical text is a key (`host:ip:010.0.0.5` is not). Keys come
from the changes a system receives and from the read functions, so a
plugin rarely builds one itself.

### Names and namespaces

Everything a plugin writes is in its own namespace, `plugin.<plugin id>.`. The
name it declares has no dot in it (`acme` may not declare `notes.verdict`: that
would be the `verdict` of the plugin `acme.notes`).
A Rhai script loaded from `<config>/plugins/graph-risk.rhai` has the id
`script.graph-risk`, so its `risk` component is
`plugin.script.graph-risk.risk`. Built-in components are read by their
plain names (`host`, `port`, `endpoint`, `param`, `finding`, `seen`, `tags`,
and so on) and built-in relation kinds as `contains`, `found_on`,
`authenticates_to` and `reflects`. Any component can be read; only the
plugin's own declared ones can be written.

### What a plugin cannot do

- It cannot create, delete, merge or alias entities: it writes on entities
  that exist.
- It cannot set or remove a built-in component, another plugin's
  component, or one it did not declare; the same for relation kinds.
- It never sees an internal entity id.
- It cannot send anything, get a network client or an OAST handle, or make
  a scope decision. The graph is for display and filtering; nothing that
  sends, scans or runs a tool reads plugin data.
- It never draws: rows and effects are data the front end shows.

### Caps, budgets and strikes

| Limit | Value |
|---|---|
| Components / relation kinds / systems / pivot providers per plugin | 64 / 32 / 8 / 8 |
| One value | 64 KiB of JSON, nesting depth 32 |
| One batch of writes (one system run) | 1,024 operations and 1 MiB; a larger batch is refused whole |
| Changes handed to one run | 2,048 (more: one `resync` instead) |
| Waiting changes per system | 64 change logs or 65,536 changes (more: one `resync` instead) |
| Listing reads (`keys_with`, `neighbors`) | 1,000 entries |
| Pivot rows per provider and entity | 16; labels cut to 80 characters, control and invisible formatting characters (bidi overrides, zero-width) removed |
| A native system run | 250 ms |
| A Rhai call | the script budget (500,000 operations, 250 ms; interrupted when exceeded) |

Systems run on tasks of their own, never where HEXE records traffic or
keeps its own graph data current: a slow plugin only delays its own
changes. A run reads the graph in short sections, so it never holds HEXE
up. Writes are checked when they are applied: a refused write is counted
and the rest of the batch still lands; a write on an entity that went away
in the meantime is skipped and not held against the plugin.

A plugin gets a **strike** for a run that panics, a run over its budget, a
batch with a refused write, or three chains within ten minutes that kept
the graph busy (its writes caused changes that caused more, and HEXE cut
the chain after 8 rounds). The three are counted over a sliding ten-minute
window, whatever the plugin's other batches did in between, so a second
system that comes to rest does not hide one that loops; a cut that comes
from HEXE's own work, or settles together with it, is not counted, and
the cuts a strike was given for are not counted again. One cut now and
then is never held against a plugin. After **three strikes** the plugin
is disabled and the Extensions tab shows it as FAULTED with the last
reason; enabling it again clears its strikes. A pivot provider is asked while HEXE holds the graph,
so one that takes longer than 250 ms is a strike too.

A native system cannot be stopped once it runs. Each run has a thread of
its own (never one HEXE needs for its own work), a system is never started
again while its last run is still out, and a run still out after 60
seconds disables the plugin at once. At most 16 runs are out at a time
across all plugins; a plugin that hangs keeps its thread until HEXE exits,
so restart HEXE after fixing one.

### What persists

Plugin components and plugin relations are saved with the project and come
back when it opens again, whether or not the plugin is loaded then: rows of
a plugin that is not loaded stay in the project untouched. Unloading a
plugin never deletes its data; only the plugin's own remove does.

### Native: the types

```rust
pub trait GraphSystem: Send + Sync {
    fn meta(&self) -> &SurfaceMeta;
    fn interest(&self) -> GraphInterest;   // asked once, at registration
    fn run(&self, cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps);
}

pub trait GraphPivotProvider: Send + Sync {
    fn meta(&self) -> &SurfaceMeta;
    fn requires(&self) -> Vec<String>;     // components an entity must all have
    fn pivots(&self, cx: &GraphCx<'_>, entity_key: &str) -> Vec<PivotItem>;
    fn invoke(&self, item: &str, entity_key: &str) -> Vec<PluginEffect>;
}
```

`GraphCx` reads: `exists(key)`, `has(key, name)`, `value(key, name)`,
`get(&component, key)`, `components(key)`, `keys_with(name, limit)`,
`neighbors(key, relation, Dir::In | Dir::Out, limit)`. `GraphOps` writes:
`set(&component, key, &value)`, `remove(&component, key)`,
`relate(from, &relation, to)`, `unrelate(from, &relation, to)`, and the
`*_named` forms with a full name. A `PluginChange` has a `kind`
(`EntityAdded`, `EntityRemoved`, `EntityMerged`, `ComponentSet`,
`ComponentRemoved`, `RelationAdded`, `RelationRemoved`, `Resync`), the
entity's `key` (none for a removed entity), the `component` or `relation`,
and `other` (a relation's target, a merge's survivor). A `Resync` means
changes were dropped (the first run after loading, an overflow, a rebuild
of the graph): read again what you need.

A complete native example that counts the findings on each host is
[`crates/hexe-tui/tests/graph_plugin/example.rs`](../crates/hexe-tui/tests/graph_plugin/example.rs).

### Rhai: the functions

A script declares what it owns and reacts to in `fn graph()`:

```rhai
fn graph() {
    #{
        components: #{ risk: "Risk" },   // short name: title ("" for none); or a list of names
        relations: ["linked"],
        subscribe: #{ components: ["finding"], relations: ["found_on"], entities: false },
        pivots: ["risk"],                // graph_pivots is asked on entities with all of these
    }
}
```

A short name (`risk`) is the script's own (`plugin.<id>.risk`); a name with
a dot, or a built-in name, is taken as written.

| Function | Does |
|---|---|
| `graph_get(key, name)` | the component's value, `true` for a built-in component that is present, `()` when absent |
| `graph_has(key, name)` | whether the entity has the component |
| `graph_keys(name, limit)` | keys of up to `limit` entities with the component |
| `graph_neighbors(key, kind, "in" or "out", limit)` | keys related by `kind` |
| `graph_set(key, name, value)` | sets an own component (maps, arrays, strings, numbers, booleans) |
| `graph_remove(key, name)` | removes an own component |
| `graph_relate(from, kind, to)`, `graph_unrelate(from, kind, to)` | adds or removes an own relation |

`on_graph_change(changes)` gets an array of maps
`#{ kind, key, component, relation, to, into }` (only the fields that
apply; `kind` is `entity_added`, `entity_removed`, `entity_merged`,
`component_set`, `component_removed`, `relation_added`,
`relation_removed` or `resync`). Its writes are collected and checked like
a native plugin's.

`graph_pivots(entity)` gets `#{ key, components, values }`, where `values`
holds the script's own components on that entity by short name, and
returns rows `#{ id, label, group }` (`group` optional: `related`,
`enrich`, `evidence`). The read and write functions answer nothing there.
`graph_invoke(item, key)` returns effect maps, as `invoke` does for a
context-menu item.

### A worked example

[`docs/examples/plugins/graph-risk.rhai`](examples/plugins/graph-risk.rhai)
counts the findings on each host (on the host or on one of its ports or
endpoints), stores the count and a level as `risk`, and offers "Explain
risk" on every host that carries it. Its system, in full:

```rhai
fn on_graph_change(changes) {
    let hosts = #{};
    for c in changes {
        if c.kind == "resync" {
            for f in graph_keys("finding", 1000) {
                for place in graph_neighbors(f, "found_on", "out", 100) {
                    let h = host_of(place);
                    if h != () { hosts[h] = true; }
                }
            }
        } else if c.kind == "relation_added" || c.kind == "relation_removed" {
            if "to" in c {
                let h = host_of(c.to);
                if h != () { hosts[h] = true; }
            }
        } else if c.kind == "component_set" && "key" in c {
            for place in graph_neighbors(c.key, "found_on", "out", 100) {
                let h = host_of(place);
                if h != () { hosts[h] = true; }
            }
        }
    }
    for h in hosts.keys() {
        let n = findings_under(h);
        graph_set(h, "risk", #{ findings: n, level: level_of(n) });
    }
}
```

`host_of` walks `contains` up from a port or endpoint to its host;
`findings_under` walks it down and counts the distinct findings
`found_on` each place. Copy the file into `<config>/plugins/` and load
plugins from the Extensions tab.

## Oracle providers

*Built (PC7, plugin API 1.7; design `docs/arch/plugin-contributions.md`
§6.9, §6.10 (b); UX `docs/ux/oracle.md` §19).* A plugin can be the Oracle
backend: `[oracle] backend = "plugin:<id>/<name>"`, picked in Settings ›
Oracle › Backend (`◇ <title>`). Example: `docs/examples/plugins/line-oast/`.

**What it needs.** A `plugin.toml` with `oracle.provider` and one `net:<host>`
per host it talks to, and an `[[oracle]]` entry per provider name. A
registration without the grant, or of a name the manifest does not declare,
is refused with the reason (never a fault).

**The Rhai contract.** Five functions; the script never holds a socket and
never sees the secret key:

```text
fn oracle_providers()                          -> [ #{ name, title } ]
fn oracle_register(name, cfg, session)         -> request map | ()
fn oracle_payload(name, cfg, session, id)      -> "<id>.<domain>"
fn oracle_poll(name, cfg, session)             -> request map
fn oracle_parse(name, cfg, session, response)  -> [ #{ id, protocol, remote, at, raw } ]
```

- `cfg`: the plugin's settings (not secrets; `setting_secret(key)` with the
  `secrets` grant); `session`: `#{ public_id }`, the client's correlation id.
- `oracle_payload` is asked once per client, with `id = session.public_id`;
  HEXE then mints `<payload label>.<domain>` itself (a payload label starts
  with the correlation id), so inserting a payload runs no script.
- A request map is `#{ method, url, headers: #{ name: value }, body }`
  (`method` defaults to `GET`; `body` text or a blob). `response` is
  `#{ status, headers, body, truncated }` (`body` text cut to the script's
  string budget on a character boundary; a cut answer is also a toast and an
  activity line, since interactions past the cut may be missing). A `429` or `5xx` answer is not given to `oracle_parse`:
  Oracle shows the server unreachable and retries.
- An entry of `oracle_parse`: `id` is text holding the payload (its label or
  the whole host name); `protocol` `dns`, `http`, `https`, `smtp` or
  `smtps`; `remote` `ip` or `ip:port`; `at` Unix seconds; `raw` the query,
  request or transcript (text or blob).
- Every call runs under the plugin's Rhai budget; an error stops Oracle with
  the reason.

**What HEXE checks.** At most 1000 entries a poll (the rest counted);
entries whose payload is not this client's dropped and counted (a forged
interaction cannot appear); `raw` cut to 64 KiB; `at` clamped to now; ids
derived from the entry, so a repeated entry is one interaction. Interactions
carry the plugin id.

**Host-performed fetch.** Each request goes only to a host the plugin holds
`net:` for (exact name, checked at every request, so a revoke is immediate),
never to a host in the project's scope (`<host> in scope · use send`), at
most 60 a minute per plugin, over `https` only (`http` just to a loopback
address written as an IP, e.g. `http://127.0.0.1:8765` for a local test
server; `localhost` or any other name does not count), through HEXE's own client (no cookie jar,
redirects not followed), 5 s host-side timeout, 2 MiB answer cap. A name is
resolved once and every address it resolves to is checked; the request then
goes to the checked address. Refused: loopback, link-local, private, shared,
unique-local, unspecified, multicast and broadcast addresses (unless the grant
names the IP itself, e.g. `net:127.0.0.1` for a local test server), in-scope
IPs, and HEXE's own listeners (the proxy, HEXE's browser, the Apprentice's MCP server; even
by literal IP). HEXE writes `Host`, `Content-Length` and `Connection`; a request
that sets them, or has control characters in a header, is refused. Every
fetch is a line in the activity log.

**A new host asks again.** The user agrees to a provider with the hosts it was
granted at that time. A `net:` host granted later stops Oracle until the user
has answered a notice that names it; nothing is sent there before. The answers
are kept on the user's machine, not in the project.

**Never a fallback.** Provider not loaded, not granted, faulted or failing to
build: Oracle is off with the reason on the Oracle tab; it starts on the
provider when it comes back, and never on another backend.

*Not yet:* the `fetch` view effect with `on_fetch(id, response)` for a
plugin's own views (§6.10 (b), first sentence) and native providers (a native
plugin is granted no `oracle.provider`); process providers come with PC8.

## Plugin tools

*Built (PC10, plugin API 1.8, engine surface only; design
`docs/arch/plugin-contributions.md` §6.12; the Jobs tab rows are a follow-up).*
A plugin can declare **tools**: pure sandboxed computation the user runs as a
job — a job kind that calls into the plugin on a worker thread instead of
spawning a process. Example: `docs/examples/plugins/host-permutator/`.

**Why no external binaries.** A plugin never declares an external binary or its
process arguments and never routes process execution through consent — not even
behind a capability. `ToolDecl.args` are different: they are validated data
passed explicitly to the pure function, never command-line arguments. External
tools remain `config.toml`-only (`[tools.<id>]`), where the user reads and vets
the command line. PC7's host-performed fetch is HTTP-only to granted hosts and
does not change this trust class; it is not wired into tools in v1.
There is **no capability** for tools in v1 either: the Rhai sandbox is the
security boundary, exactly as for Transmuter operations (TX-T10) — no process,
network or file access, and the op/time/memory budgets apply.

**The contract.** `fn tools()` declares, `fn tool_run(id, input, args)` runs:

```text
fn tools()                   -> [ #{ id, title, hint, input, args: [ <field map> ] } ]
fn tool_run(id, input, args) -> #{ lines: [ … ], findings: [ … ] }
```

- `id` is `[a-z0-9_]{1,32}`; `title` (≤ 32) and `hint` (≤ 80) are cleaned and
  cut, never refused for length. `input` is `"hosts"`, `"exchanges"`,
  `"selection"` or `"none"` (default `"none"`); `args` are field maps in the
  same shape `settings()` uses. An absent optional string field takes its
  default; a present non-string `id`, `title`, `hint` or `input` refuses that
  entry with `BadArg`, while valid siblings stand. Caps: **8 tools a plugin,
  64 in all**; a tool over a cap, with a bad or duplicate id or a bad argument
  spec is **refused** with its reason (the plugin still loads; Extensions
  lists it). Title clashes reserve the suffix before truncation and always
  finish with a unique title of at most 32 characters.
- `input` reaches the script shaped by the declaration: `#{ hosts: […] }`,
  `#{ exchanges: […] }`, `#{ text }` for `"selection"`, `#{}` for `"none"`.
  `args` is a map of field values.
- **Hexe mediates all input.** The single public registry dispatch requires a
  `TargetPolicy`; `PluginToolRequest::new` defaults to `AlwaysConfirm`, never
  `AlwaysAllow`. Only `Allowed` hosts reach the provider, input is shaped to
  the declaration, and an all-dropped nonempty host set is refused before
  dispatch. Mixed input reports the dropped hosts. `AlwaysAllow` is only an
  explicit trusted-automation/test choice. Arguments are validated against the
  declared fields before the script sees them, and a missing non-required
  argument is filled with its default. A plugin never reads history directly.
- **Strictly pure data functions.** Both functions run in a fresh sandbox with
  an empty scope and no `setting`, `setting_secret`, store, `state_get` /
  `state_set`, linked view notifier or other callback. A hidden call is an
  error, not a read or write. Every required value is explicit in `input` or
  `args` (manifest settings are not implicit tool input), so PC8 can mirror
  the functions one to one as newline-delimited JSON-RPC params/results.
- **Never auto-runs.** Every run is one explicit user action (rule 9); nothing
  in the engine starts a tool by itself.
- **Output.** Lines are cut to ≤ 4096 lines and ≤ 512 bytes a line (character
  boundary cuts), then stream through the jobs redaction path into a bounded
  scrollback; findings become **drafts** — the user's to promote, never stored
  and never filed into the Map in v1 (`JobImport::Filed` is for external
  tools). A non-map result or present non-array `lines`/`findings` field is an
  outer-shape fault. Within those arrays, non-string lines and finding
  elements that are not maps with a string `title` are skipped; valid siblings
  survive. Optional finding fields keep the shared Rhai readers' defaults.
- **Declaration accounting and lifecycle.** The entire Rhai-bounded
  declaration array is processed; malformed early entries cannot hide a valid
  tail. Each registration generation owns a refusal log bounded at 64 rows and
  its counted `RefusalOverflow(count)` accounting, rather than sharing old
  counts with another generation. Live simultaneous handles keep independent
  rows; direct handle drop destroys exactly its own generation. Each host
  ticket has one shared result payload and a one-shot run claim behind
  `Pending → Accepted | Cancelled` validity. `PluginHost::finish` accepts only
  a result whose ticket, plugin, registry and shared origin match the current
  pending entry; mismatched pairs are rejected without taking the payload or
  cancelling the result generation. Only acceptance permits loaded-disabled
  suspension, and accepted validity is terminal for stale-result drops. The
  first pending/owner result cancels only its own cohort on abandonment;
  duplicate run handles are non-owning on drop. Unload cancels pending tickets
  before late runs. Cancelled runs skip access creation and tool storage;
  every owned slot, refusal and overflow log is destroyed. Ticketed access
  ownership prevents an older cancellation from erasing a newer generation's
  record, and an access preset alone never resurrects rows.
- **Faults.** A script error, a budget overrun or a wrong **outer** result
  shape in `tool_run` panics inside containment: the plugin is FAULTED (surface
  `tool`) and only that plugin is disabled, like `run_command`. A script that
  defines `tools()` but not `tool_run(id, input, args)` fails to load with a
  clear reason; `tools()` returning a non-array fails the load; malformed
  entries are refused with reasons while valid entries stand.

**Native.**

```rust
use hexe_core::plugin::{ToolDecl, ToolInput, ToolInputData, ToolArgs, ToolOutput, ToolProvider};

struct Permutate;
impl ToolProvider for Permutate {
    fn tools(&self) -> Vec<ToolDecl> {
        vec![ToolDecl::new("permute", "Permute subdomains").input(ToolInput::Hosts)]
    }
    fn run(&self, id: &str, input: &ToolInputData, args: &ToolArgs) -> ToolOutput {
        ToolOutput { lines: input.hosts.clone(), findings: Vec::new() }
    }
}
// in Plugin::register:
registrar.tool(std::sync::Arc::new(Permutate))?;
```

**The engine surface.** `PluginRegistry::{register_tool, tools, tool_refusals,
run_tool}` and `Registrar::tool` follow `command.rs` (registry-with-handles:
unload drops them; a disabled plugin's tools are gone). `run_tool` takes a
mandatory scope policy and is the single provider-dispatch choke point. The
jobs bridge is `hexe_core::jobs::PluginToolJob::start(registry, request)`:
an explicit engine caller first builds `PluginToolRequest`, supplies input,
validated-data args and a policy, then starts one run for the user's action.
The worker uses that same scoped dispatch and returns a handle whose `output()`
pages the redacted scrollback and whose `wait()` returns the lines, finding
drafts, dropped hosts and any refusal or fault. No process is spawned and no
shell is involved. **PC10 has no Jobs-tab row or Action**; the example is
engine-only and does not imply one exists. The JSON-RPC mirror and Jobs-tab
integration remain separate follow-ups.
