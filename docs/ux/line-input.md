# The single-line input (playtest E8)

One component, `hexe-tui/src/line_input.rs` (`LineInput`), is every
one-row text field in HEXE: the filter fields (Traffic, the Logger, Map,
service URLs, Findings), comments, the rename dialog and the target bar,
the dialogs' fields, the palette's and the help overlay's query, the
project picker's name, Canary's and Oracle's small prompts, the API key
and other secret fields, and the Apprentice prompt. A field behaves the
same wherever it is; a host adds only what committing does.

This spec is the behaviour all of them share. A host's own spec says what
its field is for, its placeholder and what committing does.

## 1. What it holds

- One line of text. Control characters, line breaks included, are dropped
  on insert, so a paste of several lines becomes one line.
- At most 2048 characters (a filter field 1024; a host may ask for less).
  A paste or typing past the cap is cut; the field remembers that it was
  (`truncated`) so that its host can say so, and forgets it as soon as
  the text is shorter again.
- A character that must not reach the terminal raw (bidi and zero-width
  formatting, combining marks) is drawn as `·`, one cell, so pasted text
  can neither reorder nor hide what the field holds. The text itself is
  unchanged.
- A secret field keeps one buffer for its whole life and zeroes it when
  it closes; it is drawn masked by its host.

## 2. Caret

- The caret is a position between characters. While the field has the
  focus the terminal cursor sits on it; an unfocused field shows no
  caret.
- The row scrolls sideways so the caret is always visible; one cell is
  kept for a caret after the last character. Wide characters count their
  cells.
- An empty field shows its host's placeholder in `text_muted`; the caret
  is at its first cell.
- The mouse reaches a field through its host's hit target: a click
  focuses the field. The component itself has no mouse handling (no
  click-to-place, no drag selection); the selection is made by keys.

## 3. Selection

- A selection is the text between an anchor and the caret, drawn with
  the theme's selection tokens (`selection` / `selection_fg`). It is
  never empty: an anchor at the caret is no selection.
- `editor.select_all` selects the whole line (caret at the end).
  Extending keys (§5) move the caret and keep the anchor.
- Typing, `input.paste`, Backspace and Delete replace or delete the
  selection. A plain caret move drops it: left goes to its start, right
  to its end.
- A field opened to be overwritten (a rename) may open with everything
  selected (`LineInput::selected`); the first typed character then
  replaces it.

## 4. Word rule

A word is a run of letters, digits, `_` and `-`. Every other character
(space, `:`, `,`, `.`, `/`, …) separates words.

- Deleting the word before the caret removes the separators directly
  before the caret and then the word before them.
- Deleting the word after the caret removes the separators directly
  after it and then the word after them.
- Moving by word goes to the start of the word before the caret, or the
  end of the word after it.

So in `status:404,500 host:a.b` word deletes from the end leave
`status:404,500 host:a.`, `status:404,500 host:`, `status:404,500 `,
`status:404,`, `status:`, and then nothing. A filter term, a host name
and a path each lose one part at a time, never the whole field.

## 5. Keys

A field lives in a `[text_input]` focus chain. What reaches it as an
action, by action id (the chords are in `keymap.toml` and on
`docs/KEYBINDINGS.md`; none is chosen here):

| Action | In a field |
|---|---|
| `nav.confirm` | commit: the host uses the text |
| `nav.cancel` | cancel: the host closes the field or throws the text away |
| `editor.select_all` | select the whole line |
| `input.paste` | insert the pasted text at the caret, replacing the selection |
| `mouse.*` on the field's hit target | focus (the host's target; §7) |

Everything else is an **editing key inside the field**, like the arrows:
not a keymap action, not rebindable, the same in every field. They are
listed by what they do; the chords are fixed and documented once, in
`docs/KEYBINDINGS.md` (the paragraph on one-line text fields under
`[recast]`) and in the module's header:

| Editing key (fixed) | Does |
|---|---|
| a printable character | insert at the caret, replacing the selection |
| Backspace / Delete | delete the selection, else one character before / after the caret |
| Left / Right, Home / End | move the caret (dropping the selection) |
| the same with Shift | extend the selection |
| word-left / word-right | move by word (§4) |
| delete-word-back / delete-word-forward | delete a word (§4) |
| caret-to-end, clear-line, delete-to-end | as named |

A chord with Ctrl or Alt reaches the field only when nothing in the
focus chain binds it. Where a host's keymap binds one (the chord that
closes a tab in Recast and Ritual also deletes a word in a field) the
host maps that action to the field's word delete while its field has the
focus, so the field wins inside a field and the action everywhere else.

**Terminals.** With the kitty keyboard protocol every editing chord
arrives as itself. Without it a terminal sends the word-delete chord on
Backspace either as the byte a terminal uses for Ctrl+H (handled: it
deletes the word) or as plain Backspace (it then deletes one character;
the other word-delete chords work). The other way round, a terminal
whose Backspace key itself sends that byte (`stty erase ^H`) deletes a
word on Backspace; `docs/KEYBINDINGS.md` says how to tell and what to
change.

## 6. Layout

One row: the host's lead (a prompt glyph or a label, already styled),
then the text in the cells that are left, padded to the field's width in
the field's base style. No frame of its own; the host draws any box. At
every width the rule is the same: the lead keeps its cells, the text
scrolls. A field narrower than two cells shows the caret cell only.

## 7. Tree schema (rule 10)

Format of `docs/arch/semantic-tree.md` §17. A single-line input is one
node of role **`Field(Text)`** (`Field(Bytes)` never: a line is text;
a secret is `Field(Text)` with `secret`), a child of whatever its host
is (a dialog, a toolbar, a filter bar). It has no children.

```text
Field(Text) "<the host's label>" value=«text» [focused?] [secret?]      #<host>/<field>
   state: caret=<char index>, selection=<start..end>?, truncated?,
          placeholder=«…» (only while empty), max=<cap>
   {SetValue, nav.confirm, nav.cancel, editor.select_all, input.paste}
```

- **Key**: the host's key plus the field's name (`#port-in-use/port`,
  `#traffic/filter`); a field has no domain id of its own.
- **Value** is what the user typed: user-controlled, not target text.
  Where a host prefills a field from a target (a host name in the Target
  bar, a tag from an import) the prefill is marked `Origin::Target` until
  the user edits it. A secret field's value is never in the tree: the
  node carries `secret` and `count` (the length) only.
- **Actions**: `SetValue` replaces the whole text (how an agent or a
  screen reader types; the editing keys of §5 are the keyboard's way to
  the same result and are not tree actions). `nav.confirm` and
  `nav.cancel` are the host's commit and cancel and carry the host's
  exposure: a field whose commit sends traffic or changes scope
  (the Target bar's edit, a scope rule) is `Never` for agents, a filter
  field is `Read`.
- **Layout**: one row; nothing gives way but the text's own scroll. A
  field hidden by a narrow layout stays in the tree (`HIDDEN`).
- Today's code records the host's existing hit target for the field (a
  `Button` that focuses it); no new hit-target kind. The node is built
  with each host's tree builder in Phase ST, from `LineInput`'s state
  (`text`, `cursor`, `selection`, `truncated`).

## 8. Tests

`line_input.rs` unit tests (the word rule on the example of §4, the
selection, the cap, hidden characters) and `line_input_app_tests.rs`
(the running app under the lens shell with the real keymap: every
one-line field deletes a word back and forward and selects all by the
same keys; fields that need an engine have their tests beside them).

## Tutorial checklist

- Main tutorial:  none (fields are used by the steps that filter and name things; their editing keys are the terminal's usual ones and are not a step)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (`editor.select_all` is in the palette and the help overlay already; the editing keys are in `docs/KEYBINDINGS.md`)
- Data and test:  not needed
