# HEXE Wiki

**HEXE** — "HTTP EXploitation Engine" — is a terminal-native, keyboard-first (mouse-friendly)
web security testing workbench, free and account-free. Clean-room, FOSS (Apache-2.0), written in
Rust with `ratatui`.

> This wiki documents the whole project: architecture, every subsystem and file, end-to-end
> tutorials, and the design choices behind it. Pages cite source as `path/file.rs:line`.
> Generated 2026-11-15 at `v0.2.0`.

**Authorized use only:** test systems you own or are permitted to test. HEXE respects scope and
confirms before firing tools at a target.

---

## What HEXE is (the three core bets)
1. **The entity graph** — one place where an entire engagement lives; any finding/host/param/request
   pivots to any other. HEXE's identity.
2. **A pluggable, composable scanner** — via *insertion mode* and a plug-and-play
   check/matcher/transmutation framework, not a from-scratch detection engine.
3. **Apprentice** — a local-LLM agent driving HEXE over MCP, caged by code (not by prompt).

Supporting differentiators: self-hosted OAST (**Oracle**), cross-surface **Canary** tracking, a
plaintext/git-friendly engagement format, and a shared send-plan primitive behind Recast + the scanner.

## Current status (v0.2.0)
All three core bets are built, plus the two-tier Apprentice. See [Design Decisions](11-Design-Decisions.md)
and the [roadmap](../roadmap.md). The complete spec lives at [hexe-spec.md](../hexe-spec.md).

---

## Wiki map

### Orientation
- **[Architecture](01-Architecture.md)** — the two-crate split, engine ⟂ TUI, the hard rules, the data model, the input choke point, the engine bridge.
- **[File Index](02-File-Index.md)** — every source file with a one-line purpose, by crate and module.

### Subsystems (`sub/`)
- **[Proxy & capture](sub/proxy.md)** — the intercepting MITM proxy, intercept queue, CONNECT/TLS, WebSockets.
- **[Transaction store](sub/store.md)** — the one SQLite engagement DB (traffic + findings + assets), FTS5, content-addressed blobs, lineage.
- **[Scope, net & certificates](sub/scope-net-cert.md)** — scope rules, the request engine, the local CA.
- **[Scanner](sub/scanner.md)** — insertion mode, the context taxonomy, the 6 matchers, checks (single/sequence), the scan runner & UI.
- **[Oracle / OAST](sub/oracle.md)** — the out-of-band interaction layer (interactsh client; native server planned).
- **[Entity graph](sub/graph.md)** — on-demand node/edge derivation, pivot, reverse enrichment, orchestration-from-node.
- **[Canary](sub/canary.md)** — cross-surface, transmutation-aware token tracking (two-tier Aho-Corasick).
- **[Extensions & plugins](sub/extensions.md)** — the native-trait + Rhai plugin boundary, the Registration registry, the Extensions tab, and the registration surfaces (HTTP handlers, context-menu, passive checks, insertion detectors, matchers).
- **[Apprentice](sub/apprentice.md)** — the MCP server, the read-only + scope-caged tool tiers, the cage, the drawer.
- **[Recast & send plans](sub/recast.md)** — the Repeater equivalent and the shared send-plan primitive.
- **[Ritual](sub/ritual.md)** — the Intruder-style attack tool (payloads, positions, processing).
- **[Transmutations & Cauldron](sub/transmuter.md)** — the transform engine, recipes, the CyberChef-in-the-terminal workbench.
- **[Tools, Target & Services](sub/tools-target.md)** — the external-tool launcher (nmap/ffuf/nxc), Target/Services, jobs, actions, credentials.
- **[Comparer, Logger & Findings](sub/comparer-logger-findings.md)** — diffing, the unified traffic log, the findings stash.
- **[Render](sub/render.md)** — HTML/image/PDF rendering (sandboxed Chromium, hayro PDF, builtin image backends).
- **[TUI shell](sub/tui-shell.md)** — the event loop, Action dispatch, keymap, editor, terminal guard, theming, engine bridge.

### Using HEXE
- **[Tutorials & workflows](10-Tutorials.md)** — capture → pivot; hover → insertion-mode scan; bind tabs → Recast race; create a Canary → inspect reflections; drive the Apprentice scope-caged; import nmap → orchestrate from a host.
- **[Config & keybindings](12-Config-and-Keybindings.md)** — the config files, the no-ALT keymap, the command palette.

### Why it's built this way
- **[Design decisions](11-Design-Decisions.md)** — the load-bearing choices and their rationale (one store, send-plan factoring, payloads-dumb/detection-in-matchers, the Apprentice cage, the witch-theme naming, clean-room OAST, and more).

---

## Related reference docs (outside the wiki)
- [`docs/hexe-spec.md`](../hexe-spec.md) — the design spec (target state).
- [`docs/roadmap.md`](../roadmap.md) — milestones and status.
- [`docs/audit/`](../audit/) — the spec-vs-code audit (repo map, feature inventory, subsystem references, dependency graph).
- [`docs/ux/`](../ux/) — per-feature UX specs.
- [`CLAUDE.md`](../../CLAUDE.md) — the project guide + the full decision log.
