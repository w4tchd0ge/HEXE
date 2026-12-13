# HEXE — project guide for Claude Code and subagents

**HEXE** ("HTTP EXploitation Engine"; binary and crates `hexe`) is a clean-room, FOSS (Apache-2.0) terminal workbench for
web application security testing: intercepting MITM proxy, Recast, Ritual,
Target/Sitemap, Scanner, Transmuter (encode/decode), Scry, Oracle (OAST), Logger,
and a launcher for external FOSS tools (nmap, ffuf, subfinder, …). It is a feature-oriented
terminal web-security workbench built in Rust with `ratatui`.

Authorized use only: testing systems you own or are permitted to test. The app
respects scope and confirms before firing tools at a target.

**Read first, every session:** this file → `PROJECT_CHECKLIST.md` → the spec
section for your item (the original build prompt lives in
`docs/BUILD_PROMPT.md`) → the local-only domain reference in `docs/reference/` (gitignored, never committed; may be absent) when the
item touches a web-security domain concept (domain modeling only; never copy code).

## Repository layout

```
crates/
  hexe-core/   engine: HTTP message model, proxy, CA, request engine, intercept
                queue, history, scope, recast/ritual/scanner engines,
                transmuter (byte transforms), tool runner, extension host,
                persistence.
                MUST NOT depend on ratatui/crossterm.
  hexe-tui/    the binary `hexe`: event loop, Action enum, keymap, hit-testing,
                state, rendering, theming, config loading.
docs/           ARCHITECTURE/CONFIG/KEYBINDINGS/…, reference/, ux/ (UX specs)
.claude/agents/ subagent definitions
```

## Architecture rules (hard)

1. **Engine ⟂ TUI.** `hexe-core` knows nothing about the terminal. The TUI
   drives the engine through a cloneable **`EngineHandle`** (typed async method
   calls returning request ids, plus sync accessors), and the engine streams
   back via **`EngineEvent`** (core), coalesced into a bounded **`EngineNotice`**
   channel the UI polls (never raw bodies). *(Decision 2026-11-14, from the audit:
   this replaces the earlier text describing a `Command` `tokio::sync::mpsc` enum,
   which never existed — `EngineHandle` is the real boundary.)* The planned
   Apprentice MCP server binds to the **same `EngineHandle`** through a thin
   request/response facade — the agent and the TUI call one method API.
2. **Raw bytes are authoritative** for every HTTP message (`HttpMessage`).
   Displayed text is a view; parsed fields (start-line, headers, cookies,
   params, body) are computed on demand and carry **byte-offset spans** back
   into the raw buffer. Highlighting is read-time and never mutates bytes.
3. **`Action` is the single input choke point.** Keyboard → keymap → `Action`;
   mouse → hit-test → `Action`. Feature code handles `Action`s, never raw
   `KeyEvent`/`MouseEvent`. Every Action is listed in the command palette with
   its live binding.
4. **Rendering is a pure function of state** (`fn render(&AppState, &mut Frame)`)
   so it is snapshot-testable with `ratatui::backend::TestBackend` + `insta`.
   Rendering records hit-test regions; it performs no I/O.
5. **Never block the UI thread.** Network, disk, subprocesses, scans: all async
   on tokio; progress streams back as `EngineEvent`s.
6. **The terminal is always restorable.** Raw mode / alt screen / mouse capture
   are owned by a guard that restores on `Drop` and in the panic hook.
7. **One insertion-point model** (byte range + encoding) shared by Ritual and
   Scanner; ranges validated non-overlapping.
8. **Registry-with-handles** for extensions: every registration returns a
   `Registration` handle that deregisters; unload drops them all.
9. **Send-to-tool never auto-sends.** Send to Recast/Ritual opens a preloaded
   tab. Exception: `Ctrl+I` also adds the current selection as an injection point.
10. **The semantic tree is the UI's one source of truth** *(user decision D13,
    2026-12-12; spec `docs/arch/semantic-tree.md`)*. Each frame a tree of nodes
    (stable id from domain ids, role, label, state, actions, children) is built
    from `AppState`; the renderer draws from the tree and a layout, the export
    adapter publishes it, and one dispatcher resolves keys, mouse, palette,
    agents and plugins to an `Action` on a node (rule 3 stays). **Every new
    feature follows it**: its UX spec carries a **tree schema** (nodes, roles,
    keys, which actions on which node, what is target-controlled text) next to
    its layout, and once the tree code for its surface exists (Phase ST) it is
    built as a tree builder plus role renderers — no new `HitTarget` kinds, no
    render path that reads `AppState` directly, no private focus enum, no
    action an agent or the help overlay cannot see on a node. Text a target or
    a plugin wrote is marked untrusted; nothing that sends traffic or changes
    scope is reachable through the tree's agent surface.
11. **One shell today: the lens shell.** The classic shell is being removed (Phase
    ST, `ST0`): new work gets no classic layout, snapshot, capture or spec section.
    A shell is only a navigation subtree plus a layout over the same tree (a
    minimal "hacker's" shell is planned), so no feature may depend on a piece of
    chrome existing: whatever a bar or button offers is also a node action.

## Tech stack

Rust 2021, stable. `ratatui` + `crossterm` (mouse capture), `tokio`, `hyper` 1.x
+ `hyper-util` + `http-body-util`, `tokio-rustls`/`rustls`, `rcgen`,
`tokio-tungstenite`, `tui-textarea` (wrapped), `serde` + `toml`, `directories`,
`quick-xml`, `serde_json`, `thiserror` (core) + `anyhow` (bin), `tracing` +
`tracing-subscriber` + `tracing-appender` (log file only, never stdout),
`rusqlite` (history/search), `insta`, `proptest`.

Decisions & substitutions: the log of every dependency choice, substitution and
user decision lives in **`docs/design/decisions.md`** (one line each). Before
building an item, grep it for the item's ID, the modules and crates you touch, and
read those entries; they are binding. Append new decisions there, not here.
Vet a new or upgraded crate with the `dep-vetter` agent first.

Build environment: `.claude/settings.json` sets `CARGO_INCREMENTAL=0` and
`CARGO_BUILD_JOBS=2` for every session and subagent (several sessions build at
once and share the RAM; exit 137 is an OOM kill, so rerun it, it is not a test
failure). Run the
commit gate with `/gate` (`.claude/skills/gate/gate.sh`). A hook blocks
`git push` until 2026-12-01 and another runs rustfmt on each edited `.rs` file.

## Coding conventions

- `cargo fmt`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`.
  All three green before any commit.
- No `unwrap()`/`expect()` in non-test code except for proven invariants with a
  comment saying why. No panics on untrusted input (traffic, files, tool output).
- `thiserror` error enums in `hexe-core`; `anyhow` only in the binary.
- Public items get a one-line doc comment; modules get a `//!` header.
- Tests live next to code (`#[cfg(test)] mod tests`); integration tests in
  `crates/*/tests/`. Every bug fix comes with a regression test.
- Conventional Commits (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`, `chore:`),
  referencing the checklist ID, e.g. `feat(proxy): intercept queue [B3]`.
  End commit messages with the Co-Authored-By trailer used in history.
- Never commit captured traffic, project files, or CA private keys.

## Keybinding philosophy

- Defaults are short mnemonic chords for the most frequent actions (`ctrl+space` cast, `ctrl+r` → Recast,
  `ctrl+i` → Ritual, `ctrl+t` intercept toggle, `ctrl+f`/`ctrl+d` forward/drop).
- Every binding lives in `keymap.toml`, per context (`global`, `proxy`,
  `recast`, `ritual`, `editor`, `list`, …); contexts inherit from `global`.
- Terminals can't distinguish some chords (e.g. `ctrl+.`, `ctrl+shift+,`,
  `ctrl+i` == Tab in legacy mode). We enable the kitty keyboard protocol when
  available (`PushKeyboardEnhancementFlags`) and ship documented **alternates**
  (e.g. `alt+.`/`alt+,`) shown in the help overlay and command palette.
- Discoverability: `?` help overlay and `ctrl+shift+p` palette are generated
  from the live keymap; the status bar shows contextual quick actions.

## Definition of done (per checklist item)

Lean process (user decision 2026-11-09, to cut token use; ~4 agents per item):

1. **implementation-engineer** (opus) builds the item (code + tests + doc touch-ups).
2. **One review pass, in parallel:** **qa-engineer** (opus: correctness, error
   handling, panics, UI-thread blocking, security, spec conformance; may commit
   fixes with regression tests) and, for interactive surfaces, **ux-engineer**
   (sonnet, read-only; returns a ready-to-paste review section).
3. **One fix round**: the implementation-engineer applies QA + UX must-fixes and
   cheap should-fixes together; the rest go to a follow-up line.
4. **qa-tester** (sonnet) runs the real app by keyboard **and** mouse, tries to
   break it, files issues in `docs/qa/ISSUES.md`, and also confirms the review
   fixes. No separate UX re-check unless UX explicitly asks for one.
5. fmt/clippy/test green, tests exist, no open blocker → tick the box in
   `PROJECT_CHECKLIST.md` with the commit hash → commit.

**Tree gate (user decision 2026-12-12, rule 10).** An interactive item is not
done until its `docs/ux/<feature>.md` has a **tree schema** section (format in
`docs/arch/semantic-tree.md` §17 and §18) and, once the tree exists for its
surface, a tree snapshot test beside its cell snapshots. Items already in build
on 2026-12-12 finish as specified and get their schema when they are ported.

**Tutorial gate (user decision 2026-11-18).** An interactive item is not done
until its **tutorial checklist** (the last section of its `docs/ux/<feature>.md`,
format in `.claude/agents/ux-engineer.md`) is filled in (`none` is a valid answer,
an empty section is not), the implementation-engineer has built what it asks for
(tutorial steps, first-visit tour, tip, practice task, last-card row) **in the same
item**, the qa-tester has played the new steps by keyboard **and** mouse, and the
tutorial test (a headless run of every step; `docs/ux/tour.md` §18) is green.

**Agent reports:** verdict first, then issues one line each, then hashes and
the gate result — **at most ~300 words**. Long detail belongs in
`docs/qa/ISSUES.md`, the UX docs or commit messages, not in the report.

A panic must never leave the user's terminal broken.
