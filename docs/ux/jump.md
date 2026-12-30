# Jump mode [JUMP]

One action, `nav.jump` ("Jump to a label"), puts a short label on every place
on screen that is worth going to. Typing the label goes there. It saves the
walk with `Tab` and the arrows, and the mouse.

Approved by the user on 2026-12-30. Other terminal tools have a mode like it;
the idea is theirs, the design, the words and the code here are HEXE's own.

## 1. Behaviour

1. **Start.** `{nav.jump}`, the palette (`Jump to a label`) or the Space menu's
   Find row `jump to…`. The default is `alt+j` (user decision 2026-12-30).
   Starting it again takes the labels away; over the Space menu the key labels
   the menu's own rows, and the row labels what is beneath.
2. **Type a label.** One letter, or two. After the first of two, only the
   labels that start with it stay, without that letter. A click on a label is
   the same as typing it. Capitals count as small letters.
3. **You land:**

| On | What happens |
|---|---|
| a pane | it has the focus; an editor's caret stays where it was |
| a list row, a menu's or the palette's row | it is selected, as by one click; nothing opens or runs |
| a text field | it is focused, as by a click |
| a tab, a view, a lens, a list entry that only shows something | it is shown |
| everything else: buttons, switches, check boxes, choices, the go-menu title, an insertion point | it is **held**: marked, and `{nav.confirm}` presses it |

4. **Nothing runs from a label.** What may run at once is decided by the node's
   role and one short reviewed table (`jump::goes`); an action nobody listed is
   held. So a new button is safe before anyone thinks of this mode. `Render` is
   held although it is a tab: showing it starts the browser that renders.
5. **End.** `{nav.cancel}`, a letter no label has, any other key, a right click
   or a click that is not on a label: the labels go and nothing else happens.
   The wheel does nothing while they are up.
6. **A held button** is let go by `{nav.cancel}`, and by any other key or click,
   which then does what it always does.

It works over whatever is open. Over a dialog, a menu or the palette only that
window's own places have labels, because its backdrop covers the rest. In an
editor the labels take every letter, and nothing is typed. In vim mode the
editor owns the keys, so there it is started from the palette or the Space menu.

**Where `alt+j` does not arrive.** A legacy terminal with Caps Lock on sends
`alt+shift+j`, which is Go to Jobs; the bytes are the same, so nothing can tell
them apart. With the kitty keyboard protocol Caps Lock is reported on its own and
`alt+j` stays `alt+j`. On macOS the terminal needs "Use Option as Meta key". Some
window managers keep `Alt` chords. The palette and the Space menu always work.

## 2. Labels

- Letters only: `asdfghjkl`, then `eiruwotyqpvncmbxz`. One letter for up to 26
  places. With more, letters from the end of that list start two-letter labels,
  as few of them as will do; no label is the start of another. At most 676.
- Panes, tabs and fields get the short ones, then buttons, then rows; within a
  group in reading order. A control one cell wide comes first: it has no room
  for two.
- The same screen gets the same labels.
- A label belongs to the thing, not to the cell. When rows move under it (new
  traffic arrives), the label moves with its row; a new row has none until the
  mode is started again; a label whose row left is gone.
- **When the screen becomes another one** (a window opened or closed by itself,
  most of the places are gone, a resize) the mode ends, and for 600 ms keys do
  nothing: a letter already on its way must not reach what came up. A key is
  always judged against a frame drawn from the current state.
- A label is drawn over the first free cells of its place. Nothing moves.

## 3. Look

```
 ▸a Traffic          s 200  GET   shop.example   /api/v1/cart
  d Map              kf 200 GET   shop.example   /api/v1/items
 ...
  Jump: type a label                                     Esc cancel
```

- The screen fades to `text_muted` without bold or reverse; labels are filled
  accent chips (`active_tab`). In 16 colours and `none` they are bold and
  reversed, and the only reversed cells on screen.
- The status line is the mode's own: what to do, and its keys, each a button.
  The caret stands behind the typed letter.
- Held: the button is drawn as the focus with `▸` in its first cell if that is empty, no pane
  has the focus, and the status line reads `<name>` · `Enter press · Esc leave`.
- Too small a screen: it does not start.

States: labels up · one letter typed · held · ended because the screen changed
(nothing drawn). A window
  with nothing to go to (the palette with no match) says `Jump: nothing here to
  go to`.

## 4. Where the places come from

`jump::targets` reads the finished frame, so there is no list per view:

1. the regions the frame recorded for the mouse (`HitMap`), topmost first; a
   region covered by a window has no cell left and is no place;
2. for each, its node: the one the region names, the row's node, or the node
   whose action the region runs (the shell's own controls). Role, name and
   identity come from it.

Left out: scroll bars, gutters, backdrops, column headings (their menu does the
same by key), the status line's hints, a view's disabled controls (a
menu's row that is off says why when it is pressed, so it has a label), an empty list that
takes no click, and the one- and two-cell marks on a list row, which are part of
the row.

`every_place_on_every_screen_has_a_label` walks every capture scenario and fails
on a focusable node or a button on screen without a label, on a label that moves anything,
and on an action that a label runs at once and nobody reviewed.

## 5. Tree schema

| Node | Role | Key | State | Actions | Text |
|---|---|---|---|---|---|
| `#jump`, under the window, only while the mode is on | `Status` "Jump" | slot `jump` | value `Type a label` or `Holds a button` | none | HEXE's |
| its children | `ListItem`, named by the label (`a`, `kf`; `Enter` when held) | ordinal | value: the name of the place | none | the place's label, untrusted where the place's is |

The places themselves are the nodes that are there anyway. `nav.jump` is not
offered to agents (exposure `Never`): they address nodes by id.

## 6. Actions

`nav.jump` is listed and bound to `alt+j` in `[global]`. `mouse.jump_letter`, `mouse.jump_land`,
`mouse.jump_press` and `mouse.jump_end` are the mode's own and are not.
While the labels are up no keymap context applies.

## 7. Sizes

Same rules at every size. 80×24 has about 30 places in Traffic, 200×60 about
100: there most rows have two letters.

## Tutorial checklist

- Main tutorial step: none. It is a shortcut for people who know the screen.
- First-visit tour: none.
- Live tip: none.
- Practice task: none.
- Last card row: none.
