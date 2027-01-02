---
title: Cast requests as a group
description: Put Recast tabs in a group, choose a send mode, pass values between requests and use variables.
sidebar:
  order: 30
---

You will put a login request and a cart request into one Recast group, cast both in order with one key, and pass a value from the first response into the second request.

![Recast after casting a group: the action bar shows Cast group and the chip "group Group 1 · 2 of 2". The cart request's Cookie line carries a change mark because the session cookie set by the login response was carried over, and the response is 201 Created.](../../assets/shots/req-group-cast.svg)

## Before you start

- Two Recast tabs, opened as in [Edit and resend a request](/docs/guides/requests/recast). The example project's `POST /login` (row 4) and `POST /api/v1/cart` (row 11) work well: send both with <kbd>Ctrl</kbd>+<kbd>R</kbd>.

## Steps

1. Show the login tab (<kbd>Ctrl</kbd>+<kbd>,</kbd>) and press <kbd>Ctrl</kbd>+<kbd>F5</kbd>, or click `[ Group… ]`. The **Group** dialog offers `Add POST /login to  New group…` with a name (`Group 1`) and a mode. Click `[ Add ]`. As the dialog says, nothing is sent.

   ![The Group dialog for a tab in no group: "Add POST /login to New group…", Name Group 1, Mode "sequence, one connection", and the line "Nothing is sent." with Add and Cancel buttons.](../../assets/shots/req-group-new.svg)

2. Show the cart tab (<kbd>Ctrl</kbd>+<kbd>.</kbd>), press <kbd>Ctrl</kbd>+<kbd>F5</kbd> again, keep `Group 1` and click `[ Add ]`. The action bar now shows `[ Cast group ]` and the chip `group Group 1 · 2 of 2 ▾`. A tab is in at most one group; a group holds up to 16 items.
3. Click the chip (palette `Group send mode…`) to choose how the group is sent:

   | Mode | What it does |
   |---|---|
   | `one request` | Sends only the item you are looking at. |
   | `sequence, one connection` (default) | Sends the items in order, over one keep-alive connection for each run of items to the same target. |
   | `sequence, separate connections` | Sends the items in order, each on its own connection. |
   | `at once, single packet` | Holds back the last byte of every item and releases them together (HTTP/1.1, one connection each), so the requests arrive at the same moment. |

   ![The group chip's menu: one request, sequence one connection (ticked), sequence separate connections, at once single packet with the notes "last byte held, then sent together" and "HTTP/1.1, one connection each", then Rename group and Group.](../../assets/shots/req-group-modes.svg)

4. Press <kbd>Shift</kbd>+<kbd>F5</kbd> (or click `[ Cast group ]`). Every item is checked against your scope first: if one is refused, nothing is sent. In the sequence modes, cookies set by one item are carried to later items for the same host (the dialog's `Cookies shared` switch), which is why the cart request's `Cookie` line is marked as changed.
5. To pass a value on, press <kbd>Ctrl</kbd>+<kbd>F5</kbd> on a tab in the group. Select the item that receives the value in its response (here `1 POST /login`) and click `[ + Capture ]`. Give the capture a **Name**, choose **Where** to find the value (`header`, `json` path or `regex`) and fill in **Expr**, then click `[ Add capture ]`. Each item can have up to 8 captures.

   ![The Group dialog with the login item selected and a new capture being filled in: Name session, Where header, Expr Set-Cookie, with Add capture and Cancel buttons. Above it, the Mode, the Cookies shared switch and the two items, both "in scope".](../../assets/shots/req-group-capture.svg)

6. In a later item, write `{{session}}` where the value goes. Placeholders are underlined in the Request pane; a name that no earlier item captures is flagged `! no item captures <name>`. If a capture finds nothing when the group is cast, the cast stops there.
7. Manage the group from the same dialog or the palette: <kbd>Shift</kbd>+<kbd>Up</kbd> / <kbd>Shift</kbd>+<kbd>Down</kbd> reorders items, <kbd>Del</kbd> removes one, `[ Remove this item ]` takes the shown tab out (it stays open), `[ Delete group ]` deletes the group, and `Rename group…` renames it. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F5</kbd> collapses or expands the group on the bench. To group many tabs at once, turn on the palette's `Mode: mark rows`, mark them, and run `Group marked items…`.

### Variables

Variables work in any Recast request, grouped or not. Only a `{{name}}` you typed or pasted is one: a name that came with a recorded request is sent as text, and a click on the note that says so makes it a variable. Write `{{name}}` in the request; the value is filled in when the request is sent. Values come from two files, `variables.toml` in your config folder (global) and in the project folder:

```toml
[vars]
user = "test"

[target."http://127.0.0.1:9000"]
user = "value-1"
```

The narrowest scope wins: a target value over the project file over the global file. A `[target."<origin>"]` value is used only for requests to that origin. A value in `[vars]` is filled only into requests whose target is in scope. To create a variable from bytes in an editor, select them and choose `Selection ▸ Set variable…` in the editor menu (palette `Set variable from selection…`). Palette `Variables…` (Space menu, App column, `variables…`) lists the variables that apply here with their scope and which value shadows which; `[ Reload ]` rereads the files.

## Result

One key casts the whole group in the order and mode you chose, cookies and captured values flow from one item to the next, and every item gets its own response and attempt. Redirects are never followed inside a group. Groups are saved with the project.

## Next

- [Change how a request is cast](/docs/guides/requests/cast-settings)
- [Hooks](/docs/guides/tools/hooks)

<!-- covers: recast.group.*, recast.vars.* -->
