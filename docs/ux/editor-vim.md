# Editor vim mode + editor key add-ons

Status: **built** (2026-12-28, `feat/vim-mode`, checklist item VIM). §1–§10 are
the design with the built mechanism folded in; §13 lists where the code is, and
§14 where it differs from the first draft and why.

This is an **in-app modal (vim) editing mode** for HEXE's shared request
editor, plus a few plain editor conveniences. It does **not** touch the
external-editor round trip (`external_editor.rs`, `Ctrl+E` → `$EDITOR`), which
is the only thing "vim" means in the code today: that launches an external
program; this is a modal mode inside the `ratatui` editor and never leaves the
app.

Read first: `editor.md` (the editor as built, C3/C5), `semantic-tree.md` §4–§7
(node model, roles, the dispatcher), `keybindings.md` §3.11 (provisional
defaults), and `CLAUDE.md` rules 2, 3, 10, 12.

## 1. What it is, and what hosts it

The editor is one widget (`crates/hexe-tui/src/editor/`, the wrapped
`tui-textarea`). Its hosts are the **editable** message panes: Recast request,
Proxy intercept (held message) and Ritual's positions template. Every one of
them is the same `Editor` with `read_only = false`, surfaced on the tree as
`RequestView { editable: true }` (`ui/roles/message/`).

Modal editing is **editor-role behaviour**, so by rule 12 it lives on the
`Editor`/`RequestView` role, not on any one host: turn it on and every editable
message pane is modal at once, with no per-feature wiring. It does **not** reach
one-line fields (`Field(Text)` / `line_input`): those are a different role with
their own `Ctrl+K`/`Ctrl+W`/`Ctrl+U` line-editing (`cauldron.md` §keymap), and a
modal mode there would be a surprise, not a help. Read-only viewers
(`ResponseView`, Proxy history panes, Scry, the hex view) are never modal.

### Non-goals (v1)

- No `:`-ex command line by default (see §4, decision B). No macros (`q`, `@`),
  no named registers (deleted text has one of its own, §5), no marks (`` m` ``), no jumplist,
  no folding, no `.`-repeat of composed changes in v1 (single-verb repeat only).
- No new terminal cursor-shape control is assumed (see §7).
- It is **off by default** (decision A). HEXE's own chords always keep their
  meaning (§6).

## 2. Modes

The editor is in one of **two top-level modes**: **HEXE mode** — the non-modal
default, today's editor exactly — and **Vim mode** — modal. The **mode switch**
(§6) flips between the two, and throwing the switch is also how vim editing is
turned on (decisions A and C, settled by the user 2026-12-24). Vim mode has three
sub-modes:

| Vim sub-mode | Entered by | Caret | What keys do |
|---|---|---|---|
| **Insert** | `i a A I o O` from Normal | bar (real terminal caret) | printable keys insert, as in HEXE mode. |
| **Normal** | throwing the switch into Vim; `Esc` from Insert/Visual | block (drawn, §7) | motions move the caret; operators + motion/text-object compose an edit; counts prefix; `v`/`V` enter Visual. |
| **Visual** / **Visual-line** | `v` / `V` from Normal | block over a live selection | motions grow the `Span` selection; an operator acts on it and returns to Normal. |

**In scope for v1: HEXE mode, and Vim's Normal + Insert + Visual (char + line)
(decision B, settled).** Command `:` is **out** of v1 (§4 B).

Visual mode is cheap: the editor already owns a byte-exact `Span` selection and
the E1 expand/shrink ladder, so Visual is "a selection the motion keys grow".

## 3. Where the mode state lives (rule 12)

All of it is the editor's (`crates/hexe-tui/src/editor/vim.rs`, the executor in
`editor/vim/run.rs`); no `AppState` field and no host field holds a mode.

- **The switch** is one value for the program (decision E): `vim::on()`,
  `vim::set()`, seeded from `[editor] mode`. Every editor reads it, so a flip
  reaches all of them at once, and an editor that finds it flipped starts over in
  Normal with no pending command.
- **`EditorOptions.modal`** says whether an editor may be modal at all (default
  yes). A read-only editor and the hex view never are. The Transmuter's panels,
  the recipe steps and the finding notes opt out: they are text boxes, not
  messages.
- **`VimState`** holds Insert or not, the pending command (count, operator,
  prefix), the last `f`/`t`, the last single change for `.`, and the ends of a
  line-wise Visual selection. **Visual is not stored:** it is "something is
  selected", so a mouse drag, `ExpandSelection` and `v` all lead to the same
  mode and none can disagree with the screen.
- The parser (`Pending::feed`) is a pure function from a key to "more", "nothing"
  or one command. The executor turns a command into the editor's own primitives,
  so undo grouping, byte-exact spans (rule 2) and the read-only and binary
  refusals are inherited. A composed change (`daw`, `3dd`) is **one** undo step,
  and so is an insert session with everything typed in it (a caret key inside
  Insert starts the next step, as in vim).
- What the editor does not own it **asks** for: the clipboard, the find bar, and
  undo and redo (the host has its part in those: Ritual's positions, Recast's
  template note). `AppState::editor_ask` answers with the `Action` the chord of
  HEXE mode has.

## 4. Decisions (all settled by the user 2026-12-24)

Nothing in this section is open; the build follows it as written.

**A — Opt-in, off by default.** The editor starts in **HEXE mode** (classic,
today's behaviour). Vim editing is reached only by throwing the mode switch
(decision C), which is itself the opt-in. `config.toml [editor] mode =
"hexe" | "vim"` (default `hexe`) seeds the starting mode; the switch overrides it
and is written back to the key, so the next start is in the same mode.

**B — Normal + Insert + Visual (char + line) in v1; command `:` out.** A general
`:` ex-command line is large surface and overlaps HEXE verbs that already exist
and are better: `:w` ≈ cast with `{recast.cast}`, `:q` ≈ `{nav.cancel}`/close,
`:%s/a/b/` ≈ the find-and-replace bar (`{find.replace_field}`,
`message-views.md` §5). If a `:` line is wanted later, scope it to a tiny
whitelist, not a parser. Visual (char + line) **is** in v1.

**C — One explicit mode switch, not per-key arbitration.** There is no "which
mode wins this key" rule: the editor is wholly in **one** mode at a time and the
active mode **owns the editor's keys**, so nothing is arbitrated. A single switch
chord (`{editor.mode_toggle}`) flips HEXE ⇄ Vim and **works from both modes**
(§6).

**D — The switch chord is `F7`.** `F7` is free in `[editor]`, `[global]`,
`[recast]`, `[proxy]` and `[ritual]` (`keymap.default.toml` keeps plain
`f7`–`f12` free; `config/keymap.rs` tests assert `f7` unbound), is not a key
vim's grammar uses, and is not text in any mode, so it fires identically from
HEXE mode and every vim sub-mode (Insert included) and shadows nothing on either
side. Universal delivery (macOS `Fn+F7`). Shipped as
`editor.mode_toggle = "f7"` in `[editor]`. (Documented
alternates the user may add instead: `Ctrl+\`, vim's own to-Normal prefix — a
control byte, raw mode clears `ISIG`; or `F12` / `Alt+\`, the last with a macOS
Option-as-Meta caveat.)

**E — One shared mode flag for every editable editor (rule 12).** The mode is a
single shared flag, not per-editor: throwing the switch flips HEXE ⇄ Vim for all
editable editors at once (Recast request, Proxy intercept, Ritual positions), as
every other `EditorOptions` setting does, and it persists in `config.toml`. There
is no per-editor or per-tab mode.

**F — In Vim mode the active mode owns every key; no HEXE-verb allow-list.** Cast,
send to tool and find are reached **only** by the palette, the Space menu, the
context menu, the mouse, or the switch back to HEXE mode; their Ctrl-chords mean
the *vim* thing in Vim mode (§6). There is **no** carve-out that keeps some HEXE
chords live in Vim mode — that was considered and rejected, because it would
reintroduce the per-key arbitration decision C removes.

## 5. The keys

The grammar is **not** in the keymap (as the built-in caret keys are not,
`editor.md` §2). Help lists it in the static group "Editor (vim mode,
built-in)". A number before a command repeats it.

| Keys | Effect |
|---|---|
| `h j k l`, arrows, `Backspace`, `Space`, `+`/`Enter`, `-` | move; `j`/`k` go by the rows on screen (as the arrows do), an operator with them takes whole lines of the message |
| `w b e`, `W B E`, `0 ^ $`, `gg G {N}G`, `{ }`, `f F t T` + character, `;` `,` | move |
| `Ctrl+F B`, `Ctrl+D U`, `Ctrl+E Y` | page, half page, scroll |
| `i a I A o O` | Insert |
| `d c y` + a move, or doubled (`dd cc yy`), `D C Y S`, `x X s` | delete, change, copy |
| `iw aw iW aW`, `i" a"` (also `'` and `` ` ``), `i( i[ i{ i<` and `a…` (also `b`, `B`) | text objects, after an operator or in Visual |
| `r` + character, `J` | replace; join the next line with **one space**, vim's rule (none before `)`, none after a blank, none for an empty line) |
| `p P` | paste after or before what was stored last, the deleted text or the clipboard; whole lines go below or above |
| `v V`, `o` in Visual | select by character or line; other end |
| `gu gU` + a move, or in Visual | URL-decode, URL-encode (HEXE's in-place convert, not vim's case change) |
| `u`, `Ctrl+R`, `.` | undo, redo, repeat a single change |
| `/ ?`, `n N` | HEXE's find bar; `Enter` in it stays on the match and gives the keys back to Normal; next and previous count from the caret, also when the bar was closed |
| `:` | nothing; a toast names the palette and find-and-replace |
| `Esc`, `Ctrl+[`, `Ctrl+C` | Normal; drops a pending command |
| in Insert: `Ctrl+W`, `Ctrl+U`, `Ctrl+H` | delete the word, to the line start, a character |

Two rules of HEXE's stay above vim's:

- **Only `y` writes to the clipboard.** `d`, `c` and `x` do not: the clipboard is
  the system's, and a delete that replaced a copied token would be a loss.
- `.` repeats a change that is one verb (`x`, `dw`, `dd`, `rX`, `J`, `p`). After a
  change that went on in Insert it says there is nothing to repeat (a v1
  non-goal, §1).

**Deleted text** (0.5.1). `d c x s X D C S` and a delete or change in Visual keep
what they took in one register that all message editors share, so `ddp` swaps two
lines and a line deleted in one tab can be put in another. It stays inside HEXE.

- **`p` pastes what HEXE stored last.** After a delete that is the deleted text,
  until HEXE next copies something (`y`, Copy in a menu, a copied URL …); from
  then on it is the clipboard. A copy made in **another program** after a delete is
  not noticed, because that would take a clipboard read on every `p`: paste it
  with Paste in the context menu or the palette, or with the terminal's own paste.
- **The bytes are the ones deleted**, line ends and non-UTF-8 included. The one
  exception: between a head and a body the line ends become the ones a paste has
  there, so a line from an LF body does not leave a bare LF in the head.
- `dd`, `cc`, `D` in Visual and Visual line put whole lines. The last line of a
  message gets the line end it does not have. Where nothing follows the last line
  end (an empty body, or the last line just deleted), `p` and `P` put the lines
  there, not a blank line and then the lines; this holds for the clipboard too.
- The text a Visual `p` replaces is not kept, so the same text can be put twice.
  Deletes in Insert (`Ctrl+W`, `Ctrl+U`) and the bindable line edits below are not
  kept either.

### Actions

Bindable and in the palette, the first three on the node too; `[editor]` unless
said otherwise.

| Action id | Title | Default |
|---|---|---|
| `{editor.mode_toggle}` | the switch, from both modes | `F7` |
| `{editor.vim_normal}` | Normal | `Esc` in `[editor_vim]` |
| `{editor.vim_insert}` | Insert | unbound (`i a …` in Normal) |
| `{editor.open_line}`, `{editor.open_line_above}` | an empty line and the caret on it, one undo step | unbound |
| `{editor.join_line}` | as `J` | unbound |
| `{editor.delete_to_eol}` | as `D`; the line end stays | unbound |
| `{editor.delete_line}` | as `dd` | `Ctrl+K` (user decision 2026-12) |

The four line edits work in HEXE mode too: the editor menu has them under
**Edit line**. Suggested chords: `keybindings.md` §3.11.

## 6. The mode switch, and why there is no clash (decision C)

The editor is in exactly one mode; the active mode owns the editor's keys, so
there is nothing to arbitrate per key.

- **HEXE mode (default):** the editor is byte-for-byte today's editor. Every HEXE
  chord (`Ctrl+Space` cast, `Ctrl+F` find, `Ctrl+R`/`Ctrl+I` send to tool,
  `Ctrl+Z`/`Ctrl+Y`, `Ctrl+X/C/V`, `Alt+K` …) works exactly as it does now.
- **Vim mode:** the editor is modal (Normal/Insert/Visual, §2). The vim grammar
  **owns every one of the editor's keys** — including the Ctrl-chords vim defines
  (`Ctrl+R` is vim redo, not Send to Recast; `Ctrl+F` is page-down). HEXE verbs
  are reached **only** the mode-independent ways: the command palette, the Space
  menu, the context menu, the mouse, and the switch back to HEXE mode. There is
  no HEXE-verb allow-list in Vim mode (final, decision F). (`/`, `?`, `n`, `N` in
  Vim open and step the message find bar — `Find(Open)` — so search is still
  HEXE's one find UI, user decision 2026-12-21.)
- **The switch (`{editor.mode_toggle}` = `F7`, decision D) works from both
  modes.** Mechanism, fully rule-3: the switch is a real keymap **binding** in the
  editor chain, so the dispatcher resolves it to its `Action` *before* any key is
  delivered to the editor as `Action::Key` — in HEXE mode and in every vim
  sub-mode alike (Insert included, where `F7` is a function key, never text).
  Because it is bound, the vim interpreter never sees it, so it can never shadow a
  vim command; because `F7` is a key HEXE does not otherwise bind (§4 D), it
  shadows no HEXE verb either. The switch is the **only** shared chord, and it is
  deliberately a key neither side uses. One chord, from any sub-mode, always
  returns to HEXE mode — the user is never trapped (and the palette and mouse
  never stop working).
- **Esc, inside Vim mode.** `Esc` is bound to `{editor.vim_normal}` in
  `[editor_vim]`: Insert and Visual go to Normal, a pending command is dropped. In
  clean Normal the app reads it as `{nav.cancel}`, so it does what `Esc` does in
  HEXE mode (`AppState::vim_escape`). In HEXE mode nothing changes.
- **How the keys get past the keymap.** While the focused editor is modal its
  chain starts `editor_vim, editor, …`, and `[editor_vim]` is a **closed** level:
  what is bound in it wins, and below it only a short list of *doors* still
  resolves (`keymap::DOORS`). Every other chord reaches the interpreter. The doors
  are the ways of §4 F and what no vim key could stand for:
  `{editor.mode_toggle}`, `{app.palette}`, `{leader.open}` (the Space menu),
  `{nav.context_menu}`, `{app.help}`, `{focus.next}`, `{focus.prev}`, and
  `{apprentice.halt}`, which must work anywhere. A door only opens on a chord vim
  does not use. Quit, cast, send and find are **not** doors (decision F); quit is
  in the palette and the Space menu. A binding the user adds to `[editor_vim]`
  wins over the grammar.

## 7. On-screen look

- **Caret shape.** Terminal cursor-shape (DECSCUSR) is not portably controllable
  through the current stack, so Normal/Visual mode draws the caret as a
  **reversed cell** over the caret byte (`editor/render.rs`), and Insert mode uses the real terminal bar caret as today
  (`frame.set_cursor_position`, `ui/roles/message/`). One byte ↔ one glyph holds
  (rule 2); the block never hides a `\xNN` escape — it reverses it.
- **Mode cue in the status row.** The editor status row (`editor.md` §6:
  `Ln 7, Col 12 · 52/168 B …`) gains a leading mode chip in the left segment that
  names the active mode, so the switch is never invisible: `HEXE` in HEXE mode
  (`text_muted`), and in Vim `VIM · NORMAL` / `VIM · INSERT` / `VIM · VISUAL`
  (and `VISUAL LINE`), with `accent` only on Vim Normal (the "armed" state — one
  accent thing on screen, tui-design §3). A pending count/operator shows after it
  (`VIM · NORMAL 3d`). At the narrowest widths the position shortens,
  to `7:12` alone, and on the status line the
  chip stays even without it. An editor in a session that has never seen vim mode draws
  no chip; `HEXE` shows once the switch has been thrown.
- **Host border.** Bordered hosts that draw `EditorStatus` in the bottom border
  (`editor.md` §6 host rule) show the same chip there.

## 8. Accessibility / agents (rule 10)

The mode is **state on the `RequestView` node**, so the screen-reader export and
any agent see it without a side channel: the node's `description` carries the
mode word (`mode: HEXE` / `mode: VIM · NORMAL` …), after a warning if there is
one. `NodeState::MODAL` is **not** set: in this tree it means a dialog that traps
the focus, which the editor does not. The switch
and sub-mode verbs are `NodeAction`s on the node (`{editor.mode_toggle}`,
`{editor.vim_insert}`, `{editor.vim_normal}`) with `agent: Never`
(an agent reads the mode and does not change what the user's next key does), and the
per-keystroke vim grammar is *not* individual node actions (it is the same
static-help treatment as the built-in caret keys). Nothing new is reachable
through the agent surface that was not already (the edits are the existing
`DeleteLine`/`Cut`/… Actions).

## 9. Defaults

`F7`, `Esc` in `[editor_vim]` and `Ctrl+K` are the only default chords; the table
of actions is in §5.

## 10. Why this shape (short)

- **Rule 3 kept:** vim keys arrive as `Action::Key` (as text entry already does)
  and resolve to the editor's existing `Action`-driven primitives; mode verbs are
  real Actions.
- **Rule 12 kept:** state and interpreter live on the editor role, so all three
  editable hosts get it from one option; one-line fields and read-only viewers do
  not.
- **Rule 10 kept:** mode is node state + node actions; the renderer and the
  export read the same nodes; no new `HitTarget`, no private focus enum.
- **Rule 2 kept:** no primitive bypasses the byte-exact buffer; the block caret is
  a reversed cell, not a byte change.

## Tree schema

Built: `ui/roles/message/vim.rs`. No new node and no new role; it annotates the
editable message node (`RequestView{editable}`; the host schemas are in
`intercept.md`, `recast.md` and `ritual.md`).

```text
RequestView{editable} "Recast · request" = «POST /login HTTP/1.1 · 312 B»
   — "mode: VIM · NORMAL"      ← after a warning, with ` · `; absent until vim mode was on once
   ctx = editor                ← HEXE mode
   ctx = editor_vim > editor   ← vim mode; editor_vim is a closed level (§6)
   {editor.mode_toggle}        ← always (checked in the menu while on)
   {editor.vim_insert}         ← vim mode
   {editor.vim_normal}         ← vim mode
```

- **Agent exposure:** `Never`, all three. An agent reads the mode; it does not
  change what the user's next key does (and the switch is saved in the config).
- **Origin:** the mode word is HEXE's (`Origin::Hexe`); the value stays the
  target's.
- **Snapshots:** Recast's request in HEXE, NORMAL, INSERT and VISUAL
  (`tools/recast/vim_tests.rs`).

## Tutorial checklist

- Main tutorial:  none (an opt-in; the core run stays non-modal)
- First visit:    none
- Live tip:       the first switch into vim mode → tip `vim-mode`, once ever
- Practice:       none
- Last card:      none
- Data and test:  `assets/tutorial/tips.toml`, `Moment::VimMode`; `tutorial::live_tests`, and the headless run unchanged

## 13. Where it is

| Part | Code |
|---|---|
| switch, state, parser | `editor/vim.rs`; tests `editor/vim/tests.rs` |
| commands, motions, text objects, the line edits | `editor/vim/run.rs` |
| undo sessions | `editor/history.rs` |
| deleted text | `editor/vim.rs` (`DELETED`), dropped by `clipboard.rs` `copy` |
| chip, block caret | `editor/status.rs`, `editor/render.rs` |
| closed context and doors | `keymap/mod.rs` (`Context::EditorVim`, `DOORS`) |
| switch, asks, `Esc`, writing the key | `app_editor_mode.rs` |
| node: context, description, actions | `ui/roles/message/vim.rs` |
| menu rows | `menu.rs` (Edit line, Vim mode) |
| `[editor] mode` | `config/settings.rs`, `config/schema.rs` (Settings › Message editor) |

## 14. Where it differs from the first draft

1. **No `EditorMode` value on each editor** and no list of steps from the
   interpreter: one switch, and the executor calls the primitives itself (§3).
2. **A closed keymap level instead of a list of shadowed chords.** A list would
   have to follow every chord a user or a later release binds; the closed level
   cannot leak one.
3. **`MODAL` is not set** (§8).
4. **Extra keys** that cost a line each and that a vim user's hands expect:
   `f F t T ; ,`, `r s S X Y cc`, `W B E`, quotes and brackets as text objects,
   half pages, and the Insert deletes.
5. **`J` puts one space**, vim's rule. The draft left it open; the user can veto it.
