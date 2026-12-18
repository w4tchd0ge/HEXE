# Contributing to HEXE

Thanks for helping build HEXE. This file covers the build and test commands,
the gate every change must pass, and the project's commit conventions. Read
[`CLAUDE.md`](CLAUDE.md) for the full contributor guide and the architecture
rules, and [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for why the codebase
is shaped the way it is.

## Authorized use

HEXE is a tool for testing systems you own or are permitted to test. Do not
add features, defaults or sample payloads that encourage unauthorized use,
and never commit captured traffic, project files, real targets or CA private
keys.

## Prerequisites

- Rust **1.88** or newer (the MSRV). `rustup toolchain install 1.88.0`.
- A C compiler and `pkg-config` (the bundled SQLite is compiled by `cc`).
- Optional external tools for the features that drive them: `nmap`, `ffuf`,
  `subfinder`, `nxc` (NetExec), `sslscan`, `swaks`. HEXE detects their
  presence and shows install hints when they are missing.

## Build

```sh
cargo build --workspace          # debug build of both crates
cargo build --release            # the fast binary used in practice
cargo run -- --help             # run the TUI
```

Optional cargo features (all off by default except `native-clipboard`):

```sh
cargo build --features render-ratatui-image   # needs Rust >= 1.90
cargo build --features render-chromium        # sandboxed Chromium HTML render
```

## The gate (run before every commit)

All three must be green:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`clippy` runs with `-D warnings`, so a warning fails the build. The
workspace also forbids `unsafe_code` and warns on `unwrap`/`expect`/`dbg!`/
`todo!`. Keep the default feature set green; if you touch a feature-gated
path, build and test it with that feature too.

CI also runs `sh scripts/check-names.sh`: no file in the repository (code,
UI text, README, man page, wiki, docs, internal notes) may name another
proxy product. Describe what HEXE does, with no comparison. The script's
header lists the few exempt files (its own word list, `Cargo.lock`, license
texts).

### Coding conventions

- No `unwrap()`/`expect()` in non-test code except for a proven invariant
  with a comment saying why. **No panics on untrusted input** — traffic,
  files and tool output are all hostile.
- `thiserror` error enums in `hexe-core`; `anyhow` only in the binary.
- Public items get a one-line doc comment; modules get a `//!` header.
- Tests live next to the code (`#[cfg(test)] mod tests`); integration tests
  go in `crates/*/tests/`. Add `insta` snapshot tests for any new rendered
  surface and integration tests for engine behaviour that crosses sockets or
  processes. **Every bug fix ships with a regression test.**
- Match the surrounding style, naming and comment density.

### Agent build hygiene

Automated contributors build in their own worktree `target/` with
`CARGO_INCREMENTAL=0` and `CARGO_BUILD_JOBS` capped (shared target dirs gave
stale artifacts, and the dev box is memory-constrained — exit code 137 is an
OOM kill, so rerun rather than treating it as a test failure). Prune build
dirs when you are done; never build under `/tmp`.

## Testing aids (hidden environment switches)

A few environment variables exist only to drive tests and prove safety
properties. They are read once at startup and are not part of the public
interface — do not rely on them in normal use.

| Variable | Effect | Used by |
|---|---|---|
| `HEXE_TEST_PANIC=1` | Panic on the UI thread right after the first frame. Proves the panic hook restores the terminal (rule 6) and leaves a clean crash report. | `crates/hexe-tui/tests/pty_lifecycle.rs`, `pty_logging.rs` |
| `HEXE_TEST_TASK_PANIC=1` | Panic inside a spawned tokio task after the first frame. Proves the UI notices a dead background task, quits and exits non-zero without wedging the terminal. | `crates/hexe-tui/tests/pty_lifecycle.rs` |
| `HEXE_TEST_SETUP_FAIL=1` | Force terminal setup to fail, to exercise the error path before the alt screen is entered. | pty tests |
| `HEXE_TEST_ENGINE_DELAY_MS=N` | Hold the engine startup for N ms, to test the "engine starting" UI. | pty tests |
| `HEXE_TEST_PROBE_CAP_MS=N` | Shorten the terminal capability probe's deadline (capped). | pty tests |

When adding a safety property that can only be observed by making the running
app misbehave on purpose, prefer this pattern — a `HEXE_TEST_*` switch read
once at a well-defined point, documented here and in a comment at the read
site — over test-only code paths threaded through the app.

## Commits

Use [Conventional Commits](https://www.conventionalcommits.org/) and
reference the checklist item ID from `PROJECT_CHECKLIST.md`:

```
feat(recast): per-tab send history [D3]
fix(proxy): stop CONNECT leak on upstream reset [B2]
docs: README, ARCHITECTURE, CONTRIBUTING, EXTENSIONS for launch [J4]
```

Types: `feat`, `fix`, `refactor`, `test`, `docs`, `chore`. Commit
atomically — one logical change per commit. End each commit message with the
`Co-Authored-By` trailer used in the project's history.

Tick a checklist box in the commit that finishes the item, once it meets the
Definition of done below.

## Definition of done

An item in `PROJECT_CHECKLIST.md` is done when it meets these criteria,
checked once on the finished work (the full list is in `CLAUDE.md`):

1. The commit gate is green (`sh .claude/skills/gate/gate.sh`: names, `fmt`,
   `clippy -D warnings`, tests), the same commands CI runs.
2. The item's acceptance criteria and its spec are met.
3. New behaviour has tests; every bug fix has a regression test.
4. Interactive items: the UX doc has a tree schema and a filled-in tutorial
   checklist, what that checklist asks for is built, and the tree snapshot
   and tutorial tests are green.
5. The real app has been run by keyboard **and** mouse over what changed.
6. No open blocker for the item in `docs/qa/ISSUES.md`.

A panic must never leave the user's terminal broken.
