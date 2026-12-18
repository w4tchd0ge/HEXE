---
title: See a rendered response
description: Switch a response between its raw bytes and a rendered view of the page, image or decoded body.
sidebar:
  order: 60
---

You will see a response the way a person would read it, an HTML page laid out as text or an image drawn in the terminal, without a browser and without fetching anything.

![The exchange of row 1 with the response rendered: the pane title reads "Response · 200 OK · 914 B", the first line "HTML · HTML text ▸ · Alt+N / F6 source", then the page "Acme demo shop" as text with numbered links Shoes[1] Coats[2] Account[3] Sign in[4], the search form, and a list "Links (shown, never followed)".](../../assets/shots/proxy-render.svg)

## Before you start

- A response to look at in Traffic, Recast or Oracle. The render view exists in those three response panes.

## Steps

1. Show the response: in Traffic, select a row (or open it with <kbd>Enter</kbd>).
2. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> or <kbd>Alt</kbd>+<kbd>R</kbd>, or click `render` in the response title. The key works from any pane of that tool. Press it again to go back to the raw bytes.
3. Read the first line of the render view: the kind of response, the renderer in use and the key for the next one. The kind is decided from the bytes, not from `Content-Type`; when they disagree, a `⚠` notice says so.
4. Press <kbd>Alt</kbd>+<kbd>N</kbd> or <kbd>F6</kbd> to switch to the next renderer for this kind. This lasts for this response only.

   ![The same response with the renderer HTML source: the first line reads "HTML · HTML source ▸ · Alt+N / F6 decoded body", followed by the page's markup.](../../assets/shots/proxy-render-source.svg)

   *HTML source, the second HTML renderer.*
5. To keep a renderer as the default for its kind, run **Save renderer as default for images**, **… for SVG**, **… for HTML** or **… for PDF** from the palette. It is written to `[render.renderer]` in `config.toml`, keeping your comments.
6. Select text with the mouse (drag, double-click a word, triple-click a line) and copy it. Right-click for the menu: send the selection (or the whole response) to Transmuter or Scry, copy, select all, switch renderer or go back to raw. In HTML text, the menu also has `Go to link [n] target` and `Copy link [n] target`; links are never opened.
7. When a page is wider than the pane, press <kbd>←</kbd> and <kbd>→</kbd> (8 columns a step), <kbd>Shift</kbd>+<kbd>←</kbd> and <kbd>Shift</kbd>+<kbd>→</kbd> for the edges, or scroll sideways.

## Result

The response is shown rendered, safely: nothing is fetched, no script runs, rendering never blocks the interface, and while it works a spinner shows. A one-line notice explains a fallback, a cut decode or a failure.

Renderers in a standard build:

| Renderer | Name on screen | For |
|---|---|---|
| `html.text` | HTML text | HTML laid out as text for the pane width; links are numbered and listed, never followed; page colours are ignored; control and invisible characters are shown as escapes. The default for HTML. |
| `html.source` | HTML source | Highlighted markup. |
| `image` | Image | PNG, JPEG, GIF, WebP, BMP and ICO. |
| `svg` | SVG | The SVG drawn as an image. Text in the SVG is not drawn (a note says so); embedded images only from `data:` URLs. |
| `svg.source` | SVG source | The SVG markup. |
| `body` | Decoded body | The body de-chunked and decompressed, as text or a hex dump. Works for every kind; the last fallback. |

A PDF renders as `body` in a standard build.

Images are drawn with the terminal's graphics protocol, chosen automatically: `kitty`, `iterm2`, `sixel`, or `halfblocks`, which works everywhere and is always drawn first. **Next render image protocol (this session)** in the palette tries another one; **Save render image backend and protocol as default** writes the session's choice to `[render]` in `config.toml`.

Settings in `config.toml` (a project can override them under `[settings.render]`):

| Table | Keys |
|---|---|
| `[render]` | `enabled` (default `true`; `false` hides the switch), `protocol` (`auto`), `image_backend` (`builtin`), `allow_tmux_passthrough` (`false`), `kitty_placeholders` (`false`), `cell_px` (`"auto"` or `[w, h]`), `chromium_on_halfblocks` (`true`), `cache_mb` (128, at most 1024) |
| `[render.renderer]` | `html`, `pdf`, `image`, `svg`: `auto`, `off` or a renderer id (default `auto`) |
| `[render.limits]` | `max_body_mb = { html = 5, svg = 2, pdf = 32, image = 16 }` (at most 16, 8, 32 and 32 MiB), `max_images` (50, at most 200) |

Isolation cannot be configured: keys such as `sandbox`, `javascript` or `network` under `[render]` are refused with the warning "cannot be configured (always on)". Values out of range are clamped with a warning; an unknown renderer id falls back to the default.

:::caution[Experimental]
These renderers are not in a standard build. They exist only when HEXE is built with extra cargo features, which are off by default. What works with them today:

- `html.chromium` (Chromium): a screenshot of the page from a Chromium installed on the system, JavaScript off, inside a network namespace with a fresh profile. Needs the feature `render-chromium`. Without it, `html = "html.chromium"` falls back to HTML text. Its settings are in `[render.chromium]`: `binary`, `timeout_secs` (10, at most 30), `viewport`, `scale`, and `images`: `none`, `history-only` (the default: only images whose exact URL is in the project's history) or `history+live-in-scope` (only honoured in a project's own settings).
- `pdf.hayro` (PDF (hayro)) and `pdf.text` (PDF text): the first pages of a PDF as images, or their text, in a sandboxed helper process. Needs the feature `render-pdf-hayro`. Settings in `[render.pdf]`: `max_pages` (5, at most 20), `dpi` (110).
- The image backend `ratatui-image`, needing the feature `render-ratatui-image`. In a standard build, **Next render image backend (this session)** answers `ratatui-image isn't in this build`, and `image_backend = "ratatui-image"` in the config shows `ratatui-image isn't in this build · using builtin`.
:::

## Next

- [Read one exchange](/docs/guides/proxy/exchange)
- [Compare two responses with the Scry overlay](/docs/guides/proxy/scry-overlay)

<!-- covers: render.chips, render.toggle, render.cycle, render.save_default, render.where, render.classify, render.r.body, render.r.html_text, render.r.html_source, render.r.html_links, render.r.html_chromium, render.chromium.images, render.r.image, render.r.svg, render.image.*, render.r.pdf_hayro, render.r.pdf_text, render.pan, render.select, render.menu, render.states, render.cfg.*, traffic.view.render -->
