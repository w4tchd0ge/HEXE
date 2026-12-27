---
title: Open HEXE in its own window
description: Use hexe launch so the terminal does not take HEXE's keys, and tell HEXE which terminal it runs in.
sidebar:
  order: 90
---

You will start HEXE in a terminal window that HEXE configures itself, so the terminal's own shortcuts do not swallow <kbd>Ctrl</kbd> and <kbd>Alt</kbd> chords, and tell HEXE which terminal you use so it shows the right keys.

![The "Your terminal" card over Traffic: HEXE could not tell which terminal this is, and lists kitty, WezTerm, Ghostty, Alacritty, foot, iTerm2, Terminal.app, Windows Terminal, GNOME Terminal / VTE, Konsole, xterm, Linux console and Other, with checkboxes for tmux, zellij and screen and the buttons Use this and Use auto.](../../assets/shots/cfg-terminal.svg)

## Before you start

- For `hexe launch`: kitty, WezTerm, Ghostty or Konsole installed (Ghostty and Konsole not on macOS). Without one, HEXE simply runs in the current terminal.

:::caution[Experimental]
This is not finished. What works today: `hexe launch` builds the command line and the terminal configuration for kitty, WezTerm and Ghostty and both are tested byte for byte, but only the Konsole window has been tried in the real terminal so far. If the window does not appear, start `hexe` directly.
:::

## Steps: open HEXE with hexe launch

1. Run:

   ```sh
   hexe launch
   ```

   HEXE picks the terminal in this order: `--term`, then `[launch] terminal` in `config.toml`, then the first of kitty, Ghostty, WezTerm and Konsole found on your `PATH`. It opens a window titled `HEXE` with HEXE inside.

   ![Terminal output of hexe --help, showing the usage line "hexe launch [--term kitty|wezterm|ghostty] [--no-user-style] [-- OPTIONS]" and the description of launch, --term and --no-user-style.](../../assets/shots/cfg-launch-help.svg)

2. To choose the terminal, pass `--term`:

   ```sh
   hexe launch --term wezterm
   ```

   Or set it once in `config.toml` (`"auto"`, `"kitty"`, `"wezterm"`, `"ghostty"` or `"konsole"`):

   ```toml
   [launch]
   terminal = "kitty"
   ```

3. To pass options to the HEXE inside the window, put them after `--`:

   ```sh
   hexe launch -- --example
   ```

   HEXE checks them before any window opens. `--help`, `--version`, `--print-default-config`, `--list-projects` and another `launch` cannot be passed this way; HEXE stops with `'<option>' cannot be passed to a launched hexe`.

4. If no supported terminal is installed, HEXE prints this line on stderr and runs in the terminal you are in:

   ```text
   hexe: launch: no supported terminal found (kitty, ghostty, wezterm, konsole); running here instead
   ```

## What the launched window changes

HEXE writes a terminal configuration into its cache directory (`~/.cache/hexe/term/` on Linux) on every start: `kitty.conf`, `wezterm.lua` or `ghostty.conf`. It includes your own terminal configuration (colours, font) first, then clears the terminal's shortcuts and mouse actions. The only shortcut it keeps is <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd>, paste. Konsole works a little differently: see [Konsole](/docs/guides/workspace/konsole).

![The first lines of HEXE's bundled kitty settings: clear_all_shortcuts yes, clear_all_mouse_actions yes, macos_option_as_alt yes, confirm_os_window_close 0, enable_audio_bell no, with comments explaining each.](../../assets/shots/cfg-launch-kitty.svg)

*The kitty settings `hexe launch` starts from.*

- **Your own colours and font left out:** `hexe launch --no-user-style`.
- **Your own additions:** put them in `kitty.local.conf`, `wezterm.local.lua` or `ghostty.local.conf` next to `config.toml`. HEXE loads that file last. Do not edit the file in the cache directory: its first line says `Written by hexe launch on every start: changes here are lost.`
- **No windows inside windows:** the launched HEXE carries `HEXE_LAUNCHED=1`, so `hexe launch` typed inside it runs HEXE in that window instead of opening another.
- **Desktop menu:** HEXE ships a `hexe.desktop` entry that runs `hexe launch`, so you can start it from your desktop's application menu without a terminal. The window class is `hexe` (Ghostty: app id `io.hexe.Hexe`).

Shortcuts that your window manager, desktop or operating system takes are still taken before any terminal sees them.

## Steps: tell HEXE which terminal it runs in

The terminal profile does not change your keymap, what HEXE sends, or scope. It sets hints: which of an action's keys is shown first, and what `auto` means for colour depth, glyphs and the image protocol.

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>, type `Choose your terminal` and press <kbd>Enter</kbd> (or Settings › Display › `[ Choose your terminal… ]`). A new user sees this card at first start as **Your terminal**.
2. HEXE preselects the terminal it detected from the environment (`TERM`, `TERM_PROGRAM`, `KITTY_WINDOW_ID`, `WT_SESSION`, `VTE_VERSION` and similar). Move to yours with <kbd>Up</kbd> and <kbd>Down</kbd>, or pick **Other**.
3. Under **Also inside**, tick the multiplexer you run HEXE in, if any: tmux, zellij or screen.
4. Choose `[ Use this ]`, or `[ Use auto ]` to go back to detection.

The same values are plain settings in `config.toml` and Settings › Display:

| Key | Settings › Display | Values |
|---|---|---|
| `[ui] terminal` | Terminal | `auto`, `kitty`, `wezterm`, `ghostty`, `alacritty`, `foot`, `iterm2`, `terminal-app`, `windows-terminal`, `gnome`, `konsole`, `xterm`, `linux-console`, `other` |
| `[ui] multiplexer` | Inside | `auto`, `none`, `tmux`, `zellij`, `screen`. Keys the multiplexer takes are shown last, marked with its name. |
| `[ui] key_labels` | Key labels | `physical` labels a chord by the US key you press (`Ctrl+Shift+.`); `produced` by the character it gives (`Ctrl+>`), closer to non-US key caps. |

HEXE turns on the kitty keyboard protocol only when the terminal confirms it supports it. Many <kbd>Ctrl</kbd>+<kbd>Shift</kbd> primaries depend on it, which is why each has an alternate key (see [Rebind a key](/docs/guides/workspace/keymap)).

## Result

HEXE runs in a window where every chord reaches it, and its help, palette and hints show the keys that work in your terminal first.

## Next

- [Konsole](/docs/guides/workspace/konsole)
- [Rebind a key](/docs/guides/workspace/keymap)
- [Command-line options](/docs/reference/cli)

<!-- covers: launch.*, terminal.* -->
