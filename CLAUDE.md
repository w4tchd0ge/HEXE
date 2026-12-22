# HEXE — project guide for Claude Code and subagents

**HEXE** ("HTTP EXploitation Engine"; binary and crates `hexe`) is a clean-room, FOSS (Apache-2.0) terminal workbench for
web application security testing: intercepting MITM proxy, Recast, Ritual,
Target/Sitemap, Scanner, Transmuter (encode/decode), Scry, Oracle (OAST), Logger,
and a launcher for external FOSS tools (nmap, ffuf, subfinder, …). It is a feature-oriented
terminal web-security workbench built in Rust with `ratatui`.

Authorized use only: testing systems you own or are permitted to test. The app
respects scope and confirms before firing tools at a target.

**Read what the item needs.** For a checklist item that is its entry in
`PROJECT_CHECKLIST.md`, the spec sections it cites (`docs/BUILD_PROMPT.md`,
`docs/ux/<feature>.md`, `docs/arch/…`), the `docs/design/decisions.md` lines for
its ID and the modules it touches, and open issues for its area in
`docs/qa/ISSUES.md`. When it touches a web-security domain concept, the
local-only reference in `docs/reference/` (gitignored, may be absent) helps with
domain modelling; never copy code from it (HEXE is clean-room). For an
interactive surface, load the `hexe-tui-design` skill.

## Repository layout

```
crates/
  hexe-core/   engine: HTTP message model, proxy, CA, request engine, intercept
                queue, history, scope, recast/ritual/scanner engines,
                transmuter (byte transforms), tool runner, extension host,
                persistence. Does not depend on ratatui/crossterm (rule 1).
  hexe-tui/    the binary `hexe`: event loop, Action enum, keymap, hit-testing,
                state, rendering, theming, config loading.
docs/           ARCHITECTURE/CONFIG/KEYBINDINGS/…, reference/, ux/ (UX specs),
                design/decisions.md (decision log), harness/ (process notes)
.claude/        agents/ (optional helpers), skills/, hooks/, settings.json
```

## Architecture rules

These hold for every change. A design that needs to break one is a decision for
the user, not a local call.

1. **Engine ⟂ TUI.** `hexe-core` knows nothing about the terminal, so the engine
   can be driven by tests, the Apprentice MCP server and the TUI alike, and the
   crate split enforces it at compile time. The TUI drives the engine through a
   cloneable `EngineHandle` (typed async method calls returning request ids, plus
   sync accessors); the engine streams back `EngineEvent`s (core), coalesced into
   a bounded `EngineNotice` channel the UI polls (never raw bodies). There is no
   `Command` enum; `EngineHandle` is the boundary (decision 2026-11-14). The
   Apprentice MCP server binds to the same `EngineHandle` through a thin
   request/response facade, so the agent and the TUI call one method API.
2. **Raw bytes are authoritative** for every HTTP message (`HttpMessage`), because
   a security tool has to show and send exactly what was on the wire. Displayed
   text is a view; parsed fields (start-line, headers, cookies, params, body) are
   computed on demand and carry byte-offset spans back into the raw buffer, so
   selections and insertion points map back byte-exact. Highlighting is read-time
   and never mutates bytes.
3. **`Action` is the single input choke point.** Keyboard → keymap → `Action`;
   mouse → hit-test → `Action`. Feature code handles `Action`s, not raw
   `KeyEvent`/`MouseEvent`, so keyboard, mouse, palette, help and rebinding stay
   in step. Every Action is listed in the command palette with its live binding.
4. **Rendering is a pure function of state** (`fn render(&AppState, &mut Frame)`)
   so it is snapshot-testable with `ratatui::backend::TestBackend` + `insta`.
   Rendering records hit-test regions; it performs no I/O.
5. **Don't block the UI thread.** Network, disk, subprocesses and scans run async
   on tokio and stream progress back as `EngineEvent`s, so the UI stays
   responsive under a flood of proxied traffic.
6. **The terminal is always restorable.** Raw mode / alt screen / mouse capture
   are owned by a guard that restores on `Drop` and in the panic hook; a panic
   must never leave the user's shell broken.
7. **One insertion-point model** (byte range + encoding) shared by Ritual and
   Scanner, so both place payloads identically; ranges are validated
   non-overlapping because overlapping ranges would corrupt the request.
8. **Registry-with-handles** for extensions: every registration returns a
   `Registration` handle that deregisters; unload drops them all, so a removed
   plugin leaves no hook behind.
9. **Send-to-tool never auto-sends.** Send to Recast/Ritual opens a preloaded
   tab, so the user sees and confirms before anything touches a target.
   Exception: `Ctrl+I` also adds the current selection as an injection point.
10. **The semantic tree is the UI's one source of truth** (user decision D13,
    2026-12-12; spec `docs/arch/semantic-tree.md`), so the renderer, agents,
    plugins and help all see the same nodes and actions. Each frame a tree of
    nodes (stable id from domain ids, role, label, state, actions, children) is
    built from `AppState`; the renderer draws from the tree and a layout, the
    export adapter publishes it, and one dispatcher resolves keys, mouse, palette,
    agents and plugins to an `Action` on a node (rule 3 stays). New features
    follow it: the UX spec carries a tree schema (nodes, roles, keys, which
    actions on which node, what is target-controlled text) next to its layout,
    and once the tree code for its surface exists (Phase ST) it is built as a tree
    builder plus role renderers — no new `HitTarget` kinds, no render path that
    reads `AppState` directly, no private focus enum, no action an agent or the
    help overlay cannot see on a node. Text a target or a plugin wrote is marked
    untrusted; nothing that sends traffic or changes scope is reachable through
    the tree's agent surface.
11. **One shell: the lens shell.** The classic shell was removed (ST0, merged
    2026-12-13); new work gets no classic layout, snapshot, capture or spec
    section. A shell is only a navigation subtree plus a layout over the same
    tree (a minimal "hacker's" shell is planned), so no feature may depend on a
    piece of chrome existing: whatever a bar or button offers is also a node
    action.
12. **Behaviour belongs to the role, not the feature** (user approval
    2026-12-20). Before wiring behaviour into a feature, check whether a role
    or `FieldKind` already exists for it, and put it there, so every field of
    that kind gets it, agents and help see it on the node, and a missing case
    shows up in a test instead of in a playtest. A path input is a
    `Field(Path)` and completes on Tab because of its role; the tree
    vocabulary test fails on one that is not.

## Tech stack

Rust 2021, stable. `ratatui` + `crossterm` (mouse capture), `tokio`, `hyper` 1.x
+ `hyper-util` + `http-body-util`, `tokio-rustls`/`rustls`, `rcgen`,
`tokio-tungstenite`, `tui-textarea` (wrapped), `serde` + `toml`, `directories`,
`quick-xml`, `serde_json`, `thiserror` (core) + `anyhow` (bin), `tracing` +
`tracing-subscriber` + `tracing-appender` (log file only, never stdout, which
belongs to the TUI), `rusqlite` (history/search), `insta`, `proptest`.

Decisions & substitutions: the log of every dependency choice, substitution and
user decision lives in `docs/design/decisions.md` (one line each). They are
binding until the user changes them, so grep it for the item's ID and the
modules and crates you touch before building. Append new decisions there, not
here. Before adding or upgrading a crate, vet it (the `dep-vetter` agent does
this well): MSRV 1.88, licence, native code, side effects.

One exception kept here at the user's request (2026-12-20):
- Screen-reader export (ST4, user decision 2026-12-17): AT-SPI goes through
  `molerat` `=0.1.0`, an optional dependency behind the off-by-default `a11y`
  feature, with only its `atspi` feature (never `mcp`, which needs Rust 1.93).
  It is published with `publish()`, not `update()` (`update()` drops action
  requests), on its own `hexe-a11y` thread, and the panic hook contains its
  D-Bus panics. The user's decision overrides the dep-vetter's 2026-12-15
  rejection. Full entry in `docs/design/decisions.md` ("Export adapter
  dependency").

## Build environment and resources

- The dev box shares about 19 GB of RAM between parallel sessions.
  `.claude/settings.json` sets `CARGO_INCREMENTAL=0` and `CARGO_BUILD_JOBS=2`;
  on this machine also prefix cargo and cargo-running scripts with
  `/home/user/.local/bin/hexe-slot` when it exists (a build limiter; waiting for
  a slot is normal). Exit 137 is an OOM kill: rerun, it is not a test failure.
- `/gate` (`.claude/skills/gate/gate.sh`) is the commit gate and matches CI. A
  full run takes 10–25 minutes: start it once in the background and wait for the
  notification; don't poll it, and don't rerun a green gate on an unchanged tree.
- Before a large build, read the coordinator's `NOTICE.md`
  (`/home/user/HEXE/.claude/worktrees/coordinator/.coordination/NOTICE.md`); if it
  says pause, commit and pause.
- A hook runs rustfmt on each edited `.rs` file, so formatting is rarely the
  reason a gate fails.
- There is no token or time race on an item: take what doing it well needs, and
  spend it on the work, not on re-checking finished steps. Disk is shared too:
  delete your worktree's `target/` when the branch is finished.
- **Harness problems** (a missing file, a broken or silently failing tool, a hook
  or script that misbehaves, an environment surprise): add one dated line to
  `docs/harness/REPORTS.md` and carry on if you can.

## Coding conventions

- `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` are green before a commit; `/gate` runs all three
  the way CI does.
- No `unwrap()`/`expect()` in non-test code except for proven invariants with a
  comment saying why, and no panics on untrusted input (traffic, files, tool
  output): HEXE reads hostile data by design.
- `thiserror` error enums in `hexe-core` (callers match on them); `anyhow` only
  in the binary.
- Give public items a one-line doc comment and modules a `//!` header (they are
  how the next reader finds their way); otherwise match the surrounding code's
  comment density, naming and idiom.
- Tests live next to code (`#[cfg(test)] mod tests`); integration tests in
  `crates/*/tests/`. New behaviour gets tests and every bug fix a regression
  test, so the fix stays fixed. Rendered surfaces get `insta` snapshots through
  the testkit driver; parsers of untrusted input get `proptest`; engine
  behaviour across sockets or processes gets an integration test against an
  in-process local server (no external network).
- Conventional Commits (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`, `chore:`),
  referencing the checklist ID, e.g. `feat(proxy): intercept queue [B3]`.
  End commit messages with the Co-Authored-By trailer used in history.
- Never commit captured traffic, project files or CA private keys; they are
  user data and secrets.
- Text or code from outside (a pasted design, a spec, another repository) goes in
  only with a named source and a licence that fits Apache-2.0, recorded in
  `THIRD_PARTY_NOTICES.md`. If a document says "verbatim", "byte for byte" or
  "from the source design" without naming its source, ask the user first: AGPL
  prompt texts reached a public release that way (user decision 2026-12-22).

## Keybinding philosophy

- Defaults are short mnemonic chords for the most frequent actions (`ctrl+space` cast, `ctrl+r` → Recast,
  `ctrl+i` → Ritual, `ctrl+t` intercept toggle, `ctrl+space`/`ctrl+d` forward/drop in intercept, `ctrl+f` find everywhere).
  New default chords are the user's call: specs name actions with `{action.id}`
  placeholders and put suggestions in `docs/ux/keybindings.md` §3.11.
- Every binding lives in `keymap.toml`, per context (`global`, `proxy`,
  `recast`, `ritual`, `editor`, `list`, …); contexts inherit from `global`.
- Terminals can't distinguish some chords (e.g. `ctrl+.`, `ctrl+shift+,`,
  `ctrl+i` == Tab in legacy mode). We enable the kitty keyboard protocol when
  available (`PushKeyboardEnhancementFlags`) and ship documented alternates
  (e.g. `alt+.`/`alt+,`) shown in the help overlay and command palette.
- Discoverability: `?` help overlay and `ctrl+shift+p` palette are generated
  from the live keymap; the status bar shows contextual quick actions.

## Definition of done (per checklist item)

Goal: each item lands correct, tested and usable, for as few tokens as that
takes. One owner (the main session, or one agent it starts for the item) builds
the item to completion and checks it once, when it is finished, against these
criteria (harness decision 2026-12-13, `docs/design/decisions.md`):

1. **`/gate` is GREEN** on the final commit. Quote its verdict and `test totals`
   lines. For items that change the UI, `scripts/capture-ui.sh --check` is green
   too (the coordinator runs it at hand-over).
2. **The item's acceptance criteria** in `PROJECT_CHECKLIST.md` and its spec are
   met; anything deliberately left out is a follow-up line in the checklist.
3. **New behaviour has tests; every bug fix has a regression test.**
4. **Interactive items** (product criteria, kept from the user's decisions of
   2026-11-18 and 2026-12-12):
   - *Tree gate:* `docs/ux/<feature>.md` has a tree schema section (format in
     `docs/arch/semantic-tree.md`) and, once the tree exists for its surface, a
     tree snapshot test beside its cell snapshots. Items already in build on
     2026-12-12 get their schema when they are ported.
   - *Tutorial gate:* the tutorial checklist (last section of
     `docs/ux/<feature>.md`, template in the `hexe-tui-design` skill §14) is
     filled in (`none` is a valid answer, an empty section is not), what it asks
     for (tutorial steps, first-visit tour, tip, practice task, last-card row) is
     built in the same item, and the tutorial test
     (`crates/hexe-tui/src/tutorial/headless_tests.rs`, `docs/ux/tour.md` §18)
     is green.
5. **The real app has been run once** by keyboard and mouse over what the item
   changed, including any new tutorial steps (the `drive-the-tui` skill has the
   tmux and mouse recipes). Problems found go to `docs/qa/ISSUES.md`.
6. **No open blocker** for the item in `docs/qa/ISSUES.md`.

Then tick the item in `PROJECT_CHECKLIST.md` with the commit hash and commit.
If a check fails, fix that specific failure and check again; after two retry
rounds that still fail, stop and report to the user what is failing and why.

**When delegating is worth it** (never required; split work by the context each
part needs, not by role):
- a fresh-eyes review of a risky diff: the proxy, TLS/CA, parsers of untrusted
  input, scope and tool-firing paths, the Apprentice cage. Give the reviewer the
  diff and the item's spec, not your conclusions; ask for correctness, panics on
  untrusted input, UI-thread blocking, rule 1/rule 6 breaks and missing tests.
- real-app play testing, whose tmux output would flood your context (a general
  agent with the `drive-the-tui` skill, or `playtester`/`chaos-playtester` for a
  whole-app pass).
- independent items in parallel, each in its own worktree.
- crate vetting (`dep-vetter`).

**Agent reports:** verdict first, then issues one line each, then hashes and
the gate result, at most ~300 words, so the caller's context stays small. Long
detail belongs in `docs/qa/ISSUES.md`, the UX docs or commit messages.
