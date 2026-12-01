# TUI shell

*Part of the [HEXE wiki](../Home.md). See also [Architecture](../01-Architecture.md) ·
[Tutorials](../10-Tutorials.md).*

The binary `hexe` lives entirely in `crates/hexe-tui`. It touches none of the engine's
HTTP model: it drives `hexe-core` through one cloneable handle and renders a **pure
function of its own `AppState`**. Four of the project's hard rules are the spine of this
crate — the Action choke point (rule 3), pure render (rule 4), never block the UI (rule 5),
the terminal is always restorable (rule 6).

> Reference: [`docs/audit/reference/tui.md`](../../audit/reference/tui.md) is the file-level
> audit this page summarises; cites are `path/file.rs:line` as of writing.

---

## Purpose

Turn keystrokes and mouse events into typed intents, render state deterministically, and
own the terminal so hard that a panic on any thread still hands the user back a clean shell.

---

## How it works

### The event loop

`app::run` (`hexe-tui/src/app.rs:4795`) is the async loop: it builds `AppState`
(`app.rs:396` — the whole UI: tool deck, overlays, dialogs, menus, toasts, hover region,
focus, the *sole* argument to rendering), owns the `TerminalGuard`, and selects over the
input channel, the engine-notice channel, and timers (spinner/toast ticks), calling
`draw_frame` each pass. `AppState::tick` (`app.rs:1332`) advances time-based state
(spinners, toast expiry, OAST status) off any input, so the UI animates without a keypress.

### The `Action` choke point (rule 3)

`Action` (`hexe-tui/src/action.rs:1`) is the single vocabulary for everything the user can
do. **Keyboard** reaches feature code only as an `Action`: `input::translate`
(`hexe-tui/src/input.rs:1`) turns a `KeyEvent` into a `KeyChord`, looks it up in the
per-`Context` `Keymap` along the focus chain, and emits one `Action` (or `Action::Key` for
text widgets). **Mouse** reaches feature code only as an `Action`: `MouseTracker::translate`
(`hit.rs`) resolves the event against *last frame's* `HitMap` and the click tracker. Feature
code never sees a raw `KeyEvent`/`MouseEvent`. Each `Action` carries stable
`id`/`title`/`category` metadata — the `id` is the `keymap.toml` name — from which the
palette and help overlay are **generated**, so documentation can never drift from bindings.
Per-tool payloads ride as `*Cmd` variants (`InterceptCmd`, `RitualCmd`, `TargetCmd`,
`FindingsCmd`, `CastRequest`, …).

### The keymap: no-ALT defaults, contexts, chords

Bindings are per-`Context` chord→`Action`, defaults embedded from
`assets/keymap.default.toml`, user `keymap.toml` layered on top with `Keymap::merge`
(`hexe-tui/src/keymap/mod.rs:1`). Contexts form **chains** that inherit from `Global`
(inner-most first), one per tool plus shared leaves (`List`, `History`, `Editor`,
`TextInput`, …). A `KeyChord` (`keymap/chord.rs:1`) is one key plus modifiers in a single
canonical form, because terminals report the same physical chord many ways; letters are
stored lowercase with a `shift` modifier, punctuation as the produced character. **There is
no leader key and no key sequences** — every binding is a single chord (`docs/ux/keymap-no-alt.md`).
`Alt+` chords are the least reliable keys a terminal sends (macOS Option, legacy `ESC x`
splitting, Caps-Lock shifting, WM/IME capture), so each action whose only default was an
`Alt+` chord took a kitty-only `Ctrl+Shift+…` **primary** with the `Alt+` chord kept as a
documented **fallback**. HEXE pushes the kitty keyboard protocol when the terminal supports
it and ships the alternates in the help overlay.

### Palette & help, generated from the live keymap

The **command palette** (`hexe-tui/src/palette.rs:1`) is a fuzzy filter over `Action::all`,
rows reading `Category: Title`, ranked by a dependency-free subsequence scorer — pure
navigation primitives always sort last so the default row is never *Quit*. The **help
overlay** (`?`/`F1`, `hexe-tui/src/help.rs:1`) is generated from the live keymap for the
focus chain of the pane it opened over — never hard-coded bindings. **Context menus**
(`hexe-tui/src/menu.rs:1`) are popups of `Action`s; every menu item is an `Action` the
palette also lists, so a menu is a shortcut, never the only path.

### Rendering & hit-testing (rule 4)

`draw_frame` (`app.rs:5005`) is a pure `fn(&AppState, &mut Frame)`: it draws chrome + the
active tool + overlays and *records* clickable/hoverable/scrollable regions into a fresh
`HitMap`, doing no I/O — so it is snapshot-testable with `TestBackend` + `insta` (`testkit/`).
Next frame's mouse hits resolve against that map (`Button`, `Tab`, `Row`, `PaletteRow`,
`MenuRow`, `PaneGutter`, `ImagePlacement`, …). Pointer motion becomes one
`Action::PointerMoved` carrying the region under it; **hover highlights controls only, never
selects or reveals request internals** (rule E5).

**Resizable split panes** (`[layout]`). A tool's `PaneSet` carries an optional runtime
`ratio` + `orientation` over its static `Split`; `rects()` uses them (keeping the
sub-80-column auto-stack and a `MIN_PANE_COLS`/`ROWS` clamp so no pane vanishes). Rendering
notes a 1-cell `HitTarget::PaneGutter{tool,boundary}` on each divider (below the pane's border
controls, so a click still reaches a badge). A `Drag` whose *press* target is a gutter routes
to `AppState::drag_gutter` — snapshotting the ratio at the drag start so it resizes from the
origin (no drift) and never starting a text selection; the keyboard `layout.pane_grow` /
`pane_shrink` / `split_toggle` (default `Shift+F11` / `Ctrl+F11` / `Ctrl+Shift+F11`) do the
same off the focused pane. The orientation + ratio persist per tool to `config.toml`
`[layout.<id>]` through the J5 write queue and reload at startup. Tools laid out straight from
`PaneSet::rects` (Recast, Extensions, Target › Services, Oracle) use the flat path; the
bespoke multi-level tools (Proxy history, Logger, Scanner, Findings, Canary, Comparer) each
hold a `SplitPct` for their user-facing boundary and implement the `Resizable` capability (`ToolView::resizable()`)
(`split_ratio`/`resize_split`/`split_persist`/…), whose flat defaults (the tab's `PaneSet`) keep the first group
unchanged — so every multi-pane tool is resizable (Proxy history resizes both its
history/detail and request↔response dividers). See `docs/qa/ISSUES.md` QA-1521..1528.

### The editor widget (C3)

The hand-rolled `Editor` (`hexe-tui/src/editor/mod.rs:1`) is embedded by Proxy, Recast,
Ritual and every message viewer. **Raw bytes are authoritative:** it owns an `HttpMessage`
and shows a view computed by `hexe_core::http::display` — CRLF is one line break, and
invalid UTF-8, control bytes and invisible characters are drawn as `\xNN`/`\u{…}` escapes,
**one glyph per byte** (so there is no bidi or zero-width spoofing). Every edit is an
`HttpMessage::replace_span` on exact bytes; nothing is fixed up behind the user's back.
Highlighting is read-time into `theme::Syn` tokens; binary bodies get a **hex view**; byte-span
overlays carry injection points and search hits; messages over 256 KiB highlight
off-thread. This widget is why selections, diffs, and scanner injection points all index the
same bytes.

### Terminal guard & the raw-tty input thread

`TerminalGuard` (`hexe-tui/src/terminal.rs:1`) owns every mode HEXE switches on — raw,
alt screen, mouse capture, kitty keyboard, motion, title — and restores them on `Drop`, in
the panic hook, and on `Handover::suspend` (external editor/tool). `restore` is idempotent.
The panic hook restores the terminal *before* the message prints **and** raises a
process-wide flag the loop polls, so a panic on *another* thread (a spawned engine task)
still exits cleanly instead of leaving a wrecked terminal. Capability probes never block
setup or the first frame (`terminal/probe.rs`).

Input is read on a **dedicated thread** into a bounded channel the UI only polls
(`terminal/reader.rs`), so the UI never blocks on input. Per **QA-251**, crossterm uses the
`use-dev-tty` feature: the default mio source is edge-triggered and reads ≤1 KiB per wake, so
a >1 KiB paste burst could stall forever; a level-triggered `poll(2)` reader fixes it.
Supporting decoders live in `terminal/{decode,sgr,clamp,raw_paste}.rs`.

### Theming

`theme` (`hexe-tui/src/theme/mod.rs:1`) exposes **semantic tokens only** — render code names
`theme.accent` or `theme.selected()`, never a colour literal. A `Theme` is built (purely,
for hot reload) from a built-in palette (`dark`/`light`, or picked from the detected terminal
background for `auto`/`ansi`), the user's `theme.toml` overrides, and the terminal's colour
depth (truecolor/256/16, or `none` → bold/underline/reverse fallbacks).

### The engine bridge — `EngineHandle` / `EngineNotice`

The TUI talks to the engine through **one cloneable `EngineHandle`** (`hexe-tui/src/engine/mod.rs:1`),
calling *methods* on it — synchronous accessors (`scope`, `history`, `recast`, `intercept`,
…) and async requests that return a `RequestId` and reply later. (Note: this diverges from
CLAUDE.md rule 1's named `Command` mpsc enum — the actual bridge is method calls, flagged in
the audit.) The engine wiring module adds *application policy* — where files live, which
config key feeds which subsystem, how failures degrade (a busy port leaves the UI up with
the proxy stopped; a locked DB falls back to in-memory history) — and imports nothing from
ratatui/crossterm, so it could move into a core facade unchanged. Replies come back as
`EngineNotice` (`engine/notice.rs:1`) over a **bounded** channel: traffic-derived notices are
*offered*, and when the channel is full they are dropped-and-counted and the fan-out later
sends one `EngineNotice::Resync` with authoritative counters — so a flood can never stall the
UI or desync it.

### Startup, onboarding, project picker, migration

The **startup prompt** (`hexe-tui/src/startup.rs:1`, `[startup] mode = "prompt"`) asks which
project to open *before* `app::run`, on the same terminal guard it hands over, so the screen
doesn't flicker; input goes through the keymap (`[palette]` context) and hit map like
everywhere else. The **project picker** overlay (`project_picker.rs:1`) is a palette-like box
for New / Open / Recent. The **onboarding** walkthrough (`onboarding.rs:1`, J3) shows four
steps once after a project is chosen — authorized-use acknowledgement, trust-the-CA copyable
commands (HEXE never runs them), and so on — remembered via the J5 config queue. Project
opening, locking and the recent list live in `project.rs:1` (`--project <name|path>`,
`recent-projects.toml`). For users upgrading from the old **trawl** name, HEXE's compatibility
layer (CLAUDE.md, "Rename trawl → HEXE") moves old platform dirs once (rename, else copy +
remove; never over an existing hexe dir), rebases `recent-projects.toml`, reads `TRAWL_*` env
as a warned fallback, and renames old `trawl-ca-*.pem` in place without regenerating the CA.

---

## Design choices & rationale (WHY)

- **One `Action` vocabulary.** Routing *both* keyboard and mouse through a single typed enum
  means every capability is bindable, discoverable (palette/help generate from it), and
  testable — and feature code never special-cases an input device (`action.rs:1`, rule 3).
- **Render is pure; hit-testing is a by-product of drawing.** Because the frame records its
  own clickable regions, the mouse map can never disagree with what's on screen, and the
  whole UI is snapshot-testable with no live terminal (`app.rs:5005`, rule 4).
- **Terminal owned by a guard + a cross-thread panic flag.** The one failure a TUI must never
  have is a broken shell after a crash; owning every mode in a `Drop` guard and polling a
  panic flag set from *any* thread makes "the terminal is always restorable" true in practice
  (`terminal.rs:1`, rule 6).
- **Byte-exact editor, one glyph per byte.** Showing non-UTF-8 as `\xNN` with a 1:1
  byte↔glyph mapping defeats bidi/zero-width spoofing and keeps selections, diffs and
  injection points all indexing the same authoritative bytes (`editor/mod.rs:1`, rule 2).
- **Bounded notice channel that coalesces to `Resync`.** A proxy under load can out-produce
  the UI; dropping-and-counting then reconciling with authoritative counters keeps the UI
  responsive and *correct* instead of either blocking or lying (`engine/notice.rs:1`, rule 5).
- **No leader key, no Alt-only defaults.** Reliability over cleverness: single chords are
  predictable, and the least-reliable key class (`Alt+`) is demoted to a documented fallback
  behind kitty `Ctrl+Shift+…` primaries (`docs/ux/keymap-no-alt.md`).

---

## Use cases

- **Discover any binding:** press `Ctrl+Shift+P` or `?` — both are generated from the live
  keymap, so a rebind you made shows up immediately with no doc edit.
- **Edit a raw request safely:** open a message with a mojibake body; the editor shows
  `\xNN` escapes you can select and overwrite byte-for-byte.
- **Survive a crash:** a panic in a spawned scan task still restores your terminal and exits
  non-zero, thanks to the guard + panic flag.
- **Resize mid-session:** the layout re-renders purely from `AppState`; snapshot tests pin
  the output across widths.

---

## See also

- [Architecture](../01-Architecture.md) — the two-crate split, the hard rules, the data
  model and the input choke point in full.
- [File Index](../02-File-Index.md) — every `hexe-tui` file with a one-line purpose.
- [Config & keybindings](../12-Config-and-Keybindings.md) — config files, the no-ALT keymap,
  the palette.
- Every subsystem page — each tool tab (`ToolView`) renders and routes through this shell:
  [Proxy](proxy.md), [Recast](recast.md), [Ritual](ritual.md),
  [Tools/Target](tools-target.md), [Comparer/Logger/Findings](comparer-logger-findings.md),
  [Render](render.md).
- Reference: [`docs/audit/reference/tui.md`](../../audit/reference/tui.md) · UX specs
  [`docs/ux/shell.md`](../../ux/shell.md), [`docs/ux/editor.md`](../../ux/editor.md),
  [`docs/ux/theme.md`](../../ux/theme.md),
  [`docs/ux/keymap-no-alt.md`](../../ux/keymap-no-alt.md),
  [`docs/ux/onboarding.md`](../../ux/onboarding.md),
  [`docs/ux/projects.md`](../../ux/projects.md).
