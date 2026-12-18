---
title: Rebind a key
description: Give an action another key in the keymap editor or in keymap.toml, or remove one.
sidebar:
  order: 80
---

You will give an action a new key in Settings › Keymap, remove a key you do not want, and do the same by hand in `keymap.toml`.

![Settings › Keymap, Global context. Focus next pane now has two keys, Tab and F12, with a change mark; the line above the list reads "keymap.toml · 1 override · 0 warnings" and the footer says "set in keymap.toml:4".](../../assets/shots/cfg-keymap-3.svg)

## Before you start

- The keymap editor writes `keymap.toml` in your config directory. To experiment, start HEXE with a scratch directory: `hexe --example --config-dir /tmp/hexe-try`.

## Steps: in the keymap editor

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>e</kbd> to open Settings, then <kbd>y</kbd> for the Keymap section.
2. On the **Context** row, press <kbd>Left</kbd> or <kbd>Right</kbd> (or click `‹` `›`) to pick the context: Global, or a tool such as Recast. Each context lists its actions in three groups: **Bound here**, **From Global** and **Not bound**. To find an action in any context, press <kbd>/</kbd> and type part of its title, id or key.
3. Move to the action with <kbd>Down</kbd>. Press <kbd>Right</kbd> to walk along its key chips to `+ add` (to add a key) or to the key you want to replace.

   ![The Keymap section with Focus next pane selected and its + add chip highlighted; the footer says "Focus next pane · Enter adds a key".](../../assets/shots/cfg-keymap-1.svg)

   *Select the action, then its `+ add` chip.*

4. Press <kbd>Enter</kbd> (or double-click the chip). The panel says **Press the new key · Esc cancels**. Press the key. Every key counts, even <kbd>Ctrl</kbd>+<kbd>Q</kbd>; <kbd>Esc</kbd> or a click cancels.
5. The panel shows what the terminal sent, for example **Got F12 · the terminal sent F12**. Choose `[ Bind ]` with <kbd>Enter</kbd>, `[ Other key ]` to try again, or `[ Cancel ]`.

   ![The capture panel under the list: "Focus next pane · [global] · add a key", "Got F12 · the terminal sent F12", and the buttons Bind, Other key and Cancel.](../../assets/shots/cfg-keymap-2.svg)

   *HEXE shows the key it received before binding it.*

6. HEXE writes the change to `keymap.toml` at once (the first change creates the file) and the new key works immediately. <kbd>Ctrl</kbd>+<kbd>Z</kbd> undoes it.

If the key already belongs to another action in the same context, the panel says so and offers to take it over in the same write:

![The capture panel reporting "Got F8", then "F8 is Open mode menu here: only one can have it", with the buttons "Bind, unbind it", Other key and Cancel.](../../assets/shots/cfg-keymap-conflict.svg)

*`[ Bind, unbind it ]` moves the key and removes it from the other action.*

A key that would be hidden by a binding in another context on the focus path is reported the same way. Giving a Global action a key inside another context adds an entry to that context only; the Global keys keep working.

## Remove a key or go back to the default

- **Remove one key:** select its chip and press <kbd>Delete</kbd> (palette: **Remove key from action**).
- **Back to the defaults for this context:** select the `+ add` chip and press <kbd>Delete</kbd>, or use the reset button in the footer (palette: **Reset action's keys to default**). This removes the action's entry from `keymap.toml`.

Mouse actions cannot be rebound.

## Steps: by hand in keymap.toml

1. Open `keymap.toml` in your config directory (create it if it does not exist).
2. Add a table for the context and map the action id to a chord, or a list of chords. Find the id in the footer of Settings › Keymap (`[global] "focus.next"`) or in [Key bindings](/docs/reference/keybindings).

   ```toml
   [global]
   "focus.next" = ["tab", "f12"]

   [recast]
   "recast.cast" = ["f5"]
   ```

3. To unbind an action, give it an empty list:

   ```toml
   [global]
   "app.redraw" = []
   ```

4. Save. HEXE reloads the keymap at once. A line it cannot use is dropped with a warning (Settings › Problems); the action keeps its default.

Chords are written `mod+mod+key`. Modifiers: `ctrl`, `alt`, `shift`, `super`. Named keys: `space`, `enter`, `esc`, `tab`, `backtab`, `backspace`, `delete`, `insert`, `up`, `down`, `left`, `right`, `home`, `end`, `pageup`, `pagedown`, `menu`, `f1` to `f24`, `plus`. An entry you do not write keeps its default. Contexts form a focus path, innermost first and `[global]` last; the first one that binds the chord wins. A binding that conflicts with another in the same context is rejected with a warning.

:::caution[Experimental]
This is not finished. What works today: every binding is a single chord. Multi-key sequences such as `"ctrl+g x"` and an old `[keymap]` table are not supported: they are dropped with a warning.
:::

## Alternates for chords a terminal cannot send

Some chords never reach HEXE in some terminals, so many actions ship with a second key. The keymap editor lists both.

| Action | Primary | Alternate | Why |
|---|---|---|---|
| Next / previous tool | <kbd>Ctrl</kbd>+<kbd>.</kbd> / <kbd>Ctrl</kbd>+<kbd>,</kbd> | <kbd>Alt</kbd>+<kbd>.</kbd> / <kbd>Alt</kbd>+<kbd>,</kbd>, <kbd>Ctrl</kbd>+<kbd>PgDn</kbd> / <kbd>Ctrl</kbd>+<kbd>PgUp</kbd> | Needs the kitty keyboard protocol. |
| Cast request | <kbd>Ctrl</kbd>+<kbd>Space</kbd> | <kbd>F5</kbd> | Input methods often take <kbd>Ctrl</kbd>+<kbd>Space</kbd>. |
| Send to Ritual | <kbd>Ctrl</kbd>+<kbd>I</kbd> | <kbd>Alt</kbd>+<kbd>I</kbd> | Without the kitty protocol <kbd>Ctrl</kbd>+<kbd>I</kbd> is the same as <kbd>Tab</kbd>. |
| Open command palette | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> | <kbd>Ctrl</kbd>+<kbd>P</kbd> | Older terminals send <kbd>Ctrl</kbd>+<kbd>P</kbd> instead. |
| Go to Recast | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> | <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> | Older terminals send it as <kbd>Ctrl</kbd>+<kbd>R</kbd> (Send to Recast). |
| Open context menu | <kbd>Shift</kbd>+<kbd>F10</kbd> | <kbd>Alt</kbd>+<kbd>M</kbd> | Many terminals take <kbd>Shift</kbd>+<kbd>F10</kbd>. |
| Show keyboard shortcuts | <kbd>?</kbd> | <kbd>F1</kbd> | Some terminals take <kbd>F1</kbd>. |

When the capture panel says **The kitty keyboard protocol is on: every chord arrives as pressed**, your terminal can deliver the primary chords. If it cannot, bind a key it does send, or open HEXE in a terminal it controls with [hexe launch](/docs/guides/workspace/launch).

## Result

The action answers to the new key everywhere its context applies, and `keymap.toml` holds only your changes.

## Next

- [All default key bindings](/docs/reference/keybindings)
- [Open HEXE in its own terminal window](/docs/guides/workspace/launch)

<!-- covers: keymap_editor.* -->
