---
title: Konsole
description: Use HEXE's Konsole profile, know which keys arrive in Konsole, and undo it.
sidebar:
  order: 91
---

Konsole is the terminal HEXE's default keys are tested in, with HEXE's own profile. You will open HEXE in it, or add the profile to your own Konsole.

## The short way: a window of its own

```sh
hexe launch --term konsole
```

Every default HEXE key arrives in this window, except <kbd>Menu</kbd>, which Konsole keeps for its context menu (use <kbd>Shift</kbd>+<kbd>F10</kbd>). Your Konsole settings are not changed: HEXE keeps the profile in its cache directory and hands it to this one window. Konsole itself keeps only <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> and <kbd>V</kbd>, <kbd>Shift</kbd>+<kbd>Insert</kbd>, <kbd>Ctrl</kbd>+<kbd>+</kbd> / <kbd>-</kbd>, <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>0</kbd> and <kbd>F11</kbd>.

To change the font, put this in `konsole.local.profile` next to `config.toml`:

```ini
[Appearance]
Font=Hack,12
```

## Add the profile to your own Konsole

1. Run `hexe konsole install`. It writes four files to `~/.local/share/konsole` and lists them: `HEXE.profile`, `HEXE.colorscheme`, `HEXE.keytab` and `shortcuts/HEXE`. If one of them exists and was changed, it asks first. Your default profile and `konsolerc` stay as they are.
2. Start it with `konsole --profile HEXE`, or pick **HEXE** from Konsole's list of profiles. HEXE starts in it directly.
3. To undo it, run `hexe konsole remove`.

`--dir <PATH>` uses another directory, `--force` does not ask. HEXE never writes through a symlink; if your Konsole directory is one, name the real directory with `--dir`.

### Keys your own Konsole takes first

A profile cannot change Konsole's shortcuts. With Konsole's defaults, these HEXE keys do not arrive there:

| Key | What Konsole does with it |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd>, <kbd>I</kbd> | watch the tab for activity or silence |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> | bookmark |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> | menu bar |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd>, <kbd>T</kbd>, <kbd>W</kbd> | new window, new tab, close tab |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> | print |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> | save the output |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> and <kbd>.</kbd> | settings, copy input to tabs |
| <kbd>Shift</kbd>+<kbd>F10</kbd>, <kbd>Menu</kbd> | Konsole's menu |
| <kbd>Alt</kbd>+<kbd>F</kbd>, <kbd>N</kbd>, <kbd>O</kbd>, <kbd>P</kbd>, <kbd>S</kbd> | buttons of the tool bars, while those are shown |

HEXE shows the other key of such an action first and marks these `(konsole)`. You can:

- use `hexe launch --term konsole`, which does not have the problem;
- hide Konsole's tool bars, which frees the <kbd>Alt</kbd> keys;
- change the shortcuts in Konsole's **Configure Keyboard Shortcuts**. The installed scheme `HEXE` (**Manage Schemes**) frees them all at once, but **for every Konsole window**, not only for HEXE.

## What the key table does

Konsole before 26.08 sends the same bytes for <kbd>Ctrl</kbd>+<kbd>I</kbd> and <kbd>Tab</kbd>, and for <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> and <kbd>Ctrl</kbd>+<kbd>R</kbd>. HEXE's key table sends its own sequence (`CSI u`) for these keys, and HEXE reads it.

It does so only while a full-screen program runs. A shell prompt in the same profile gets the usual keys. Another full-screen program in it (an editor, a pager) gets the new sequences too: nano, for example, types a few stray characters on <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> and ignores <kbd>Ctrl</kbd>+<kbd>I</kbd>. That includes the editor HEXE opens for you.

Konsole 26.08 speaks the kitty keyboard protocol, on by default (`KittyKeyboardEnabled` in the profile's `[Terminal Features]`; HEXE's profile sets it). HEXE then uses the protocol and the key table is idle. Konsole's own shortcuts still come first. HEXE has not been tried in 26.08 yet.

## Inside tmux

tmux reads the new sequences and passes the plain keys on, so HEXE inside tmux behaves as in any other terminal without the protocol: it shows the alternate keys first. This was the same in tests (tmux 3.5a) with `extended-keys on`; `extended-keys always` lets <kbd>Ctrl</kbd>+<kbd>,</kbd> and <kbd>Shift</kbd>+<kbd>Enter</kbd> through, but no <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+letter. Konsole's own shortcuts are taken before tmux sees them, too.

## Next

- [Open HEXE in its own window](/docs/guides/workspace/launch)
- [Rebind a key](/docs/guides/workspace/keymap)
