# File Index

Every source file in the workspace, with a one-line purpose, organised by crate → module. This
expands [`docs/audit/repo-map.md`](../audit/repo-map.md) (which stops at module granularity) down to
the file. Files marked _test_ are test-only (`#[cfg(test)]` modules or `tests/` integration files)
and compile out of release builds.

> Purposes are paraphrased from each file's `//!` header. For how the modules fit together, see
> [Architecture](01-Architecture.md); for a subsystem's design, follow the [`sub/`](Home.md#subsystems-sub) pages.

---

## `crates/hexe-core` — the engine

Top-level: `lib.rs` (crate root, declares the modules), `event.rs` (`EngineEvent`, the engine → TUI
event enum), `recorder.rs` (the private per-job ffuf recorder, L11b), `redact.rs` (credential
redaction shared by findings export and job output), `contain.rs` (panic containment for
third-party code on hostile input), `test_clock.rs` (_test_ work-budget clock).

### `actions/` — service/node action model (external-tool runs)
| File | Purpose |
|------|---------|
| `mod.rs` | Service actions (S3): which external tools HEXE offers against a host/service. |
| `def.rs` | `ActionDef` and its `[[actions]]` TOML form, validated. |
| `registry.rs` | `ActionRegistry`: built-in + user actions and the tools they bind. |
| `prepare.rs` | Turn an `ActionDef` + host/service into a vetted command. |
| `template.rs` | Argument templates (one template element = one argv element). |
| `batch.rs` | One action over many services (L10): which may batch. |
| `job.rs` | Bridge from an approved action to the job queue (S4). |
| `replay.rs` | Replay ffuf hits back through HEXE (S5). |
| `scan.rs` | "Scan with nmap…" (L9): built-in nmap scan profiles. |
| `session.rs` | ffuf-with-your-session (L11): `-request` run from history. |
| `example.rs` | "Send example request to Recast" (S5): a `GET /`. |
| `edits.rs` | Per-project remembered command edits (L5). |
| `edit_rules.rs` | What an edited command may not do (L5 denylist). |
| `trust.rs` | "Don't ask again for this action in this project." |
| `trust_store.rs` | Where those answers live: machine-local `<data>/trust/actions.toml`, keyed by project id and path. |
| `wordlists.rs` | Auto-detecting common wordlist locations (L3). |
| `tests.rs`, `tests/creds.rs`, `tests/l5.rs`, `tests/l11.rs`, `tests/qa.rs` | _test_ action registry, creds, L5/L11, S3 injection. |

### `apprentice/` — local-LLM agent (MCP server, engine side)
| File | Purpose |
|------|---------|
| `mod.rs` | The Apprentice (§11): HEXE as a local MCP server for a separate local LLM. |
| `protocol.rs` | Hand-rolled MCP server over JSON-RPC 2.0. |
| `tools.rs` | The read-only MCP tool set and its request/response facade. |
| `tier.rs` | Trust tier (§11.4): which MCP tools are exposed. |
| `cage.rs` | The scope cage: deterministic in-code request-layer gate. |
| `notes.rs` | Quarantined, attributed agent-notes layer. |
| `tests.rs`, `test_support.rs` | _test_ cross-cutting flow; a canned `ApprenticeTools`. |

### `assets/` — hosts/services/scan imports (now tables in the one DB)
| File | Purpose |
|------|---------|
| `mod.rs` | Assets (S1): hosts and services from nmap scans. |
| `model.rs` | The asset model: hosts, names, services, imports. |
| `store.rs` + `store/jobs.rs`, `store/results.rs`, `store/ffuf.rs` | The asset store; the `jobs` table; job results per service; ffuf JSON imports. |
| `gnmap.rs` | nmap grepable output (`-oG`) into `NmapRun`. |
| `smb.rs` | SMB results (S7) from `nxc smb`. |
| `tls.rs` | TLS scan results (S5) from sslscan. |
| `sniff.rs` | Detect what an `Import scan…` file is (nmap XML, gnmap, ffuf…). |
| `batch.rs` | What `Import scan…` imports when handed a glob/dir. |
| `validate.rs` | Strict validation of untrusted scan values (IPs, hosts, ports). |
| `tests.rs`, `tests_l4.rs`, `tests_l8.rs` | _test_ imports, merges, caps, ffuf-by-origin. |

### `canary/` — cross-surface token reflection tracking
`mod.rs` (Canary engine, spec §10) · `index.rs` (single Aho-Corasick automaton over active variants) ·
`config.rs` (`canary.toml` plaintext definitions) · `tests.rs` _test_.

### `cert/` — local MITM certificate authority
`mod.rs` (local CA for TLS interception) · `host.rs` (host normalisation/validation for leaf subjects).

### `compare/` — Scry diff engine
`mod.rs` (word/byte diffs of two raw buffers, H3) · `myers.rs` (linear-space Myers with a work budget) ·
`tests.rs` _test_.

### `creds/` — credentials (S6)
`mod.rs` (store: secrets in OS keychain, references in project) · `backend.rs` (`SecretBackend` trait,
keychain) · `deliver.rs` (0600 job-file / env delivery) · `model.rs` (`CredentialRef`) ·
`secret.rs` (`Secret` in memory) · `store.rs` (`CredStore` references).

### `findings/` — curated reportable vulnerabilities (V1)
| File | Purpose |
|------|---------|
| `mod.rs` | Findings: curated vulns with pinned evidence. |
| `model.rs` | The finding: classification, assets, references, text. |
| `evidence.rs` | Pinned exchanges with highlighted byte ranges and notes. |
| `cvss.rs` | CVSS v4.0: parse, validate, canonicalise, score. |
| `id.rs` | UUIDv7 ids of findings and evidence. |
| `store.rs` | `FindingsStore` (findings tables of the engagement DB). |
| `json.rs` | The `hexe.findings/v1` JSON document. |
| `export.rs` | Markdown/JSON findings export + import (V5). |
| `tests.rs`, `export_tests.rs` | _test_ CRUD/versions/evidence; export escaping. |

### `graph/` — entity graph & pivot (a view, not a store)
| File | Purpose |
|------|---------|
| `mod.rs` | Entity graph (§4): an on-demand pure view over the one store. |
| `derive.rs` | Derive nodes/edges/pivots by querying the store at call time. |
| `node.rs` | Typed derived entities (`Node`/`NodeKind`). |
| `edge.rs` | Typed relations between nodes from the lineage columns. |
| `pivot.rs` | Pivots: stand on a node → every sensible next action. |
| `enrich.rs` | Reverse enrichment: annotate a captured request. |
| `select.rs` | Resolve a request-editor selection to a graph node. |
| `tests.rs` | _test_ node derivation, edges, pivots. |

### `history/` — the one shared traffic store (`hxhi`)
| File | Purpose |
|------|---------|
| `mod.rs` | History: a persistent, searchable log of every recorded exchange. |
| `store.rs` | `HistoryStore`: the SQLite-backed database. |
| `schema.rs` | Pragmas, SQL functions, and the schema migrations (lineage cols, content-addressed blobs, FTS5). |
| `entry.rs` | `NewEntry` rows and metadata derived from their bytes. |
| `query.rs` | Filters, sorting, keyset pagination → SQL. |
| `recorder.rs` | `HistoryRecorder`: batch engine events into transactions. |
| `websocket.rs` | WebSocket message history (B5). |
| `tests.rs`, `tests/qa.rs`, `tests/g1_qa.rs`, `tests/g3_qa.rs` | _test_ store/query/recorder; scope SQL; base id spans. |

### `http/` — raw-bytes HTTP model
| File | Purpose |
|------|---------|
| `mod.rs` | HTTP message model: raw bytes authoritative, fields are views. |
| `message.rs` | The raw-bytes-authoritative `HttpMessage`. |
| `parse.rs` | Lenient, span-exact HTTP/1-style parser. |
| `span.rs` | Byte-offset spans into a raw buffer. |
| `token.rs` | Region/token classification of message offsets. |
| `display.rs` | Display view: byte offsets ↔ (line, display column). |
| `multipart.rs` | Span-exact lenient `multipart/*` parsing. |
| `h2.rs` | HTTP/2 messages as synthesised HTTP/1-style text. |
| `body/mod.rs`, `body/detect.rs`, `body/json.rs`, `body/markup.rs` | Body detection + span-exact structure; content-type sniff; JSON lexer; XML/HTML tag tokenizer. |
| `decode/mod.rs`, `decode/chunked.rs` | Decoded body view (R1): de-chunk then undo content-encoding; chunked parser. |
| `tests.rs`, `qa_tests.rs`, `c5_tests.rs`, `e1_tests.rs`, `body/tests.rs`, `body/qa_tests.rs`, `decode/tests.rs` | _test_ model, span edge cases, round-trip, E1 tokens, bodies, decode bombs. |

### `insertion/` — the shared insertion-point model (rule 7)
`mod.rs` (`InsertionPoint` = byte range + encoding) · `discover.rs` (auto point discovery) ·
`encoding.rs` (context encodings applied to raw payloads) · `tests.rs` _test_.

### `intercept/` — the intercept queue (B3)
`mod.rs` (park requests/responses) · `controller.rs` (`InterceptController` hook + `InterceptHandle`) ·
`rules.rs` (which messages park).

### `jobs/` — background external-tool jobs (S4)
`mod.rs` (jobs run limited and persisted) · `manager.rs` (`JobManager`: queue, limits, lifecycle) ·
`model.rs` (`JobRequest` and listing) · `progress.rs` (live line/progress) · `scrollback.rs` (bounded
newest lines) · `blob.rs` (zstd output blobs) · `redact.rs` (secret masking over output text).

### `matcher/` — the scanner's detection contract (spec §5)
| File | Purpose |
|------|---------|
| `mod.rs` | The matcher engine: evaluate a context → verdict. |
| `ctx.rs` | The context a matcher evaluates over. |
| `expr.rs` | The matcher *expression* (mode/weights) a check references. |
| `verdict.rs` | A matcher's decision. |
| `calibrate.rs` | Calibration (baseline + controls), "mandatory, not optional." |
| `hit.rs` | The store-backed hit record: the shared evidence spine. |
| `util.rs` | Byte helpers (substring search, etc.). |
| `builtins/mod.rs` + `reflect.rs`, `signature.rs`, `time.rs`, `diff.rs`, `anomaly.rs`, `callback.rs` | The six built-in matchers: reflect, signature, time, diff, anomaly, OAST callback. |
| `tests.rs` | _test_ each matcher fires / doesn't. |

### `net/` — upstream client + wire framing
`mod.rs` (network layer) · `client.rs` (the client shared by proxy/Recast/Ritual) · `h1.rs` (byte-exact
HTTP/1.1 framing) · `h2conv.rs` (`HttpMessage` ⇄ HTTP/2 parts) · `io.rs` (byte-stream plumbing) ·
`tls.rs` (rustls on the `ring` provider).

### `oast/` — Oracle / out-of-band interactions
| File | Purpose |
|------|---------|
| `mod.rs` | Oracle/OAST core model. |
| `interaction.rs` | Recorded DNS/HTTP/SMTP interactions. |
| `payload.rs` | Payload ids, generator, injectable `Payload`. |
| `key.rs` | The 32-byte client secret key (scopes + decrypts payloads). |
| `poller.rs` + `poller/tests.rs` | Background client-owning task; _test_. |
| `state.rs` | Persisted client state across restarts. |
| `store.rs` + `store/correlate.rs`, `store/extra.rs` | `OastStore` (K4); Ritual payload correlation; tab notes/hits. |
| `filter.rs` | Interaction filters + client-side drain buffer. |
| `disabled.rs` | The backend used when Oracle is off. |
| `memory.rs` | In-process backend for tests/demos. |
| `interactsh/mod.rs`, `interactsh/crypto.rs`, `interactsh/wire.rs` | The interactsh backend: client, crypto, JSON wire format. |
| `testing.rs` | _test_ in-process mock interactsh (feature `test-support`). |

### `ops/` — Cauldron operations (adapters over Transmuter)
`mod.rs` (byte→byte op engine) · `adapter.rs` (the one `Operation` behind every codec/hash) ·
`args.rs` (strict argument parser) · `find_replace.rs` (plain/regex Find & replace) ·
`json_fmt.rs`/`json_beautify.rs`/`json_minify.rs` (byte-level JSON reformat) · `case.rs`/`upper_case.rs`/`lower_case.rs` ·
`base64_encode.rs`/`base64_decode.rs`, `base32_encode.rs`/`base32_decode.rs`, `hex_encode.rs`/`hex_decode.rs`, `url_encode.rs`/`url_decode.rs`,
`html_encode.rs`/`html_decode.rs`, `unicode.rs`, `hash.rs`, `decompress.rs` (per-op adapters) · `tests.rs` _test_.

### `plugin/` — plugin host (native + Rhai)
`mod.rs` (the small versioned boundary, I1) · `host.rs` (loads plugins, owns handles) ·
`registry.rs` (registry-with-handles + contained hook dispatch, rule 8) · `surface.rs` (registration
surfaces a plugin acts on) · `rhai_bridge.rs` (Rhai scripts through the same boundary) ·
`scanner.rs` (reserved scanner surfaces) · `demo.rs` (built-in demo plugin) · `tests.rs` _test_.

### `project/` — projects, locking, persistence files
`mod.rs` (a project is a directory with `project.toml`) · `manifest.rs` (`project.toml`) ·
`lock.rs` (one process per project, flock) · `recent.rs` (`recent-projects.toml`) ·
`temporary.rs` (throwaway real projects) · `recast_file.rs` (`recast.json`) · `fsutil.rs` (owner-only
file helpers) · `tests.rs` _test_.

### `proxy/` — the intercepting MITM proxy
`mod.rs` (the proxy) · `session.rs` (per-connection HTTP/1.1, CONNECT, TLS) · `h2srv.rs` (HTTP/2 to the
client) · `ws.rs` (WebSocket relay, B5) · `hooks.rs` (intercept/history/scope extension points) ·
`events.rs` (the `EngineEvent`s it emits).

### `recast/` — request replay
| File | Purpose |
|------|---------|
| `mod.rs` | Recast engine: tabs of editable requests + per-tab history. |
| `engine.rs` | Sending tabs: preparation and the exchange. |
| `tab.rs`, `set.rs` | One tab (draft/target/options/history); the ordered tab set. |
| `curl.rs`, `paste.rs`, `shell.rs` | curl ⇄ request; smart paste; shell-word splitting. |
| `redirect.rs` | Redirect following (resolve `Location`). |
| `template.rs` | Send-to-Recast session templates (L7). |
| `persist.rs` | Serde helpers (bytes as base64). |
| `tests.rs`, `qa_tests.rs`, `paste_tests.rs`, `template_tests.rs` | _test_ tabs/send/history/paste; L7 templates. |

### `recipe/` — Cauldron recipes
`mod.rs` (ordered `ops` with enable flags) · `run.rs` (the recipe runner) · `library.rs` (`recipes/`
library + file format) · `share.rs` (`hexe:transmutation:v1:` share string) · `tests.rs` _test_.

### `render/` — response render pipeline (mostly feature-gated)
| File | Purpose |
|------|---------|
| `mod.rs`, `service.rs`, `service/tests.rs` | Render-tab core; `RenderService` pipeline (decode→classify→resolve→render); _test_. |
| `classify.rs`, `charset.rs` | Magic-byte classifier over a decoded body; HTML charset detection. |
| `registry.rs`, `cache.rs` | Which renderers are compiled in + `Choice` resolution; bounded LRU cache. |
| `text.rs` | The `body` renderer (decoded body as text/hex). |
| `html.rs` + `html/forms.rs`, `html/nest.rs`, `html/shield.rs` | `html.text` layout; form controls; nesting pre-pass; keeping hidden chars visible. |
| `image.rs`, `image_source.rs` + `image_source/tests.rs` | Raster image renderer (R3); Chromium image-load policy (R6); _test_. |
| `svg.rs`, `svg_budget.rs` | SVG via resvg; rasterisation work/memory budget. |
| `chromium/mod.rs` + `args.rs`, `bridge.rs`, `host.rs`, `lockdown.rs`, `profile.rs` | `html.chromium` (R5): sandboxed browser, CDP bridge, host task, page lockdown, per-render profile. |
| `pdf/mod.rs` + `render.rs`, `worker.rs`, `sandbox.rs`, `proto.rs`, `extract.rs` | `pdf.hayro` (R7): parent, rasteriser, sandboxed worker, network-namespace command, length-prefixed protocol, text extraction. |
| `pdf_stub.rs` | Feature seam for further PDF engines. |
| `html/tests.rs`, `html/review_tests.rs`, `chromium/tests.rs`, `pdf/tests.rs`, `tests.rs` | _test_ HTML layout/charsets; R4 UX fixes; browser; PDF; settings clamping. |

### `ritual/` — the fuzzer
`mod.rs` (payload sets, attack types, processing) · `attack.rs` (attack types + request plan) ·
`runner.rs` (the attack runner) · `payload.rs` (lazy restartable payload generators) ·
`process.rs` (payload-processing rules) · `grep.rs` (grep-match/extract per response) ·
`oracle.rs` (fresh OAST payload per request, K6) · `record.rs` (batched history recording) ·
`attack/tests.rs` _test_.

### `scanner/` — the check model and runner (spec §6)
| File | Purpose |
|------|---------|
| `mod.rs` | Scanner check model/runner: payloads + recipe + detect over the send primitive. |
| `spec.rs` | The on-disk TOML shape of a check. |
| `check.rs` | The compiled, runnable `Check`. |
| `runner.rs` | `ScanRunner`: the one execution path for `single` and `sequence`. |
| `registry.rs` | `CheckRegistry` the insertion dropdown joins. |
| `outcome.rs`, `error.rs` | What a run produces; load/run errors. |
| `share.rs` | The `hexe:check:v1:` share string. |
| `tests.rs` | _test_ loader/compile. |

### `scope/` — target scope (B6)
`mod.rs` (which URLs/hosts/tool targets are in scope) · `rule.rs` (one rule: protocol×host×port×path) ·
`host.rs` (host normalisation, IP ranges, matchers) · `hooks.rs` (`ScopeHooks` keep out-of-scope
traffic out) · `json.rs` (scope import/export) · `tests.rs`, `g1_tests.rs`, `review_tests.rs` _test_.

### `send/` — the shared send-plan primitive (F2)
`mod.rs` (the primitive, §6/§8) · `plan.rs` (`SendPlan`: axes + four send modes) ·
`engine.rs` (`SendEngine` runs a plan of steps) · `step.rs` (one request + capture→rewrite) ·
`vars.rs` (step variable namespace, `{{name}}`) · `cookies.rs` (cookie jar across steps) ·
`race.rs` (single-packet/last-byte race).

### `sitemap/` — site map as a view over history (G1)
`mod.rs` (history → tree of origins/path segments) · `tests.rs`, `tests/g1_qa.rs` _test_.

### `tools/` — external FOSS tool adapters (§11)
| File | Purpose |
|------|---------|
| `mod.rs` | External tool integration. |
| `registry.rs` | The tool set: built-in adapters + config entries. |
| `nmap.rs`, `ffuf.rs` + `ffuf/raw.rs`, `nxc.rs`, `subfinder.rs`, `sslscan.rs` | Adapters: nmap XML; ffuf JSON (+ raw report rows); NetExec SMB; subfinder; sslscan. |
| `generic.rs` | Config-registered tools (add one without code). |
| `target.rs` | What a tool is pointed at + hosts a scope policy must vet. |
| `policy.rs` | Scope-guard hook: may a tool fire at a host? |
| `retarget.rs` | Args that point a tool off its vetted target. |
| `presence.rs` | Is a tool installed, where, which version? |
| `runner.rs` | Async process runner (line streaming, capture, cancel). |
| `command.rs`, `term.rs`, `discovery.rs`, `error.rs` | Command-as-data with shell quoting; output cleanup; engine-level results; error type. |

### `transmuter/` — byte transforms (`Transform`)
`mod.rs` (encode/decode/hash engine + chains) · `b64.rs`, `b32.rs`, `hex.rs`, `url.rs`, `html.rs`, `unicode.rs`
(codecs) · `jwt.rs` (JWS decode for display) · `compress.rs` (gzip/deflate with cap) · `hash.rs`
(MD5/SHA digests) · `hexdump.rs` (`hexdump -C` view) · `smart.rs` (conservative smart decode).

### `websocket/` — RFC 6455 codec (B5)
`mod.rs` (frame codec + deflate + relay) · `frame.rs` (frame headers: parse/check/encode/mask) ·
`deflate.rs` (`permessage-deflate`, bounded inflater).

---

## `crates/hexe-tui` — the binary `hexe`

Top-level: `main.rs` (entry point), `cli.rs` (argument parsing), `action.rs` (`Action`, the single
input vocabulary), `input.rs` (the choke point: terminal event → at most one `Action`),
`hit.rs` (mouse hit-testing regions), `dialog.rs` (confirm/cancel modal), `menu.rs` (+`menu/tests.rs`,
context menus, E3), `palette.rs` (command palette over `Action::all`), `help.rs` (+`help/tests.rs`,
help overlay), `toast.rs` (transient status messages), `logging.rs` (file logging + crash reports),
`clipboard.rs` (+`clipboard/app_tests.rs`, system clipboard), `external_editor.rs` (+`tests.rs`,
`$EDITOR` round-trip), `onboarding.rs` (+`tests.rs`, first-run walkthrough), `startup.rs`
(+`tests.rs`, startup prompt), `project.rs` / `project_picker.rs` (the open project; the picker overlay).

### `app.rs`
Application state, the `Action` dispatcher and the async event loop (the heart of the binary).

### `engine/` — the W1 wiring layer (UI ↔ core)
| File | Purpose |
|------|---------|
| `mod.rs` | Engine wiring: starts the core subsystems and exposes `EngineHandle`. |
| `notice.rs` | Lightweight `EngineNotice`s and the bounded, coalescing UI channel. |
| `fanout.rs` | The fan-out task: the only reader of the proxy event channel. |
| `recorder.rs` | The live-recorder factory (L11b). |
| `config_writer.rs` | The one config write queue (J5). |
| `actions.rs`, `assets.rs`, `creds.rs`, `findings.rs`, `graph.rs`, `jobs.rs`, `plugins.rs`, `ritual.rs`, `scanner.rs`, `apprentice.rs`, `canary.rs`, `compare.rs`, `render.rs`, `transmute.rs`, `template.rs`, `recast_store.rs`, `scope_file.rs` | Engine side of each `EngineHandle` facet (service actions, assets, creds, findings, graph, jobs, plugins, Ritual, quick-scan, Apprentice Tier 1, canary, Scry jobs, render jobs, Transmuter jobs, L7 templates, `recast.json`, scope file). |
| `actions_tests.rs`, `assets_tests.rs`, `creds_tests.rs`, `findings_tests.rs`, `jobs_tests.rs`, `oast_tests.rs`, `project_tests.rs`, `tests.rs` | _test_ wiring per facet; full proxy/CA/recorder/fan-out rig. |

### `keymap/` — chord → Action bindings
`mod.rs` (per-context keymap) · `chord.rs` (`KeyChord`: canonical key + mods) · `label.rs` (display
labels) · `legacy.rs` (renamed contexts/ids read as aliases).

### `config/` — config loading, schema, in-place edits
`mod.rs` (`config.toml`/`keymap.toml`/`theme.toml`) · `settings.rs` (typed sections) ·
`schema.rs` (the Settings-tool schema, J5) · `keymap.rs` (layering user keymap over built-in) ·
`render.rs` (`[render]` raw section) · `editors.rs` (`[editors]`) · `watch.rs` (hot reload) ·
`edit.rs` (+`edit/tests.rs`, `edit/qa_tests.rs`, in-place `toml_edit` editing, J5) · `tests.rs` _test_.

### `terminal/` — terminal lifecycle + input thread
`terminal.rs` (`TerminalGuard`: raw mode/alt screen/mouse, restore on Drop + panic) ·
`reader.rs` (input on a dedicated thread, QA-251) · `decode.rs` (owned input decoding) ·
`probe.rs` (non-blocking capability probes, A6) · `sgr.rs` (16-colour SGR on the wire) ·
`clamp.rs` (size-clamping backend) · `raw_paste.rs` (non-UTF-8 bracketed paste bytes).

### `editor/` — the hand-rolled byte-exact message editor (C3)
`mod.rs` (the self-contained widget) · `handle.rs` (every `Action` it understands) ·
`render.rs` (pure state → `Buffer`) · `layout.rs` (lines → rows → placed glyphs) ·
`highlight.rs` (read-time syntax runs) · `job.rs` (off-thread highlighting for large bodies) ·
`history.rs` (byte-level undo/redo) · `status.rs` (cursor/caveat/encoding line) ·
`tests.rs`, `qa_tests.rs`, `c5_tests.rs` _test_.

### `render_view/` — the Render view of a response pane (R2)
| File | Purpose |
|------|---------|
| `mod.rs` | The Render view: Raw \| Render chips and the rendered body. |
| `draw.rs` | Drawing the chips and body. |
| `graphics.rs` | Terminal graphics: which pixel protocol. |
| `select.rs` | Text selection over rendered output (E6). |
| `image/mod.rs` + `kitty.rs`, `iterm2.rs`, `sixel.rs`, `halfblocks.rs`, `rimage.rs`, `layer.rs` | Pictures: fitting + backends; builtin kitty/iTerm2/Sixel/half-block encoders; `ratatui-image` backend; the terminal layer for builtin protocols. |
| `tests.rs`, `image/tests.rs`, `tests/html_r4.rs`, `tests/chromium_r5.rs`, `tests/pdf_r7.rs`, `tests/ux_r3.rs` | _test_ pane state, encoders, HTML/Chromium/PDF renders, R3 UX fixes. |

### `theme/` — semantic colour tokens
`mod.rs` (token resolution) · `color.rs` (RGB + 256/16-colour tables) · `palette.rs` (built-in
dark/light) · `styles.rs` (syntax style tokens) · `detect.rs` (variant + colour depth) ·
`file.rs` (`theme.toml` overrides) · `tests.rs` _test_.

### `ui/` — shared chrome (pure render)
`mod.rs` (rendering: pure functions of `AppState`) · `status_bar.rs` · `tab_bar.rs` ·
`overlay.rs` (palette/dialogs/menus) · `menu.rs` (context-menu render) · `help.rs` (help overlay) ·
`onboarding.rs` (+`onboarding/tests.rs`, walkthrough overlay) · `escape.rs` (untrusted-text escape
model) · `hover_tests.rs`, `selection_tests.rs`, `tests.rs` _test_.

### `testkit/` — the UI test harness (A8)
`mod.rs` (one way to drive/observe the UI) · `driver.rs` (`App` through the real input path on
`TestBackend`) · `engine.rs` (`FakeEngine` + `RealEngine` rigs) · `keys.rs` (key scripts →
crossterm events) · `style.rs` (style-aware snapshots) · `cpu.rs` (work-budget clock) · `tests.rs`.
All _test_.

### `apprentice/` (TUI) — the Apprentice drawer (M10)
`mod.rs` (the right-hand drawer) · `actions.rs` (its `Action`s) · `render.rs` (pure render +
hit-test) · `tests.rs` _test_.

### `tools/` — the main tabs (`ToolView`s)
Shared: `mod.rs` (top-level tools + the `ToolView` trait), `deck.rs` (one pane slot of a `PaneSet`),
`border.rs` (bottom-border text), `dashboard.rs` (task progress + event log).

Each tab is a folder with (typically) `mod.rs`, `actions.rs`, `render.rs`, `tests.rs`:

| Tab | Files (beyond the usual mod/actions/render/tests) | Purpose |
|-----|---------|---------|
| `proxy/` | `api.rs`, `table.rs`, `columns.rs`, `filter.rs`, `intercept.rs`, `intercept_render.rs`, `websockets.rs`, `qa_tests.rs`, `intercept_tests.rs`, `websockets_tests.rs` | Intercept queue (B3), HTTP history table (B7), WebSocket history (B5). |
| `recast.rs` | `recast/input.rs`, `recast/render.rs`, `recast/template.rs`, `recast/tests.rs` | Recast (D1–D5): tabs of editable requests sent through the engine. |
| `ritual/` | `form.rs`, `setup.rs`, `results.rs`, `oracle_tests.rs` | Ritual (F2–F5): attack configs, positions, payloads, results. |
| `transmuter/` | `jwt.rs` | Transmuter (G2): stacked transform panels. |
| `oracle/` | `api.rs`, `table.rs`, `text.rs` | Oracle (K5–K7): OAST interactions tab + payload insert. |
| `target/` | see below | Target: site map, services, scope, scans, credentials, graph. |
| `scry/` | — | Scry (H3): two item lists + side-by-side diff. |
| `logger/` | — | Logger (G3): every HTTP request from every tool, searchable. |
| `findings/` | `api.rs`, `detail.rs`, `source.rs`, `transfer.rs` | Findings (V2/V3/V5): record/classify/prove + export/import. |
| `jobs/` | `form.rs`, `notify.rs` | Tools tab: the Jobs panel (S4) + run-a-tool form. |
| `extensions/` | — | Extensions (I2): load/enable/disable/unload plugins. |
| `settings/` | `model.rs`, `keys.rs`, `keys_ui.rs`, `keys_render.rs`, `keys/tests.rs`, `tests/keymap.rs`, `tests/qa.rs`, `tests/wordlists.rs` | Settings (J5) + the keymap editor (J2). |
| `scanner/` | — | Scanner tool (M6): live scan results. |
| `canary/` | — | Canary tool (M7): create tokens, watch reflections. |
| `insertion/` | — | Insertion-reveal mode (M6): the app-level modal overlay. |

**`target/`** is the largest tab. Core: `mod.rs`, `actions.rs`, `render.rs`, `api.rs`, `tree.rs`
(site-map tree view-model), `graph.rs` (Graph view, M9b), `scope.rs`/`change.rs` (scope rules + edits),
`scan.rs`/`run.rs`/`args.rs`/`batch.rs` (nmap scan form; run an action; edit command; batch over
services), `creds.rs` (credentials, S6), `origins.rs`/`url_actions.rs` (ffuf origins; discovered-URL
actions). Services sub-view: `services/mod.rs`, `services/render.rs`, `services/menu.rs`,
`services/text.rs`, `services/urls.rs`, `services/url_render.rs`. Tests (_test_):
`tests.rs`, `tests/g1_*.rs`, `tests/graph_view.rs`, `tests/l1_l4.rs` … `tests/l11.rs`,
`tests/m9c.rs`, `tests/s2.rs` … `tests/s7_ux.rs` (one per checklist milestone).

---

## See also

- **[Home](Home.md)** — the wiki map.
- **[Architecture](01-Architecture.md)** — the two-crate split, the hard rules, the data model, the
  engine bridge.
- The [`sub/`](Home.md#subsystems-sub) pages — each module's design and how its files cooperate.
- Reference: [`docs/audit/repo-map.md`](../audit/repo-map.md) (module-level map) and the
  [`docs/audit/reference/`](../audit/reference/) subsystem lanes.
