---
title: Configuration files
description: Where HEXE reads config.toml, keymap.toml and theme.toml, and how to start your own.
sidebar:
  order: 75
---

You will find HEXE's configuration directory, start a `config.toml` from the built-in defaults, and know how HEXE treats a key it does not know.

![Settings, Files section: "Where hexe reads its configuration". It shows the config directory with a Copy path button, config.toml present, keymap.toml and theme.toml absent, and the layers built-in, config.toml and the example project.](../../assets/shots/cfg-files.svg)

## The three files

HEXE reads up to three TOML files from one directory. None of them is required: with no files you get the built-in defaults.

| File | Holds |
|---|---|
| `config.toml` | Settings: display, mouse, proxy, logging, tools and the rest. |
| `keymap.toml` | Key bindings, one `[context]` table per context. See [Rebind a key](/docs/guides/workspace/keymap). |
| `theme.toml` | Colours over a built-in palette. See [Pick colours and a theme](/docs/guides/workspace/themes). |

The directory is:

| System | Directory |
|---|---|
| Linux | `~/.config/hexe/` (`$XDG_CONFIG_HOME/hexe`) |
| macOS | `~/Library/Application Support/hexe/` |
| Windows | `%APPDATA%\hexe\config\` |

Settings › Files (<kbd>Ctrl</kbd>+<kbd>G</kbd>, <kbd>e</kbd>, then <kbd>i</kbd>) shows the directory HEXE is really using, which files exist, and the layers in effect.

## Steps

1. Create the directory and print the built-in `config.toml` into it:

   ```sh
   mkdir -p ~/.config/hexe
   hexe --print-default-config > ~/.config/hexe/config.toml
   ```

   The printed file lists every key with its default and a comment, so it doubles as the reference.

   ![Terminal output of hexe --print-default-config: the header comment explaining where the file goes, that it is layered over the defaults, that unknown keys are warnings, and the start of the [ui] table.](../../assets/shots/cfg-default-config.svg)

2. Delete what you do not change. Your file is layered over the built-in defaults table by table, so it only needs the keys that differ. For example, to scroll five lines per wheel notch:

   ```toml
   [mouse]
   scroll_lines = 5
   ```

3. Save the file. HEXE watches the directory and applies the change about 200 ms after the save. If the edit is broken, HEXE reports it and keeps the last good configuration active.
4. To use another directory, for one engagement or to experiment, start HEXE with `--config-dir`:

   ```sh
   hexe --config-dir ~/engagements/acme/hexe-config
   ```

## Unknown keys and errors

- **Unknown key** (a typo, or a key from a newer HEXE): a warning, and the key is ignored. The rest of the file still applies. Warnings show in Settings › Problems.
- **Wrong type or value** (`scroll_lines = "three"`): an error naming the file, line and column. The last good configuration stays active.
- **`keymap.toml`**: an unknown context drops that table, an unknown action or a bad chord drops that one entry, each with a warning. Only a TOML syntax error rejects the whole file.
- **`theme.toml`**: a value that is not a colour is an error and the file is not applied; an unknown token is a warning.
- **Old names.** Table and action names from before HEXE's tools were renamed are still read, with a warning naming the new one.

## What goes in keymap.toml and theme.toml

`keymap.toml` maps an action id to a chord or a list of chords, inside the context where it applies. An empty list unbinds:

```toml
[global]
"focus.next" = ["tab", "f12"]   # Tab and F12
"app.redraw" = []               # unbound

[recast]
"recast.cast" = ["f5"]          # only F5: Ctrl+Space no longer casts
```

The default keymap, with comments, is built into HEXE. No command prints it: read the live keys in the help overlay (<kbd>?</kbd>) or Settings › Keymap, or the full list at [Key bindings](/docs/reference/keybindings).

`theme.toml` can set `inherits` (the base palette) and the tables `[palette]`, `[ui]`, `[syntax]`, `[severity]`, `[diff]` and `[highlight]`.

## Local override files

There is no second `config.toml` that overrides the first. The only override files next to `config.toml` are for [hexe launch](/docs/guides/workspace/launch): `kitty.local.conf`, `wezterm.local.lua`, `ghostty.local.conf` or `konsole.local.profile`, loaded last into the terminal window HEXE opens. A project can also carry its own render settings, which Settings › Files lists as the project layer.

## The window title

With `[ui] set_title = true` (the default; Settings › Display › Window title), HEXE shows the open project in the terminal's window title, for example `acme · hexe`, and restores the previous title when it exits.

## Result

You have a `config.toml` you control, HEXE picks up your edits as you save, and Settings › Files shows which files it read.

## Next

- [Change a setting](/docs/guides/workspace/settings)
- [Every configuration key](/docs/reference/config)
- [Command-line options](/docs/reference/cli)

<!-- covers: config.* -->
