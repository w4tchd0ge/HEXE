---
title: Change a setting
description: Open Settings, find a value, change it, and know when the change takes effect.
sidebar:
  order: 70
---

You will open the Settings tool, change a value, and see where HEXE wrote it and whether it applies at once or at the next start.

![Settings with the Mouse section open. Scroll lines is selected and now reads 4 lines, marked as changed; the footer says "Default 3 · set in config.toml:5 · applies now" and offers a Reset to 3 button.](../../assets/shots/cfg-settings.svg)

## Before you start

- Settings writes to the `config.toml` of your config directory, also in the example project. To try things without touching your own file, start HEXE with a scratch directory: `hexe --example --config-dir /tmp/hexe-try`. See [Configuration files](/docs/guides/workspace/config-files).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>e</kbd>. Settings opens with two panes: **Sections** on the left and the selected section's settings on the right. You can also press <kbd>Space</kbd> then <kbd>,</kbd>, or run **Go to Settings** from the command palette. From inside a tool, **Open settings for this tool** in the palette jumps straight to that tool's section.
2. Pick a section. Move with the arrow keys and press <kbd>Enter</kbd> or <kbd>Right</kbd>, or press the section's letter while the Sections list has focus (for example <kbd>m</kbd> for Mouse). The letters are listed in the table below.
3. Move to a setting with <kbd>Down</kbd> and <kbd>Up</kbd>. The footer under the list shows the setting's key (such as `[mouse] scroll_lines`), what it does, its default, whether it is in your `config.toml`, and when it applies.
4. Change the value:
   - <kbd>Enter</kbd> edits a text or number, toggles a box, opens the value menu or runs a button.
   - <kbd>Space</kbd> toggles a box or picks the next value.
   - <kbd>Right</kbd> and <kbd>Left</kbd> (or <kbd>l</kbd> and <kbd>h</kbd>) step a number or a choice; <kbd>Shift</kbd>+<kbd>Right</kbd> and <kbd>Shift</kbd>+<kbd>Left</kbd> step ten at a time.
   - With the mouse, click a value chip, a `[x]` box or the `‹ ›` arrows.
5. Read the footer. It now says `set in config.toml:<line>`. There is no Save button: every change is written to `config.toml` at once.
6. To go back to the default, press <kbd>Delete</kbd> on the setting (or click `[ Reset to … ]` in the footer). This removes the key from the file.
7. To undo the last change you made in Settings during this session, press <kbd>Ctrl</kbd>+<kbd>Z</kbd>.

## What happens when you change a value

- **Written in place.** HEXE edits only the bytes of that key; your comments and the order of the file stay as they were. The first change creates `config.toml` (owner-only, mode 0600, with a short header comment).
- **Checked first.** Before writing, HEXE loads the new file in a dry run. A change that would fail to load, or add a warning, is refused. A change is also refused if the key was edited on disk since Settings read it.
- **Applied or marked for restart.** Each setting says `applies now` or `restart` in its footer, and a section where everything waits for a restart says `· restart` in its title. Settings read only at startup are those in Proxy, Jobs, Oracle, Scanner (except `passive` and `trusted_origins`), Logging, Startup, and three Apprentice keys (`confirm`, `confirm_checks`, `timeout_secs`). Everything else, colours and keys included, applies at once.
- **Asks before weakening security.** A value that weakens a security property, such as turning **Verify upstream TLS** off again after you turned it on, opens a dialog that explains the risk first.

![Settings, Proxy section, with a dialog titled "Stop verifying upstream certificates?" explaining that HEXE would accept any certificate, with Stop verifying and Cancel buttons.](../../assets/shots/cfg-settings-weaken.svg)

*Turning off certificate checks asks first.*

## Other keys in Settings

| Key or palette action | What it does |
|---|---|
| <kbd>v</kbd> | Shows a masked secret for 30 seconds, then hides it again. |
| <kbd>Ctrl</kbd>+<kbd>E</kbd> (**Copy config.toml path**) | Copies the path of `config.toml` to the clipboard. It does not open an editor. |
| **Copy setting key** (palette or right-click) | Copies the setting's key, for example `mouse.scroll_lines`, to use in a file or a note. |
| <kbd>/</kbd> | Filters the sections and settings by name. |

## The sections

Letters work while the Sections list has focus. They are provisional and may change; the help overlay (<kbd>?</kbd>) shows the current ones.

| Section | Letter | What you set there |
|---|---|---|
| Problems | <kbd>q</kbd> | Shown only when the last load had errors or warnings: each one, with a jump to its section. |
| Proxy | <kbd>p</kbd> | Listen address, Intercept on start, Verify upstream TLS. Read at startup. |
| Scope | none | Manual request scope enforcement. |
| Browser | <kbd>b</kbd> | The browser HEXE opens: binary, profile, refuse out of scope. |
| Display | <kbd>d</kbd> | Key labels, Theme, Colour depth, Accent, Glyphs, Terminal, Inside (multiplexer), Brief folds, Window title, and the buttons `[ Choose your terminal… ]` and `[ Choose your colours… ]`. |
| Mouse | <kbd>m</kbd> | Double-click time, Scroll lines, Hover highlight. |
| Clipboard | <kbd>c</kbd> | Clipboard backend and the OSC 52 size limit. |
| Render | <kbd>r</kbd> | The render view: renderers for HTML, PDF, images and SVG, image protocol, cache, Chromium and PDF limits. |
| Oracle | <kbd>l</kbd> | Oracle settings. Read at startup. |
| Apprentice | <kbd>a</kbd> | Apprentice settings, with `[ Test connection ]`, `[ Use <id> ]`, `[ Start · Tier 1 ]`, `[ Start · Tier 2… ]` and `[ Stop ]`. The API key is kept in the system keychain, never in the file. |
| Scanner | <kbd>s</kbd> | Scanner settings. |
| Jobs | <kbd>o</kbd> | Settings for external tool jobs. Read at startup. |
| Findings | <kbd>f</kbd> | Findings settings. |
| Target | <kbd>t</kbd> | Target and Map settings. |
| Wordlists | <kbd>w</kbd> | Configured wordlists, listed read-only, with a `+ add wordlist` row. |
| Startup | <kbd>u</kbd> | What HEXE opens at start, and whether the walkthrough and terminal step were seen. |
| Tutorial | <kbd>h</kbd> | Tutorial mode, All tips, and `[ Start the tutorial ]`, `[ Open example project ]`, `[ Practice tasks ]`, `[ Reset tutorial progress ]`. |
| Logging | <kbd>n</kbd> | Log level. Read at startup. See [Logs and crash reports](/docs/guides/workspace/logging). |
| Keymap | <kbd>y</kbd> | The keymap editor. See [Rebind a key](/docs/guides/workspace/keymap). |

After the `read-only` separator come sections you read here and edit in the file by hand:

| Section | Letter | What it lists |
|---|---|---|
| Editors | <kbd>e</kbd> | The external editors from `[editors]`. |
| Tools | <kbd>v</kbd> | External tools configured as `[tools.<id>]`. |
| Actions | <kbd>x</kbd> | Service actions configured as `[[actions]]`. |
| Project | <kbd>z</kbd> | The open project's own settings. |
| Files | <kbd>i</kbd> | Where HEXE reads its configuration: the directory, which of the three files exist, `[ Copy path ]` buttons and `[ Show keyboard shortcuts ]`. |

If `config.toml` does not parse at all, Settings shows the last good configuration read-only, together with the problem, until you fix the file. A single broken value in a file that parses can be fixed or reset in place.

## Result

The new value is in `config.toml` and the setting shows `set in config.toml:<line>`. If it says `applies now`, the screen already uses it; if it says `restart`, quit and start HEXE again.

## Next

- [Configuration files](/docs/guides/workspace/config-files)
- [Pick colours and a theme](/docs/guides/workspace/themes)
- [All configuration keys](/docs/reference/config)

<!-- covers: settings.* -->
