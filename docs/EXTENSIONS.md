# Extensions

> **Status: the plugin boundary (I1) and the Extensions tab (I2) are built.**
> The versioned boundary lives in `hexe_core::plugin`: the [`Plugin`] trait, the
> [`PluginRegistry`] registry-with-handles, the [`PluginHost`], the Rhai bridge,
> the launch surfaces (HTTP handler, context-menu contributor, passive check,
> insertion detector), and the built-in demo/sample plugins (native + Rhai). The
> Rhai bridge reaches all four of those surfaces. I2 adds the
> Extensions tab (load / list / enable / disable / unload / reload) and wires
> the surfaces into the live proxy flow and the context-menu build. The
> scanner **Detector** and active-check surfaces are *reserved* (metadata
> defined, engine post-launch). Sections below mark what is **built** versus
> **reserved/not yet implemented**. The boundary is versioned ([`ApiVersion`],
> current `1.3`) and meant to stay small and additive.

## The Extensions tab (I2)

The **Extensions** tab lists every loaded plugin — name, version, source
(`native` / `Rhai`), the boundary version it declares, its state
(`ENABLED` / `DISABLED` / `FAULTED`, or `LOADING` while its `register` has
not returned) and the surfaces it registered — with a
detail pane for the selected plugin (id, surfaces, description, and the fault
reason when it faulted) and a short **activity log** of what plugins reported
for recent proxied exchanges.

Keys (all rebindable, see [KEYBINDINGS.md](KEYBINDINGS.md)):

| Key | Action | What it does |
|---|---|---|
| `l` | `extensions.load` | Discover and load the built-in samples plus every `.rhai` script in the plugins directory (already-loaded plugins are skipped). |
| `e` | `extensions.enable` | Enable (or re-enable after a fault) the selected plugin, re-registering its hooks live. |
| `d` | `extensions.disable` | Disable the selected plugin: drops its `Registration` handles so its hooks stop dispatching, keeping it loaded. |
| `r` | `extensions.reload` | Reload the selected plugin: clears a fault, drops its registrations and registers it again. A script is read again from its file first, so an edited script takes effect. |
| `x` | `extensions.unload` | Unload the selected plugin entirely. |

A **double-click** on a plugin row toggles it on or off; a **right-click** (or
`M-m`) opens the same actions as a context menu. Every action is also in the
command palette (`Ctrl+Shift+P`) with its live binding, **on every tab**:
`Load plugins` runs where you are; on a plugin's own tab the other four act on
the plugin that owns the tab; anywhere else they open this tab and act on the
selected row.

A plugin's **views** (the tabs it adds, see [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md))
are listed in the detail pane. A click on a view's row, or `Enter` on the
plugin, goes to its tab. Loading, enabling, disabling, reloading and unloading
add and remove those tabs at once; nothing needs a restart.

**Nothing waits for plugin code.** A plugin's `register` runs on a thread of
its own. While it has not returned the plugin reads `LOADING`: Enable, Disable
and Reload of it answer `busy`, Unload takes it off the list, and every other
plugin (and the rest of hexe) keeps working.

**Enable / disable / unload drive the host.** The tab holds no plugin logic: it
asks the engine (`EngineHandle::plugins()`), which owns the one
[`PluginHost`]. Disable drops the plugin's `Registration` handles (rule 8) so
its hooks are deregistered without destroying the plugin; enable re-runs its
`register`; unload drops everything. A plugin a contained hook panic disabled
shows **FAULTED** with its reason and can be reloaded or unloaded; the fault
never trips the terminal-restore panic hook (rule 6).

## Discovery (I2)

Plugins come from two places, loaded by `extensions.load`:

- **Built-in native samples** — compiled into hexe (`plugin::demo`).
- **Rhai scripts** — `*.rhai` files in the **plugins directory**,
  `<config>/plugins/` (e.g. `~/.config/hexe/plugins/` on Linux). Each file
  becomes a plugin with id `script.<file-stem>`; a script that fails to compile
  loads as a **FAULTED** row with the parse error, never crashing the tab.
  Files are capped (≤ 256 KiB each, ≤ 64 per pass) and read off the UI thread.

Loading is **never automatic**: a plugin acts on your traffic, so nothing runs
until you press `extensions.load`.

## Live dispatch (I2)

The three built surfaces fire in the live flow, all **off the UI thread and off
the proxy path** (rule 5), each hook contained (rule 6):

- **`HttpHandler`** — every proxied request/response is dispatched to the loaded
  handlers (`on_request` / `on_response`); their byte-range annotations and
  notes feed the Extensions activity log. Observe/annotate only — no rewrite.
- **`PassiveCheck`** — each observed exchange is inspected; the findings a check
  raises are surfaced as drafts in the activity log (a tester promotes them with
  "Create finding from this" — a plugin never writes findings directly).
  Since SC2 its hits are also scanner **passive issues** (Scanner › Issues,
  source `passive`). A check runs **once per row**: on an in-scope row with
  passive checks on, the scanner's passive runner runs it (`observe`) and its
  result feeds both the issue book and the activity log; any other proxied
  exchange (out of scope, or `[scanner] passive = false`) is inspected by the
  hook dispatcher for the activity log only. A sweep over old history books
  issues but does not repeat log lines.
- **`ContextMenuContributor`** — loaded contributors add items to the
  right-click / keyboard context menu (built from the current selection); an
  item's `invoke` returns `PluginEffect`s (notice / clipboard / open-Transmuter
  / finding draft) the app carries out.
- **`InsertionDetector`** — loaded detectors add insertion points to Ritual /
  the scanner's discovery; their points are validated (bounds, boundaries,
  non-overlap — rule 7) and merged with the built-ins.

Native plugins and Rhai scripts register through the one boundary, so a Rhai
contributor's items and a Rhai detector's points appear exactly like a native
one's (see the Rhai contract below).

A plugin whose hook panics is disabled on the spot (only that plugin), and the
tab is refreshed to show it FAULTED.

[`Plugin`]: ../crates/hexe-core/src/plugin/mod.rs
[`PluginRegistry`]: ../crates/hexe-core/src/plugin/registry.rs
[`PluginHost`]: ../crates/hexe-core/src/plugin/host.rs
[`ApiVersion`]: ../crates/hexe-core/src/plugin/mod.rs

## The model (designed)

HEXE's plugin boundary is **a native Rust trait API as the base, plus
[Rhai](https://rhai.rs) as a sandboxed scripting bridge** (decided
2026-11-10; built in I1). The two produce indistinguishable plugins to the
engine:

- **Native plugins** are Rust that implements the extension traits directly —
  the most power, compiled in or loaded as the project decides.
- **Rhai scripts** implement the same contracts through a thin adapter. Rhai
  is pure Rust, sandboxed by default, and runs under an operation/time budget,
  so a script cannot spin forever or escape its sandbox. Lua was rejected
  (it vendors C); WASM was deferred (heavier, aimed at later third-party
  distribution).

Why these constraints exist is the same reason the rest of HEXE is shaped the
way it is — see [ARCHITECTURE.md](ARCHITECTURE.md):

- Plugins act on the **core model** (raw bytes, parsed fields with byte
  spans, `findings`) and only *declare* UI surfaces. The engine ⟂ TUI split
  (architecture rule 1) holds for extensions too: a plugin never draws and
  never touches the terminal.
- Plugins never get a raw `net::Client` or OAST handle. They request sends
  and payload tokens through a context object, so a plugin cannot bypass
  scope, rate limits or the request budget — and a Rhai script never sees
  tokio.

## Lifecycle (designed)

Every plugin follows the same four-step lifecycle, and the registration step
uses the **registry-with-handles** pattern (architecture rule 8):

1. **load** — the host reads the plugin (native library or Rhai script) and
   constructs it.
2. **initialize(api)** — the plugin is handed a versioned host API and does
   its one-time setup.
3. **register** — the plugin registers handlers on the surfaces it wants.
   *Each registration returns a `Registration` handle.* The handle
   deregisters the handler when it is dropped.
4. **unload** — the host drops all of the plugin's `Registration` handles,
   which removes every handler it added, then drops the plugin. There are no
   lingering callbacks.

**Panic containment.** A hook that panics is caught at the boundary; it never
trips HEXE's terminal-restore panic hook (architecture rule 6) and never
takes down the app. A misbehaving plugin disables its failing hook, not the
workbench.

**Versioning.** The boundary carries an `ApiVersion` (`plugin::API_VERSION`,
currently **`1.3`**) that is **independent of the crate semver** — it is bumped
only when the boundary types change (major on a breaking change, minor on an
additive one). **1.3** (SC2) added `PassiveCheck::observe` (a defaulted method:
a plugin that only implements `inspect` has each finding filed as a firm hit,
confidence 0.7) with `PassiveInput` and `PassiveHit`; a 1.0–1.2 plugin loads
unchanged. The host refuses a plugin whose required major differs, or whose
required minor is newer than the host's, with a clear
`PluginError::IncompatibleApi` at load time (`PluginHost::load`), rather than
letting it misbehave later. The same check runs per surface in the registry.

**Compatibility corpus.** The plugins that loaded at API 1.2 are kept frozen in
`crates/hexe-core/tests/plugin_corpus/` with pins of what they register and how
their views look; every later minor of major 1 must pass them unedited.

**Budgets (Rhai).** Every Rhai hook runs under a `rhai_bridge::Budget`:
`max_operations` (deterministic op cap), `max_time` (a wall-clock deadline
enforced via `Engine::on_progress`), and string/array/map size caps. The engine
is built from a sandboxed template per call (`eval` disabled, a dummy module
resolver so `import` cannot reach the filesystem, `max_modules = 0`). A script
that exceeds its budget or errors aborts the hook; the boundary's panic
containment then disables the plugin — a runaway script never hangs the engine.

## Registration surfaces

The **Rhai** column says whether the Rhai bridge exposes the surface (every
surface is available to native plugins).

| Surface | Status | Rhai | What it does |
|---|---|---|---|
| HTTP handler (`HttpHandler`) | **built** | `on_request` / `on_response` | Observe/annotate requests and responses on the core model (read-only on the bytes; returns byte-range annotations/notes). |
| Context-menu contributor (`ContextMenuContributor`) | **built** | `context_menu` / `invoke` | Declare context-menu items against the core model; `invoke` returns declared `PluginEffect`s (notice / clipboard / open-Transmuter / finding). |
| Insertion detector (`InsertionDetector`) | **built (F3)** | `detect` | Emit extra insertion points (`{start, end, context}`) for Ritual / the scanner; the dispatcher validates and merges them with the built-ins (rule 7). |
| Passive check (`PassiveCheck`) | **built** | `inspect` | Inspect one observed exchange, emit `PluginFinding`s. Never sends. |
| Scan **matcher** (`matcher::Matcher`) | **built (M4)** | native only | The scanner's detection primitive — `evaluate(&MatchCtx) -> Verdict` over the flat 6-matcher model (reflect/signature/diff/time/callback/anomaly). Registers via `PluginRegistry::register_matcher`; built-ins and plugins load the same way. Named **matcher**, never "Oracle" (that word is the OAST tool). The scan runner that drives it is M5/M6. |
| Transmutation operation (`ops::OpDef`) | **built (TX-T10)** | `operations` / `run_operation` | A byte → byte operation for the Transmuter's recipes, listed as `plugin.<plugin-id>.<name>` under Plugins. See [Transmutation operations](#transmutation-operations). |
| Active scan check (`CheckMeta`) | **reserved (post-launch)** | — | A passive/active scanner check that emits Issues. Metadata defined; the M5/M6 scan runner is unbuilt. |
| Custom tab / custom editor / settings panel | **not yet specified** | — | Named in the design; no trait yet. |

The built surfaces live in `hexe_core::plugin::surface`; the reserved scanner
surfaces in `hexe_core::plugin::scanner`. All carry a `SurfaceMeta`/`*Meta` with
the `ApiVersion`, so the boundary version already covers the reserved shapes and
I1 freezes one contract. The scanner's fuller trait sketch (`Check`,
`PassiveCheck`/`ActiveCheck`, the driven detector state object, the structured
`Verdict`, the `ScanRegistry`) is in
[`docs/design/scanner.md`](design/scanner.md) — its "Oracle" wording is renamed
**Detector** here.

A plugin never receives a raw `net` client or `oast` handle; the engine owns all
sending, so a plugin (native or Rhai) cannot bypass scope, rate limits or the
request budget.

## The Rhai contract

A Rhai script implements a surface by defining a function; it registers the
matching surface automatically. Each hook runs in a fresh sandboxed engine under
the operation/time/size `Budget`; a hook that exceeds its budget, errors or
returns the wrong shape faults (and so disables) only that plugin. All output is
bounded and malformed entries are skipped, never faked.

| Function | Surface | Returns |
|---|---|---|
| `inspect(msg)` | passive check | array of finding maps `#{ title, severity, detail, side, start?, end? }` |
| `on_request(req)` / `on_response(req, resp)` | HTTP handler | outcome map `#{ notes, annotations }` |
| `context_menu(cx)` | context menu | array of item maps `#{ id, label }` (≤ 64) |
| `invoke(item_id, cx)` | context menu | array of effect maps (≤ 32), each `#{ effect, … }` |
| `detect(req)` | insertion detector | array of point maps `#{ start, end, context, name? }` (≤ 1024) |
| `views()` with `view(id)` and optionally `on_view_event(id, ev)` | view (a tab) | view maps, a model map, a response map: see [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md#a-rhai-example) |

- **Message map** (`msg` / `req` / `resp`): `method`, `path`, `status`,
  `headers` (lower-cased, first wins), `body` (lossy, size-capped). A `detect`'s
  `req` also carries `raw`, the raw request as a **blob**, so a detector can
  compute byte offsets exactly.
- **Menu context** (`cx`): `surface` (`"request"` / `"response"` /
  `"list_row"`), and `selection` (present only when text is selected)
  `#{ text, start, end }` — `text` is the lossy, capped selected bytes.
- **Effect maps** (from `invoke`): `#{ effect: "notice", text }`,
  `#{ effect: "clipboard", text }`, `#{ effect: "transmuter", text }`, or
  `#{ effect: "finding", title, severity, detail, side, start?, end? }`. An
  unknown effect is skipped.
- **Point maps** (from `detect`): `context` is a taxonomy label validated
  against `insertion::Context` (e.g. `param.value`, `header.value:custom`,
  `jwt.claim`, or a vendor `vendor.thing`); an invalid label skips that point.
  Spans are validated (bounds, boundaries, non-overlap) and merged with the
  built-ins by the dispatcher — a bad point is dropped, not fatal.
- **Helpers** every script has (script API v1, shared with hook scripts):
  `header(msg, name)`, `finding(title, severity)`,
  `finding(title, severity, side, start, end)`, `find_bytes(blob, text)`.
  `print` / `debug` do nothing (they would write on the terminal) and `sleep`
  is an error (it would block past the time budget).
- **The store** (plugin scripts only): `state_get(key)` and
  `state_set(key, value)` keep a small map per loaded script between calls
  (64 keys, 256 KiB; `state_set(key, ())` removes a key). A script's functions
  share it, so a traffic hook can count what a view shows. It is gone when the
  script is unloaded or reloaded.

**Hook scripts (P0.5) and plugin scripts.** A `[[hook]]` in `hooks.toml` can
name a script in the `scripts/` folder beside it (`fn post_receive(ex)`,
returning findings that become hook flags): same sandboxed engine, same
message maps and helpers, but loaded and toggled with the hooks, not here; see
CONFIG.md "Script hooks". A plugin script is the other way round: loaded from
`<config>/plugins/` in this tab, registering surfaces (passive check, HTTP
handler, menu, detector) rather than one hook. The decision for Rhai (over Lua
and WASM) above holds for both.

## Built-in sample plugins

`extensions.load` loads these benign hygiene samples (no working exploit), one
working sample per launch surface:

- **`plugin::demo::demo_plugin()`** (native) exercises all three surfaces: a
  cookie-flag **HTTP annotation** (`Set-Cookie` without `Secure`), a
  header-hygiene **passive check** (missing `X-Content-Type-Options: nosniff`),
  and a "Copy selection as base64" **context-menu item**.
- **`plugin::demo::rhai_demo_plugin()`** (Rhai) is a sandboxed **passive check**
  (`Server`-header disclosure).
- **`plugin::demo::rhai_http_demo_plugin()`** (Rhai) is an **HTTP handler** that
  notes responses with no `Content-Security-Policy`.

The native demo also has a **view**, the `Hosts seen` tab, and a
**transmutation operation**, `plugin.hexe.demo.rot-n` (ROT-n over ASCII
letters). The Rhai passive-check demo also declares `swap-case`
(`plugin.hexe.demo.rhai.swap-case`). The faulty demo
(`HEXE_DEMO_PLUGINS=faulty`) has `plugin.hexe.demo.faulty.misbehave`, whose
`mode` panics, spins past the plugin time or returns too much, to show each
containment.

`plugin::demo::panicking_demo_plugin()` is a deliberately panicking passive
check used by the tests to show fault containment; it is not loaded by the tab.

Two more plugins misbehave on purpose (`plugin::faulty`: a view that panics or
stalls when asked to, and a plugin that is slow to register). They are loaded
only when hexe is started with `HEXE_DEMO_PLUGINS=faulty` in its environment,
never by default; see [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md#testing-the-failure-states).

Sample `.rhai` scripts you can copy into `<config>/plugins/` live in
[`docs/examples/plugins/`](examples/plugins/): `server-header.rhai` (passive
check), `csp-note.rhai` (HTTP handler), `selection-menu.rhai` (context-menu
contributor), `bearer-insertion.rhai` (insertion detector),
`header-tally.rhai` (a view: a tab with a table and a detail pane) and
`xor-key.rhai` (a transmutation operation).

## What is not yet implemented

- **Scanner Detector / active-check engine is reserved** (Phase H); only the
  metadata and marker traits exist.
- **Custom editor / settings-panel surfaces** are named but have no trait.
  Custom **tabs** exist: [PLUGIN_VIEWS.md](PLUGIN_VIEWS.md).
- **Scan matchers are native-only.** The Rhai bridge covers passive checks,
  HTTP handlers, context-menu contributors, insertion detectors and views; a
  `Matcher` is still native Rust.
- **Graph pivots from plugins** are offered with the graph's own pivots;
  they show in the pivot menu once that menu reads them from the graph
  (the Graph view work that follows).

## Transmutation operations

A plugin can add operations to the Transmuter's recipe engine (TX-T10, plugin
API **1.2**; additive, so a 1.0 or 1.1 plugin loads unchanged). They are listed
in the recipe view's picker under **Plugins**, marked `◇ <plugin-id>` (`~` with `[ui] glyphs = "plain"`), have an
`Add step: …` palette row while the recipe view is shown, and are named in
recipes, share strings and the Apprentice's `cook_recipe` as
`plugin.<plugin-id>.<name>` (the plugin id with `_` written `-`).

**Registration.** `Registrar::operation(Arc<dyn OpDef>)` (native) or
`fn operations()` (Rhai) per operation; the handle deregisters on unload,
disable and reload (rule 8). Refused, with the reason in the Extensions tab's
`ops` block (the plugin keeps loading): a name that is not lower-case words
joined by `-` or is longer than 48 bytes, an other name (alias) with a dot
(aliases are plain words, so one can never stand for another plugin's
`plugin.<id>.<name>`), a name or id that already resolves to an operation (a
built-in can never be replaced), a flow-control operation, a missing title,
help line or argument help line, more than 64 operations, and two plugin ids
that share a namespace (`v.my_tool` and `v.my-tool`, named in the refusal).
An argument with `secret: true` is shown masked in recipe rows and cards and
withheld from share strings and exports. A native operation's
`Operation::cost` declares its work and memory per call (the default is
linear in the input); it is charged before the call.

**What runs where.** Arguments reach the plugin only after the same strict
parse as a built-in's (types, ranges, choices; unknown keys refused). The
recipe view (`Profile::Workbench`) runs them with 5 s of plugin time per bake
and a 64 MiB output cap per step; payload runs cap each step at 1 MiB (or the
consumer's smaller cap), samples at 1 MiB.
Where a recipe runs unattended (scanner checks, Ritual, Casts: `Payload`; the
Apprentice's sample: `Sample`) they are **refused** when the recipe is built
(a step built at run from a register reference included) unless the operator
set `[transmutations] plugin_ops_outside_workbench = true` in `config.toml`
([CONFIG.md](CONFIG.md)), which a recipe, check or share string can never do;
then each such run has 250 ms of plugin time. A recipe keeps the setting it
was built under (a check built before the change keeps it until checks are
loaded again). A plugin operation never runs inline on the UI thread.

**Containment.** Every `build` and call runs contained: a panic fails that step
(`plugin <id>: panicked: …`), disables the plugin (`FAULTED`, surface
`operation`) and never trips the terminal-restore hook. Output past the step's
cap is refused (`output exceeds …`). Wall time is charged against the run's
plugin time (`plugin time (ms): … over the budget of …`); a native call is
given the time left as `OpCx::deadline` and must call `cx.check()` in a long
loop: native plugins are trusted code compiled into hexe, and a native
operation that never calls `cx.check()` can hang the thread of its bake or
scan (it is charged afterwards, never stopped). A native `OpDef::build` runs
on the UI thread (the recipe view builds the recipe after every edit, and
again when a plugin comes or goes): keep it cheap and bounded. **Liveness**: a built operation (a check's cached recipe, a bake in
flight) checks its registration before and after each call; once the plugin is
unloaded, disabled or faulted it fails with `plugin <id>: plugin unloaded` and
never calls the plugin again. A panic in any of `build`, a call, `cost` or
`warning` makes the plugin FAULTED in Extensions with the reason (the same
row and re-enable as any hook fault), and its steps then read `plugin <id>
panicked: … · it is off until you reload it in Extensions`.

**Recipes naming a plugin that is not loaded** load: the step is kept, marked
`◇ <plugin-id>` and `plugin <plugin-id> not loaded or off · load it in
Extensions`, never run (a build refuses it
unless it is off), and saved, shared and exported as it is (a share string or
export withholds all its arguments, since which are secret cannot be told).

**Magic checks** (TX-T17). A native operation may declare `OpMeta::checks`:
what an input it decodes looks like (`MagicCheck { pattern, args, … }`, design
`transmutations-engine.md` §16). At registration each pattern must start with
`^` and compile under Magic's caps (Unicode off, ≤ 1 KiB), or the check is
entropy-only (`MagicCheck::entropy`: no pattern, a range within 0–8), and each `args` must
be a JSON object the operation's argument specs accept; at most 8. Magic lists
a plugin operation whose check matches as a possible next step, but never runs
it (only built-in operations run inside a Magic search). Rhai operations
declare none yet.

Minimal native operation:

```rust
use std::sync::Arc;
use hexe_core::ops::{ArgKind, ArgSpec, Args, ArgsError, OpDef, OpError, OpGroup, OpMeta, Operation};

const ARGS: &[ArgSpec<'static>] = &[ArgSpec {
    key: "n", label: "Shift", help: "Places each letter moves",
    secret: false, required: false, random_len: None,
    kind: ArgKind::Int { min: 1, max: 25, default: 13 },
}];

struct Rot;
impl OpDef for Rot {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "rot-n", // filed as plugin.<plugin-id>.rot-n
            title: "ROT-n", group: OpGroup::Plugins,
            help: "Shift ASCII letters by n places", description: "",
            names: &[], keywords: &["caesar"], args: ARGS, flow: false, plugin: true, checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(RotOp(args.int("n") as u8))) // validated: 1..=25
    }
}

#[derive(Debug)]
struct RotOp(u8);
impl Operation for RotOp {
    fn id(&self) -> &str { "rot-n" }
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if input.len() > limit { return Err(OpError::OutputTooLarge { limit }); }
        Ok(input.iter().map(|&b| match b {
            b'a'..=b'z' => (b - b'a' + self.0) % 26 + b'a',
            b'A'..=b'Z' => (b - b'A' + self.0) % 26 + b'A',
            b => b,
        }).collect())
    }
}

// In Plugin::register:
// registrar.operation(Arc::new(Rot))?;
```

Minimal Rhai operation (bytes in, bytes out; a `for` loop over a blob yields
bytes of a type Rhai does not compare with numbers, so index it):

```rhai
fn operations() {
    [#{
        name: "xor-key",
        title: "XOR with a byte",
        help: "XOR every byte with k",
        args: [#{ key: "k", label: "Key", help: "The byte", kind: "int",
                  min: 0, max: 255, "default": 32 }],
    }]
}

fn run_operation(name, input, args) {
    let out = blob();
    for i in 0..input.len() { out.push(input[i] ^ args.k); }
    out // a blob, or a string (its UTF-8 bytes)
}
```

`input` is a blob (bytes; index it, `input[i]` is an integer 0 to 255); `args`
is a map by key: `text` and `choice` arguments arrive as strings, `int` as
integers, `bool` as booleans.

An argument map is `#{ key, label, help, kind, "default" }` (`default` is a
reserved word in Rhai: quote it) with `kind` `"text"` (`max`, at most 64 KiB),
`"bool"`, `"int"` (`min`, `max`) or `"choice"` (`choices`, an array of
strings), optionally `secret: true` (a key or passphrase: shown masked in
recipe rows and cards, withheld from share strings and exports, never in an
error or a log) and `required: true` (no usable default: the step says `fill
in` and does not build until it is given); an operation map may add
`description`, `cost` (work per 64 bytes, 1 to 1024), `names` (other names
it resolves by, an array of plain words with no dot: aliases can never spell
another operation's `plugin.<id>.<name>`) and `keywords` (search words that
never resolve). Any other key in an operation or argument map is refused at
registration with the key named, never ignored. Each call runs in a fresh sandboxed engine under the
plugin's `Budget` (operation count; its time cut to the plugin time left),
with no `state_get` / `state_set` (an operation is a pure function of its
input and arguments). A `throw` or any script error is that step's error and
does not disable the plugin; running out of operations is a `cost` error.
**Memory:** every value a script builds (an array, counted in elements, a
blob or a string, nested values included) is at most 256 KiB and never more
than the step's cap, so a Rhai operation's output is at most 256 KiB; each
call is charged its input plus 6 MiB against the run's per-call memory budget
(256 MiB in the recipe view, 8 MiB in payloads). A value over the limit fails
the step (`a script value is over 256 KiB`).

## Graph

A plugin can add its own data to the entity graph (the hosts, ports,
endpoints, params, credentials and findings HEXE derives from the project),
react when the graph changes, and offer actions on entities. Plugin API
version **1.1** added these surfaces; a 1.0 plugin loads unchanged.

### The four surfaces

All four are registered through the same `Registrar` as every other
surface, each returns a handle, and unloading the plugin drops them all.

| Surface | Native (`Registrar`) | Rhai |
|---|---|---|
| Component | `graph_component::<T>("risk", Some("Risk"))` → `GraphComponent<T>` | `components` in `fn graph()`, then `graph_set` / `graph_get` |
| Relation kind | `graph_relation("linked")` → `GraphRelation` | `relations` in `fn graph()`, then `graph_relate` |
| System | `graph_system(Arc<dyn GraphSystem>)` | `fn on_graph_change(changes)` |
| Pivot provider | `graph_pivot_provider(Arc<dyn GraphPivotProvider>)` | `fn graph_pivots(entity)` and `fn graph_invoke(item, key)` |

- A **component** is JSON stored under `plugin.<plugin id>.<name>`. A native
  plugin reads and writes it as its own serde type `T`; the title, if given,
  names the component in the UI.
- A **relation kind** is `plugin.<plugin id>.<name>`, from one entity to
  another.
- A **system** says what it reacts to (`GraphInterest`: component names,
  relation kinds, entity events), receives the coalesced changes since its
  last run as `PluginChange`s, and answers with writes in a `GraphOps`.
- A **pivot provider** names the components an entity must carry
  (`requires`), returns rows (`PivotItem { id, label, group }`) for such an
  entity, and answers a selected row with effects (`invoke`): the same
  effects a context-menu item can return (a notice, the clipboard, the
  Transmuter, a finding draft).

### Keys

A plugin names entities by the text of their key, never by an internal id.
One form per kind:

```text
host:ip:10.0.0.5
host:name:shop.example
port:ip:10.0.0.5/tcp/443
endpoint:ip:10.0.0.5/tcp/443/GET /admin/
param:ip:10.0.0.5/tcp/443/GET /admin/?query:id
cred:<credential id>
finding:<uuid>
```

Only the canonical text is a key (`host:ip:010.0.0.5` is not). Keys come
from the changes a system receives and from the read functions, so a
plugin rarely builds one itself.

### Names and namespaces

Everything a plugin writes is in its own namespace, `plugin.<plugin id>.`.
A Rhai script loaded from `<config>/plugins/graph-risk.rhai` has the id
`script.graph-risk`, so its `risk` component is
`plugin.script.graph-risk.risk`. Built-in components are read by their
plain names (`host`, `port`, `endpoint`, `param`, `finding`, `seen`, `tags`,
and so on) and built-in relation kinds as `contains`, `found_on`,
`authenticates_to` and `reflects`. Any component can be read; only the
plugin's own declared ones can be written.

### What a plugin cannot do

- It cannot create, delete, merge or alias entities: it writes on entities
  that exist.
- It cannot set or remove a built-in component, another plugin's
  component, or one it did not declare; the same for relation kinds.
- It never sees an internal entity id.
- It cannot send anything, get a network client or an OAST handle, or make
  a scope decision. The graph is for display and filtering; nothing that
  sends, scans or runs a tool reads plugin data.
- It never draws: rows and effects are data the front end shows.

### Caps, budgets and strikes

| Limit | Value |
|---|---|
| Components / relation kinds / systems / pivot providers per plugin | 64 / 32 / 8 / 8 |
| One value | 64 KiB of JSON, nesting depth 32 |
| One batch of writes (one system run) | 1,024 operations and 1 MiB; a larger batch is refused whole |
| Changes handed to one run | 2,048 (more: one `resync` instead) |
| Waiting changes per system | 64 change logs or 65,536 changes (more: one `resync` instead) |
| Listing reads (`keys_with`, `neighbors`) | 1,000 entries |
| Pivot rows per provider and entity | 16; labels cut to 80 characters, control and invisible formatting characters (bidi overrides, zero-width) removed |
| A native system run | 250 ms |
| A Rhai call | the script budget (500,000 operations, 250 ms; interrupted when exceeded) |

Systems run on tasks of their own, never where HEXE records traffic or
keeps its own graph data current: a slow plugin only delays its own
changes. A run reads the graph in short sections, so it never holds HEXE
up. Writes are checked when they are applied: a refused write is counted
and the rest of the batch still lands; a write on an entity that went away
in the meantime is skipped and not held against the plugin.

A plugin gets a **strike** for a run that panics, a run over its budget, a
batch with a refused write, or three chains within ten minutes that kept
the graph busy (its writes caused changes that caused more, and HEXE cut
the chain after 8 rounds). The three are counted over a sliding ten-minute
window, whatever the plugin's other batches did in between, so a second
system that comes to rest does not hide one that loops; a cut that comes
from HEXE's own work, or settles together with it, is not counted, and
the cuts a strike was given for are not counted again. One cut now and
then is never held against a plugin. After **three strikes** the plugin
is disabled and the Extensions tab shows it as FAULTED with the last
reason; enabling it again clears its strikes. A pivot provider is asked while HEXE holds the graph,
so one that takes longer than 250 ms is a strike too.

A native system cannot be stopped once it runs. Each run has a thread of
its own (never one HEXE needs for its own work), a system is never started
again while its last run is still out, and a run still out after 60
seconds disables the plugin at once. At most 16 runs are out at a time
across all plugins; a plugin that hangs keeps its thread until HEXE exits,
so restart HEXE after fixing one.

### What persists

Plugin components and plugin relations are saved with the project and come
back when it opens again, whether or not the plugin is loaded then: rows of
a plugin that is not loaded stay in the project untouched. Unloading a
plugin never deletes its data; only the plugin's own remove does.

### Native: the types

```rust
pub trait GraphSystem: Send + Sync {
    fn meta(&self) -> &SurfaceMeta;
    fn interest(&self) -> GraphInterest;   // asked once, at registration
    fn run(&self, cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps);
}

pub trait GraphPivotProvider: Send + Sync {
    fn meta(&self) -> &SurfaceMeta;
    fn requires(&self) -> Vec<String>;     // components an entity must all have
    fn pivots(&self, cx: &GraphCx<'_>, entity_key: &str) -> Vec<PivotItem>;
    fn invoke(&self, item: &str, entity_key: &str) -> Vec<PluginEffect>;
}
```

`GraphCx` reads: `exists(key)`, `has(key, name)`, `value(key, name)`,
`get(&component, key)`, `components(key)`, `keys_with(name, limit)`,
`neighbors(key, relation, Dir::In | Dir::Out, limit)`. `GraphOps` writes:
`set(&component, key, &value)`, `remove(&component, key)`,
`relate(from, &relation, to)`, `unrelate(from, &relation, to)`, and the
`*_named` forms with a full name. A `PluginChange` has a `kind`
(`EntityAdded`, `EntityRemoved`, `EntityMerged`, `ComponentSet`,
`ComponentRemoved`, `RelationAdded`, `RelationRemoved`, `Resync`), the
entity's `key` (none for a removed entity), the `component` or `relation`,
and `other` (a relation's target, a merge's survivor). A `Resync` means
changes were dropped (the first run after loading, an overflow, a rebuild
of the graph): read again what you need.

A complete native example that counts the findings on each host is
[`crates/hexe-tui/tests/graph_plugin/example.rs`](../crates/hexe-tui/tests/graph_plugin/example.rs).

### Rhai: the functions

A script declares what it owns and reacts to in `fn graph()`:

```rhai
fn graph() {
    #{
        components: #{ risk: "Risk" },   // short name: title ("" for none); or a list of names
        relations: ["linked"],
        subscribe: #{ components: ["finding"], relations: ["found_on"], entities: false },
        pivots: ["risk"],                // graph_pivots is asked on entities with all of these
    }
}
```

A short name (`risk`) is the script's own (`plugin.<id>.risk`); a name with
a dot, or a built-in name, is taken as written.

| Function | Does |
|---|---|
| `graph_get(key, name)` | the component's value, `true` for a built-in component that is present, `()` when absent |
| `graph_has(key, name)` | whether the entity has the component |
| `graph_keys(name, limit)` | keys of up to `limit` entities with the component |
| `graph_neighbors(key, kind, "in" or "out", limit)` | keys related by `kind` |
| `graph_set(key, name, value)` | sets an own component (maps, arrays, strings, numbers, booleans) |
| `graph_remove(key, name)` | removes an own component |
| `graph_relate(from, kind, to)`, `graph_unrelate(from, kind, to)` | adds or removes an own relation |

`on_graph_change(changes)` gets an array of maps
`#{ kind, key, component, relation, to, into }` (only the fields that
apply; `kind` is `entity_added`, `entity_removed`, `entity_merged`,
`component_set`, `component_removed`, `relation_added`,
`relation_removed` or `resync`). Its writes are collected and checked like
a native plugin's.

`graph_pivots(entity)` gets `#{ key, components, values }`, where `values`
holds the script's own components on that entity by short name, and
returns rows `#{ id, label, group }` (`group` optional: `related`,
`enrich`, `evidence`). The read and write functions answer nothing there.
`graph_invoke(item, key)` returns effect maps, as `invoke` does for a
context-menu item.

### A worked example

[`docs/examples/plugins/graph-risk.rhai`](examples/plugins/graph-risk.rhai)
counts the findings on each host (on the host or on one of its ports or
endpoints), stores the count and a level as `risk`, and offers "Explain
risk" on every host that carries it. Its system, in full:

```rhai
fn on_graph_change(changes) {
    let hosts = #{};
    for c in changes {
        if c.kind == "resync" {
            for f in graph_keys("finding", 1000) {
                for place in graph_neighbors(f, "found_on", "out", 100) {
                    let h = host_of(place);
                    if h != () { hosts[h] = true; }
                }
            }
        } else if c.kind == "relation_added" || c.kind == "relation_removed" {
            if "to" in c {
                let h = host_of(c.to);
                if h != () { hosts[h] = true; }
            }
        } else if c.kind == "component_set" && "key" in c {
            for place in graph_neighbors(c.key, "found_on", "out", 100) {
                let h = host_of(place);
                if h != () { hosts[h] = true; }
            }
        }
    }
    for h in hosts.keys() {
        let n = findings_under(h);
        graph_set(h, "risk", #{ findings: n, level: level_of(n) });
    }
}
```

`host_of` walks `contains` up from a port or endpoint to its host;
`findings_under` walks it down and counts the distinct findings
`found_on` each place. Copy the file into `<config>/plugins/` and load
plugins from the Extensions tab.
