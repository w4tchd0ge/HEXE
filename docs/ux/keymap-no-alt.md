# Proposal: a keymap that leans less on Alt

Status: **applied (2026-11-10)**. Every row that was open is now decided:
each action whose only default was an `Alt+` chord took a kitty-only
`Ctrl+Shift+…` **primary** with the old `Alt+` chord kept as the **fallback**
behind it (user decision 2026-11-10; see CLAUDE.md "No-ALT default remap").
The shipped defaults (`crates/hexe-tui/assets/keymap.default.toml`) now carry
these chords. Rows that already had a non-Alt default (e.g. `recast.tab_close`
= `ctrl+w`/`alt+w`, `logger.pause_toggle` = `p`/`alt+p`) were out of scope and
keep their `Alt+` chord as the fallback they already were.

hexe has **no leader key** and no key sequences (user decision,
2026-11-08). Every binding is a single chord. A `keymap.toml` that still
has a `[keymap]` table or a binding such as `"ctrl+g x"` loads with a
warning; those entries are ignored.

## Why

`Alt+` chords are the least reliable keys hexe binds:

- macOS terminals send them only with "Use Option as Meta key" turned on;
  otherwise `Alt+R` types `®` and `Alt+N` starts a dead key.
- Legacy terminals send `Alt+x` as `ESC x`. A slow link or a multiplexer
  can split the pair into a lone `Esc` (cancel) plus `x` (typed text), and
  `Alt+Shift+O` is never usable (`ESC O` is the SS3 prefix).
- With Caps Lock on, every `Alt+letter` arrives as `Alt+Shift+letter`,
  which is a different binding (`Alt+R` render toggle becomes
  `Alt+Shift+R` Go to Recast).
- Window managers and IMEs take `Alt+` chords (`Alt+1`…`Alt+9` switch
  workspaces in several Linux desktops, `Alt+F*` in most).

## What only kitty delivers

The replacements below lean on chords that need the **kitty keyboard
protocol** (hexe enables it when the terminal offers it):

- `Ctrl+Shift+,` / `Ctrl+Shift+.` (canonical `ctrl+<` / `ctrl+>`) and
  `Ctrl+,` / `Ctrl+.` arrive only under the protocol. In legacy terminals
  (VTE / GNOME Terminal, Konsole, default tmux and xterm) the terminal
  sends nothing, or the bare `,` / `.`, so hexe cannot tell them apart
  from each other or from typing.
- `Ctrl+Shift+letter` arrives as `Ctrl+letter` in legacy terminals
  (`Ctrl+Shift+R` is `Ctrl+R`, Send to Recast).

Konsole delivers all of these from 26.08 (kitty keyboard protocol), and
before that in HEXE's own profile, whose key table sends them
(`docs/site/guides/workspace/konsole.md`).

hexe marks such keys `(kitty)` in help and the palette and lists them
after the keys the terminal can send; an action whose **only** keys in a
context need kitty gets a startup warning (docs/KEYBINDINGS.md "Chords
that need the kitty keyboard protocol").

## Decided

| Action (id) | Default | Decision |
|---|---|---|
| Go to tool 1–9 (`tab.select.1`…`9`) | none (was `alt+1` … `alt+9`) | **Decided (2026-11-08): unbound by default.** The actions stay in the palette (`Go to <Tool> (tool N)`), users can bind them in `keymap.toml` (`"tab.select.3" = "alt+3"`), and the tab bar stays clickable. Send-to toasts drop their `· Alt+N goes there` hint while the action is unbound. |
| Go to Recast (`recast.switch_to`) | `ctrl+shift+r` (kitty), `alt+shift+r` | **Decided (2026-11-08): keep as is.** `Ctrl+Shift+R` is primary; `Alt+Shift+R` is the fallback for terminals without the kitty protocol, where `Ctrl+Shift+R` arrives as `Ctrl+R`. `recast.send_to` stays `ctrl+r`. |
| Recast history (`recast.history_prev` / `recast.history_next`) | `ctrl+shift+,` / `ctrl+shift+.` (kitty) first, then `alt+shift+,` / `alt+shift+.`, `alt+left` / `alt+right` | **Decided: `Ctrl+Shift+,` / `Ctrl+Shift+.` stay the primary binding**, first in help, the palette and the keymap. The fallbacks are under the rule below. |

## Rule: an Alt chord may stay as a fallback

**Decided (user, 2026-11-08), for Go to Recast and for the history, tool and
tab fallbacks below:** an `Alt+` chord may stay in the defaults as a *fallback* behind a
kitty-only primary chord (`Ctrl+Shift+…`, `Ctrl+,` / `Ctrl+.`). The
primary chord is declared first; the `Alt+` chord is what a legacy
terminal can send. An `Alt+` chord with no kitty-only primary in front of
it is what the rest of this proposal tries to replace.

Fallbacks this rule keeps (decided 2026-11-08). Status hints and help name the primary chord first; the fallback is listed after it:

| Action (id) | Primary (kitty) | Fallback(s) |
|---|---|---|
| Recast history (`recast.history_prev` / `_next`) | `ctrl+shift+,` / `ctrl+shift+.` | `alt+shift+,` / `alt+shift+.`, `alt+left` / `alt+right` |
| Next / previous tool (`tab.next` / `tab.prev`) | `ctrl+.` / `ctrl+,` | `alt+.` / `alt+,` (and `ctrl+pagedown` / `ctrl+pageup`, not Alt) |
| Next / previous Recast tab (`recast.tab_next` / `_prev`) | `ctrl+.` / `ctrl+,` | `alt+.` / `alt+,` |
| Next / previous Ritual tab (`ritual.tab_next` / `_prev`) | `ctrl+.` / `ctrl+,` | `alt+.` / `alt+,` |
| Send to Ritual (`ritual.send_to`) | `ctrl+i` | `alt+i` |

## Stepping actions: `Ctrl+Shift+,` / `Ctrl+Shift+.`

**Decided (applied 2026-11-10).** Actions pressed many times in a row
(previous / next) share Recast history's keys, so one pair steps
everywhere. Each takes `ctrl+shift+,` / `ctrl+shift+.` (kitty) with
`alt+left` / `alt+right` kept as the layout-independent legacy fallback
(open question 2, below). None of these contexts binds `ctrl+<` / `ctrl+>`
otherwise, so no conflict.

| Action (id) | Primary (kitty) | Fallback |
|---|---|---|
| Ritual previous / next view (`ritual.view_prev` / `_next`) | `ctrl+shift+,` / `ctrl+shift+.` | `alt+left` / `alt+right` |
| Oracle previous / next view (`oast.view_prev` / `_next`) | `ctrl+shift+,` / `ctrl+shift+.` | `alt+left` / `alt+right` |
| Findings previous / next view (`findings.view_prev` / `_next`) | `ctrl+shift+,` / `ctrl+shift+.` | `alt+left` / `alt+right` |
| Scry previous / next difference (`scry.prev_diff` / `next_diff`) | `ctrl+shift+,` / `ctrl+shift+.` | `alt+left` / `alt+right` |

## The remaining `Alt+` defaults — decided (applied 2026-11-10)

Every row below was open; all are now **decided** as a kitty-only
`Ctrl+Shift+…` **primary** with the old `Alt+` chord kept as the
**fallback** behind it (user decision 2026-11-10; CLAUDE.md "No-ALT
default remap"). The `Ctrl+Shift+letter` is chosen mnemonic where free;
where the natural letter is taken or unsafe, a free letter is chosen and
the reason noted. Two hard constraints shaped the choices:

- **Never shadow a global the user needs.** `Ctrl+Shift+P` (palette) and
  `Ctrl+Shift+R` (Go to Recast) are untouched in every context (a
  regression test enforces `Ctrl+Shift+P` → palette everywhere).
- **Legacy collapse must be harmless.** A `Ctrl+Shift+letter` arrives as
  `Ctrl+letter` without kitty, so letters whose `Ctrl+letter` runs a
  consequential action are banned: **`d`** (→ `Ctrl+D` Drop), **`f`**
  (→ `Ctrl+F` Forward), and **`q`** is avoided (→ `Ctrl+Q` Quit). The
  per-action guard `no_default_chord_collapses_into_a_consequential_action`
  enforces this.

Nothing becomes keyboard-unreachable without kitty: every row keeps a
deliverable `Alt+` fallback.

### `[global]`

| Action (id) | Primary (kitty) | Fallback | Note |
|---|---|---|---|
| Go to Proxy intercept (`proxy.show_intercept`) | `ctrl+shift+i` | `alt+shift+i` | legacy: `Tab` |
| Go to Proxy HTTP history (`proxy.show_history`) | `ctrl+shift+h` | `alt+shift+h` | |
| Go to Proxy WebSockets history (`proxy.show_websockets`) | `ctrl+shift+w` | `alt+shift+w` | |
| Send to Transmuter (`transmuter.send_to`) | `ctrl+shift+t` | `alt+shift+d` | `d` is Drop-unsafe; `t` = Transmuter (shadowed in Recast/Scry/Transmuter/WS-message panes, reached by menu/palette there) |
| Copy new Oracle payload (`oast.copy_payload`) | `ctrl+shift+y` | `alt+c` | `ctrl+shift+c` is the terminal's copy; `y` = yank |
| Go to Oracle (`oast.show`) | `ctrl+shift+o` | `alt+shift+c` | |
| Create finding from this (`findings.create_from`) | `ctrl+shift+b` | `alt+f` | `ctrl+shift+f` is Forward-unsafe; `b` is free, collapses to an unbound `Ctrl+B` |
| Go to Findings (`findings.show`) | `ctrl+shift+g` | `alt+shift+f` | go to findin**g**s |
| Go to Tools (`jobs.show`) | `ctrl+shift+j` | `alt+shift+j` | |
| Raw / Render toggle (`render.toggle`) | `ctrl+shift+e` | `alt+r` | `ctrl+shift+r` is Go to Recast; `e` = r**e**nder |
| Context menu (`nav.context_menu`) | — (kept `shift+f10` / `menu`) | `alt+m` | out of scope: already had non-Alt defaults |
| Cycle renderer (`render.cycle`) | — (kept `f6`) | `alt+n` | decided earlier (R4) |

### `[proxy]`, `[recast]`

| Action (id) | Primary (kitty) | Fallback | Note |
|---|---|---|---|
| Fix Content-Length (`editor.fix_content_length`) | `ctrl+shift+k` | `alt+k` | |
| Reopen closed tab (`recast.tab_reopen`) | `ctrl+shift+t` | `alt+shift+t` | browser convention |

### `[ritual]`

| Action (id) | Primary (kitty) | Fallback | Note |
|---|---|---|---|
| Pause / resume attack (`ritual.pause`) | `ctrl+shift+m` | `alt+p` | `p` is the palette; no free mnemonic, so `m` (zero collisions; click the Pause button or `alt+p`) |
| Cancel attack (`ritual.cancel`) | `ctrl+shift+k` | `alt+k` | |
| Add position (`ritual.add_point`) | `ctrl+shift+a` | `alt+a` | |
| Clear positions (`ritual.clear_points`) | `ctrl+shift+x` | `alt+x` | |
| Auto positions (`ritual.auto_points`) | `ctrl+shift+u` | `alt+u` | |

(None of the `[ritual]` primaries is a global, so they still reach the
template editor; the stepping views are in the table above.)

### `[editor]`

| Action (id) | Primary (kitty) | Fallback | Note |
|---|---|---|---|
| Expand / shrink selection (`editor.expand_selection` / `shrink_selection`) | `ctrl+shift+up` / `ctrl+shift+down` | `alt+up` / `alt+down` | arrow chords: legacy terminals do send these |
| Line wrap (`editor.toggle_wrap`) | `ctrl+shift+n` | `alt+z` | `w` = Scry compare-words in the shared editor panes, `z` = redo, `q` = Quit-unsafe; `n` is free |
| Line numbers (`editor.toggle_line_numbers`) | — | `alt+l` | *(2026-11-30: `ctrl+shift+l` went to Redraw the screen, `app.redraw`, which has no fallback by user decision; line numbers keep `alt+l` only)* |
| Insert Oracle payload (`oast.insert_payload`) | `ctrl+shift+y` | `alt+c` | matches the global Copy chord (shadows it in editors, as `alt+c` did) |

### `[websocket_message]`, `[transmuter]`, `[scry]`, `[jobs]`

| Action (id) | Primary (kitty) | Fallback | Note |
|---|---|---|---|
| WS message show text / hex (`websockets.hex`) | `ctrl+shift+t` | `alt+t` | |
| Decode as… (`transmuter.decode_as`) | `ctrl+shift+k` | `alt+d` | `d` is Drop-unsafe; `k` free in Transmuter |
| Encode as… (`transmuter.encode_as`) | `ctrl+shift+e` | `alt+e` | |
| Hash… (`transmuter.hash`) | `ctrl+shift+h` | `alt+h` | |
| Smart decode (`transmuter.smart_decode`) | `ctrl+shift+s` | `alt+s` | |
| Transmuter view (`transmuter.view_cycle`) | `ctrl+shift+t` | `alt+t` | |
| Compare words (`scry.words`) | `ctrl+shift+w` | `alt+w` | |
| Compare bytes (`scry.bytes`) | `ctrl+shift+b` | `alt+b` | |
| Scry view (`scry.view_cycle`) | `ctrl+shift+t` | `alt+t` | |
| Tools output wrap (`jobs.toggle_wrap`) | `ctrl+shift+n` | `alt+z` | same chord as the editor's line wrap |

Rows that already had a non-Alt default and so were **out of scope** keep
their `Alt+` chord as the fallback it already was: `recast.tab_close` /
`ritual.tab_close` (`ctrl+w` + `alt+w`), `logger.pause_toggle` (`p` +
`alt+p`), `websockets.hex` in the table view (`b` + `alt+t`).
`recast.template_change` (`alt+t`) is **not** a row in this document, so it
is left as the one remaining Alt-only default (follow-up).

<details><summary>Original per-action option tables (superseded)</summary>

### `[global]`

| Action (id) | Current default | (a) plain key + palette/menu | (b) `ctrl+shift+…` (kitty) | Status |
|---|---|---|---|---|
| Context menu (`nav.context_menu`) | `shift+f10`, `menu`, `alt+m` | keep `shift+f10` / `menu`, drop `alt+m` | — | open |
| Go to Proxy intercept (`proxy.show_intercept`) | `alt+shift+i` | palette; the "Request intercepted" toast names it | `ctrl+shift+i` (legacy: `Tab`) | open |
| Go to HTTP history (`proxy.show_history`) | `alt+shift+h` | palette | `ctrl+shift+h` (legacy: `Backspace` in some terminals) | open |
| Go to WebSockets history (`proxy.show_websockets`) | `alt+shift+w` | palette | `ctrl+shift+w` (legacy: `Ctrl+W` close tab) | open |
| Send to Transmuter (`transmuter.send_to`) | `alt+shift+d` | menu, palette | `ctrl+shift+d` (legacy: `Ctrl+D` drop) | open |
| Copy new Oracle payload (`oast.copy_payload`) | `alt+c` | palette, Oracle tool | `ctrl+shift+c` (often the terminal's copy) | open |
| Go to Oracle (`oast.show`) | `alt+shift+c` | palette, tab bar | `ctrl+shift+o` | open |
| Create finding from this (`findings.create_from`) | `alt+f` | menu, palette | not `ctrl+shift+f` (legacy: `Ctrl+F` Forward) | open |
| Go to Findings (`findings.show`) | `alt+shift+f` | palette, tab bar | not `ctrl+shift+f` (see above) | open |
| Go to Tools (`jobs.show`) | `alt+shift+j` | palette, tab bar | `ctrl+shift+j` | open |
| Raw / Render toggle (`render.toggle`) | `alt+r` | plain `r` in read-only views | not `ctrl+shift+r` (Go to Recast) | open |
| Cycle renderer (`render.cycle`) | `alt+n`, `f6` | plain `n` in read-only views | `ctrl+shift+n` (legacy: `Ctrl+N` new tab) | **decided (R4 UX review, 2026-11-08): `f6` added** as the non-Alt alternate; `alt+n` stays |

### `[proxy]`, `[recast]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Fix Content-Length (`editor.fix_content_length`) | `alt+k` | menu, palette (the border warning names the key) | `ctrl+shift+k` | open |
| Close Recast tab (`recast.tab_close`) | `ctrl+w`, `alt+w` | keep `ctrl+w`, drop `alt+w` | — | open |
| Reopen closed tab (`recast.tab_reopen`) | `alt+shift+t` | tab menu, palette | `ctrl+shift+t` (legacy: `Ctrl+T` intercept toggle) | open |

### `[ritual]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Pause / resume attack (`ritual.pause`) | `alt+p` | `p` in the results table | `ctrl+shift+space`? | open |
| Cancel attack (`ritual.cancel`) | `alt+k` | menu, palette | `ctrl+shift+k` | open |
| Add position (`ritual.add_point`) | `alt+a` | menu, palette | `ctrl+shift+a` | open |
| Clear positions (`ritual.clear_points`) | `alt+x` | menu, palette | `ctrl+shift+x` | open |
| Auto positions (`ritual.auto_points`) | `alt+u` | menu, palette | `ctrl+shift+u` (GTK: Unicode input) | open |
| Close Ritual tab (`ritual.tab_close`) | `ctrl+w`, `alt+w` | keep `ctrl+w`, drop `alt+w` | — | open |

### `[editor]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Expand / shrink selection (`editor.expand_selection` / `shrink_selection`) | `alt+up` / `alt+down` | — (editors type) | `ctrl+shift+up` / `ctrl+shift+down` (legacy terminals do send these) | open |
| Line wrap (`editor.toggle_wrap`) | `alt+z` | menu, palette | `ctrl+shift+z` (often redo) | open |
| Line numbers (`editor.toggle_line_numbers`) | `alt+l` | menu, palette | `ctrl+shift+l` | open |
| Insert Oracle payload (`oast.insert_payload`) | `alt+c` | menu, palette | `ctrl+shift+c` (see above) | open |

### `[websockets]`, `[websocket_message]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Show as text / hex (`websockets.hex`) | `b`, `alt+t` (table); `alt+t` (message) | keep `b` in the table; plain `b` in the read-only message viewer | `ctrl+shift+t` (see above) | open |

### `[transmuter]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Decode as… (`transmuter.decode_as`) | `alt+d` | operations list / menu | `ctrl+shift+d` | open |
| Encode as… (`transmuter.encode_as`) | `alt+e` | operations list / menu | `ctrl+shift+e` | open |
| Hash… (`transmuter.hash`) | `alt+h` | operations list / menu | `ctrl+shift+h` | open |
| Smart decode (`transmuter.smart_decode`) | `alt+s` | operations list / menu | `ctrl+shift+s` | open |
| Text / hex view (`transmuter.view_cycle`) | `alt+t` | menu, palette | `ctrl+shift+t` | open |

### `[scry]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Compare words (`scry.words`) | `alt+w` | plain `w` (read-only panes) | `ctrl+shift+w` | open |
| Compare bytes (`scry.bytes`) | `alt+b` | plain `b` | `ctrl+shift+b` | open |
| Text / hex view (`scry.view_cycle`) | `alt+t` | plain `t` | `ctrl+shift+t` | open |

### `[logger]`, `[jobs]`

| Action (id) | Current default | (a) | (b) | Status |
|---|---|---|---|---|
| Pause / resume logging (`logger.pause_toggle`) | `p`, `alt+p` | keep `p`, drop `alt+p` | — | open |
| Tools output: line wrap (`jobs.toggle_wrap`) | `alt+z` | plain `w` in the output view | `ctrl+shift+z` | open |

</details>

## Not in the keymap

Built-in widget keys that use Alt and are not rebindable today:
`Alt+Backspace` (delete the previous word in a text field; `Ctrl+W` does
the same). They stay; they have non-Alt equivalents.

## Open questions

1. ~~**The fallback rule**~~ — decided 2026-11-08. ~~Follow-up:~~
   **Done (2026-11-10):** the Recast status hint `HINT_HISTORY` and the
   stepping-view hints now name their `Ctrl+Shift+.` primary (shown when
   kitty is live; otherwise the compact hint falls to the first deliverable
   fallback). The help overlay and command palette list the whole chord
   set — deliverable chords first, `(kitty)` chords after — while the
   Settings keymap editor lists the primary first; the compact status bar
   shows one chord to stay inside its width budget.
2. ~~**Stepping fallbacks.**~~ **Decided (2026-11-10):** keep `alt+left` /
   `alt+right` as the layout-independent legacy fallback behind the
   `Ctrl+Shift+,` / `Ctrl+Shift+.` primary (not a plain `[` / `]`).
3. ~~**Every row marked open.**~~ **Decided (2026-11-10):** option (b),
   a `Ctrl+Shift+…` primary with the old `Alt+` chord as the fallback (not
   plain keys). See the decided tables above.
4. **Users' own `keymap.toml`.** A user who rebound an `Alt+` action keeps
   their binding (overrides replace per action, so a user `Alt+` binding is
   not silently dropped or duplicated). A user who relied on an old default
   now gets the new `Ctrl+Shift+…` primary plus the same `Alt+` chord as
   its fallback — no default was removed, so nothing a user depended on
   disappears; the release notes should still carry the decided tables.
