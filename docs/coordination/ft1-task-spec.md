# FT1 — Familiar byte-duplex transport + framing (HEXE side)

> Note (2026-11-30): "qrexec" was dropped from the design — the transport is a stream-agnostic
> byte-duplex and the host is the operator's concern. FT1 was built stream-agnostic, so this is
> a wording fix only; the delivered code is unaffected.

**Task spec for the HEXE `implementation-engineer`.** Written by the coordinator. Build
exactly this, no more. See [`familiar-protocol.md`](familiar-protocol.md) for the contract
and [`COORDINATION.md`](COORDINATION.md) for why.

## Goal

Give HEXE the **server end** of the Familiar wire transport: frame codec + mux + bind
handshake envelope, byte-compatible with the Familiar's already-built client
(`/home/user/HEXE-familiar/crates/transport` and `/crates/bind`). This is the foundation
every later Familiar ticket (T2 tools, T3 spawner, T4 control API) sits on.

**The qube is untrusted.** Every byte HEXE reads here comes from a separate VM that may be
hostile. Parsing must never panic and must bound every length before allocating.

## Reference — read these first (do not copy code; match the wire format)

- `/home/user/HEXE-familiar/crates/transport/src/lib.rs` — frame codec + `Channel` mux.
- `/home/user/HEXE-familiar/crates/bind/src/lib.rs` — `Hello`, `BindContext`, the reply
  envelope, `PROTO_VERSION`.

Match the bytes exactly. HEXE reimplements (the repos share no crate yet); a cross-repo
golden fixture (below) guarantees they stay byte-identical.

## Wire format (authoritative)

- Frame: `len(LE u32, payload only) || tag(u8) || payload[len]`. `MAX_FRAME = 16 MiB`.
  A length over `MAX_FRAME` is **rejected before allocation**.
- Tags: `HANDSHAKE=0x00`, `MCP=0x01`, `API=0x02`, `PROXY=0x03`.
- Handshake (tag `0x00`, before the mux): Familiar sends `Hello{proto_version:u32, token:String}`;
  HEXE replies with the bind reply envelope carrying `BindContext{project:{id,name},
  scope:{targets:[String]}, egress:{mode:String, tags:[String]}, allowed_tools:[String]}`
  (serde). Mirror the Familiar's reply type (ok/err variants) exactly.
- After a successful handshake the same stream halves start the mux; `MCP`/`API`/`PROXY`
  flow as tagged sub-streams.

## Build it (HEXE)

New module in **`hexe-core`** (arch rule 1: core knows nothing about the terminal). Suggested
`crates/hexe-core/src/familiar/` with `mod.rs`, `transport.rs` (frame codec + mux `Channel`),
`bind.rs` (handshake types + server-side handshake fn). Judgment on exact file split is yours.

Deliver four things:

1. **Frame codec** — async `read_frame`/`write_frame` over any `AsyncRead`/`AsyncWrite`;
   `MAX_FRAME` enforced; round-trips the reference bytes.
2. **Mux `Channel`** — splits one duplex into per-tag sub-streams (bounded channels),
   byte-compatible with the Familiar's `Channel::start`. Carries `MCP`/`API`/`PROXY`.
3. **Bind handshake, server side** — read `Hello`, **version-check** (`proto_version`;
   refuse a mismatch, don't guess), produce a `BindContext` via an injected
   **`BindContextProvider` trait** (stub/fixed impl in FT1 — real scope/egress wiring is T3/T5).
4. **Stream-agnostic duplex + a test provider** — the transport takes abstract halves. For
   dev/tests use `tokio::io::duplex` (and/or loopback TCP), the same way the Apprentice
   server already serves "stdio or a loopback socket." **No qrexec syscall / qvchan here.**

## Tests (required — this is a security boundary)

- Round-trip every frame; mux delivers each tag to the right sub-stream.
- **Hostile input never panics:** oversize length prefix (reject), truncated frame
  (`UnexpectedEof`), unknown tag, garbage handshake payload, wrong `proto_version` → typed
  error, never a panic.
- Handshake happy path + version-mismatch refusal.
- **Golden wire fixture:** commit a small hex fixture of canonical frames (a `Hello`, a
  `BindContext` reply, one frame per tag) under `crates/hexe-core/tests/fixtures/`. Add a
  test that asserts HEXE's codec produces/consumes exactly those bytes. Note in the commit
  that the **Familiar repo must adopt the same fixture** (cross-repo conformance — I'll file
  the matching Familiar task).

## Arch rules to honor

- `hexe-core` only; no `ratatui`/`crossterm`. `thiserror` error enum (no `anyhow` in core).
- No `unwrap`/`expect` in non-test code except proven invariants with a comment.
- **No panic on untrusted input.** Bound before alloc.
- All async on tokio; nothing blocks. Public items get a one-line doc; module gets `//!`.
- `cargo fmt` + `cargo clippy --workspace --all-targets -D warnings` + `cargo test` green.

## Explicitly OUT of scope (do not build — later tickets)

- Real host connection (the Familiar listen/accept + HEXE dial) + token validation → **T3**.
- Real `BindContext` from project scope/egress → **T3/T5** (FT1 uses a stub provider).
- MCP tool surface / Tier-3 tools → **T2**. Control/read API semantics → **T4**.
- Familiar TUI tab → gated on T4.

## Housekeeping

- Work in your own worktree. **Do not push, do not merge to main** (push freeze until
  2026-12-01). Commit on your worktree branch.
- Conventional Commits referencing `[FT1]`. End messages with the Co-Authored-By trailer.
- Add an `FT1` line to `PROJECT_CHECKLIST.md` under a new "Familiar" section.
- Report back ≤300 words: verdict, what you built, test results, anything that forced a
  deviation from this spec.

## Definition of done

fmt/clippy/test green · hostile-input tests exist and pass · golden fixture committed ·
no panic path on qube input · scope boundary respected (stub provider only) · checklist line
added · reported to the coordinator.
