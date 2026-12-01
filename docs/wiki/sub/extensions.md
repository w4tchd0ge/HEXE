# Extensions & plugins

> HEXE is extensible on **one small, versioned boundary**: a plugin — native Rust or a
> sandboxed Rhai script — acts on the core model (raw bytes, parsed fields, `findings`) and
> only *declares* UI surfaces back to the TUI. The same boundary carries HTTP handlers,
> context-menu items, passive checks **and** the scanner's own insertion detectors and
> matchers, so a built-in check and a third-party one load the exact same way.

Spec/design: `docs/EXTENSIONS.md`, `docs/design/scanner.md`, CLAUDE.md "Plugins (I1)".
Engine: `crates/hexe-core/src/plugin/{mod,host,registry,surface,scanner,rhai_bridge,demo}.rs`
and `src/contain.rs`. UI: `crates/hexe-tui/src/tools/extensions/` + `src/engine/plugins.rs`.

---

## Purpose

The extension model is **a native Rust trait API as the base, plus [Rhai](https://rhai.rs)
as a sandboxed scripting bridge** (decided 2026-11-10, built in I1; `plugin/mod.rs:1`). The
two front ends produce plugins that are **indistinguishable to the engine**: a Rhai script
registers through the same `Registrar` a native plugin does. A plugin reads
`HttpMessage` bytes and byte-span fields, can emit byte-range annotations, finding drafts
and context-menu items, and can plug into the scanner — but it never draws, never touches
the terminal, and never receives a `net`/`oast`/filesystem handle, so it cannot bypass
scope, rate limits or the request budget. This holds the whole-crate rules for extensions:
engine ⟂ TUI (rule 1), raw bytes authoritative (rule 2), registry-with-handles (rule 8).

## How it works

### The `Plugin` trait and the host lifecycle

A plugin is the object-safe `Plugin` trait (`plugin/mod.rs:186`): `meta() -> PluginMeta`
(`:188`), an optional `source()` (native vs Rhai), and `register(&Registrar)` (`:199`), its
one-time setup. `PluginHost` (`host.rs:104`) drives the lifecycle over one shared registry:

- **`load`** (`host.rs:135`) — version-check → contained `register` → keep the handles the
  plugin produced. A duplicate id or incompatible version is refused *before* any handler is
  registered; a panic inside `register` is contained and surfaced, never fatal.
- **`enable`** (`host.rs:188`) — clears a fault and, if the handlers were dropped,
  re-registers them live.
- **`disable`** (`host.rs:218`) — drops the plugin's `Registration` handles so its hooks
  stop dispatching, keeping the plugin loaded so `enable` can re-register it.
- **`unload`** (`host.rs:175`) — drops *everything*; no lingering callbacks.

`PluginState` (`host.rs:25`) is `Enabled` / `Disabled` / `Faulted`; `poll_faults`
(`host.rs:231`) drains contained panics into the per-plugin record before `views`
(`host.rs:266`) builds the terminal-free projection the Extensions tab renders.

### Registry-with-handles (rule 8)

Every `register_*` on `PluginRegistry` returns a `#[must_use] Registration`
(`registry.rs:517`) whose `Drop` deregisters the one handler it added. The `Registrar`
(`registry.rs:557`) collects a plugin's handles during `register`; the host keeps them and
drops them all on unload. This is the single mechanism behind disable/enable/unload — there
is no second "remove" path to forget. The registry is `Clone` over one `Arc<Mutex<Inner>>`
(`registry.rs:88`); the engine holds one and dispatches hooks through it. Handlers are
**cloned out of the lock before any hook runs** (`enabled`, `registry.rs:495`), so a hook
can never re-enter the registry under its own lock.

### The dedicated `ApiVersion`

The boundary carries an `ApiVersion` (`API_VERSION = 1.0`, `plugin/mod.rs:71`) that is
**independent of the crate semver** — bumped only when the boundary types change (major on a
break, minor on an addition). `compatible_with` (`plugin/mod.rs:93`) requires the same major
and a minor no newer than the host's; an incompatible plugin is refused at load *and* per
surface with a clear `PluginError::IncompatibleApi` (`:207`), rather than misbehaving later.

### The Rhai bridge — sandboxed, budgeted, per-call

A Rhai script implements surfaces by defining functions — `inspect(msg)` (a passive check),
`on_request(req)` / `on_response(req, resp)` (an HTTP handler), `context_menu(cx)` +
optional `invoke(item_id, cx)` (a context-menu contributor), and `detect(req)` (an insertion
detector); `load_rhai` (`rhai_bridge.rs`) compiles it and refuses a script that declares
none of them. Messages cross as plain Rhai maps (`method`/`path`/`status`/`headers`/`body`;
a `detect`'s `req` also carries the raw request as a `raw` **blob** for byte-exact offsets);
`cx` carries the menu `surface` and `selection`. The script returns plain data, never a
handle — item/effect/point maps are bounded (≤ 64 items, ≤ 32 effects, ≤ 1024 points) and a
`detect` context label is validated against `insertion::Context` (invalid → skipped).
`sandboxed_engine` (`rhai_bridge.rs:62`) is **built fresh per
hook call**: `eval` disabled, a `DummyModuleResolver` so `import` cannot reach the
filesystem, `max_modules = 0`, and a `Budget` (`rhai_bridge.rs:35`, default 500k ops /
250 ms / 256 KiB strings) whose time ceiling is armed through `Engine::on_progress`
(`:79`). A script that overruns its budget or errors is turned into a panic at the call site
(`call_array`, `:238`) which the boundary's containment then disables — a runaway script
never hangs the engine.

### Hook-panic containment (rule 6)

Every hook runs under `contain::contained` (`contain.rs:36`): a `catch_unwind` that marks
the thread (`is_contained`, `:20`) so HEXE's terminal-restore panic hook stays silent for a
contained panic. On a hook panic the registry's `record_fault` (`registry.rs:240`) adds the
plugin to a `disabled` set and records a `PluginFault` — **only the faulting plugin is
disabled**; every other plugin keeps running and the terminal is never broken. This is the
same containment the R3 renderers use for hostile decode input.

### The registration surfaces

All surfaces live on one boundary; built-ins and third-party extensions load identically.

The **Rhai** column lists the entry function the Rhai bridge exposes the surface through
(every surface is available to native plugins).

| Surface | Trait / type | Rhai | What it does |
|---|---|---|---|
| HTTP handler | `HttpHandler` (`surface.rs:84`) | `on_request` / `on_response` | Observe/annotate a request/response on the core model; returns byte-range `Annotation`s + notes. Read-only on the bytes. |
| Context menu | `ContextMenuContributor` (`surface.rs:162`) | `context_menu` / `invoke` | Declare menu `items` against a `MenuContext`; `invoke` returns `PluginEffect`s (`surface.rs:149`) — notice / clipboard / open-Transmuter / finding draft — the app carries out. |
| Passive check | `PassiveCheck` (`surface.rs:214`) | `inspect` | Inspect one `ObservedExchange`; emit `PluginFinding` drafts. Never sends. |
| Insertion detector | `InsertionDetector` (`scanner.rs:142`, F3) | `detect` | Parse a request and emit `DetectedPoint`s; the dispatcher validates them into rule-7 insertion points. |
| Matcher | `matcher::Matcher` (re-exported `scanner.rs:67`, M4) | native only | The scanner's detection primitive: `evaluate(&MatchCtx) -> Verdict` over the flat 6-matcher model. |

The scanner surfaces are the load-bearing idea: `discover_insertion_points`
(`registry.rs:400`) runs every detector contained, then validates the merged set
(bounds, boundaries, non-overlap) so a detector cannot break rule 7 — and the built-in
discovery registers through it as `BuiltinInsertionDetector` (`scanner.rs:157`), wrapping
`insertion::discover_with`. Likewise `register_matcher` (`registry.rs:207`) /
`evaluate_matcher` (`registry.rs:464`) back **every** matcher, built-in or third-party
(`matcher/mod.rs:155`). So a community GraphQL/JWT detector or a custom matcher loads the
same way the scanner's own ones do. (`CheckMeta`/`IssueMeta` in `scanner.rs` are *reserved*
metadata — shape frozen now to version the boundary; the active-check scheduler is
post-launch.)

### The Extensions tab (I2)

`Extensions` (`tools/extensions/mod.rs:77`, `ToolId::Extensions`) is a **pure view** over
the engine's host — it holds no plugin logic. It lists each plugin's name, source
(`native`/`Rhai`), boundary version, a state dot (`ENABLED`/`DISABLED`/`FAULTED`) and the
surfaces it registered, with a detail pane (id, surfaces, description, fault reason) and a
capped activity log (`ACTIVITY_CAP = 100`, `mod.rs:44`) of what plugins reported for recent
exchanges. Keys (all rebindable, `actions.rs`): `l` load, `e` enable, `d` disable, `r`
reload, `x` unload; double-click toggles, right-click opens the same actions
(`context_menu`, `mod.rs:381`), and every one is in the palette.

Discovery is **never automatic** (`extensions.load` only): `discover_and_load`
(`engine/plugins.rs:160`) loads the built-in native samples (`builtin_samples`, `:148`) plus
every `.rhai` under `<config>/plugins/`, capped ≤256 KiB and ≤64 files, read off the UI
thread (`read_scripts`, `:196`; a bad script becomes a FAULTED row, never a crash). Live
dispatch runs **off the UI thread and off the proxy path**: `spawn_dispatch`
(`engine/plugins.rs:404`) forwards each exchange (only when a handler is registered —
`Dispatcher::offer`, `:384`) to a task that runs the `HttpHandler` and `PassiveCheck` hooks
and emits a `PluginActivity`; a contained fault triggers an unsolicited `PluginsChanged`
refresh. `ContextMenuContributor`s wire into the live menu instead
(`app.rs:2459`/`run_plugin_menu_item:2298`), turning declared `PluginEffect`s into app
requests.

### The sample plugins

`plugin::demo` ships one benign sample per front end (`demo.rs`): `demo_plugin()` (`:27`,
native) exercises all three launch surfaces — an insecure-`Set-Cookie` annotation, a
missing-`nosniff` passive check, and a "Copy selection as base64" menu item;
`rhai_demo_plugin()` (`:50`) and `rhai_http_demo_plugin()` (`:78`) are the Rhai passive-check
and HTTP-handler equivalents; `panicking_demo_plugin()` (`:96`) is the fault-containment
fixture the tab never loads.

## Design choices & rationale

- **Rhai, not Lua or WASM.** Rhai is pure Rust and sandboxed by default, so the scripting
  bridge adds no C to vendor and no capability to leak. Lua was rejected (vendors C); WASM
  was deferred as heavier and aimed at later third-party distribution (CLAUDE.md I1).
- **Native-trait base + scripting bridge, one boundary.** Native plugins get the most power;
  Rhai scripts implement the same contracts through a thin adapter and are indistinguishable
  to the engine. There is one `Registrar`, one registry, one version.
- **Scanner checks/detectors/matchers are registration surfaces.** Insertion detectors and
  matchers register through the *same* rule-8 boundary as HTTP handlers and passive checks,
  so built-in and third-party scanner pieces load identically (the user's "also do this for
  the scanner"). The boundary is deliberately small and versioned.
- **Hook panics are contained, so a plugin can never break the terminal.** Containment marks
  the thread the panic hook consults; a bad hook costs itself, not the session (rule 6).
- **Plugins never write findings directly.** A `PassiveCheck`/menu finding is a *draft*
  surfaced in the activity log; a tester promotes it through the findings flow. The boundary
  declares UI surfaces; the engine owns all sending and all persistence.
- **The `ApiVersion` is its own axis.** Decoupling the boundary version from the crate semver
  lets HEXE refactor internals freely and bump the plugin API only when the contract itself
  changes.

## Use cases

- **Write a Rhai passive check.** Drop an `inspect(msg)` script in `<config>/plugins/`,
  press `l` in the Extensions tab; it runs sandboxed under a budget and its findings appear
  as drafts in the activity log.
- **Add a context-menu action.** Implement `ContextMenuContributor` in native Rust, or a
  Rhai `context_menu(cx)` + `invoke(item_id, cx)` script; your item shows in the right-click
  menu against the current selection and its `PluginEffect` (e.g. open Transmuter with the
  bytes) is carried out by the app.
- **Extend the scanner's point model.** Register a GraphQL/JWT `InsertionDetector` — native,
  or a Rhai `detect(req)` script emitting `{start, end, context}` maps; its points appear in
  the same insertion-mode reveal and quick-scan dropdown as the built-ins.
- **Add a custom matcher.** Register a `Matcher`; a check references it by id and the scan
  runner evaluates it, contained, alongside the six built-ins.
- **Operate plugins.** Load / enable / disable / reload-a-fault / unload from the Extensions
  tab, by keyboard or mouse.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) — rule 1 (engine ⟂ TUI), rule 2
  (raw bytes), rule 8 (registry-with-handles).
- [Scanner](scanner.md) — the insertion detectors, matchers and checks that register through
  this boundary; the detection primitive a plugin `Matcher` implements.
- [TUI shell](tui-shell.md) — the Action choke point, the menu and engine bridge the
  Extensions tab plugs into.
- [Comparer, Logger & Findings](comparer-logger-findings.md) — the findings flow a plugin's
  draft is promoted through.
- Reference: `docs/EXTENSIONS.md` · `docs/design/scanner.md` · CLAUDE.md "Plugins (I1)".

---

## Writing your own — starter template

A ready-to-clone starter repo, **`hexe-extension-template`**, is the fastest way in: it holds a
README authoring guide plus working examples built from this exact API — a Rhai **passive check**
(`missing-security-headers.rhai`), a Rhai **HTTP handler** (`annotate-set-cookie.rhai`), and a
**native** skeleton (context-menu contributor + insertion detector + passive check) for the
compile-in path. Drop a `.rhai` into `<config>/plugins/`, load it in the Extensions tab, done.

**Rhai quick facts** (from `plugin/rhai_bridge.rs`): the whole API is the argument maps + return
contracts plus sandboxed Rhai — no injected host functions. Entry points: `inspect(msg)` → array of
finding maps (passive check); `on_request(req)` / `on_response(req, resp)` → an outcome map
(`notes`, byte-range `annotations`); `context_menu(cx)` → item maps + `invoke(item_id, cx)` → effect
maps (context menu); `detect(req)` → insertion-point maps `{start, end, context, name?}` over
`req.raw` (insertion detector). Hooks run via `call_fn`, so keep data **inside** the function
(script-level `const`/`let` aren't in scope). Budgets: 500k ops, 250 ms, 256 KiB strings; `eval`/`import`
disabled. Only the **scanner matcher** is native-only today; context menus and insertion detectors are
now reachable from Rhai.
