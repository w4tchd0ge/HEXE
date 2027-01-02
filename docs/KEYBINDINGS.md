# Key bindings

The shipped defaults live in
[`crates/hexe-tui/assets/keymap.default.toml`](../crates/hexe-tui/assets/keymap.default.toml);
that file is the source of truth and its comments explain each choice.
Override any binding in your own `keymap.toml` (same format; an empty list
unbinds), by hand or in **Settings › Keymap** (the keymap editor, below).
The `?` help overlay and the command palette (`Ctrl+Shift+P`, or
`Ctrl+P`) always show the live bindings.

## Getting around: the lens shell

HEXE draws the **lens shell** (its one shell; see
[CONFIG.md `[ui]`](CONFIG.md#ui)). It has no tool tab bar, so you move with:

- the **navigation menu** (`shell.go_menu`, `Ctrl+G`): one letter per lens
  (Traffic, Held, Map, Findings, Signals, Jobs, Apprentice), Recast, Ritual,
  the other tools and the Bench tools (`1`–`3`: Recast, Ritual, Scanner).
  Going there only navigates: a new item is `recast.tab_new` /
  `ritual.tab_new`;
- the **Space menu** (`leader.open`, `Space` in a list, `Alt+;` anywhere):
  go to a lens, act on the selection, find, app actions;
- the **view's name**, first on the left panel (from 100 columns) or on the
  view's own line: click it for the navigation menu;
- the **left panel** (100 columns and wider; `← Places` where the view has a
  page of its own there): click a lens or a Bench tool (one
  row per tool with its item count; opening one never creates an item);
- the **context line**: click a view (`all  proxy  sockets`) or a chip;
- the command palette (`Ctrl+Shift+P`): every action, including every *Go to
  <Tool>* and *Go to <Lens>* row, with its live key;
- `Ctrl+.` / `Ctrl+,` still step through the tools.

In Traffic, `v` peeks at the selected request under the list, `Enter` opens
the exchange and `Esc` goes back. Where the exchange sits (side by side,
the pair at the bottom, or by width) is the Traffic layout: palette
*Traffic layout: …* (`traffic.layout_next`, `traffic.layout_auto`,
`traffic.layout_side`, `traffic.layout_bottom`, no default key) or Settings ›
Display › Traffic layout. Drag the divider between list and exchange, or use
Resize panes, to size it. Recast's request │ response is laid out the same
way: palette *Recast layout: …* (`recast.layout_next`, `recast.layout_auto`,
`recast.layout_side`, `recast.layout_stacked`, `recast.layout_single`, no
default key), Settings ›
Display › Recast layout, or *Toggle split orientation* for the other one;
drag the divider or use Resize panes to size it. The quick-menu and
lens keys are **provisional** defaults awaiting the keymap layout decision
([`docs/ux/keybindings.md`](ux/keybindings.md) §3.11).

## Rebinding in Settings › Keymap

Settings › Keymap lists every action per context with its live keys and
writes your `keymap.toml` (comments and order kept; only the edited entry
changes; the file reloads at once, so help, the palette and the status bar
follow without a restart).

- Pick the context on the first row (`←` `→`, or `Enter` for the list).
  `Bound here` is what the context binds, `From Global` what it inherits;
  giving an inherited action a key there adds an entry to that context
  only, and the Global keys keep working. `/` searches titles, ids and keys
  (`ctrl+e` or `Ctrl+E`) in every context; the search also lists the
  actions not bound anywhere the context sees, to bind them there.
- On an action, `←` `→` select one of its keys (or `+ add`); `Enter`
  captures a new key for it. While the capture waits, every key is read as
  the terminal delivers it, before any binding, so `Ctrl+Q` is captured
  instead of quitting; `Esc` or a click cancels (bind `Esc` itself in the
  file). The review shows what the terminal sent and warns when the chord
  needs the kitty keyboard protocol (`Ctrl+I` is `Tab` without it), when a
  legacy terminal sends another chord the same way (`Ctrl+Shift+R` as
  `Ctrl+R`), when a text field types the key instead, and when it hides or
  is hidden by another context's binding.
- A key another action has **in the same context** cannot be bound alone
  (one of them would never fire, and the loader would drop yours): `Bind,
  unbind it` moves it in one write. That is never the `Enter` default.
  Neither is binding a key that types (a letter, Space, Enter, Tab): it may
  be pasted text, so `Enter` cancels there and `Bind` takes `←` or a click.
- Search `alt-only` to list the bindings that rely on Alt alone (fragile on
  macOS and in some multiplexers); their detail line says so.
- `Del` removes the selected key; on `+ add` it resets the action's keys
  in that context to the defaults (the entry leaves `keymap.toml`).
  `Ctrl+Z` undoes the last change. Every change is checked by the loader
  first (no new warning), exactly as a hand edit would load.
- There is always a way back: the editor refuses a change that leaves
  Quit hexe or Open command palette without a Global key every terminal
  sends (`Quit hexe needs a key`; `… needs a key without kitty` when only
  kitty-only chords would remain). Give it another key first. A capture
  also ends on a paste, focus loss or a resize, and a change waits until
  the previous one is saved and reloaded.
- The mouse does all of it: click a key to select it, double click to
  change it, click `+ add`, `‹` `›`, the panel's buttons and `[ Reset to
  default ]`; right click for the row menu.

Palette actions without a default key: Add key to action
(`settings.key_add`), Remove key from action (`settings.key_remove`),
Reset action's keys to default (`settings.key_reset`).

## Quick Cast (selection verb, no chord)

`scan.quick_cast` (Quick Cast…): no global chord; the Space menu's Act row
`quick cast…` (provisional letter `z`), the editor context menu row
**Quick Cast…** and the palette. Select the bytes to fuzz in any request
editor (Recast request, Traffic / Proxy history or Intercept request,
Logger request, Ritual template; a caret inserts there) and pick a saved
Cast: it opens as a new `Quick Cast: <name>` Ritual tab and starts at once
(out-of-scope targets still ask first); or pick a check under `Checks for
<context>` for a scope-checked quick scan. The menu rows (`cast.run`,
`cast.scan`) are not bindable; `cast.from_file` / `cast.new` (New Cast from
file… / New Cast…) are palette and menu only. Provisional, pending the
default-keymap pass.

## Chords that need the kitty keyboard protocol

Some chords never arrive on a legacy terminal: `Ctrl+Shift+letter` (sent
as `Ctrl+letter`), `Ctrl+` punctuation (`Ctrl+.`), `Ctrl+I` / `Ctrl+M`
(the bytes of `Tab` / `Enter`), `Shift+Enter` / `Ctrl+Enter`, `Super+…`
and `Menu`. hexe enables the kitty keyboard protocol when the terminal
offers it. Without it, the help and the palette list such keys after the
others, dimmed and marked `(kitty)`. When the protocol is not active at
startup (or after a keymap reload), an action whose **only** keys in a
context need it gets a warning toast (`Ctrl+Shift+S (Go to Settings in
Global) needs the kitty keyboard protocol · bind another key`) and one log
line each. Every shipped default has a legacy-safe alternate, so the
defaults never warn. The one exception is Redraw the screen, `Ctrl+Shift+L`
only (user decision 2026-11-30): it is left out of that warning, and on a
legacy terminal it is run from the palette.

When the protocol is on, hexe asks for every key as an escape code, with
event types, alternate keys and the text each key typed (flags 31). Only
presses act (a held key repeats, as before); releases and a modifier or
lock key on its own (Ctrl, Shift, AltGr, Caps Lock) are read and ignored.
Typing is unchanged: the text the terminal reports is what is typed, so
Caps Lock, AltGr, compose and non-Latin layouts type what they always did.
A Ctrl chord on a non-Latin layout uses the key's Latin letter, as legacy
terminals do (`Ctrl+й` on a Russian layout is `ctrl+q`). This was checked
against the kitty protocol's byte sequences in tests, not yet in a real
kitty, Ghostty or WezTerm window.
The flags are popped on every exit (quit, error, crash, signal) and around
the external editor. Your terminal's own shortcuts still come first:
`hexe launch` (see [LAUNCH.md](LAUNCH.md)) opens HEXE in kitty, Ghostty, WezTerm or
Konsole with those shortcuts cleared.

**Konsole before 26.08** has no kitty keyboard protocol. HEXE's Konsole
profile (`hexe launch --term konsole` or `hexe konsole install`) sends the
same chords through a key table, and sets `HEXE_KEYS=csi-u` so that HEXE
shows them first; no releases or repeats are reported there. Inside tmux
the variable is ignored. Keys that Konsole's own shortcuts take are listed
last and marked `(konsole)`, unless `hexe launch` opened the window. What
each setup delivers: `docs/site/guides/workspace/konsole.md`.

hexe has no key sequences or leader key: every binding is one chord. An
older `keymap.toml` with a `[keymap]` table (`leader`,
`sequence_timeout_ms`) or a two-key binding such as `"ctrl+g x"` still
loads; each such entry is ignored with a warning and the rest applies.

## Renamed names / aliases

Some tools were renamed; the old keymap names still load, are read as the
new ones, and log a deprecation warning that names the new spelling (rename
them at your leisure). If a file sets both spellings for one action, the
**new name wins** and the old entry is ignored with a warning.

| Old (still read) | New |
|---|---|
| `[decoder]` | `[transmuter]` |
| `decoder.*` (incl. `decoder.send_to`, `decoder.apply.<transform-id>`) | `transmuter.*` (`transmuter.send_to`, `transmuter.apply.<transform-id>`) |
| `[repeater]` | `[recast]` |
| `repeater.send` | `recast.cast` (Cast request) |
| `repeater.*` (every other id, e.g. `repeater.send_to`, `repeater.switch_to`, `repeater.tab_next`) | `recast.*` (`recast.send_to`, `recast.switch_to`, `recast.tab_next`) |
| `mouse.repeater_tab`, `mouse.repeater_tab_close` | `mouse.recast_tab`, `mouse.recast_tab_close` |
| `logger.filter.repeater` | `logger.filter.recast` |
| `[intruder]` | `[ritual]` |
| `intruder.*` (every id, e.g. `intruder.send_to`, `intruder.start`, `intruder.sort.status`) | `ritual.*` (`ritual.send_to`, `ritual.start`, `ritual.sort.status`) |
| `mouse.intruder_tab`, `mouse.intruder_tab_close`, `mouse.intruder_interactions`, `menu.intruder_interactions_set` | `mouse.ritual_tab`, `mouse.ritual_tab_close`, `mouse.ritual_interactions`, `menu.ritual_interactions_set` |
| `logger.filter.intruder` | `logger.filter.ritual` |
| `[collaborator]` (Oracle's ids were always `oast.*` and did not change) | `[oracle]` |

The table lives in `crates/hexe-tui/src/keymap/legacy.rs`.

## Contexts

Focus is a path of contexts, innermost first; lookup walks outward and the
first context that binds a chord wins. `[global]` is always last.
Text-entry contexts (`editor`, `text_input`, `palette`) keep unmodified
typing keys (letters, `?`, Enter, arrows) for the widget.

| Where | Chain (outermost first) |
|---|---|
| Proxy › HTTP history table | `global > proxy > history > list` |
| Proxy › HTTP history, filter field open | `global > proxy > history > list > text_input` |
| Proxy › Request / Response, Intercept message | `global > proxy > editor` |
| Proxy › Intercept queue | `global > proxy > list` |
| Proxy › WebSockets history table | `global > proxy > websockets > list` |
| Proxy › WebSockets history, filter field open | `global > proxy > websockets > list > text_input` |
| Proxy › WebSockets message viewer | `global > proxy > websocket_message > editor` |
| Recast request / response | `global > recast > editor` |
| Replay as: identities and buttons; request and answer | `global > replay > list`; `global > replay > editor` |
| Any of the three editable messages (Recast request, held message, Ritual template) in vim mode | `global > … > editor > editor_vim`; past `editor_vim` only the chords listed under it resolve |
| Ritual › Positions template, Results request / response | `global > ritual > editor` |
| Ritual › Positions list, Payloads, Options | `global > ritual > list` |
| Ritual › Results table | `global > ritual > results > list` |
| Ritual, a target, tab name or form field being edited | `global > ritual > text_input` |
| Oracle › Interactions table | `global > oracle > interactions > list` |
| Oracle › Interaction (detail viewer) | `global > oracle > editor` |
| Oracle › Payloads | `global > oracle > payloads > list` |
| Oracle › Payloads, custom-data or note field open | `global > oracle > payloads > list > text_input` |
| Oracle off | `global > oracle` |
| Target › Site map tree | `global > target > sitemap > list` |
| Target › Site map, filter field open | `global > target > sitemap > list > text_input` |
| Target › Contents | `global > target > list` |
| Target › Request / Response | `global > target > editor` |
| Target › Scope rules | `global > target > scope > list` |
| Target › Services tree and detail | `global > target > services > list` |
| Target › Services, filter field open | `global > target > services > list > text_input` |
| Target › Services › URLs (discovered-URL table, L6) | `global > target > services > list > service_urls` |
| Target › Services › URLs, filter field open | `global > target > services > list > text_input` |
| Target, rule form or import / export prompt open | `global > target > text_input` |
| Transmuter panel (input or an output) | `global > transmuter > editor` |
| Transmuter › recipe view, step rows | `global > transmuter_recipe > transmuter_steps > list` |
| Transmuter › recipe view, an expanded step's arguments | `global > transmuter_recipe > transmuter_args` |
| Transmuter › recipe view, Operations (pane or picker) | `global > transmuter_recipe > transmuter_catalog` |
| Transmuter › recipe view, Input / Output | `global > transmuter_recipe > editor` |
| Transmuter › recipe view, a dialog open | `global > transmuter_recipe > text_input` |
| Scry › Item 1 / Item 2 lists | `global > scry > list` |
| Scry › Item 1 diff / Item 2 diff | `global > scry > editor` |
| Findings › Findings list | `global > findings > finding_list > list` |
| Findings › Findings, filter field open | `global > findings > finding_list > list > text_input` |
| Findings › Finding (the page) | `global > findings > finding_detail > list` |
| Findings › Note | `global > findings > editor` |
| Findings › Detail | `global > findings > finding_detail > list` |
| Findings › Detail, a field open | `global > findings > finding_detail > list > text_input` |
| Findings › Description / Risk / Remediation / Evidence | `global > findings > editor` |
| Tools › Jobs | `global > jobs > list` |
| Tools › Output / Results | `global > jobs` |
| Tools, Run a tool form open | `global > jobs > text_input` |
| Extensions › Plugins list | `global > list > extensions` |
| Extensions › Details | `global > extensions` |
| Settings › Sections | `global > settings > settings_sections > list` |
| Settings › Settings | `global > settings > settings_fields > list` |
| Settings › Settings, a value being typed (or the Keymap search) | `global > settings > settings_fields > text_input` |
| Settings › Keymap, capturing a key | none: keys are read raw, before the keymap |
| Command palette | `global > palette` |
| Context menu (open) | `global > menu` |
| Apprentice window or sheet (a card focused) | `global > apprentice` (never the active tool's context) |
| Apprentice prompt line (enabled with the built-in driver, AP6) | `global > apprentice > apprentice_prompt > text_input` |
| Apprentice Tier 3 run panel | `global > apprentice_run` (never `apprentice`) |
| Apprentice Tier 3 run panel, typing a `message>` / `goal>` line | `global > text_input` (every printable key is text) |
| Navigation menu (` Go to `, open) | `global > go_menu` |
| Mode menu (` Mode `, open) | `global > mode_menu` |
| Mark rows mode (Proxy HTTP history) | `global > proxy > history > list > mark_rows` |
| Resize panes mode | `global > resize` |
| Scry comparison overlay (open) | `global > scry` |
| Findings menu (open, lens shell) | `global > findings_menu` |

## Defaults by context

### `[global]`

| Action | Keys |
|---|---|
| Quit hexe (asks first) | `Ctrl+Q` |
| Command palette | `Ctrl+Shift+P`, `Ctrl+P` |
| Help | `?`, `F1` |
| Redraw the screen (clears the terminal and repaints everything) | `Ctrl+Shift+L` (kitty). Without the kitty keyboard protocol: the palette, `Redraw the screen` (the chord then arrives as `Ctrl+L`, which is Edit target in Recast and Ritual and nothing elsewhere) |
| Jump to a label (`nav.jump`: a label on every place on screen; type it to go there, `Esc` ends it; a button waits for `Enter`; `docs/ux/jump.md`) | `Alt+J`. Also the palette (`Jump to a label`) and `jump to…` in the Space menu: use those in vim mode, and on macOS unless the terminal has "Use Option as Meta key" on. Without the kitty keyboard protocol, Caps Lock turns it into `Alt+Shift+J` (Go to Tools) |
| First-run walkthrough (`app.walkthrough`: authorized use, trust the CA, proxy settings, check; `docs/ux/onboarding.md`) | no default key (palette, or the help's *Getting started* row) |
| Held, by kind (`docs/ux/intercept.md`): throw away an edit the browser no longer waits for (`proxy.discard_edit`), forward the held messages of the shown kind (`proxy.forward_kind`), drop them (`proxy.drop_kind`), let the shown kind pass, or stop it again (`proxy.let_pass`), menu: its folder, host or method (`proxy.let_pass_wider`), menu: what passes by itself (`proxy.passes`), hold the response to the shown request (`proxy.stop_response`), put the shown message back as it came (`proxy.undo_edit`), show it as it came (`proxy.show_before`), stop kinds not chosen yet, or let them pass (`proxy.stop_new`), stop static files, or let them pass (`proxy.stop_static`), stop socket messages both ways (`proxy.intercept_ws`), the places on the left bar (`proxy.held_places`), the held kinds on the left bar (`proxy.held_kinds`) | no default key (buttons, the message menu, palette) |
| Choose another proxy port… (`proxy.choose_port`, playtest C1: the "port in use" dialog again, while the proxy's port is held by other software; `docs/ux/proxy-port.md`) | no default key (palette; the dialog opens by itself when the proxy cannot bind) |
| HEXE's browser (`browser.launch`, playtest B4) | no chord of its own; the navigation menu's row, letter `v` (provisional, `docs/ux/keybindings.md` §3.11), the tutorial's last card, the walkthrough's certificate and proxy steps (`b`), the palette |
| Practice tasks (`tutorial.practice`, Q8: the example project's unguided tasks) | no default key (palette, the navigation menu's Learn block, the last card's status line, Settings › Tutorial) |
| Live tip: OK / Don't show again (`tip.ok`, `tip.dismiss_forever`, Q8) | **no default key** (the brief's `f3` is editor find, `docs/ux/keybindings.md` C49/§3.11): bind one in the `[tip]` table, which is active only while a tip or a first-visit tour is on screen; until then the strip's buttons and the palette (the strip's key line names the palette route); any key carries on past a tip and counts as OK; it acts on the tip or tour on screen only |
| Tutorial and first-visit tours: next (`tutorial.next`) | `Enter`, provisional, only while a Look step, a card or a tour is on screen; `Up`/`Down` move the first-start question and the practice list (`[tutorial]`, provisional); `Esc` skips a tour |
| Choose your terminal (`terminal.choose`: the first start's *Your terminal* step; `docs/ux/onboarding.md` §6) | no default key, provisional per `docs/ux/keybindings.md` §3.11 (palette, or the help's *Getting started* row; Settings › Display edits `[ui] terminal` directly) |
| Your setup: look and scanner (`setup.open`: the first start's card with the terminal, the colours, eye candy and the scanner's passive, active and intrusive checks; `docs/ux/first-run.md`) | no default key, provisional per `docs/ux/keybindings.md` §3.11 (palette, Settings › Startup's `[ Your setup… ]`, or the help's *Getting started* row). In the card: `↑`/`↓` move, `Space` changes the row, `Tab` goes to the checks, `/` filters them, `Enter` uses, `Esc` goes back or closes |
| Next / previous pane | `Tab` / `Shift+Tab` |
| Grow / shrink the focused pane (split pane resize; any multi-pane tool, editors included) | `Shift+F11` / `Ctrl+F11` |
| Toggle the split orientation (rows ⇄ columns) of the focused tool | `Ctrl+Shift+F11` |
| Next / previous tool | `Ctrl+.` / `Ctrl+,` (kitty), `Alt+.` / `Alt+,`, `Ctrl+PgDn` / `Ctrl+PgUp`; mouse: wheel down/right / up/left anywhere over the top tab bar (one tool per notch, at most one per 100 ms; not while an overlay is open) |
| Go to tool 2–9 | no default key (palette `Go to <Tool>`, the tab bar); bind `tab.select.2` … `tab.select.9` yourself, e.g. `"tab.select.3" = "alt+3"` (`tab.select.1` was the Dashboard; a key you gave it opens the Messages panel) |
| Confirm / cancel | `Enter` / `Esc` |
| Context menu | `Shift+F10`, `Menu`, `Alt+M` |
| Send to Recast | `Ctrl+R` |
| Open the findings menu (`shell.findings_menu`: the scanner's active and passive issues under the lens shell's stats bar; its `findings N` opens it too) | `Alt+O` (**provisional**). Inside (`[findings_menu]`): `f` next filter (all, active, passive), `Up`/`Down`, `j`/`k`, page keys, `Home`/`End` move, `Enter` opens the detail, `Esc` back then close, `Ctrl+R` sends the evidence request to a new Recast item (not sent) |
| Go to Recast | `Ctrl+Shift+R` (kitty), `Alt+Shift+R` |
| Go to Proxy intercept / HTTP history / WebSockets history | `Alt+Shift+I` / `Alt+Shift+H` / `Alt+Shift+W` |
| Send to Ritual | `Ctrl+I` (kitty), `Alt+I` |
| Replay as… (the request here as each identity; opens the view, Send there asks) | `Alt+Y` |
| Send to Transmuter (the editor selection, else the whole message; never switches tools) | `Alt+Shift+D` |
| Send to Scry / Send response to Scry (the focused list's selected row (its request or response; in Recast the tab's response from any pane), else the editor selection, else the whole message; never switches tools) | (palette and menus) |
| Open in external editor (focused editable message; see [CONFIG.md `[editors]`](CONFIG.md#editors)) | `Ctrl+E` |
| Copy selection (the focused editor's; see [CONFIG.md `[clipboard]`](CONFIG.md#clipboard)) | `Ctrl+C` |
| Copy new Oracle payload | `Alt+C` (in an editor it inserts instead, see `[editor]`) |
| Go to Oracle | `Alt+Shift+C` (`Alt+Shift+O` is never used: `ESC O` is the SS3 prefix) |
| Toggle intercept | `Ctrl+T` (from any tool) |
| Create finding from this (the selected request; an editor selection becomes its first highlight; never switches tools) | `Alt+F` (never `Ctrl+Shift+F`: without kitty it arrives as `Ctrl+F`, Find) |
| Add as evidence to finding (a picker of recent findings) | (palette and menus) |
| Go to Findings | `Alt+Shift+F`; `F` in the navigation menu (`Ctrl+Shift+G` went to the menu, Q1) |
| Open navigation menu (` Go to `; every context, text entry included) | `Ctrl+G`, `Ctrl+Shift+G` (*provisional*; without kitty `Ctrl+Shift+G` arrives as `Ctrl+G`, the same action) |
| Open mode menu (` Mode `: insertion points, Mark rows, Resize panes, intercept) | `F8` (*provisional*) |
| Go to Recast / Ritual, new item (palette only, not in the navigation menu); Go to Extensions; Go to bench item 1–9; Mode: mark rows / resize panes (`recast.go_new`, `ritual.go_new`, `extensions.show`, `bench.open.1`…`9`, `mode.mark_rows`, `mode.resize`) | no default key (palette, and the quick menus' letters) |
| Go to Tools (the Jobs panel; where a queued service action shows up) | `Alt+Shift+J` |
| Toggle Raw \| Render of the response shown (Proxy history, Recast, Oracle; [`docs/ux/render.md`](ux/render.md)) | `Alt+R` |
| Cycle renderer for this response (quick switch, not saved) | `Alt+N`, `F6` (R4 review: `F6` is the non-Alt alternate every terminal sends; reserved for this; "new" stays `Ctrl+N`. Legacy terminals send `ESC r` / `ESC n`; with Caps Lock on, `Alt+R` arrives as `Alt+Shift+R`, Go to Recast, like every Alt+letter. macOS without Option-as-Meta types `®` / the `˜` dead key: use the palette) |
| Show raw / rendered response, Save renderer as default for images / SVG / HTML / PDF | (chips and palette) |
| Pan a page wider than the pane left / right, to its left / right edge (`render.pan_left`, `render.pan_right`, `render.pan_start`, `render.pan_end`; renderer audit run 5, R5-1) | no default chord (the user picks them; palette). With the Render view focused the unbound `←` / `→` pan by 8 columns and `Shift+←` / `Shift+→` go to the edges; the horizontal wheel and `Shift`+wheel pan too |
| Next render image backend / protocol (this session), Save render image backend and protocol as default (`render.image_backend`, `render.image_protocol`, `render.save_image_defaults`) | (palette; [`docs/CONFIG.md`](CONFIG.md) `[render]`) |
| Find (`find.open`; user decision 2026-12-21): starts the search of whatever has the focus | `Ctrl+F` (from anywhere). A message pane opens its bottom bar (find; find and replace where the message can be edited: Recast's request, a held message), a list or table opens its filter, and with nothing to search a toast says so. In the bar: `Enter` / `Shift+Enter` next / previous match, `Tab` to the replace field (`Enter` there replaces), `Esc` closes; modes Plain, Regex (`${1}` groups), Escape (`\r \n \t \xNN`) and Recipe (a saved Transmuter recipe on each match); [`docs/ux/message-views.md`](ux/message-views.md) §3 |
| Forward intercepted message | `Ctrl+Space` in Proxy (user decision 2026-12-21: the chord that casts in Recast; acts only in Proxy › Intercept, in HTTP history a toast says where to go or `Nothing intercepted`; from another tool: the palette) |
| Drop intercepted message | `Ctrl+D` (acts only in Proxy › Intercept; elsewhere a toast says where to go or `Nothing intercepted`) |
| Scry: Mark response as A (`scry.anchor`; the shown Recast response; again on the same one clears it) | `Shift+F12` (**provisional**) |
| Scry: Compare with A (`scry.compare`; opens the Scry overlay, A vs the shown response) | `Ctrl+F12` (**provisional**) |
| Scry: Clear anchor A (`scry.clear_anchor`) | (palette) |
| Scanner: Mark row to compare (`scanner.mark`; the selected scan or issue as A, then B; again unmarks) | `m` in `[scanner]` (**provisional**, QC3; not `Space`, the Space menu there), row menu and palette |

`Ctrl+F` is Find since 2026-12-21 (it was Forward; Forward moved to
`Ctrl+Space` in Proxy). `Alt+F` is Create finding from this, in editors too
(`docs/ux/findings.md` §8). `Ctrl+Shift+F` has no default: a legacy
terminal would deliver it as `Ctrl+F`.
Forward all and Toggle intercepting responses have no
default key (palette and toolbar).

**Scry (provisional keys).** `Shift+F12` copies the shown response (with its
request) as anchor **A**; it survives history steps, tab switches, closing
its tab and leaving Recast. Show any other response and press `Ctrl+F12`:
the Scry overlay compares A with it. The status bar shows `A set · <key>
compare` while an anchor exists, Recast badges the anchored entry (`A` in the
response title, `· A` in the request title, `A` on its tab when another tab
is shown), and the response pane's menu has *Mark response as A* / *Compare
with A*. `Esc` in Recast does not clear A (it already cancels a send and
clears an editor selection); use the same `Shift+F12` on A, or *Clear Scry
anchor A* in the palette. Inside the overlay (`[scry_overlay]`): `n` / `]` next
difference, `Shift+N` / `[` previous (also `Ctrl+Shift+.` / `Ctrl+Shift+,`,
`Alt+→` / `Alt+←` as in Scry), `u` side by side ⇄ unified, `b` words ⇄
bytes, `Tab` / `Shift+Tab` request ⇄ response, `c` adds both to the Scry
tab, arrows / `j` `k` / PgUp PgDn / Home End (`g` `G`) scroll, `Ctrl+C`
copies a side's selection, `Esc` (or a click outside the box) closes and
keeps A. All of these are provisional defaults; the user decides the final
chords.

**Scry in the Scanner (provisional keys).** In the Issues or Scan tasks list,
`Space` marks the selected row as **A**, then **B** (an `A` / `B` badge in the
row's first column; again unmarks, and unmarking A makes B the A), moving
down. `Ctrl+F12` (`scry.compare`) then opens Scry on the two marked rows'
exchanges — request and response diff. With one mark it compares that row
with the selected one; with none it compares anchor A with the selected row,
or says `Mark two rows (Space) to compare`; a third mark is refused
(`Compare takes two · unmark one`). The row menu has *Mark as A / B to
compare*, *Unmark* and *Compare*.

**Resizable split panes.** A multi-pane tool's split is adjustable at runtime.
With the keyboard, `Shift+F11` / `Ctrl+F11` grow / shrink the *focused* pane
along its nearest split and `Ctrl+Shift+F11` turns that split between rows and
columns (PL1: in a nested layout such as Scanner, Scan tasks or Issues turn the
tasks │ issues split and Detail the split above it). With the mouse, drag
the thin divider (gutter) between two panes — it highlights on hover. Either way
the split clamps so no pane disappears, and the panes below `80` columns still
auto-stack. The new orientation and ratio are saved per tool to
[`config.toml` `[layout]`](CONFIG.md#layout) and restored next launch. Modified
function keys are used (not `Ctrl+Shift+arrow`, which the editor reads as
word-select); rebind `layout.pane_grow` / `layout.pane_shrink` /
`layout.split_toggle` in your `keymap.toml`. Every multi-pane tool is resizable
(Proxy history detail resizes both its history/detail and its request↔response
divider); [CONFIG.md `[layout]`](CONFIG.md#layout) lists the boundary per tool.

**Quick menus** (Q1, [`docs/ux/shell.md`](ux/shell.md) L19–L23). `Ctrl+G` opens
the navigation menu and `F8` the mode menu from anywhere, a focused editor or
text field included (not over the palette, help, a dialog, the walkthrough or
the project picker; over the Apprentice window they stack and deny nothing).
One highlighted letter in each row's name runs it; `↑` `↓` `Tab` `Shift+Tab`
`Home` `End` move (in the navigation menu `←` `→` jump columns), `Enter` runs the
selected row, `Esc` or the opening chord closes, a click runs a row and a click
outside closes. The letters live in `[go_menu]` and `[mode_menu]`: rebind one and
the menu highlights the new letter (a key that is not a letter of the name is
drawn before it). All quick-menu keys are **provisional** defaults awaiting the
keymap layout decision ([`docs/ux/keybindings.md`](ux/keybindings.md) §3.11).

| `[go_menu]` (lens shell) | Key | `[go_menu]` (both shells) | Key |
|---|---|---|---|
| Traffic (`lens.traffic`) | `T` | Recast (`recast.switch_to`, keeps its tabs) | `R` |
| Held (`lens.held`) | `H` | Ritual (`tab.select.4`, keeps its tabs and view) | `I` |
| Map (`lens.map`) | `M` | Transmuter (`tab.select.7`) | `U` |
| Findings (`findings.show`) | `F` | Scry (`tab.select.8`) | `C` |
| Signals (`lens.signals`) | `S` | Settings (`settings.show`) | `E` |
| Jobs (`lens.jobs`) | `J` | Extensions (`extensions.show`) | `X` |
| Apprentice (the window, `apprentice.toggle`) | `A` | Bench rows (`bench.open.N`: `1` Recast, `2` Ritual, `3` Scanner; `4`–`9` answer `No bench item N`) | `1`–`9` |

| `[mode_menu]` | Key | Direct key |
|---|---|---|
| Insertion points (`insertion.toggle`) | `I` | `F9`, `Alt+G` |
| Mark rows (`mode.mark_rows`) | `M` | none |
| Resize panes (`mode.resize`) | `R` | none (the `Shift+F11` family stays) |
| Intercept (`proxy.intercept_toggle`, shown `now off` / `now on`) | `T` | `Ctrl+T` |

**Mark rows** (`[mark_rows]`, Proxy HTTP history today): `Space` marks or
unmarks the row and moves down, `A` marks every row held (up to 500), `C` clears
the marks, `Enter` or `.` opens *Act on N marked* (Highlight, Copy N URLs,
Delete N requests…), `Esc` leaves and drops the marks. While rows are marked,
Highlight (`H`, `Shift+H`), Copy URL and Delete (`Delete`) act on all of them and
end the mode; actions that take one row say so. A marked row shows a bold `+`
in its marker column. A click marks the clicked row.

**Resize panes** (`[resize]`): `←` `→` (or `↑` `↓` for a stacked split; also `h`
`l` `k` `j`) move the active split 2 cells, `Shift` + arrow 8; `Tab` / `Shift+Tab`
pick the next split; `O` turns it (the split the active gutter belongs to,
nested ones included); `0` resets it to the default; `Esc` leaves
and saves `[layout.<tool>]` once. The active split is drawn heavy. Dragging a
gutter works in the mode and outside it.

### `[proxy]`

| Action | Keys |
|---|---|
| Fix Content-Length of the intercepted message (one undo step, seen before you forward; the border warning names the key when it would cure the warning) | `Alt+K` |

The intercept keys are global, above.

### `[history]` (Proxy HTTP history and the Logger)

| Action | Keys |
|---|---|
| Highlight history item (next colour) | `h` |
| Highlight history item (previous colour) | `Shift+H` |
| Comment on history item: opens the note window (`Tab` then `Enter` saves, a click outside saves, `Esc` asks before text is lost) | `c` |
| Delete history item (asks; `Del` again or `y` deletes) | `Del` |
| Sort history by next column | `s` |
| Reverse history sort order | `Shift+S` |
| Clear history filters | `x` |

Not bound on purpose: `d` (reads as Drop next to `Ctrl+D`), `Backspace` to
clear filters (pressed by accident), `Ctrl+L` (users expect a redraw).
The quick filter chips, the MIME cycle, "Select newest history item", the
column toggles, "Sort history by <column>" and "Highlight history item
<colour>" are palette actions; the chips, the header and the "N new" badge
are also clickable, and the row and header menus offer the rest.

### `[websockets]` and `[websocket_message]` (Proxy WebSockets history)

| Action | Keys |
|---|---|
| Cycle direction filter (both, to server, to client) | `t` |
| Cycle message type filter (all, data, control) | `m` |
| Only edited or dropped messages | `e` |
| Show the message as text / hex | `b`, `Alt+T` (table); `Alt+T` (message viewer) |
| Clear WebSocket filters | `x` |
| Edit the text filter | `/` (from `[list]`) |

The viewer is a read-only editor, so it binds no bare letters; `Alt+T` is
the text / hex switch of Transmuter and Scry too. The filter chips do the
same by mouse. Intercept WebSocket messages to the server / to the client
have no default key (palette and the table's menu); while either is on the
status bar shows `WS →`, `WS ←` or `WS →←` after `Intercept on|off`.

### `[list]`

| Action | Keys |
|---|---|
| Up / down | `↑` `k` / `↓` `j` |
| Top / bottom | `Home` `g` / `End` `Shift+G` |
| Page up / down | `PgUp` / `PgDn` |
| Search or filter | `/` |
| Tag the selected request, tab or Map entity | `#` |

`#` stays text in an editor and in a field; there the tags are in the
right-click menu, the Space menu (`Alt+;`) and the palette (*Tag…*, *Tags of
this project…*, *Rename a tag…*, *Delete a tag…*, which have no key). A `#` you
bind yourself, in any table, keeps winning.

### `[replay]` (Replay as)

| Action | Keys |
|---|---|
| Send the ticked identities (`replay.send`): asks first, and the same key never answers the question | `Ctrl+Space` |

### `[recast]`

| Action | Keys |
|---|---|
| Send | `Ctrl+Space`, `F5` |
| Next / previous request in history | `Ctrl+Shift+.` / `Ctrl+Shift+,` (kitty), `Alt+Shift+.` / `Alt+Shift+,`, `Alt+→` / `Alt+←` |
| Next / previous Recast tab (goes around the ends, never to another tool) | `Ctrl+.` / `Ctrl+,` (kitty), `Alt+.` / `Alt+,` |
| New Recast tab | `Ctrl+N` |
| Close Recast tab | `Ctrl+W`, `Alt+W` (asks first with unsent edits; Cancel is the default, `Ctrl+W` again or `Y` closes) |
| Reopen closed tab | `Alt+Shift+T` (the last 10 closed tabs) |
| Rename Recast tab | `F2` |
| Edit target | `Ctrl+L` |
| Cancel sending | `Esc` |
| Duplicate tab, close other tabs, paste as new tab | palette and the tab menu |
| Fix Content-Length now: of the request (from either pane; one undo step; the menu and palette row is `Fix Content-Length now`) | `Alt+K` |
| Change request template (L7: a tab opened from a discovered URL; a picker of same-origin history requests plus `Plain GET (no session)`; also a click on the `Template:` row; rebuilds the request as one undo step, never sends) | `Alt+T` |
| Auto length: fix Content-Length on cast, per tab (on by default, switch it off here to keep a hand-set or repeated `Content-Length` as written; the request pane names this switch whenever the cast would change the length; the fix is applied in the editor, visibly, just before each cast; with it off the title reads `Request · length as written`; a request that names `Transfer-Encoding` in any spelling is never changed; typing "send" in the palette finds it too) | palette and the request menu (its row is `Auto length`, with `on` or `off` beside it; the length cue names it: `menu: Auto length`) |
| Change method… (a picker: GET, POST, PUT, PATCH, DELETE, HEAD, OPTIONS, Custom…; between a query method and a body method a form payload moves between the query and the body, `Content-Type` is added or removed and `Content-Length` follows Auto length; one undo step; nothing is sent) | no default key: the bar's method button (`[ POST ▾ ]`), the request menu's `Change method` row and the palette (`recast.method_menu`; bind it in `[recast]`) |
| Make the recorded {{name}} a variable (a `{{name}}` that came with the request is sent as text; this makes the one at the caret, else the first, fill like one you typed; one undo step) | no default key: the note on the request's rule, the request menu and the palette (`recast.make_variable`; bind it in `[recast]`) |
| View: pretty (JSON and XML indented) (a view: the bytes stay, copying takes them without the added breaks; typing in a request goes back to raw; again: raw; also Traffic, Held and the message viewers) | no default key: the rule's `pretty` switch item, the pane menu and the palette (`view.pretty`) |
| View: decoded (content coding undone) (the response as text with `chunked`, `gzip`, `deflate`, `br`, `zstd` undone; a view: the stored bytes stay and the pane's rule says `decoded view (gzip) · bytes on the wire differ`; again: raw; also Traffic) | no default key: the response rule's `decoded` switch item and the palette (`view.decoded`) |
| Save response to file… / headers / body (as received) / body (decoded), and the same four for the request (a path prompt above the status line: `Tab` completes the path, `Enter` saves, an existing file asks before it is replaced; the suggested name comes from the URL, made safe; also Traffic) | no default key: the message pane menu's `Save to file ▸` and the palette (`save.response`, `save.response_headers`, `save.response_body`, `save.response_body_decoded`, `save.request…`) |
| Save request to file… (also beside `Copy as curl command` in the menus of Traffic, Recast and Held; the palette finds it by `export` and `sqlmap`) writes the raw request, the file `sqlmap -r <file>` reads; for an https target add `--force-ssl` | no default key (`save.request`) |

Content-Length is never changed out of sight (checklist C5): a new tab
fixes it on cast, in the editor, as one undo step you see, and the per-tab
switch turns that off. A request whose `Content-Length` does not match its
body says so in the request pane's bottom border (`Content-Length 3 → 17 on
cast`, or with the switch off `! Content-Length 3 ≠ body 17 · Alt+K fixes`,
and the status bar then leads with `fix length`). A request with no body and
no `Content-Length`, or with a `Transfer-Encoding`, is never changed. `Alt+K` is not in `[editor]`: there it would shadow
Ritual's Cancel attack in the template editor.

Copy URL, Copy as curl command and Copy as HTTP request (`Message`
category) have no default key; they are in the palette.

Mouse on the tab list (the left bar's page in Recast from 100 cells; under
100 the context line's switcher): click selects, double-click renames,
middle click closes, the wheel steps through the tabs. A click on the
target edits it; a click on `↻ Cancel` cancels the send.

The action row under the context line (`docs/ux/recast.md` §A): the wide
`▶ Cast`, the attempts between `‹ ›` (` 1 200   2 400 `, a click shows
one), the method, `redirects on|off`, `→ Ritual`, `[ Follow redirect ]`
(only while a `3xx` waits and Follow redirects is off) and, muted at the
right, `Group…`, `Cast Settings` and `+ New`, each the same action as its
key. The tab list's search (`recast.search`) looks through every tab and
attempt; `recast.hit_next` / `recast.hit_prev` step between the marked
hits (no default chords, `docs/ux/keybindings.md` §3.11). Provisional
keys:

| Action | Keys |
|---|---|
| Toggle Cast Settings (`cast_settings.toggle`, any context) | `Shift+F7`, `F19` |
| Follow redirect (`recast.follow_redirect`) | palette, the bar |

### `[cast_settings]` (the Cast Settings pane, Q4)

| Action | Keys |
|---|---|
| Next / previous row | `↓` / `↑`, `J` / `K` |
| Run the row (select its span, mark a layer, flip an option) | `Enter` |
| Next / previous view | `→` / `←`, `L` / `H` |
| selection / request / response / options view | `1` `2` `3` `4` |
| Edit decoded, Transmute…, Copy decoded | `E`, `T`, `Y` |
| Back to the message pane | `Esc` |
| Apply the Edit decoded / Transmute… dialog | `Enter` in its field, `Ctrl+Enter`, `Alt+Enter` |
| HTTP version, follow redirects (this request) | palette, the options view |

In the rename dialog and the target bar (`[text_input]`), and in **every
other one-line text field** (the filter fields of Traffic, the Logger, Map,
service URLs and Findings; comments; the command palette, this help and the
project picker; Canary's and Oracle's small prompts; the dialogs' fields;
the API key and other secret fields; the Apprentice prompt): `Ctrl+A`
selects all (typing or a paste then replaces it, `Backspace` or `Delete`
deletes it), `Ctrl+E` moves to the end, `Ctrl+U` clears, `Ctrl+K` deletes to
the end, `Ctrl+Backspace` / `Alt+Backspace` / `Ctrl+W` delete the word
before the caret, `Ctrl+Delete` / `Alt+Delete` / `Alt+D` the word after it,
`Ctrl+←` / `Ctrl+→` move by word, `Shift+←/→/Home/End` extend the selection,
`Ctrl+Z` undoes, `Ctrl+Y` / `Ctrl+Shift+Z` redoes (never in a secret field).
A **double click** on a view's text field opens its text in a larger editor
with a line of help (`field.expand`, *Open larger*, no default key):
`Enter` accepts, `Esc` cancels.
These are editing keys inside a field, like the arrows; they are not keymap
actions and cannot be rebound. In the palette, the help and the project
picker `Home` / `End` move in the list, as before.

A word is a run of letters, digits, `_` and `-`; everything else (space, `:`,
`,`, `.`, `/`) separates words. A word delete takes the separators next to
the caret and then one word, so `status:404,500 host:a.b` loses `b`, then
`a.`, then `host:`, then `500 `, then `404,`, then `status:`.

Without the kitty keyboard protocol a terminal sends `Ctrl+Backspace` either
as `Ctrl+H` (handled: it deletes the word) or as the same byte as plain
`Backspace` (it then deletes one character; use `Alt+Backspace` or `Ctrl+W`).
Where `Ctrl+W` is bound (it closes the tab in Recast and Ritual) it deletes
the word while a field of that tool has focus.

The other way round: a terminal whose **`Backspace` key sends `Ctrl+H`**
(`stty erase ^H`; some serial consoles, older xterm and PuTTY setups, a
"Backspace sends ^H" option) cannot be told apart from `Ctrl+Backspace`
without the kitty keyboard protocol, so there `Backspace` deletes a whole
word in every field. `stty -a` shows `erase = ^H` when that is the case.
Set the terminal to send `^?` (DEL) for Backspace, which is the default
nearly everywhere, or use a terminal with the kitty keyboard protocol.

### `[ritual]` and `[results]`

| Action | Keys |
|---|---|
| Send to Ritual (from any message; the selection becomes a position; never starts an attack) | `Ctrl+I` (kitty), `Alt+I` (`[global]`) |
| Start attack (not `F5`: that is Recast's Cast request) | `Ctrl+Enter` (kitty), `F4` |
| Pause / resume attack | `Alt+P` |
| Cancel attack | `Alt+K` (`Esc` never cancels an attack; it says which key does) |
| Add point (selection, or an empty position at the caret) | `Alt+A` |
| Clear points | `Alt+X` |
| Auto points (every parameter, cookie and path segment; no headers) | `Alt+U` |
| Auto points including headers (never hop-by-hop, `Host` or `Content-Length`) | palette, template menu |
| Next / previous view (Positions, Payloads, Options, Results) | `Alt+→` / `Alt+←` |
| Next / previous Ritual tab (goes around the ends, never to another tool) | `Ctrl+.` / `Ctrl+,` (kitty), `Alt+.` / `Alt+,` |
| New / close / rename tab, edit target | `Ctrl+N` / `Ctrl+W`, `Alt+W` / `F2` / `Ctrl+L` |
| Sort results by next column / reverse | `s` / `S` (`[results]`) |
| Clear results filters | `x` (`[results]`) |
| Show the result's Oracle interactions (Oracle tab, filtered to the row's payload) | `i` (`[results]`), a click on the Interactions count, results menu |
| Mark result to compare in Scry (`ritual.mark`; A, then B; again unmarks; moves down) | `m` (`[results]`, **provisional**, QC3), results menu |
| Compare result with the baseline in Scry (`ritual.compare_baseline`; baseline A, the row B) | `b` (`[results]`, **provisional**, QC3), results menu |
| Next / previous outlier result (`ritual.outlier_next` / `ritual.outlier_prev`) | `o` / `Shift+O` (`[results]`, **provisional**, QC3) |
| Sort by words, lines, difference from the baseline, reflection / Canary (`ritual.sort.words` / `.lines` / `.diff` / `.signal`); filters `differs` / `refl` / `outliers` (`ritual.filter.differs` / `.reflected` / `.outliers`) | palette, header clicks, chips, results menu `Filter ▸` |
| Change attack type, show a view, sort by a column, toggle a filter chip | palette, and clicks |
| Payload encoding of one point (Positions list) | `←` / `→` on the point's row, a click on its `‹` `›`, the list's menu (`none` included) |
| Payload encoding of every point: each point's default, or none (`ritual.encode_default` / `ritual.encode_none`) | `←` / `→`, `Enter` or a click on the `Encode payloads` row; palette, the list's menu; no default key |

In the Positions list, Payloads and Options: `↑` `↓` select a row; `Enter`,
`Space` or a double click toggles a checkbox, cycles a choice (`‹ … ›`) or
edits the value in place (`Enter` commits, `Esc` cancels); `←` / `→`
cycle a choice (attack type, a position's encoding, payload set, type,
number base, rule kind, delay, redirects, grep kind); `Del` removes a list
item, position, processing rule or grep rule; `Shift+↑` / `Shift+↓` move a
processing rule. Pasting into Payloads adds one list item per line.
Closing a tab with results or a running attack asks first (Cancel is the
default). Starting a tab that has results asks `Replace N results?`
first (Cancel is the default). An attack on a host that is not in scope
asks first, naming its `scheme://host:port`: Cancel is the default, input
in its first second is ignored, and neither a Start key nor a letter
answers it (`Tab`, `Enter` starts it). In the results table `Enter` or a
double click on a row focuses the Response viewer.

Mouse: the tab strip as in Recast; the view names, `[Add point]`
`[Clear points]` `[Auto points]`, `▶ Start`, `⏸ Pause` / `▶ Resume`, `■ Cancel`,
the results header (sort) and the filter chips are buttons. A right click
on a result opens its menu.

| Where | Menu |
|---|---|
| Ritual template | Add point, Clear points, Auto points, Auto points including headers, Start attack, then the editor menu |
| Ritual result row | Send to Recast (loads the row first if needed) / Ritual · Copy payload · Copy URL / as curl / as HTTP request · Compare with baseline, Mark as A / B for compare, Compare marked rows · Filter ▸ · Pause / Resume, Cancel attack |
| Ritual tab label | Rename, Close · New tab |

### `[editor]`

| Action | Keys |
|---|---|
| Cut selection | `Ctrl+X` |
| Paste from clipboard (native clipboard if in use, else hexe's copy; your terminal's own paste always works) | `Ctrl+V` (also in `[text_input]`) |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y`, `Ctrl+Shift+Z` (kitty) |
| Expand / shrink selection | `Alt+↑` / `Alt+↓` |
| Select all | `Ctrl+A` |
| Delete line (the caret's whole line with its line end; with a selection every line it touches; one undo step; refused in a read-only message) | `Ctrl+K` (user decision 2026-12), also the editor menu and the palette (`editor.delete_line`). Note: without the kitty protocol `Ctrl+Shift+K` arrives as `Ctrl+K`, so inside Recast/Intercept/Ritual editors use `Alt+K` for Fix Content-Length / cancel attack |
| Vim mode on / off (one switch for the Recast request, a held message and Ritual's template; kept in `config.toml` `[editor] mode`) | `F7`, also the editor menu (`editor.mode_toggle`) |
| Delete to line end, open a line below / above, join the next line | the editor menu's Edit line and the palette (`editor.delete_to_eol`, `editor.open_line`, `editor.open_line_above`, `editor.join_line`); no default key |
| Toggle wrap / line numbers | `Alt+Z` / `Alt+L` |
| Insert Oracle payload (at the caret or over the selection, one undo step; a read-only editor copies one instead) | `Alt+C` |
| URL-decode / URL-encode / Base64-decode / Base64-encode selection | palette and the editor menu's Convert selection (in place, one undo step, result stays selected; editable editors only) |

No default key for the conversions on purpose: the usual `Ctrl+Shift+U` /
`Ctrl+Shift+B` arrive as `Ctrl+U` / `Ctrl+B` without the kitty protocol,
which would run the opposite conversion.

### `[editor_vim]` (an editor in vim mode)

The status row says which mode the keys are in: `VIM · NORMAL`,
`VIM · INSERT`, `VIM · VISUAL`. `F7` goes back to HEXE's keys.

| Action | Keys |
|---|---|
| Normal mode; in Normal with nothing pending, what `Esc` does elsewhere | `Esc` (`editor.vim_normal`) |

The other keys are vim's and built in (help lists them: `?` from the palette,
or `F1`): moves `h j k l w b e 0 ^ $ gg G { } f t`, `d` `c` `y` with a move or a
text object (`daw`, `ci"`, `di{`), `dd cc yy D C x r J`, `p P`, `v V`,
`u` / `Ctrl+R`, `.`, counts, `/ n N` for the find bar, `gu` / `gU` to URL-decode
or encode.

Vim mode owns every key of the editor, `Ctrl` chords too: `Ctrl+R` is redo, not
Send to Recast. Cast, send, find and quit are in the palette
(`Ctrl+Shift+P`), the Space menu's chord, the context menu and on the mouse. Only
these keep their keys: the switch, the palette, the Space menu, the context menu,
help, `Tab` / `Shift+Tab` between panes, and the Apprentice halt. Only `y`
writes to the clipboard; a delete keeps its text inside HEXE. `p` pastes whichever
of the two HEXE stored last (`ddp` swaps two lines).

### `[menu]` (an open context menu)

| Action | Keys |
|---|---|
| Move up / down (skips disabled rows, wraps) | `↑` / `↓`, `Tab` / `Shift+Tab` |
| First / last row | `Home` `PgUp` / `End` `PgDn` |
| Run the row (or open its submenu) | `Enter` |
| Open / close a submenu | `→` / `←` |
| Close (a submenu first) | `Esc`, or the menu key again |
| Jump to the next row starting with a letter (runs it if it is the only one) | the letter |

Open a menu with a right click, or `Shift+F10`, `Menu`, `Alt+M` (from
`[global]`) at the caret or selected row. A right click first focuses the
pane and moves the caret or row selection under the pointer, unless it
lands inside the current selection, so the menu acts on what you clicked.
With the mouse a press highlights a row and the release on the same row
runs it (drag off to cancel); hovering never selects. A click outside
closes the menu; a right click outside opens it there. Disabled rows show
why on the right (`read-only`, `nothing selected`) and say so if run.
Every row is a palette action with the same title, so anything in a menu
can be bound in `keymap.toml`.

| Where | Menu |
|---|---|
| Any message editor (except Proxy › Intercept, whose menu must fit 24 rows: Send to Scry is in its queue-row menu and the palette) | Send to Recast / Ritual / Transmuter / Scry · Cut, Copy, Paste, Select all, Expand selection, Delete line, Convert selection ▸ · Copy URL / as curl / as HTTP request · Line wrap, Line numbers |
| Recast request | Cast request, then the editor menu |
| Recast tab label | Rename, Duplicate, Close, Close other tabs, Reopen closed tab · New tab |
| Proxy › Intercept | Forward, Drop, Forward all, then the editor menu without Send to Scry (queue row: send, Send to Scry of the message as edited, copy-as). An intercepted response cannot be sent or copied as a request. |
| Proxy › HTTP history row | Send to Recast / Ritual, Send to Scry (request) / (response) · Copy URL / as curl / as HTTP request · Highlight ▸ (nine colours, None) · Comment…, Delete… |
| Proxy › HTTP history header | Sort by this column, Reverse sort order, Sort by next column · show or hide each optional column |
| Proxy › WebSockets history | Cycle direction, Cycle message type, Only edited or dropped, Show as hex, Clear filters · Intercept messages to the server, Intercept messages to the client (checked) |

### `[findings]`, `[finding_list]` and `[finding_detail]`

| Action | Keys |
|---|---|
| New finding | `Ctrl+N` (`[findings]`), `n` (`[finding_list]`) |
| Save finding text (the Markdown open in the viewer; it also saves when focus leaves it) | `Ctrl+S` |
| Show evidence response / request | `Alt+→` / `Alt+←` |
| Set finding status… (menu) | `s` (list and detail) |
| Delete finding… (asks; `Del` again or `Y` deletes) | `Del` (list) |
| Remove selected item (asset, reference, tags, CVSS vector, evidence (asks), notice) | `Del` (detail) |
| Clear finding filters | `x` (list) |
| Reverse finding sort order | `Shift+S` (list) |
| Next / previous value of the detail row (status, severity, CVSS metric; an exchange's response / request), `findings.step_next` / `findings.step_prev` | `→` / `←` (detail) |
| Merge evidence into duplicate… (copies this finding's evidence into the selected possible duplicate, then asks whether to delete this one; Cancel default), `findings.merge_duplicate` | `m` (detail) |
| Dismiss notice or duplicate hint (on a possible-duplicate row: that pair never hints again; on `+ n more`: all of them; elsewhere: the version notice only), `findings.dismiss_hint` | `Del` on the row (detail), palette |
| Export findings… / Import findings… (a dialog: Markdown, Markdown folder or JSON; `docs/FINDINGS.md`), `findings.export` / `findings.import` | palette, list and detail menus |

Statuses, severities, the filter chips and the sorts are palette actions
(`Set status: Confirmed`, `Filter findings: High`, `Sort findings by
CVSS score`); the chips, headers, status and severity chips and the
CVSS values are clickable. Every message and row menu with Send to
Recast also offers Create finding from this and Add as evidence to….

### `[jobs]` (the Tools tab)

| Action | Keys |
|---|---|
| Run a tool… (a form; Enter shows the exact command to confirm) | `n` |
| Cancel job (asks while it runs; `Del` again or `Y` cancels) | `Del` |
| Run job again… (scope checked again, command shown) | `r` |
| Copy job command | `c` |
| Show job's results in the Map (an nmap job's import, L1; where another job's results were filed, playtest F4) | `s`, `Enter` on its Results |
| Show job results | `Enter` (jobs table), palette |
| Show job output | palette |
| Select text in Output / Results | drag, double / triple click; `Shift`+arrows, `Home`, `End`; `Ctrl+A` all; `Esc` drops it |
| Copy the selection as shown (none: the Results cursor's row) | `Ctrl+C` |
| Move the Results cursor | `↑`/`↓`, `j`/`k`, PgUp/PgDn, Home/End, click a row |
| Open a result row's URL in Recast (a preloaded tab, never sent) | `Enter`, `Ctrl+R`, double click |
| Open it in Ritual | `Ctrl+I`, `Alt+I` |
| Copy URL (of the result row) | palette, row menu |
| Find in Output / Results (as typed, case does not matter; matches highlighted, count shown) | `/` |
| Next / previous match | in the field `Enter`, `↓` / `↑`; `›` `‹`; menu, palette |
| Close find | `Esc`; `×` |

The table's rows, the pane's Output / Results tabs, `+ Run a tool` and
the form's tool chips, fields and buttons are clickable; right click (or
`Alt+M`) on a row opens its menu. In the lower pane the menu leads with the
result row and the text: Send to Recast / Ritual, Copy row or selection,
Copy URL, Select all.

### `[extensions]` (the Extensions tab)

| Action | Keys |
|---|---|
| Load plugins (built-in samples + `.rhai` scripts in `<config>/plugins/`) | `l` |
| Enable plugin (or re-enable a faulted one) | `e` |
| Disable plugin (drops its registrations, keeps it loaded) | `d` |
| Reload plugin (clears a fault, registers it again; a script is read again from its file) | `r` |
| Unload plugin | `x` |

A double-click on a plugin row toggles it on or off; right click (or `Alt+M`)
opens the same actions as a menu. See [EXTENSIONS.md](EXTENSIONS.md).

The five actions are in the palette on every tab. `Load plugins` runs where
you are. On a plugin's tab the other four act on **the plugin that owns the
tab**; on any other tab they open Extensions and act on the row selected
there. None of them needs a restart: a plugin's tabs appear and disappear as
it is loaded, enabled, disabled or unloaded.

### `[plugin-<plugin>-<view>]` (a plugin's tab)

A plugin's tab is a list like any other (`global > plugin-<plugin>-<view> >
list`): the `[list]` keys move the selection, `Enter` activates the selected
row, and `Space` opens the Space menu under the lens shell.

| Action | Keys |
|---|---|
| The plugin's own actions | the keys the plugin suggests, where free; yours from `[plugin-<plugin>-<view>]` in `keymap.toml` ([CONFIG.md](CONFIG.md#keymaptoml)); always its buttons, the actions menu and the palette |
| Plugin actions: list them in a menu (`plugin_view.actions`) | no default key (the `[ ⋯ ]` button, the palette) |
| Reload this plugin (`plugin_view.reload`) | no default key (the error pane's `[ Reload plugin ]`, the palette) |

A key a plugin suggests is bound only when nothing of hexe's or yours has
it; the Extensions tab lists every key of a view, the ones that lost
(`✗ g → … taken · used by Move to top`) and bindings of yours that name no
action of the view.

A binding **you** write in `[plugin-<plugin>-<view>]` is innermost on that
tab, exactly like a binding in `[proxy]` or any other tool's table: it wins
over `[global]` there (QA-2564). Bind `ctrl+q` to a plugin action and
`Ctrl+Q` no longer quits while that tab is on screen; bind `f8` and the Mode
menu's key is gone there. hexe does not warn about this, as it does not for
any tool context. Only a **plugin's suggestions** always lose to `[global]`
and to the list keys. Extensions marks your bindings `yours`.

The tab's split resizes with the layout keys and by dragging the gutter, in
both shells (also in the stacked form the lens shell shows below 100
columns), and is saved under `[layout.plugin-<plugin>-<view>]`
([CONFIG.md](CONFIG.md#layout)).

### `[plugincmd-<plugin>]` (plugin commands, PC3)

A plugin's global commands have **no key** unless you give one. Each is in
the palette (`Extensions: ◇ <plugin>: <title>`), the Space menu's `◇ Plugins`
group and the Extensions tab. To bind one, add a table named after the plugin
id with every `.` written `-`:

```toml
[plugincmd-script-tagger]
clear_tags = "F7"
```

The key works everywhere (it sits with `[global]`). A chord a built-in
`[global]` action already has stays the built-in's: the keymap warns at load,
help and Extensions show `F1 taken by Help`. A plugin may *suggest* a key; hexe
shows it (`suggests F7`) and never binds it. The table of a plugin that is not
loaded is kept and does nothing (help lists it as `plugin not loaded`).

| Action | Default |
|---|---|
| Run a plugin command (`plugin.command`) | none (yours from `[plugincmd-<plugin>]`) |
| Copy keymap line (`extensions.copy_command_key`, Extensions: the selected command's two lines) | none |

In the Extensions detail pane, `Up`/`Down` move over the selected plugin's
commands and `Enter` runs the one under the cursor; a click on a command row
runs it, a click on the `bind in keymap.toml` line copies it.

**Plugin access and autoload (PC6).** Unbound by default (`[extensions]`);
each is a palette row, a row-menu entry and a button in the detail pane
(`docs/ux/plugin-views.md` §13.13):

| Action | Default |
|---|---|
| Review access… (`extensions.review_access`: the consent dialog for what the selected plugin does not hold; `[ Grant… ]`) | none |
| Revoke access (`extensions.revoke`: the granted capability under the detail cursor; `[ Revoke ]`) | none |
| Autoload on/off (`extensions.autoload`: pinned to the plugin's files; `[ Turn on ]` / `[ Turn off ]`) | none |
| Rescan plugin folder (`extensions.rescan`: read manifests and hash files, run no plugin code) | none |

In the detail pane `Up`/`Down` move over the `access` rows first, then the
commands; `Enter` presses the row's button. The consent dialog's keys are
its own and fixed: `Tab`/`Shift+Tab` and the arrows move between buttons,
`Enter` presses the focused one (`[ Cancel ]` when it opens), `Esc` cancels,
`PgUp`/`PgDn` scroll a tall body.

### `[apprentice]` (the Apprentice window)

Global: `Ctrl+Shift+A` (kitty) / `Alt+Shift+A` opens the window over the view
you are on, or hides it; `Shift+F9` (or `F21`) halts the Apprentice from
anywhere (never asks). Start (Tier 1) is the palette or the window's
`[ Start ]`; Tier 2 is palette only, never one key. Delete finished handoffs
(`apprentice.clear_finished`) is palette only and asks first. Full behaviour:
[`docs/ux/apprentice.md`](ux/apprentice.md) section 8.

| Action | Keys |
|---|---|
| Run the filled button of the focused card (Import on a recipe, Accept on a note, Deny on a pending send) | `Enter` |
| Hide the window (**denies every pending send or check**; the cards stay) | `Esc` |
| Previous / next card | `Up` / `Down`, `k` / `j`; `Tab` / `Shift+Tab` |
| Move the filled button (disabled buttons are skipped) | `Right` / `Left`, `l` / `h` |
| Scroll the exchange | `PgUp` / `PgDn`, the wheel over the window |
| Import the recipe (asks once, naming `recipes/<name>.toml`) | `i` |
| Copy the recipe's whole share string | `c` |
| Open the recipe in Transmuter (only when every step is a Transmuter codec) | `o` |
| Accept / discard the note (`d` also dismisses a recipe or a refusal) | `a` / `d` |
| Delete a finished handoff (never a pending send) | `x` |
| Approve / deny the **focused** pending send or check (Tier 2) | `y` / `n` |
| Open the Apprentice lens (built in AP3; until then a toast) | `z`, `Alt+Z` |

Mouse: every button, card header and the tier chip is a click target. Import,
Copy, Open in Transmuter, Accept and Dismiss act on press; Discard, Delete,
Deny and Approve act on release (press arms, sliding off cancels). A click
outside the window hides it (and is swallowed). While the window is hidden the
status-line chip ` Apprentice ● T1 · 2 new ` opens it.

### `[settings]`, `[settings_sections]` and `[settings_fields]`

| Action | Keys |
|---|---|
| Go to Settings | palette, tab bar (no default chord) |
| Open settings for this tool | palette |
| Edit setting (toggle, value menu, run a button) | `Enter` |
| Toggle or next value (wraps) | `Space` |
| Next value / Previous value (a step for numbers; stops at the ends) | `→` `l` / `←` `h` |
| Step ×10 up / down | `Shift+→` / `Shift+←` |
| Reset to default (removes the key; on an unknown key, removes it) | `Del` |
| Show or hide secret (30 s) | `v` |
| Undo last settings change | `Ctrl+Z` |
| Copy config.toml path | `Ctrl+E` |
| Copy setting key | palette, menu |
| Copy value (secrets only while shown) | `Ctrl+C` |
| Keymap: change / add a key (capture) | `Enter`, `Space` (a double click, `+ add`) |
| Keymap: select a key, step the context | `→` `l` / `←` `h` |
| Keymap: remove the key; on `+ add`, reset to default | `Del` |
| Keymap: search actions by title, id or key | `/` |
| Add key to action / Remove key from action / Reset action's keys to default | palette, menu |

In Settings › Wordlists (L3) `Enter` edits the selected entry's path,
`Del` removes the entry, and `Enter` on `+ add wordlist` asks for a name,
then a path (`Enter` moves on / saves, `Esc` drops it).

**Section letters** (`[settings_sections]`, provisional, see
[`docs/ux/keybindings.md`](ux/keybindings.md) §3.11): while Sections has
focus each section's letter is highlighted in its name (as in the navigation
menu) and opens that section with its settings focused. Going to Settings
(the navigation menu's `E`, the palette) lands on Sections, so the next key
can be a letter: `Ctrl+G` `E` `M` opens Settings › Mouse.

| Section | Key | Section | Key | Section | Key |
|---|---|---|---|---|---|
| Problems | `Q` | Oracle | `L` | Tutorial | `H` |
| Proxy | `P` | Apprentice | `A` | Logging | `N` |
| Browser | `B` | Scanner | `S` | Tools | `V` |
| Display | `D` | Jobs | `O` | Actions | `X` |
| Mouse | `M` | Findings | `F` | Project | `Z` |
| Clipboard | `C` | Target | `T` | Keymap | `Y` |
| Editors | `E` | Wordlists | `W` | Files | `I` |
| Render | `R` | Startup | `U` | | |

In Sections, `Enter` or `→` shows the section's settings; in Settings,
`Esc` (or `←` on a row with nothing to step) goes back. Typing a digit on a
number opens its field with that digit. Chips, `[x] on`, `‹` `›`, `v show`,
the footer's `[ Reset to … ]` and the Sections rows are clickable; a
double click edits a text or number; the wheel scrolls and never changes a
value; right click (or `Alt+M`) opens the row menu.

### `[palette]`

`Enter` runs, `↑` `↓` `PgUp` `PgDn` move, `Esc` closes. Rows show up to
two chords bound in the pane the palette opened over (a kitty-only chord
is dimmed with `(kitty)` when the protocol was not negotiated). An action
bound only in another context shows that binding dimmed, as
`Ctrl+Space in Recast`. With a query, rows rank by how well they match
(the query found at a word start beats scattered letters). Among equally
good matches, actions bound in this pane come first, then those bound
elsewhere, then unbound ones. With an empty query, rows with no key in
that pane rank after the bound rows of their group.
The tab switch `Go to Recast` and `recast.switch_to` (also `Go to
Recast`) are one row with all their chords (the old `(tool N)` suffix went
with the classic shell, QA-2767). Some rows also match words that are not on them: `switch` and
`workspace` find `Open project…`, `keep` and `temporary` find
`Save project as…`. The project actions (`app.project_new`,
`app.project_open`, `app.project_recent`, `app.project_save_as`) have no
default chord; a right click on the project name (tab bar or status bar)
opens a menu with all four.

## Help overlay (`?`, `F1`)

The help overlay is generated from the live keymap (defaults plus your
`keymap.toml`) for the pane it opens over. Its header names the open
project (`Project acme · ~/…/projects/acme`) and that pane's chain
(`Here: global > recast > editor`). Groups, top to bottom:

1. **Here**: one group per context of the chain, plus the built-in groups
   that apply: `Editor (built-in)` (caret keys, which are not
   rebindable), `History table (mouse)` (header, chip and badge clicks; over
   the Logger also its `pause`/`resume` and `clear…` border buttons, plus a
   `Logger filter terms` group)
   and `Site map legend` (`●` `○` `▶` `▼`). The tool's own contexts come
   first (`Recast`, `History table`), then their built-ins, then generic
   ones (`List`, `Editor`), and `Editor (built-in)` comes last.
2. **Global**, by category (`Global · Application`, `Global · Navigation`,
   `Global · Message`, …).
3. **Mouse** and **Terminal** notes: the gestures, *Hold Shift to use your
   terminal's own selection and middle-click paste*, what `(kitty)` means,
   macOS Option-as-Meta (when `TERM_PROGRAM` is Terminal.app or iTerm2),
   and why colours are off (`NO_COLOR` or `[ui] color = "none"`).
4. **Elsewhere**: every other context's bindings.

Each row is the action's title with its chords as full labels,
deliverable ones first; chords that need the kitty protocol are dimmed
with `(kitty)` when it was not negotiated. A chord the pane takes for
something else is listed under the row as `↳ Alt+. Ctrl+. (in Recast:
Next Recast tab)`, and one a text field keeps as typing as
`↳ ? (types text in Editor)`.

Keys (through `[palette]`): type to filter (every word must appear in the
title, a key label or the group heading, e.g. `send f5`, `alt+shift`),
`Backspace` deletes, `Ctrl+Backspace` clears; `↑` `↓` `PgUp` `PgDn` `Home`
`End` and the wheel scroll; `Esc`, `?` or `F1` close; `Ctrl+P` switches to
the palette. A click outside closes it.

### Oracle (`[oracle]`, `[interactions]`, `[payloads]`)

| Action | Context | Keys |
|---|---|---|
| Poll Oracle now | `oracle` | `F5` |
| Show interaction request / response | `oracle` | `Alt+←` / `Alt+→` |
| Show Oracle payloads | `interactions` | `P` |
| Show interactions for this payload | `interactions` (toggles) / `payloads` | `p` / `Enter` |
| Clear Oracle filters | `interactions` | `x` |
| Back to interactions | `payloads` | `Esc` |
| Copy new payload with custom data | `payloads` | `n` |
| Edit payload note | `payloads` | `c` |
| Select newest interaction | list | `End`, `G` (and the `N new ↓` badge) |

`Ctrl+C` on an Interactions or Payloads row copies that row's payload.
Palette only (no default key): Copy / Insert Oracle payload as URL,
Toggle Oracle filter: DNS / HTTP / SMTP, Start a new Oracle
client (asks first; no chord on purpose), Show Oracle status.
`Ctrl+Shift+C` stays unbound: it is the terminal's own copy. A click on
the status bar's `OAST` indicator goes to Oracle (inside it, it shows
the status).

### Map lens (`[map_tree]`, `[map_card]`, lens shell)

See [`docs/ux/map.md`](ux/map.md). Under the lens shell Site map, Services and
Graph are the Map's `surface` view: one host → service → path tree beside the
card. `[map_tree]` sits innermost over `[list]`, `[sitemap]` and `[services]`,
so every Target key below keeps working there (`a e u r n i * x / .`). Keys
marked *provisional* wait for the user's keymap layout pass
(`docs/ux/keybindings.md` §3.11).

| Action | Context | Keys |
|---|---|---|
| Open the card (from 100 columns: focus it; under 100: the whole card over the tree) | `map_tree` | `Enter` |
| Expand / collapse (or go to the first child / the parent) | `map_tree` | `→` `l` / `←` `h` (and a click on `▶`/`▼`, a double click) |
| Peek the card under the tree (under 100); move focus tree ⇄ card (from 100) — `map.peek` | `map_tree`, `map_card` | `v` (provisional) |
| These requests in Traffic (the Logger filtered by host, port and path) — `map.show_in_traffic` | `map_tree`, `map_card` | `t` (provisional) |
| Open a row of the card: drill into a node (the tree follows, or the breadcrumb grows), open a request's exchange inside the Map, run a Next row through its ordinary confirm (a grey row says why it cannot) | `map_card` | `Enter` (a click runs an action row; a second click or a double click opens a node or request row) |
| Back one node of the card's trail; with no trail, back to the tree (closes an opened exchange or the preview's focus first) — `map.back` | `map_card` | `Esc` (palette: `map.back`) |
| Forward one node of the card's trail — `map.forward` | palette | none |
| Move between the tree, the card and its request preview | `map_tree`, `map_card` | `Tab` / `Shift+Tab` |
| Run ▸ for the card's service (the Next rule's `run ▸` hint) — `target.run_action` | `map_card` | `r` (provisional; the tree's own key) |
| Open the previewed request's exchange (request │ response inside the Map; `Esc` back) | `map_card` (preview) | `Enter`, a double click |
| Send the previewed request (an endpoint's selected request, else its newest) to Recast / Ritual | `map_tree`, `map_card` | the global `recast.send_to` / `ritual.send_to` keys |
| Resize the tree │ card split (persisted in `[layout.target]`) | `global` | drag the `│`; `Shift+F11` / `Ctrl+F11` |
| Focus the card — `map.focus_card` | palette | none |
| Space menu | `map_tree`, `map_card` | `Space` (provisional) |
| Space menu Act rows: include / exclude / run ▸ / in Traffic | `leader` | `n` / `u` / `o` / `w` (provisional) |

### Target (`[target]`, `[sitemap]`, `[services]`, `[scope]`, `[credentials]`)

See [`docs/ux/target.md`](ux/target.md).

| Action | Context | Keys |
|---|---|---|
| Expand site map item (or go to its first child) | `sitemap` | `→`, `l` |
| Collapse site map item (or go to its parent) | `sitemap` | `←`, `h` |
| Expand or collapse | `sitemap` | `Enter` (and a double click, or a click on `▶`/`▼`) |
| Expand everything below site map item | `sitemap` | `*` |
| Add to scope (the item's protocol, host and port, and the item with everything below it: `/api` takes `/api/…`, not `/apiv2`) | `sitemap` | `a` |
| Exclude from scope (same prefix) | `sitemap` | `e` |
| Clear site map filters | `sitemap` | `x` |
| Filter the site map | `list` | `/` (Enter keeps, `Esc` restores, a click elsewhere keeps) |
| Open the selected Contents request | `list` | `Enter` (and a double click) |
| Add include / exclude rule | `scope` | `a` / `e` |
| Edit scope rule | `scope` | `Enter`, `F2` (and a double click) |
| Enable or disable scope rule | `scope` | `Space` |
| Remove scope rule (asks; `Del` again or `y` removes) | `scope` | `Del` |
| Expand host or service (or go to its first child) | `services` | `→`, `l` |
| Collapse host or service (or go to its parent) | `services` | `←`, `h` |
| Expand or collapse | `list` (Services) | `Enter` (and a double click, or a click on `▶`/`▼`) |
| Expand every host | `services` | `*` |
| Scan with nmap… (L9: the scope's hosts, four profiles, the exact command and the scope gate before it runs) | `services` | `n` (and the empty state's button; palette from anywhere) |
| In the scan form: pick a profile / review the command / close | text field | `↑` `↓` (or a click) / `Enter` (or `[ Review ]`) / `Esc` |
| Run action on matching services… (L10: one action on every service the filter and chips show; pick, then one confirm; intrusive and credential actions never batched) | palette | none (palette from anywhere; the Services menu with nothing selected) |
| Stop action on matching services (cancels the batch's jobs not ended; the status bar leads with it while one runs) | `services` | `Shift+S` (also `Stop <tool> on services` first in every Services menu while one runs) |
| Import scan… (nmap XML/grepable, ffuf JSON, a glob such as `~/scans/*.xml` or an `-oA` basename; `~` is your home) | `services` | `i` (and the empty state's button) |
| Complete the path in Import scan… (directories end in `/`; several names are listed) | `text_input` (the prompt) | `Tab` |
| An ffuf origin that matches no service: Add as service / Skip | dialog | `Enter`/`y` adds, `Esc`/`n` skips (and the buttons) |
| Several ffuf origins: "Add which origins as services?" | checklist | `↑`/`↓` move, `Space` toggles (or a click), `a` toggles all, `Enter` adds the checked ones, `Esc` skips all |
| "Already imported" ffuf report: Import again / Close | dialog | `r` or `Enter` imports again, `Esc` closes |
| Show service in site map (HTTP services) | `services` | `s` (and the detail pane's button) |
| Clear services filters | `services` | `x` |
| Filter the services (`name:http` narrows to service names) | `list` | `/` |
| Send example request to Recast (HTTP services; `GET /` with the session template of `[target] url_template`, nothing is sent) | `global` (Send to Recast) | `Ctrl+R` |
| Show discovered URLs (the service's URL table, L6) | `list` (Services) | `Enter` on its `URLs` row (and a double click) |
| Back from URLs to services | `global` / `services` | `Esc`, `←`, `h` (`←` first closes an open group) |
| Send URL to Recast (a group: open or close it) | `list` / `global` | `Enter`, `Ctrl+R` (and a double click) |
| Send URL to Ritual | `global` | `Ctrl+I`, `Alt+I` |
| Filter URLs (`status:200,403`, `status:4xx`, `size:!1234`, `words:>10`, `lines:<=3`, `type:json`, text) | `list` | `/` (`x` clears) |
| Group URLs by status and size (soft 404s fold) | `service_urls` | `g` |
| Sort URLs: path, newest, status, size | `service_urls` | `s` (a click on a column header, the menu's `Sort by ▸` or the palette's `Sort URLs by …` picks any of the seven) |
| Next / previous URL new in the last run (`n` here, not Scan with nmap…) | `service_urls` | `n` / `p` |
| Mark URL (a group: all of it) for Replay selected | `service_urls` | `Space` |
| Run action on service… (the service's menu at `Run ▸`) | `service_urls` | `r` |
| Add credential… (S6) | `credentials` | `a` (and the toolbar's `+ Add`) |
| Edit credential… | `credentials` | `Enter`, `F2` (and a double click) |
| Test credential unlock (reads the secret from the keychain and drops it; it may prompt) | `credentials` | `t` |
| Delete credential… (asks; `Del` again or `y` deletes) | `credentials` | `Del` |

Run dialogs (L3): a dialog's extra buttons are pressed by the letter its
key line names, even in a destructive dialog (they never run anything),
or by Tab / `←` `→` and `Enter`, or a click. The `needs a wordlist`
dialog: `Enter` uses the list found, `c` Choose file… (a path prompt,
`Enter` saves it in config.toml, `Esc` cancels). A run confirm with
several usable wordlists: `w` Wordlist… (a menu of the configured lists;
`Esc` comes back to the confirm). Every run confirm (L5): `e` Edit
command… opens the argument editor, one field per argument: `Tab`/`↓`
next field, `Shift+Tab`/`↑` previous, `Enter` applies (the confirm comes
back with the new command; on the `↺ Reset` row it resets to the
action's command), `Esc` comes back to the confirm unchanged; a click
focuses a field, the Reset row and `[ Apply ]`/`[ Cancel ]` are
clickable. `a` on a host whose tool name is a PTR or certificate name
asks `Also put <name> in scope?`: `Enter` adds both, `o` the address
only, `Esc` cancels.

In the rule form (`[text_input]`): `Tab` / `Shift+Tab` and `↓` / `↑` move
between fields, `←` / `→` or `Space` change the protocol, `Enter` saves,
`Esc` cancels; a click on a field focuses it.

Palette and menu only (no default key): Show site map, Show scope rules,
Add host to scope, Exclude host from scope, Remove from scope (asks),
Collapse the whole site map, the site map filter chips (`scope`,
`hide:404`, `hide:static`, also clickable), Import scope rules, Export
scope rules, Rebuild site map, Show services, Reload services, Collapse
every host and service, the services filter chips (`scope`, `open`,
`closed`, `filtered`, also clickable), Show only services with this name,
Copy address, Copy address:port, Copy name (the name tools target), Send example request to Recast (`Ctrl+R` in
Services), Replay ffuf hits through hexe… (asks, with a `Replay with
session` checkbox, `Space` toggles it; also the URLs row's button), Stop
replaying ffuf hits (L7; the menu row and the URLs row's `[ Stop ]` while
a replay runs), Create finding from TLS result (`Alt+F` in Services, no confirm;
also the TLS scan's button), Copy hosts-file line and Copy command to add the
hosts-file line (playtest I3: from the TLS certificate's names and the host's
scanned address; copy only, nothing is run; the service row's `Hosts file ▸`
menu and the buttons under the names; under the lens shell each certificate
name is a row of the Map card whose menu also has Copy name, `map.copy_cert_name`;
no default key), Find subdomains of the selected certificate name… (playtest I4:
`map.find_subdomains` opens the Run a tool form with subfinder and the name's
domain filled in, and runs nothing; the name's menu; no default key), Remove from the Map… and Restore the last removal from the Map
(playtest J1: `map.remove` asks, naming what goes; `map.restore` is the one
undo while the project is open; the row's menu; no default key), Remove entries from the Map…
(playtest J2: `map.remove_matching`, a form that removes everything, the filter's
entries, or entries by status code, text or regex over the path, showing the
count first; the row's menu; no default key), Import API description… and Import API
description from this response (OPENAPI: `target.import_api` asks for an OpenAPI or
Swagger file, `target.import_api_response` reads the selected Traffic row's or issue's
response; then the server address; the operations go on the Map, nothing is sent; no
default key), Restore removed entries… (batch 3
fix round: `map.restore_removed` lists the stored removals, which outlive the session,
to lift one or all; the row's menu; no default key), Create finding from SMB result (S7; `Alt+F`
on a service with nxc results, no confirm; also the SMB block's button),
the URL chips (`2xx`, `3xx`, `401/403`, `5xx`, `new`, also clickable),
Replay selected URLs… (asks), Sort URLs by path / newest / status /
size / words / lines / type, Show URL in site map (a `◌` node until
requested), Create finding from this on a URL (`Alt+F`, the job as
evidence). The
Contents header sorts on click; the `Site map` / `Services` / `Scope`
strip labels and the scope toolbar are buttons.

| Where | Menu |
|---|---|
| Target › Site map item | Add to scope, Add host to scope, Exclude from scope, Exclude host from scope, Remove from scope… · Copy URL · Expand everything below, Collapse the whole site map |
| Target › Contents row | Send to Recast / Ritual, Send to Scry (request) / (response) · Copy URL / as curl / as HTTP request |
| Target › Scope rule | Edit…, Enable / Disable, Remove… · Add include rule…, Add exclude rule… · Import…, Export… |
| Target › Services, service row | Run ▸ (the actions matching the service; `r` runs the first) · Show in Site map, Only `<name>` services · Copy address, Copy address:port, Copy name · `<name>` (a named host), Copy URL · Import scan… |
| Target › Services › URLs row | Send to Recast, Send to Ritual · Copy URL, Show in Site map, Create finding from this · Mark / Unmark, Replay selected… (`Replay N marked…`, `Replay these N…` on a group) · Group by status and size / Ungroup, Sort by ▸ (all seven, active ticked) · Back to Services |
| Target › Services, host row | Add host to scope, Exclude host from scope, Undo scope change · Rescan host ▸ (L9: Quick, All TCP ports, Default scripts, UDP top 100, each with its arguments), Run on this host's HTTP services ▸ (L10: the actions matching them) · Copy address, Copy address:port (disabled), Copy name · `<name>` · Expand every host, Collapse everything · Import scan…, Reload services |
| Target › Services, nothing selected | Scan with nmap…, Import scan…, Reload services · Run action on matching services… (L10; `Stop <tool> on services` while one runs) · Expand every host, Collapse everything |

### Transmuter (`[transmuter]`)

See [`docs/ux/transmuter.md`](ux/transmuter.md). Panels are editors (`editor`
innermost), so every key is an `Alt` chord.

| Action | Keys |
|---|---|
| Decode as (picker for the focused panel) | `Alt+D` |
| Encode as | `Alt+E` |
| Hash with | `Alt+H` |
| Smart decode | `Alt+S` |
| Switch text, hex and JWT view | `Alt+T` |
| Next / previous panel | `Tab` / `Shift+Tab` (`[global]`) |

In an open picker a letter jumps to (and with a single match runs) the
transform starting with it: `Alt+D b` jumps to Base64 decode (a second `b`
reaches Base32 decode).

Palette and menu only (no default key): every transform as `Transmuter: Apply
<transform>` (bind one in `keymap.toml` as `transmuter.apply.<id>`, e.g.
`transmuter.apply.url-decode`), Show panel as text / hex / JWT, Remove
transform, Clear Transmuter. With the mouse: the view chips, the pickers and
Smart decode are buttons in each panel's bar, `✕` in an output's title
removes the transform that made it (on release), `▲` / `▼` rows show
panels scrolled out of view.

| Where | Menu |
|---|---|
| Transmuter panel | Decode as ▸, Encode as ▸, Hash with ▸, Smart decode · View ▸, Remove transform · Cut, Copy, Paste, Select all · Line wrap, Clear Transmuter |

### Transmuter recipe view (`[transmuter_recipe]`, TX-T8)

See [`docs/ux/transmuter-recipe.md`](ux/transmuter-recipe.md). The view is
switched by `transmuter.show_recipe` / `transmuter.show_panels` (the lens
context line, the palette). **No `transmuter.recipe.*`
action has a default key** (the user decides the layout; suggestions in
`docs/ux/keybindings.md` §3.11): each is in the palette as `Transmuter: …`,
in the menus and on screen. One palette action per operation adds it after
the selected step (`Transmuter: Add step: Base64 decode`,
`transmuter.recipe.add.<op-id>`). Built in, not rebindable: in an argument
field typing edits it live, `Enter` is done, `Esc` reverts, `Tab` /
`Shift+Tab` move between fields, `Space` toggles a checkbox, `←` / `→` cycle
a choice, `↑` / `↓` step a whole number. Operations: typing searches,
`Enter` adds, `↑` / `↓` move (`[transmuter_catalog]`). Steps: `Enter` opens
the arguments, `Esc` closes them or ends a preview, the `[list]` keys move.
Mouse: click a row to select, its title (or a double click) to expand,
`[x]` to switch, `✕` (on release) to delete, drag `≡` to move (an `accent`
drop line; one undo step); double click or drag an operation to add it.

| Where | Menu |
|---|---|
| Recipe step | Edit arguments, Turn off / on, Preview output after this step, Move up, Move down, Duplicate, Delete · Add step after… · Undo, Redo · Describe operation |
| Recipe, empty area | Add step… · New, Open…, Save, Save as…, Details…, Share…, Import…, Export… |
| Operations row | Add after step N, Add at the end · Describe operation · Clear search |
| Output | Copy, Select all · Copy output, Use output as input, Send to Scry · Show final output (previewing) · View ▸ Text, Hex |

### Scry (`[scry]`)

See [`docs/ux/scry.md`](ux/scry.md). The compared items are
read-only editors (`editor` innermost), so every key is an `Alt` chord.

| Action | Keys |
|---|---|
| Compare words | `Alt+W` (`Enter` or a double click in an item list) |
| Compare bytes | `Alt+B` |
| Next / previous difference | `Alt+→` / `Alt+←` |
| Switch text and hex view | `Alt+T` |
| Move the pick in an item list | `↑/↓`, `j/k`, `Home/End`, `g/G`, `PgUp/PgDn` (`[list]`) |
| Scroll both compared items | wheel over either, `Ctrl+↑/↓`, `PgUp/PgDn` in a diff |

Palette and menu only (no default key): Swap item 1 and item 2, Remove
Scry item, Clear Scry. A paste into an item list adds the pasted
text as an item.

| Where | Menu |
|---|---|
| Scry item list | Compare words, Compare bytes, Swap item 1 and item 2 · Remove item, Clear Scry |
| Scry diff | Next difference, Previous difference, Show as hex / text · Copy, Select all, Send to Transmuter, Send to Scry · Line wrap, Line numbers |
| Ritual results row | Send to Recast / Ritual, Send to Scry (request) / (response) · Copy payload, Copy URL / as curl / as HTTP request · Compare with baseline, Mark as A / B for compare, Compare marked rows · Filter ▸ · Pause / Resume attack, Cancel attack |

### Logger (`[logger]`, plus `[history]`)

See [`docs/ux/logger.md`](ux/logger.md). The log table is a history table
(`list > history > logger`), so everything in `[history]` works there
(`s` / `Shift+S` sort, `x` clears filters, `h` / `Shift+H` highlight, `c`
comments, `Del` deletes from the project after asking).

| Action | Keys |
|---|---|
| Pause or resume logging | `p`, `Alt+P` (any Logger pane, as Ritual's pause) |
| Filter (`host:` `method:` `status:` `source:` terms, other words as text) | `/` |
| Open the selected request | `Enter` (or a double click) |

Palette, menu and mouse only (no default key): Clear the log… (asks),
Show cleared and paused requests, and the source chips (Toggle log filter: Proxy /
Recast / Ritual / Scanner / Extension requests). With the mouse: the
`pause` / `resume` and `clear…` buttons sit in the log's top border; the
chips, headers and the `N new` badge are clickable.

| Where | Menu |
|---|---|
| Logger row | Send to Recast / Ritual / Transmuter, Send to Scry (request) / (response) · Copy URL / as curl / as HTTP request · Highlight ▸, Comment…, Delete… · Pause / Resume logging, Clear the log…, Show cleared and paused requests |
