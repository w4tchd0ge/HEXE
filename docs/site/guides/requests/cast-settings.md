---
title: Change how a request is cast
description: Use the Cast Settings pane to pick the HTTP version, follow redirects and edit a value in its decoded form.
sidebar:
  order: 40
---

You will open the Cast Settings pane under a Recast response, set the HTTP version and the redirect policy for one tab, and change an encoded value by editing its decoded form.

![Recast with the Cast Settings pane under the response. The prefs cookie value is selected in the request; the pane's selection view shows "24 B · line 6, col 30 · cookie.value prefs", the value as sent, and the layer "base64-decode" with the decoded text {"theme":"light"}, followed by Edit decoded, Transmute and Copy decoded buttons and an overview of the body, cookies and headers.](../../assets/shots/req-cs-selection.svg)

## Before you start

- A Recast tab with a request, as in [Edit and resend a request](/docs/guides/requests/recast). The example uses the example project's `POST /api/v1/cart`, whose `prefs` cookie holds Base64.

## Steps

1. In the Request pane, select the bytes you are interested in. Here, double-click the `prefs` cookie value `eyJ0aGVtZSI6ImxpZ2h0In0=`.
2. Press <kbd>Shift</kbd>+<kbd>F7</kbd> or click `[ Cast Settings ]`. The pane opens under the Response (as a third column on terminals 182 cells wide or more). Its rule names four views: `selection`, `request`, `response`, `options` (shortened to `sel  req  resp  opts` on narrow screens).

   | View | What it shows |
   |---|---|
   | `selection` | Length, line and column, and insertion-point kind of the selection (`cookie.value prefs`), the bytes as sent, and one line per encoding layer that can be peeled (`base64-decode {"theme":"light"}`). |
   | `request` | Overview rows: query, body, cookies, headers and the number of insertion points. A row selects its bytes in the editor. |
   | `response` | Status, type, size, time, `Set-Cookie` and title of the response. |
   | `options` | The per-tab HTTP version and redirect policy. |

   Click a view name to focus the pane. Inside it, <kbd>1</kbd> to <kbd>4</kbd> pick a view, <kbd>Left</kbd> / <kbd>Right</kbd> (or <kbd>h</kbd> / <kbd>l</kbd>) change the view, <kbd>Up</kbd> / <kbd>Down</kbd> (or <kbd>k</kbd> / <kbd>j</kbd>) move between rows, <kbd>Enter</kbd> runs the row, and <kbd>Esc</kbd> returns to the message.
3. Click `opts` (or press <kbd>4</kbd>). Choose the **HTTP version**: as the request line says (the default), `HTTP/1.1` or `HTTP/2`. Turn **Follow redirects** `on` or `off` (off by default). Both settings belong to this tab and are saved with it; the palette has them too (`Switch HTTP version (this request)`, `Follow redirects on or off (this request)`).

   ![The options view of Cast Settings: HTTP version with the choices HTTP/1.1 and HTTP/2 and the note "as the request line says"; Follow redirects with on and off and the note "a 3xx offers [ Follow redirect ] · one hop per click, scope checked"; and "Saved with this tab."](../../assets/shots/req-cs-options.svg)

   With follow redirects on, Recast follows up to 10 hops by itself and drops credentials when a hop changes origin. With it off, a `3xx` offers `[ Follow redirect ]`, one hop per click.
4. Go back to `sel` and click `[ Edit decoded ]` (or press <kbd>e</kbd> in the pane). The **Edit decoded** dialog shows the decoded value. Change it, here `{"theme":"light"}` to `{"theme":"dark"}`. The dialog shows how it encodes back (`base64-decode ↔ base64-encode`) and what will replace the selection.

   ![The Edit decoded dialog: the decoded value {"theme":"dark"}, the line "encodes back through base64-decode ↔ base64-encode", and "replaces with eyJ0aGVtZSI6ImRhcmsifQ==", with Apply and Cancel buttons.](../../assets/shots/req-cs-edit.svg)

5. Click `[ Apply ]` (or press <kbd>Ctrl</kbd>+<kbd>Enter</kbd>). The new encoded value is written into the request as one undo step.
6. For other changes, `[ Transmute… ]` (<kbd>t</kbd>) transforms the selection with a chain of operations you pick in a dialog, and `[ Copy decoded ]` (<kbd>y</kbd>) copies the decoded value.

## Result

The request now carries `prefs=eyJ0aGVtZSI6ImRhcmsifQ==`, and the selection view shows the new decoded value `{"theme":"dark"}`. The pane itself never changes bytes: every change goes through the request editor, so <kbd>Ctrl</kbd>+<kbd>Z</kbd> undoes it. Cast the request to send it.

![Recast after Apply: line 6 of the request now reads prefs=eyJ0aGVtZSI6ImRhcmsifQ==, and the selection view shows base64-decode {"theme":"dark"}, 16 B.](../../assets/shots/req-cs-applied.svg)

Cast Settings exists in Recast only. Timeouts, TLS and cookie-jar settings are not in this pane.

## Next

- [Convert a value with Transmuter](/docs/guides/requests/transmuter)
- [Quick Cast a selection](/docs/guides/requests/quick-cast)

<!-- covers: cast_settings.*, recast.redirect.auto -->
