# Build Prompt — Terminal-Based Web Security Testing Workbench (Rust/Ratatui)

> Original specification for this project, kept verbatim-in-substance as the
> reference for every checklist item. Section numbers are cited from
> `PROJECT_CHECKLIST.md` and `CLAUDE.md`.

---

## 0. Mission

Build a modern, responsive, good-looking terminal UI (TUI) application in Rust using `ratatui` that is a feature-oriented intercepting-proxy + manual-testing + automated-scanning workbench for web application security testing.

The app is a legitimate penetration-testing / bug-bounty workbench (the same category as other intercepting-proxy security tooling). It is also a launcher and integrator for other FOSS security tools (nmap, ffuf, subfinder, and more), unifying them behind one keyboard- and mouse-driven interface.

A domain reference may exist locally in `docs/reference/` (gitignored, never committed). Use it for domain modeling only, not as code to copy.

## 2. Tech stack

- Rust 2021, stable. `rustfmt` + `clippy` (deny warnings in CI).
- TUI: `ratatui` + `crossterm` (mouse events).
- Async: `tokio` multi-threaded. UI event loop talks to backend via `tokio::sync::mpsc` / `watch`.
- Proxy/MITM: `hyper` (+ `hyper-util`, `http-body-util`) HTTP/1.1 + HTTP/2, `tokio-rustls`, `rcgen` local CA + per-host leaf certs. WebSockets via `tokio-tungstenite`.
- Editing: `tui-textarea` as base; wrap to also shell out to an external editor.
- Highlighting: `syntect` or hand-rolled (justify), plus content sniffing (Content-Type first, then structural).
- Config: `serde` + `toml`; paths via `directories`.
- External tools: `tokio::process::Command`; nmap XML (`quick-xml`/`serde`), ffuf JSON, subfinder JSONL.
- Errors/logging: `thiserror` + `anyhow`; `tracing` + `tracing-subscriber` to a log file (never stdout).
- Persistence: project file (history, repeater tabs, sitemap, scope); `rusqlite` acceptable.
- Testing: `cargo test`, `insta` snapshots of `TestBackend` frames, `proptest`, proxy integration tests against a local echo server.

## 3. Architecture

Hard separation of engine/core and TUI, connected only by typed messages.

```
┌───────────────────────── TUI layer (ratatui) ─────────────────────────┐
│  App state, focus/router, tabs, panes, event loop                      │
│  Input: keyboard + mouse → Action enum (via configurable keymap)       │
│  Render: pure fn(state) -> frame   (snapshot-testable)                 │
└───────────────┬───────────────────────────────▲───────────────────────┘
                │ Action / Command                │ Event / StateUpdate
                ▼                                 │
┌───────────────────────── Engine core (async) ─────────────────────────┐
│  Proxy (MITM, CA, intercept queue)  │  HTTP request engine (send)      │
│  Repeater  │  Intruder  │  Scanner  │  Sitemap  │  Scope  │  Comparer  │
│  Decoder   │  OAST/Collaborator-like client  │  Project persistence    │
│  Tool runner (nmap/ffuf/subfinder/…) with a common adapter trait       │
│  Extension host (plugin API + lifecycle)                               │
└────────────────────────────────────────────────────────────────────────┘
```

- Raw bytes are authoritative for every HTTP message; text is a view; parsed fields computed on demand.
- The Action enum is the choke point for all input; keyboard and mouse both resolve to Actions.
- The engine never blocks the UI thread; long operations stream progress events.

## 4. Tabs

| Tab | Purpose | v1 priority |
|---|---|---|
| Proxy | Intercept, view/edit, forward/drop live HTTP/S + WebSocket traffic; history | P0 |
| Repeater | Edit and re-send single requests, multi-tab, history per tab | P0 |
| Intruder | Injection points, payload sets, result table | P1 |
| Target / Sitemap | Tree of hosts/paths; scope management | P1 |
| Scanner | Passive + active checks producing issues | P2 |
| Decoder / Encoder | URL/base64/hex/HTML/JWT transforms | P1 |
| Comparer | Diff two requests/responses | P2 |
| OAST | Collaborator-like out-of-band client (may start as stub) | P2 |
| Tools | Run & parse nmap / ffuf / subfinder / etc. | P1 |
| Extensions | Load, list, enable/disable, unload plugins | P2 |
| Logger / Event log | All traffic + app events, searchable | P1 |
| Settings | Keymap editor, editor config, proxy/CA config, theme | P0 |

## 5. Master feature checklist

See `PROJECT_CHECKLIST.md` (the living, expanded version).

## 6. Keyboard AND mouse, both first-class

For every interactive element: reachable/operable by keyboard (focus traversal, accelerators, command palette) and by mouse (click to focus, click/drag select, scroll wheel, right-click context menu, draggable splitters, clickable tabs). Mouse resolves through hit-test → Action. The command palette (`ctrl+shift+p`) lists every Action with its binding. Reflow gracefully on resize; never block on I/O. UX engineer signs off each interactive tab.

## 7. Request-aware editor (built-in)

- Regions styled distinctly: start-line, header name, separator, header value, blank line, body.
- Body format highlighting: JSON (keys/strings/numbers/punctuation), HTML/XML (tags/attrs/text), form-urlencoded (name/value/&/=), multipart (boundaries, part headers, part bodies), JS, plain, binary (hex view).
- Read-time, non-destructive highlighting.
- Line numbers, optional word-wrap, position/encoding indicator, injection-point markers overlaid on the syntax layer.

## 8. Configurable external editors

```toml
[editors]
default = "builtin"            # builtin | $EDITOR | explicit command
repeater = "nvim"
intruder = "hx"
body     = "nano"
nvim = "nvim {file}"           # command templates may reference {file}
```

Non-builtin: write buffer to temp file, suspend TUI cleanly, spawn editor, wait, restore TUI, re-read file. Handle not-found, non-zero exit, no-change. Fallback: context → `$EDITOR` → builtin. Document trade-off (external editors lose overlays).

## 9. Keybindings (defaults; all in `keymap.toml`, rebindable per context)

| Action | Default | Context |
|---|---|---|
| Send request | `ctrl+space` | Repeater |
| Repeater history next / prev | `ctrl+shift+.` / `ctrl+shift+,` | Repeater |
| Repeater tab next / prev | `ctrl+.` / `ctrl+,` | Global/Repeater |
| Send selection/request to Repeater | `ctrl+r` | Any message view |
| Switch to Repeater tab | `ctrl+shift+r` | Global |
| Send to Intruder (+ selection → injection point) | `ctrl+i` | Message view w/ selection |
| Toggle intercept | `ctrl+t` | Proxy |
| Forward / Drop | `ctrl+f` / `ctrl+d` | Proxy intercept |
| Command palette | `ctrl+shift+p` | Global |
| Help overlay | `?` | Global |
| Open in external editor | `ctrl+e` | Editable message |
| Search / filter | `/` | Lists & history |
| Quit (confirm) | `ctrl+q` | Global |

Where a terminal can't distinguish a chord, provide a documented alternate shown in the help overlay. Settings screen to rebind interactively; conflict detection; per-context overrides inherit from global; reload without restart.

## 10. QoL interaction

- Token-aware double-click and keyboard "expand selection to token": cookie value → whole value; param name → whole name; param value → whole value; header value → whole value; URL path segment → segment. Triple-click / expand-again → line; again → region.
- Selection reveals quick actions in the status bar.
- Copy as curl / Copy URL / Copy as HTTP request.
- Smart paste: raw HTTP request or curl command into Repeater parses into a request.
- Selection state shared with Actions so `ctrl+i`/`ctrl+r` act on exactly what's highlighted.

## 11. External FOSS tool integration

- `Tool` trait: `command(target, opts) -> Command`, `parse(output) -> ToolResult`, `into_findings(result) -> Vec<Finding>`.
- Adapters: nmap (`-oX -`), ffuf (`-of json`), subfinder (`-oJ`). Extensible via config without code.
- Presence detection + install hints; live stdout streaming; results flow into Sitemap/Scope/Target and can seed Intruder/Scanner.
- Never run against a host unless in scope or confirmed; show the exact command before running.

## 12. Extensibility

Plugins can add a tab, HTTP handler, scan check, context-menu items, message-editor overlay, settings panel, persist state. Registration returns a handle; unload deregisters everything. Native-trait vs scripting decision justified in `ARCHITECTURE.md`. One sample plugin per surface.

## 13. Subagents

`implementation-engineer`, `qa-engineer`, `qa-tester`, `ux-engineer` — see `.claude/agents/`. Workflow / DoD in `CLAUDE.md`.

## 14. Using the domain reference

- Raw bytes are the message; text and fields are views.
- Insertion points = byte-range + encoding rules; shared by Intruder & Scanner; validated non-overlapping.
- OAST: payloads are tokens tied to a client secret; interactions (DNS/HTTP/SMTP) polled and attached to issues.
- Issues: name, detail, remediation, severity (HIGH/MEDIUM/LOW/INFO), confidence (CERTAIN/FIRM/TENTATIVE), evidence pairs, optional interactions.
- Scan checks: passive vs active; per-host / per-request / per-insertion-point; consolidation/dedup.
- Extensions: register → `Registration` handle → deregister on unload; one API object hands out sub-tools.
- Send-to-tool opens a preloaded tab and does not auto-send (except our `ctrl+i` also inserts an injection point).

Clean-room only: no third-party code or obfuscated internals.

## 15. Constraints & non-goals

Apache-2.0. No telemetry. Traffic and CA key stay local and are git-ignored. README states authorized use; app warns before firing tools and respects scope. v1 ships P0/P1 solid first.
