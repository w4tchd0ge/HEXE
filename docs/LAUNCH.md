# `hexe launch`: a window of its own

Terminals bind many Ctrl and Alt chords themselves (new tab, copy, font
size), and those never reach HEXE. `hexe launch` opens HEXE in a dedicated
window of **kitty**, **Ghostty**, **WezTerm** or **Konsole** (Ghostty and
Konsole not on macOS) with a
HEXE-owned terminal config that clears the terminal's shortcuts, keeping
only `Ctrl+Shift+V` for paste:

```sh
hexe launch                              # first of kitty, ghostty, wezterm, konsole on PATH
hexe launch --term konsole               # or [launch] terminal in config.toml
hexe launch --no-user-style -- --temp    # without your terminal theme; hexe gets --temp
```

Everything after `--` goes to the launched hexe. Your own terminal config
(colours, font) is loaded first unless `--no-user-style`; put overrides in
`kitty.local.conf`, `wezterm.local.lua`, `ghostty.local.conf` or
`konsole.local.profile` next to
HEXE's `config.toml` (`~/.config/hexe/` on Linux), loaded last. With none of
them installed, HEXE says so and runs in the current terminal.
`hexe.desktop` (in `crates/hexe-tui/assets/`) starts `hexe launch` from a
desktop menu; the window class is `hexe` (Ghostty: app id `io.hexe.Hexe`,
X11 instance name `hexe`).

The terminal is looked up in the absolute entries of `PATH` only (a `.` or
other relative entry is skipped, so nothing runs from the working
directory). The option names in the kitty, Ghostty and WezTerm configs were checked against each
terminal's documentation and the command lines and files are tested byte
for byte, but `hexe launch` has not yet been tried in a real kitty, Ghostty
or WezTerm window: please report anything that does not work.

## Konsole

HEXE ships a Konsole profile and tests its default keys in it (Konsole
25.04). `hexe launch --term konsole` opens a window on it where every
default key arrives, `Menu` apart, and leaves your Konsole settings alone.
To have the profile in your own Konsole as well:

```sh
hexe konsole install             # says which files it writes; asks before replacing one you changed
konsole --profile HEXE           # starts HEXE
hexe konsole remove              # undo
```

In your own Konsole its shortcuts still take a few keys first: see the
[Konsole guide](site/guides/workspace/konsole.md).

One limit remains: shortcuts of the window manager, the desktop and the OS
(workspace switching, screenshots, input-method switching) are taken before
any terminal sees them. Rebind those in your desktop settings if HEXE needs
the chord.
