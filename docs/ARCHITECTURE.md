# Architecture

This document describes how HEXE is put together and the hard rules that keep
it that way. It is the public-facing companion to the "Architecture rules"
section of [`CLAUDE.md`](../CLAUDE.md); where they disagree, `CLAUDE.md` wins.

## Two crates

HEXE is a Cargo workspace of two crates, and the split is enforced at compile
time:

```
crates/
  hexe-core/   the engine. HTTP message model, MITM proxy + CA, request
               engine, intercept queue, history, scope, Recast/Ritual/scanner
               engines, Transmuter byte transforms, OAST client, tool runner,
               jobs, findings, render engine, project/persistence.
               MUST NOT depend on ratatui or crossterm.
  hexe-tui/    the binary `hexe`. Event loop, the Action enum, keymap and
               hit-testing, app state, rendering, theming, config loading,
               the external-editor bridge, onboarding.
```

`hexe-core` knows nothing about terminals, drawing or input. `hexe-tui`
knows nothing about sockets, TLS or SQLite. They meet only at a typed
message boundary. Keeping the engine terminal-free means its logic is
testable headless and could, in principle, back a different front end.

## The hard rules

These nine rules are non-negotiable. Every change is reviewed against them.

1. **Engine ⟂ TUI.** The TUI talks to the engine only through typed
   messages: `Command` (TUI → engine, over a `tokio::sync::mpsc`) and
   `EngineEvent` / `EngineNotice` (engine → TUI, over `mpsc`/`watch`). No
   shared mutable state, no back-channel. Long-running work is driven by
   request-id calls on an `EngineHandle` whose results stream back as events.

2. **Raw bytes are authoritative.** Every HTTP message (`HttpMessage`) is a
   raw byte buffer. The displayed text is a *view*; parsed fields
   (start-line, headers, cookies, params, body) are computed on demand and
   carry **byte-offset spans** back into the raw buffer. Highlighting is a
   read-time concern and never mutates bytes. This is what makes
   token-aware selection and injection-point overlays span-exact.

3. **`Action` is the single input choke point.** Keyboard events go through
   the keymap to an `Action`; mouse events go through hit-testing to an
   `Action`. Feature code handles `Action`s and *never* matches raw
   `KeyEvent`/`MouseEvent`. Every Action appears in the command palette with
   its live binding.

4. **Rendering is a pure function of state.** `render(&AppState, &mut Frame)`
   has no I/O and no side effects beyond recording hit-test regions, so it is
   snapshot-tested with `ratatui::backend::TestBackend` + `insta`. State that
   rendering needs (hover target, scroll offset) is computed from Actions,
   not during draw.

5. **Never block the UI thread.** Network, disk, subprocesses and scans all
   run async on tokio (SQLite on `spawn_blocking`); progress streams back as
   events. The draw loop must stay responsive while work is pending.

6. **The terminal is always restorable.** Raw mode, the alternate screen and
   mouse capture are owned by a guard that restores them on `Drop` *and* from
   the panic hook. A panic must never leave the user's terminal broken.

7. **One insertion-point model.** Byte range + encoding, validated
   non-overlapping and in `[0, len]`. Ritual and the (planned) scanner share
   it; nobody forks it.

8. **Registry-with-handles for extensions.** Every registration returns a
   `Registration` handle that deregisters on drop; unloading a plugin drops
   all of its handles. See [EXTENSIONS.md](EXTENSIONS.md).

9. **Send-to-tool never auto-sends.** "Send to Recast/Ritual" opens a
   preloaded tab; it does not fire a request. The one documented extra is
   `Ctrl+I`, which also adds the current selection as an injection point.

## Data flow

A request typed in Recast and sent is a good end-to-end example:

```
key/mouse ──▶ keymap / hit-test ──▶ Action::Recast(Cast)
   │                                      │
   │                        AppState updates (pure)
   │                                      │
   └── hexe-tui ─ Command::RecastSend ──▶ hexe-core request engine (tokio)
                                          │  (scope checked, TLS, timing)
            EngineEvent::RecastResult ◀───┘
                    │
            AppState updates ──▶ render(&state) ──▶ frame + hit map
```

The proxy, intercept queue, jobs, OAST poller and render service all follow
the same shape: a `Command` or `EngineHandle` call in, a stream of
`EngineEvent`/`EngineNotice` out, work on tokio, bytes to SQLite off the
draw loop.

## Persistence

State lives under the platform state directory (`~/.local/state/hexe/` on
Linux), inside a **project** directory with a `project.toml` manifest and a
lock file. History is a `rusqlite` (bundled SQLite) database. Since schema v9
it is a *piece store*: each message is a recipe, a list of shared,
content-addressed pieces (one per header line, the body cut into chunks of a
few KiB), so repeated headers and bodies are stored once; body pieces are
compressed with zstd by a background packer after the insert. FTS5 trigram
indexes over URL/host and over the distinct header lines give substring
search; body search scans each distinct piece once. Raw bytes stay
authoritative: a read reassembles exactly the bytes that were recorded. A
file from an older build is upgraded once on open, after a copy is kept
beside it (`history.sqlite.pre-pieces`); see
[`design/piece-store.md`](design/piece-store.md). Findings, assets
(nmap/service data) and jobs live in the same project database. The CA root key never
leaves the config/state tree and is never committed.

## Decisions of record

Design decisions and the reasons for them are logged one line at a time in
the "Decisions & substitutions" list in [`CLAUDE.md`](../CLAUDE.md) (e.g. why
highlighting is hand-rolled over byte spans rather than `syntect`, why the
WebSocket codec is hand-rolled, why the OAST layer is clean-room). Larger
design notes live in [`docs/design/`](design/).

## Plugins (I1 decision)

HEXE's plugin boundary is **a native Rust trait API as the base plus
[Rhai](https://rhai.rs) as the sandboxed scripting bridge** (user decision,
2026-11-10). Rhai is pure Rust, sandboxed by default, and runs under an
operation/time budget; Lua was rejected because it vendors C, and WASM was
deferred as heavier and aimed at later third-party distribution.

- Registration surfaces reuse the `Registration`-handle registry (rule 8).
- Plugins act on the **core model** — raw bytes, parsed fields, `findings` —
  and only *declare* UI surfaces, so the engine ⟂ TUI boundary (rule 1)
  holds even for extensions.
- Hook panics are **contained** and never trip the terminal-restore panic
  hook (rule 6).
- **Scanner checks and oracles are registration surfaces** on the same
  boundary, so built-in and third-party checks/oracles load the same way.

The engine-side boundary is **built (I1)** in `hexe_core::plugin`: the
`Plugin` trait and lifecycle (`PluginHost::load` → `register` → handles dropped
on `unload`), the `PluginRegistry` (rule 8), the Rhai bridge with its
operation/time `Budget`, the three launch surfaces (HTTP handler, context-menu
contributor, passive check) and a built-in demo plugin (native + Rhai). The
boundary is versioned by a dedicated `plugin::API_VERSION` (`1.0`), independent
of the crate semver and bumped only on boundary changes; an incompatible plugin
is refused at load. The scanner **matcher** surface (`matcher::Matcher`, the flat
6-matcher model, M4) is **built** and registers through
`PluginRegistry::register_matcher`; the active-check (`CheckMeta`) surface stays
**reserved** (metadata only) until the M5/M6 scan runner. The Extensions tab (load/list/enable/disable/unload) is **I2**,
not built. The scanner side of the boundary — the `Check`/detector traits, the
verdict model, and how they register — is worked out in detail in
[`docs/design/scanner.md`](design/scanner.md); review it before building. The
user-facing plugin model (lifecycle, script shape, what is built vs reserved)
is in [EXTENSIONS.md](EXTENSIONS.md).
