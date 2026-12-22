# Config & keybindings

How to configure HEXE and bind keys — an **orientation**, not an exhaustive list.
For every key and every setting, this page points you at the two reference docs:

- **[`docs/CONFIG.md`](../CONFIG.md)** — every `config.toml` / `theme.toml` key,
  with defaults.
- **[`docs/KEYBINDINGS.md`](../KEYBINDINGS.md)** — every default chord, by context.

> Prefer to learn by doing? The [Tutorials](10-Tutorials.md) use these chords in
> context. For *why* the keymap avoids `Alt+`, see
> [Design decisions](11-Design-Decisions.md#the-no-alt-keymap).

---

## The config files

HEXE reads up to **three optional TOML files** from one directory. None is
required; with no files you get the built-in defaults.

| File | Contents |
|---|---|
| `config.toml` | Settings: UI, mouse, editors, proxy, logging, render, Oracle, Apprentice, clipboard, tools/actions. |
| `keymap.toml` | Keybinding overrides, per context. |
| `theme.toml` | Colours: palette and token overrides over a built-in theme. |

**Where they live:**

| Platform | Directory |
|---|---|
| Linux, BSD | `$XDG_CONFIG_HOME/hexe`, usually `~/.config/hexe` |
| macOS | `~/Library/Application Support/hexe` |
| Windows | `%APPDATA%\hexe\config` |

`hexe --config-dir <path>` uses another directory (a per-engagement setup or a test
fixture). To start a fully-commented `config.toml` that doubles as the reference:

```sh
mkdir -p ~/.config/hexe
hexe --print-default-config > ~/.config/hexe/config.toml
```

Then delete everything you don't change — your file only needs the keys that differ.

**Layering.** Built-in defaults first, your files merged on top: `config.toml` is
merged table by table (setting one key leaves its siblings at default); `keymap.toml`
replaces a given action's bindings (`[]` unbinds it); `theme.toml` overrides are
validated (unknown tokens warn, bad colours error). Unknown `config.toml` keys warn
and are ignored; wrong types/values are startup errors naming file:line:column.

**Hot reload.** HEXE watches the config directory and reloads all three files ~200 ms
after a save. If the new files don't load, the error is reported and the **last good
config stays active** — nothing applies partially. A few settings only matter at
startup (`[proxy] listen`, `intercept_on_start`, `[startup] mode`, `[logging] level`,
`[oracle]`, `[apprentice]`): restart to apply.

Full details — errors/warnings, aliases, the Settings-tool write model — are in
[`docs/CONFIG.md`](../CONFIG.md).

### Project files

A project is a directory (under `<data>/projects/<name>/`, or any directory),
guarded by a `flock` on `project.lock`:

```
project.toml      project id, settings, per-project action edits
scope.toml        the scope rules
history.sqlite    the one engagement DB (traffic + findings + assets)
recast.json       saved Recast tabs
credentials.toml  keychain references (0600; secrets live in the OS keychain)
canary.toml       canaries and their match forms
oast/             the Oracle client + oast.sqlite (0600)
```

Switching projects **re-execs** HEXE (a process per project keeps the lock
stale-free). See [`docs/ux/projects.md`](../ux/projects.md) and
[Transaction store](sub/store.md).

---

## The main `config.toml` sections

A quick map — see [`docs/CONFIG.md`](../CONFIG.md) for every key.

| Section | What it sets |
|---|---|
| `[ui]` | UI preferences: `shell` (`lens`, the default, or `classic`), theme, colour depth, glyphs, terminal, key-label style. |
| `[mouse]` | `scroll_lines`, `double_click_ms`, capture behaviour. |
| `[editors]` | External-editor commands (`Ctrl+E`); per-tool overrides. |
| `[proxy]` | `listen` address/port (default `127.0.0.1:8080`), `intercept_on_start`, upstream TLS. |
| `[startup]` | `mode` (`prompt`/`last`/`default`), `walkthrough_seen`. |
| `[logging]` | `level` for HEXE's own modules (file only, never stdout). |
| `[oracle]` | OAST backend: `backend` (`none`/`interactsh`), `server_url`, `token`, `poll_interval_secs`, `accept_invalid_certs`. Off by default; read at startup. |
| `[apprentice]` | Agent send confirmation: `confirm` (`mutations`/`all`/`none`), `timeout_secs`. **The scope cage is not configurable** — out-of-scope is always dropped. Read at startup. |
| `[clipboard]` | `backend` (`auto`/`osc52`/`native`/`internal`) and `osc52_max_bytes` for Copy/Cut/Paste. |
| `[render]` | HTML/image/PDF rendering: `[render.renderer]`, `[render.chromium]`, `[render.pdf]`, `[render.limits]`, per-project overrides. See [Render](sub/render.md). |
| `[jobs]` | External-tool job settings. |
| `[findings]`, `[target]` | Findings stash and Target/scope behaviour (e.g. `url_template`). |
| `[tools.<id>]`, `[[actions]]`, `[wordlists]` | Ad-hoc tools, service actions (nmap/ffuf/nxc), wordlist locations. See [Tools, Target & Services](sub/tools-target.md). |

A few that are easy to miss:

- **`[oracle]`** — a public interactsh server's operator sees every interaction with
  your payloads; use a self-hosted server for sensitive work. `http://` to a
  non-local host or `accept_invalid_certs = true` raises a visible insecure marker.
- **`[apprentice]`** — `confirm` gates **operator approval only, never scope**. The
  loopback-only bind, quarantined agent notes and per-send attribution
  (`source = apprentice`, `listener_port = 8081`) are all fixed.
- **`[clipboard]`** — OSC 52 works over SSH; HEXE never *reads* the terminal
  clipboard (use the terminal's own paste). Copies are text; non-UTF-8 bytes become
  U+FFFD.

### The Settings tool

The last tab, **Settings** (palette: *Go to Settings*), edits `config.toml` in place,
**one key at a time**: only the edited key's bytes change (comments kept), the changed
file is validated through the real loader before writing, and an edit made outside
HEXE is never clobbered. Reset-to-default *removes* the key (Settings never writes a
default value). Writes go through one atomic, off-UI-thread queue shared with Render's
*Save as default*. See [`docs/ux/settings.md`](../ux/settings.md).

### `theme.toml`

Override the palette and semantic tokens over a built-in theme. Unknown tokens warn;
bad colours are errors. See [`docs/CONFIG.md`](../CONFIG.md#themetoml) and
[`docs/ux/theme.md`](../ux/theme.md).

---

## The no-ALT keymap model

HEXE binds a **single chord per action** — no leader keys, no key sequences. Because
`Alt+` chords are unreliable (macOS Option, legacy `ESC x` splitting, Caps Lock,
WM/IME grabs), the keymap uses:

- **A kitty-protocol `Ctrl+Shift+…` primary**, listed first in help and the palette.
  HEXE enables the kitty keyboard protocol when the terminal offers it.
- **An `Alt+…` fallback** behind it — what a legacy terminal can send when
  `Ctrl+Shift+letter` collapses to `Ctrl+letter`.

So, for example, *Go to Recast* is `Ctrl+Shift+R` (kitty) with `Alt+Shift+R` as the
fallback; *Go to Scanner* is `Ctrl+Shift+S` / `Alt+Shift+S`. Chords that need kitty
are marked `(kitty)` in help and listed after the deliverable ones; an action whose
**only** keys need kitty gets a startup warning. Letters whose legacy collapse would
hit a consequential action — `d` (Drop), `f` (Forward), `q` (Quit) — are never used
as `Ctrl+Shift+` primaries (a guard test enforces this).

Rationale and the full decided tables:
[`docs/ux/keymap-no-alt.md`](../ux/keymap-no-alt.md) and
[Design decisions](11-Design-Decisions.md#the-no-alt-keymap).

### A starter set of global chords

The most-used actions (shipped defaults in
`crates/hexe-tui/assets/keymap.default.toml`; `[global]`, so available everywhere):

| Action | Chord(s) |
|---|---|
| Command palette | `Ctrl+Shift+P`, `Ctrl+P` |
| Navigation menu (lenses, tools, bench) | `Ctrl+G`, `Ctrl+Shift+G` |
| Space menu (go, act on the selection, find, app) | `Space` in a list, `Alt+;` anywhere |
| Mode menu (insertion points, mark rows, resize panes, intercept) | `F8` |
| Help overlay | `?`, `F1` |
| Quit (asks first) | `Ctrl+Q` |
| Next / previous tool | `Ctrl+.` / `Ctrl+,` (kitty), `Alt+.` / `Alt+,`, `Ctrl+PgDn`/`Ctrl+PgUp` |
| Next / previous pane | `Tab` / `Shift+Tab` |
| Context menu | `Shift+F10`, `Menu`, `Alt+M` |
| Toggle intercept | `Ctrl+T` |
| Forward / drop (in Intercept) | `Ctrl+Space` / `Ctrl+D` |
| Find (a message's bottom bar, a list's filter) | `Ctrl+F` |
| Send to Recast / Go to Recast | `Ctrl+R` / `Ctrl+Shift+R` (`Alt+Shift+R`) |
| Send to Ritual | `Ctrl+I` (kitty), `Alt+I` |
| Send to Transmuter | `Ctrl+Shift+T` (`Alt+Shift+D`) |
| Reveal insertion points | `F9` (`Alt+G`) |
| Go to Scanner | `Ctrl+Shift+S` (`Alt+Shift+S`) |
| Go to Canary | `Ctrl+Shift+M` (`Alt+Shift+M`) |
| Go to Oracle / Copy-or-insert payload | `Ctrl+Shift+O` (`Alt+Shift+C`) / `Ctrl+Shift+Y` (`Alt+C`) |
| Go to Findings / Create finding from this | `Alt+Shift+F` (`Ctrl+Shift+G` is the navigation menu) / `Ctrl+Shift+B` (`Alt+F`) |
| Go to Tools | `Ctrl+Shift+J` (`Alt+Shift+J`) |
| Toggle Raw \| Render | `Ctrl+Shift+E` (`Alt+R`) |
| Apprentice drawer / Halt | `Ctrl+Shift+A` (`Alt+Shift+A`) / `Shift+F9` |
| Open in external editor / Copy | `Ctrl+E` / `Ctrl+C` |

The quick-menu chords are provisional defaults (the default layout is still being
settled). *Go to tool 1–9* has **no default chord** — bind `tab.select.1`…`9`
yourself, use the navigation menu, the rail (lens shell) or click the tab bar
(classic shell, `[ui] shell = "classic"`). Tool-local chords (in Recast, Ritual, Scanner, Canary, Target,
Transmuter, Scry, Oracle, Findings, Settings) live in their own contexts; see
[`docs/KEYBINDINGS.md`](../KEYBINDINGS.md#defaults-by-context).

### Contexts

Focus is a **path of contexts**, innermost first; lookup walks outward and the first
context that binds a chord wins. `[global]` is always last, and text-entry contexts
(`editor`, `text_input`, `palette`) keep plain typing keys for the widget. Examples:

- Proxy HTTP history table → `global > proxy > history > list`
- Recast request/response → `global > recast > editor`
- Insertion mode → `global > insertion` (a modal, non-text-entry context with its
  own keys: `Tab`/`Shift+Tab` move, `Enter`/`Space` open the dropdown, `s` quick-scan,
  `m` mark, `Esc` leave)

The full context chain table is in
[`docs/KEYBINDINGS.md`](../KEYBINDINGS.md#contexts).

---

## How to rebind

Put overrides in `keymap.toml`, keyed by `"action.id"`, per context table:

```toml
[global]
# Bind "Go to tool 3" (unbound by default)
"tab.select.3" = "alt+3"

[recast]
# Replace Recast's Cast binding
"recast.cast" = ["ctrl+space", "f5"]
```

Each `"action.id" = chord(s)` entry **replaces** that action's bindings in that
context; an empty list (`[]`) unbinds it; entries you don't mention keep their
defaults. An unknown context drops that table; an unknown action id or an unparsable
chord drops that one entry (with a warning) and keeps the default; a chord that
**conflicts** with another action in the same context is dropped (your binding),
the default kept, and a warning names both.

**Canonical chord form:** letters are lowercase with a `shift` modifier; punctuation
is stored as the produced character with shift dropped (`ctrl+shift+.` ≡ `ctrl+>`;
see `keymap/chord.rs`). **No leader keys** — a `keymap.toml` with a `[keymap]` table
or a `"ctrl+g x"` sequence loads with a warning and those entries are ignored.

**Rebinding in Settings.** Settings › Keymap captures a key and writes `keymap.toml`
for you (the first change creates it, `0600`, with a header comment). Renamed tools'
old names are read as aliases with a deprecation warning
(`[repeater]`→`[recast]`, `[intruder]`→`[ritual]`, `[decoder]`→`[transmuter]`,
`[collaborator]`→`[oracle]`); the new name wins if both are set. See
[`docs/KEYBINDINGS.md`](../KEYBINDINGS.md#rebinding-in-settings--keymap) and
[`docs/KEYBINDINGS.md`](../KEYBINDINGS.md#renamed-names--aliases).

### Discoverability

You never have to memorise a chord:

- **`?` / `F1`** — the help overlay, generated from the **live** keymap (your
  rebindings included), deliverable chords first and `(kitty)` chords after.
- **`Ctrl+Shift+P` / `Ctrl+P`** — the command palette, which lists **every action**
  with its current binding; type a few letters to find it.
- **The status bar** shows contextual quick actions for whatever you're standing on.

---

## Environment variables

HEXE's env vars are `HEXE_*` (old `TRAWL_*` names are read once as a warned fallback
during migration):

| Variable | Effect |
|---|---|
| `HEXE_LOG` | Log filter for HEXE's modules. Precedence: `HEXE_LOG` > `--debug` > `[logging] level`. |
| `HEXE_KEYCHAIN` | Credential backend selector; `memory` is a testing-only switch (no plaintext fallback). |

Command-line flags do the rest: `--config-dir <path>`, `--project <name|path>`,
`--temp` (throwaway project), `--list-projects`, `--log-dir`/`--data-dir`, `--debug`,
`--print-default-config`, `--help`/`--version`. (`HEXE_LIVE_INTERACTSH`/`HEXE_LIVE_OAST`
and the `HEXE_TEST_*` vars are for the test suite, not normal use.) Run `hexe --help`
for the authoritative list and the log-file location.

---

## See also

- [`docs/CONFIG.md`](../CONFIG.md) — the exhaustive `config.toml` / `theme.toml`
  reference.
- [`docs/KEYBINDINGS.md`](../KEYBINDINGS.md) — every default chord, by context.
- [`docs/ux/keymap-no-alt.md`](../ux/keymap-no-alt.md) — the no-ALT remap and its
  decided tables.
- [TUI shell](sub/tui-shell.md) — the Action dispatch, keymap and theming internals.
- [Tutorials](10-Tutorials.md) · [Design decisions](11-Design-Decisions.md) ·
  [Home](Home.md).
