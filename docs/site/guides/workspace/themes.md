---
title: Pick colours and a theme
description: Choose a built-in palette and an accent colour, or write your own theme.toml.
sidebar:
  order: 85
---

You will choose one of HEXE's palettes and an accent colour, and override single colours in a `theme.toml`.

![The "Your colours" card over Traffic, with Nightshade selected in the Palette list (Match my terminal, Graphite, Graphite light, Nightshade, High contrast, High contrast light) and the accent swatches Default, Ember, Plum, Berry, Indigo, Teal, Moss and Custom below.](../../assets/shots/cfg-colours.svg)

## Steps: pick a palette and an accent

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>, type `Choose your colours` and press <kbd>Enter</kbd>. (Or Settings › Display › `[ Choose your colours… ]`. A new user sees the same card at first start as **Your colours**.)
2. Move through the **Palette** list with <kbd>Up</kbd> and <kbd>Down</kbd>. The screen behind the card switches to each palette as you move, so you see it on real content.
3. Press <kbd>Tab</kbd> to move to **Accent**, then <kbd>Left</kbd> and <kbd>Right</kbd> to try the swatches. **Custom…** takes your own `#rrggbb`.
4. Press <kbd>Enter</kbd> on `[ Use this ]` to keep the choice, or <kbd>Esc</kbd> to leave everything as it was. Nothing is saved until you choose `[ Use this ]`.

HEXE writes your choice to `[ui] theme` and `[ui] accent` in `config.toml`. Colour changes apply at once, whether they come from the card, from Settings or from saving a file.

![Settings, Display section: Key labels, Theme (auto, dark, light, ansi), Colour depth (auto, truecolor, 256, 16, none), Accent, the Choose your colours button, Glyphs, Terminal, Inside, the Choose your terminal button, Brief folds and Window title.](../../assets/shots/cfg-display.svg)

*Settings › Display holds the same settings as plain values.*

## The built-in palettes

Set one with `[ui] theme` in `config.toml`, or with `inherits` in `theme.toml` (which wins over `[ui] theme`).

| `theme` value | Palette | Background | Text | Default accent |
|---|---|---|---|---|
| `graphite` (alias `dark`) | Dark, the default dark palette | `#16181d` | `#d8dce3` | ember `#ff8c42` |
| `graphite-light` (alias `light`) | The same on a light background | `#fbfbfc` | `#1f2328` | plum `#7d2a9a` |
| `nightshade` | Violet-cast dark | `#141219` | `#ddd8e6` | ember `#ff8c42` |
| `high-contrast` | White on black | `#000000` | `#ffffff` | ember, brighter: `#ffa14a` |
| `high-contrast-light` | Black on white | `#ffffff` | `#000000` | plum `#5e1a78` |

Two more values do not name a palette:

- `auto` (the default) picks `graphite` or `graphite-light` from your terminal's background. HEXE asks the terminal at startup, falls back to `$COLORFGBG`, and otherwise assumes dark.
- `ansi` uses your terminal's own 16 colours, choosing the dark or light set by the background. Use it on the Linux console or with a terminal colour scheme you want to keep.

## The accent presets

The accent colours focus, the active tool and palette matches. Set it with `[ui] accent`. Each preset has a value for dark palettes and one for light palettes:

| `accent` value | Dark palettes | Light palettes |
|---|---|---|
| `default` | the palette's own accent (ember on dark, plum on light) | |
| `ember` | `#ff8c42` | `#b03a0a` |
| `plum` | `#c792ea` | `#7d2a9a` |
| `berry` | `#f07aae` | `#b01d63` |
| `indigo` | `#a89bff` | `#4b3cc4` |
| `teal` | `#3cc7b4` | `#006b63` |
| `moss` | `#b5c454` | `#5c6c00` |
| `"#rrggbb"` | your colour, adjusted | your colour, adjusted |

A custom accent keeps its hue but HEXE steps its lightness until it is readable: a contrast of at least 4.5 on the background and on surfaces, and 3.0 on the selection. If your colour is close to a status colour (red, amber, green), HEXE warns you. The colours card shows the adjusted value.

## Colour depth and no colour

`[ui] color` (Settings › Display › Colour depth) is `auto`, `truecolor`, `256`, `16` or `none`. Under `auto`, HEXE uses no colour when `NO_COLOR` is set, truecolor when `COLORTERM` is `truecolor` or `24bit`, 256 colours when `TERM` contains `256color`, and 16 colours otherwise. With no colour, HEXE shows state with bold, underline and reverse only. An explicit `[ui] color` wins over `NO_COLOR`.

## Steps: write a theme.toml

1. Create `theme.toml` next to `config.toml` (see [Configuration files](/docs/guides/workspace/config-files)).
2. Pick the base palette with `inherits`, then override what you want. A value can be a hex colour, a name from `[palette]`, another token, or a table with `hex`, `c256`, `c16`, `bold`, `italic` and `underline`:

   ```toml
   inherits = "nightshade"

   [palette]
   orange = "#3cc7b4"            # the accent swatch: retargets accent and border_focus

   [ui]
   danger = "#f47067"
   warn = { hex = "#e8b339", c256 = 179 }

   [syntax]
   "http.method" = { hex = "#dcbdfb", bold = true }

   [severity]
   high = "danger"

   [diff]
   add = "#1f3a28"

   [highlight]
   pink = "#f69dc8"
   ```

3. Save. HEXE applies the theme at once. A value that is not a colour is an error with file, line and column, and the file is not applied; an unknown token is a warning and is ignored.

The swatch named `orange` holds the accent in every palette, even where it is plum. For the accent, an `accent` or `border_focus` token (or `[palette] orange`) in `theme.toml` wins over `[ui] accent`, which wins over the palette default.

## Result

HEXE draws in your palette and accent, and keeps them across restarts.

## Next

- [Change a setting](/docs/guides/workspace/settings)
- [Every configuration key](/docs/reference/config)

<!-- covers: theme.* -->
