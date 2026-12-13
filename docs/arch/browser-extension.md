# Browser extension: HEXE's eyes and hands inside HEXE's own browser

Status: **Phase 0 design, revision 2. Not approved, nothing built.** Waiting on the open decisions in section 1.
Verified against `main` at `b4078b4` ("HEXE 0.3.0") on 2026-12-13, then rebased onto GitHub `main`
`799d65c7` ("HEXE 0.3.1"). The cited Q10 lines are unchanged there; the managed listener's
intercept hooks moved to `hexe-tui/src/engine/browser.rs:460`.
Paths are under `crates/` (`hexe-core/src/…`, `hexe-tui/src/…`) unless they start with `docs/`.
Marks follow `docs/design/managed-browser.md`:
- **V**: checked in this repository's code.
- **U**: a claim about Chromium made from memory, not checked today. Each **U** is a spike in the
  phase that first relies on it (section 12).

Working name: **Hexglass** (D5; "Scryer" collides with Scry, see D5).

## Revision 2: what the user decided (2026-12-13)

Verbatim:
> "i first want the extention to be only built into the hexe browser (chromium). Make it also have
> shortcuts and especially a HEXE-Shortcut that would be similar to our GoTo Submenu. Also add
> 'turn intercept on/off' to the roadmap list"

What follows from it:

1. **Target: HEXE's managed browser only** (Q10, `hexe-core/src/browser/`), which means
   **Chromium only**.
   - The tester's own Firefox or Chromium profile is parked (appendix A). Revision 1's Firefox
     matrix, pairing codes and CA probe moved there.
   - This **reverses two approved Q10 rules**:
     - "extensions off": `--disable-extensions` is at `browser/args.rs:34`, and
       `--load-extension` / `--disable-extensions-except` are refused at `browser/guard.rs:51-52`;
     - "no control channel" (`managed-browser.md` §12, last row).

     Section 4 lists exactly what changes in Q10 and what stays.
2. **Shortcuts, and a HEXE menu shaped like the navigation menu** (`shell.go_menu`, `Ctrl+G`,
   `docs/ux/shell.md` L20). Section 7.
3. **Intercept on/off from the browser** joins the phase list (BX4) and the protocol. Section 6.

Things that get **simpler** because the browser is HEXE's own:

| Revision 1 problem | Revision 2 answer |
|---|---|
| Pairing codes and a TUI Allow prompt | HEXE writes the extension and a **per-launch secret** into the profile when it launches the browser. The launch confirm dialog *is* the consent |
| Firefox vs Chromium proxy asymmetry (old D2) | Gone. Every request already goes through the managed listener, scope-enforced (`managed-browser.md` §8) |
| CA-trust detection, and the proxy change G3 | Gone. Trust is the project CA's SPKI pin on the command line (`managed-browser.md` §4.2, **V** T6). Nothing to detect. G3 is dropped |
| "Send to Traffic" for unproxied requests (old D7) | Gone. Every page request has a history row (`listener_port` = the managed port), so "send" always uses **wire bytes** |

## 0. Findings that still shape the design

1. **The bridge's own connection must not go through the managed proxy.**
   - HEXE's browser sends everything, loopback included, through its listener
     (`--proxy-bypass-list=<-loopback>`, `browser/args.rs:58`).
   - That listener **always refuses HEXE's own ports** (`managed-browser.md` §12, QA-1770).
   - So the extension's WebSocket to HEXE would be refused. Fix: one bypass entry for exactly
     the bridge's `127.0.0.1:<port>` (**U**: the host:port bypass syntax, spike in BX2).
   - Pages can then reach that port directly. The Origin check plus the secret (section 5) is
     what stops them.
2. **Plugins cannot host this** (`hexe-core/src/plugin/mod.rs:38-40`; `docs/EXTENSIONS.md` "What a
   plugin cannot do"). The HEXE side listens on a socket, asks for scope changes, toggles
   intercept and writes stores, so it is **core + engine, built like the Apprentice** (D3).
   ⚠ **That modifies HEXE core** (section 10).
3. **The graph world is derived from stores** ("the store rows stay the truth", `graph/mod.rs`;
   "the world never holds a value that is not saved", `hexe-tui/src/engine/graph.rs:353`).
   Browser state needs a store plus a feed (G4), never a direct `Commands::upsert`.
   - Since every request of HEXE's browser is recorded, cookies and requested endpoints
     **already** reach the graph through traffic ingest (`graph/feed.rs`).
   - Capture adds only what the wire never shows: storage, and endpoints the page names but has
     not requested yet.
4. **Intercept is one switch for both listeners.**
   - The managed listener is built on the same `inner.intercept_hooks`
     (`hexe-tui/src/engine/browser.rs:460`).
   - The TUI toggles through the Proxy tool, so edited held messages go out *with* their edits
     (`hexe-tui/src/app.rs:6096`).
   - So "Intercept off" from the browser turns intercept off **for HEXE**, not for the browser
     alone. Turning it off forwards every held request without a prompt and toasts the count
     (user decision 2026-12-06, `docs/design/decisions.md`). Both facts are visible in the menu
     (section 7).

## 1. Decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | Control transport | **Localhost WebSocket**, bound on `127.0.0.1:0` (ephemeral) **only while HEXE's browser runs**, like the managed listener.<br>**Provisioning, no pairing UI:** at launch HEXE writes `bridge.json` (port, 256-bit per-launch secret) into the extension directory inside the 0700 profile. It is *not* web-accessible, so pages cannot fetch it. The extension reads it with `fetch(chrome.runtime.getURL(...))`.<br>**Authentication:** an HMAC challenge, so the secret never crosses the wire. The Origin must equal the extension's fixed id. The secret is rotated every launch.<br>The control channel is separate from the proxy: a different listener, and it never carries target traffic. |
| D2 | The brief's per-tab proxy toggle | **Dropped for HEXE's browser, on purpose.** Routing a tab around HEXE would break Q10's "nothing leaves" guarantee. The extension gets **no `proxy` permission**, so it cannot weaken routing at all. Capability 1 becomes **status + scope + intercept** (section 3). |
| D3 | HEXE-side home | **Core + engine service, the "bridge"**: the codec and stores in `hexe-core/src/bridge/`, and the listener bound to `EngineHandle` in `hexe-tui/src/engine/bridge.rs`. Not a plugin (finding 2). ⚠ Touches core. |
| D4 | State-capture consent | **Confirmed.** In-scope hosts only, explicit action only, never passive. Storage **values are not stored by default** (keys, size, SHA-256 and a JWT-shape flag only). "Capture values" is a second explicit choice. Tokens reach the credential store only through "Save as credential". |
| D5 | Name | "Scryer" collides with **Scry**, HEXE's comparison overlay (`hexe-tui/src/scry/`, `Action::Scry`, keymap context `[scry]`). Recommendation: **Hexglass**, ids `glass.*`, no collision found. Alternatives with no collision: *Lantern*, *Seer*. No new lens. Output lands in Traffic, Map and Signals. |
| D6 | Where the extension runs | **Decided by the user: HEXE's managed browser (Chromium) only, first.** The user's own browsers and Firefox: appendix A, later. |
| D7 | Extension code: language and build | **Plain JavaScript (ES modules, MV3), no build step, no npm runtime dependency.** The files are embedded in the `hexe` binary (`include_str!`, as `browser/policy.rs:66` does for `self_traffic.txt`) and written into the profile at launch. Then `cargo build` needs no Node, and the shipped extension is exactly the reviewed source.<br>Unit tests use the built-in `node --test` (Node 22 is present in this container), and they are optional in `/gate` when `node` is absent.<br>**`webextension-polyfill`: not now.** It exists for Firefox, and Firefox is parked. One small `browser.js` alias module keeps the code ready for it (appendix A). |
| D8 | Canary DOM sightings | **A new sightings store** (G5). Today every canary hit needs a traffic transaction (`canary/mod.rs` `CanaryHit.txn`), and DOM-only reflections have none. |
| D9 | Registrable domain | **No public-suffix list.** HEXE has none and deliberately avoids guessing (`scanner/passive/util.rs:333`). The menu offers each parent of the host down to two labels as `Exact` + `Wildcard` (`Wildcard` excludes the apex, `scope/host.rs:380`), and the user picks one. |
| D10 | Entity-graph branch | Only `main` exists, and EG0–EG6 are ticked. Build against `main`. **Name another branch if there is one.** |
| D11 | *(new)* The HEXE shortcut and menu | **`Alt+G` opens the HEXE menu**, a popup shaped like the navigation menu (L20): the **same letters** for the same places, plus a "This page" column. Section 7. Plus three direct shortcuts that mirror HEXE's own chords: `Alt+T` intercept, `Alt+R` Recast, `Alt+A` add host to scope. The menu letters come from HEXE's keymap (`[browser_menu]`), so `keymap.toml` stays the one source. |
| D12 | *(new)* Branded Google Chrome | Chrome-branded builds ignore `--load-extension` (**U**: reported since Chrome 137, spike in BX2). The managed browser still launches there without the extension, and the confirm dialog says `Extension · unavailable on Google Chrome (it ignores --load-extension) · use Chromium`. The search order already puts open-source builds first (`managed-browser.md` §9). |
| D13 | *(new)* The example project | **Bridge allowed** (unlike the Apprentice), because the managed browser runs there and the tutorial can then teach the menu. Captures go into the temporary project and die with it. |
| D14 | *(new)* Intercept from the browser | **A real toggle of HEXE's one switch**, through the same app path as `Ctrl+T` (so held edits go out with their edits). Turning it off forwards held requests with no prompt, as in the TUI (decision 2026-12-06). The menu row and the toast both name the held count. The toolbar badge shows `N` held, because a hanging page in HEXE's browser is usually a held request. |

## 2. Inventory (what HEXE has today)

### 2.1 Control surfaces

| Surface | Where | Fit |
|---|---|---|
| `EngineHandle`, the one method API for the TUI and the Apprentice (CLAUDE.md rule 1) | `hexe-tui/src/engine/mod.rs:624` | the bridge binds here |
| Apprentice MCP server | `hexe-core/src/apprentice/protocol.rs` (newline JSON-RPC, raw TCP); listener `hexe-tui/src/engine/apprentice.rs:3724`, loopback-only, no authentication | the pattern to copy (opt-in, loopback, tiered, "no target-touching tool" assertion). Not usable by a browser |
| Managed browser (Q10) | `hexe-core/src/browser/{args,guard,profile,launch,listener,policy,trust,process}.rs`; engine `hexe-tui/src/engine/browser.rs`; design `docs/design/managed-browser.md` | **the host of the extension** (section 4) |
| WebSocket library | `tokio-tungstenite 0.30`, `handshake` feature (`hexe-core/Cargo.toml:243`) | server accept with header inspection is in that feature (**U** for the 0.30 function name; BX1 spike). **No new Rust crate** |
| HMAC | `ring` (already used by `browser/trust.rs` and `canary`) | the bridge's challenge |

### 2.2 Proxy, the managed listener and the CA

- **Main listener.** `127.0.0.1:8080` (`proxy/mod.rs:82`, `[proxy] listen`). Not used by HEXE's browser.
- **Managed listener.** `ManagedListener::start` (`hexe-tui/src/engine/browser.rs:410-420`). It binds an ephemeral loopback port only while the browser runs.
  - It has its own scope mode (`ScopeMode::ManagedBrowser`) and refuses outside scope once an include rule exists.
  - It never tunnels blind.
  - Its rows are `ToolSource::Proxy` with `listener_port`.
- **CA.** The **per-project CA** lives in `<project>/browser/ca/`. Its SPKI pin is on the command line (`browser/trust.rs`). The main listener uses the user-level CA (`cert/mod.rs`).

### 2.3 Scope

- **Model.** `Scope { include, exclude }`, where exclude wins (`scope/mod.rs:234`).
  - `ScopeRule { enabled, protocol, host: HostMatcher, port, path, comment }` (`scope/rule.rs:518`).
- **Runtime.** `EngineHandle::scope()`, `scope_view()`, `set_scope()` (`engine/mod.rs:708-743`).
- **Adding a host.** There is no `add_rule` method. The operator path is `AppRequest::IncludeHost(String)` (`hexe-tui/src/tools/mod.rs:409`) → Target's `include_host` (`tools/target/mod.rs:5007`).
  - It asks on the first include and is undoable.
  - Q10's refused-hosts list already uses it. **The bridge uses the same path.**

### 2.4 Recast, Ritual, Traffic

- **Recast and Ritual.** `RecastTab::from_message(request, target)` never sends (`recast/tab.rs:588`). The TUI routes `AppRequest::SendToRecast` / `SendToRecastAs { caution }` (`tools/mod.rs:283`). Ritual's equivalent is `ritual.send_to`. The template for a link (L7) is `recast/template.rs`.
- **Traffic** is a lens (`shell/lens.rs:28`) over `HistoryStore`.
  - Jumping to a row uses `AppRequest::ShowInTraffic` (`app.rs:5192`).
  - `ToolSource` is `Proxy | Recast | Ritual | Scanner | Apprentice | Extension | Tool(String)` (`history/mod.rs:91`).

### 2.5 Intercept

- **Controller.** `InterceptHandle` comes from `EngineHandle::intercept()` (`engine/mod.rs:702`). It has `is_enabled`, `set_enabled`, `toggle` and `pending` (`intercept/controller.rs:560-718`).
- **TUI path.** `Action::ToggleIntercept` (`app.rs:6096`) goes through the Proxy tool first, so edited held messages go with their edits.
- **Keys.** It is bound to `ctrl+t` (`keymap/mod.rs:1473`). The Held lens shows pending requests.

### 2.6 Navigation menu (what D11 mirrors)

- **Action.** `shell.go_menu`, `ctrl+g` / `ctrl+shift+g` (`keymap/mod.rs:1568`; `docs/ux/shell.md` L20).
- **Columns.** Two:
  - **Lenses**: Traffic `t`, Held `h`, Map `m`, Findings `f`, Signals `s`, Jobs `j`, Apprentice `a`, each with a live count.
  - **Tools and pages**: Recast `r`, Ritual `i`, Transmuter `u`, Comparer `c`, Settings `e`, Extensions `x`, and Bench `1`–`9`.
- **Behaviour.**
  - The letter sits **inside** the name, highlighted.
  - One letter runs the row and closes the menu.
  - Every row is an `Action` (mouse parity).
  - Letters live in the `[go_menu]` keymap context and are unique, enforced by a lint test.
  - A disabled row shows its reason where the count would be.

### 2.7 Entity graph, Canary, Oracle, Findings

- **Graph upsert.**
  - `Commands::upsert(impl Into<KeySpec>)` is idempotent and creates `Contains` (`graph/world/commands.rs:252`).
  - It is applied only by the engine's world task, through `feed` functions over store rows.
  - Kinds are `Host, Port, Endpoint, Param, Credential, Finding, Plugin` (`graph/world/key.rs:25`).
  - A cookie is a `Param` with `ParamLocation::Cookie`. There is **no storage kind**.
  - Never-requested endpoints use `SiteMap::discover` (`sitemap/mod.rs:972`) via `EngineHandle::discover_sitemap` (`engine/mod.rs:848`).
- **Canary.**
  - A token is `cnry_` + 10 base62 characters (`canary/mod.rs:60-79`). Definitions live in `<project>/canary.toml`.
  - The API is `EngineHandle::canary_*` (`engine/canary.rs:69-115`).
  - **Every hit has a `txn`.**
- **Oracle.**
  - A payload label is `<correlation 20, 0-9a-v><nonce 13, a-z2-7><custom 0..16>` (`oast/payload.rs:5-11`).
  - An `Interaction { id, kind, at, client_ip, …, payload_id }` is defined at `oast/interaction.rs:251`, and interactions are queried with `OastQuery` (`oast/store.rs:259`).
  - **There is no canary ↔ Oracle pairing.**
- **Findings.**
  - Created with `FindingsStore::create(draft, evidence)` (`findings/store.rs:676`). Evidence kinds are `Exchange | Note | Attachment | JobRun`. Provenance is `OriginKind::Oracle` (`findings/model.rs:217`).

### 2.8 Agents (`.claude/agents/`)

| Purpose | Agents |
|---|---|
| Build | `implementation-engineer` |
| Review | `qa-engineer`, `ux-engineer` |
| Testing | `qa-tester`, `playtester`, `chaos-playtester` |
| Dependency vetting | `dep-vetter` |
| Roadmap | `roadmap-surveyor`, `roadmap-gap-analyst`, `roadmap-risk-reviewer`, `roadmap-synthesizer`, `roadmap-verifier` |

Each phase follows CLAUDE.md's definition of done:

1. `implementation-engineer` builds the phase.
2. `qa-engineer` and `ux-engineer` review in parallel.
3. One fix round.
4. `qa-tester` runs it by keyboard **and** mouse.
5. The tutorial gate passes.
6. `/gate` passes.

## 3. The capabilities in HEXE's browser

Legend: **Direct** = an existing API. **Adapter** = existing pieces plus bridge glue. **Gap** = a
new HEXE-side piece (section 10).

### Capability 1: status, scope and intercept (replaces "proxy toggle"; D2)

| Item | Class | Entry point |
|---|---|---|
| Page status in the menu header: project, scope (`in`, `out`, `refused`), intercept state, held count | Adapter | `status` + `scope.check` + `event.intercept` |
| Add host to scope (`Alt+A`, menu `d`) | Adapter | `scope.add_host` → `AppRequest::IncludeHost` (Target's confirm + undo) |
| Add a parent domain (D9) | small Gap G2 (TUI only) | `AppRequest::IncludeHostAndSubdomains` |
| Refused page | Direct | the listener's own refusal page already offers `{scope.add_host}` (`managed-browser.md` §8). The menu adds the same row |
| **Intercept on/off** (`Alt+T`, menu `n`) | Adapter | `intercept.set {on}` → `Action::ToggleIntercept` via the app (`app.rs:6096`). The reply carries `forwarded: N` when turned off |
| Held badge | Adapter | `event.intercept {on, pending}` from `InterceptHandle::pending()` changes. The toolbar badge shows `N` |
| Go to Held (menu `h`) | Adapter | `hexe.go {to: "held"}` → `lens.held` |

### Capability 2: send to HEXE (wire bytes, always)

| Item | Class | Entry point |
|---|---|---|
| Page or request → Traffic (`Alt+G` then `t`, or the context menu) | Adapter | `history.find {method, url, started_ms, window_ms}`, filtered to the managed `listener_port` → `AppRequest::ShowInTraffic` |
| Page or request → Recast (`Alt+R`, menu `r`) / Ritual (menu `i`) | Adapter | the same lookup → the row's request → `AppRequest::SendToRecast` / `ritual.send_to`. A preloaded tab, **never sent** (rule 9) |
| Link → Recast | Adapter | `recast::template` (L7: same-origin session headers, else a bare `GET`) |
| Form → Recast | Adapter | the content script serialises it per method, action and enctype → `SendToRecastAs { caution: "built from the form, not sent" }` |
| Refused request (no history row) | — | the menu row is disabled with the reason `refused · not recorded`, and offers "Add host to scope" instead. Since 0.3.1 this happens only for an **excluded** host, or for an out-of-scope host while `Settings › Browser › Refuse out of scope` is on: that switch is **off by default** (user decision 2026-12-12, `managed-browser.md` §8). With it off, out-of-scope pages are recorded and every send row works |
| Several identical requests within the window | Adapter | the closest in time wins. The menu says `1 of N` |

### Capability 3: capture browser state (D4)

| Item | Class | Entry point |
|---|---|---|
| Cookies (incl. HttpOnly, `chrome.cookies.getAll`) | **Gap G4** | `capture.state` → browser-observation store → `feed::browser` → `Param(Cookie)` under the port's cookie root. Same natural key as traffic, so the same entity |
| localStorage / sessionStorage | **Gap G4** | a `client_storage` **component** on the origin's port entity (keys, size, SHA-256, JWT flag; values only with "Capture values") |
| Token → credential | Adapter | "Save as credential" → `creds` (OS keychain) → the existing credentials feed |
| Endpoints from fetch/XHR hooks, forms and in-page URLs | **Gap G4** | the store → `SiteMap::discover` + `Endpoint` with `seen: browser`. In scope only. Third-party URLs are counted, not stored |

### Capability 4: Canary markers and DOM sinks

| Item | Class | Entry point |
|---|---|---|
| Watch list | Adapter | `canary.watchlist` → the active canary ids (raw and URL-decoded forms) |
| Sink hooks + DOM watch | (extension) | section 8 |
| Report | **Gap G5** | `canary.sighting` → the sightings store → Signals › canary. **Unknown ids are dropped and counted** |

### Capability 5: Canary + Oracle

| Item | Class | Entry point |
|---|---|---|
| Pair a canary with a payload | **Gap G6** | `canary.toml` gets an optional `oast = "<payload id>"` field, and an action "Pair with Oracle payload" |
| Correlate | **Gap G6** | a sighting of C, plus an interaction on payload P paired with C, plus (optionally) the canary's traffic hit gives **one finding draft**. Evidence: an Exchange (the injecting request), a Note (sink, URL, stack), an Attachment (the interaction as JSON), and `Origin::Oracle` |
| Self-trigger guard | **Gap G6** | if HEXE's own browser loaded the payload URL, the draft is marked **self-triggered**. That case is visible in history: a managed-listener row to the Oracle domain inside the window |

## 4. What changes in Q10 (the managed browser) ⚠ core

| Q10 today | Revision 2 |
|---|---|
| `--disable-extensions` (`browser/args.rs:34`) | replaced by `--disable-extensions-except=<P>/hexglass` + `--load-extension=<P>/hexglass`. The latter is HEXE's own path only, built from typed values |
| `--load-extension` and `--disable-extensions-except` refused (`browser/guard.rs:51-52`) | **still refused in `extra_flags`** and for any path other than HEXE's. `check_managed_argv` allows exactly one pair, naming `<P>/hexglass`. Tests at `guard.rs:177,198` are extended, not removed |
| `--disable-component-extensions-with-background-pages`, `--disable-default-apps` | kept, so no other extension ever loads |
| `--proxy-bypass-list=<-loopback>` (`args.rs:58`) | `<-loopback>;127.0.0.1:<bridge port>`: the only direct connection (**U** syntax) |
| The profile seed is re-asserted every launch (`profile.rs`) | the extension files (embedded) and `bridge.json` are re-written every launch, so a page or user edit never persists. The directory is 0700 and the files 0600 |
| "No control channel" (`managed-browser.md` §12) | **one** control channel: the bridge. It is bound only while the browser runs, authenticated per launch, and **exposes no message that makes HEXE send to a target** (an asserted invariant, as `exposes_no_target_tool` does for the Apprentice) |
| `[browser]` config keys (`managed-browser.md` §14) | adds `extension = true` (global only, never from `project.toml`) |
| Confirm dialog (`managed-browser.md` §3) | one more line: `Extension  Hexglass 0.1 · control channel 127.0.0.1:<port> (this browser only) · Alt+G menu`, or the reason it is unavailable (D12) |
| Self-traffic list | unchanged. An unpacked extension with no `update_url` makes no update calls (**U**, asserted by the T2-style egress test in BX2) |
| Always-refused list | the bridge port is added to "HEXE's own listeners", so a *proxied* request to it is refused. Only the bypass reaches it directly |

**Kept from Q10, unchanged:**
- the sandbox;
- no CDP and no debugging port in production;
- the pin;
- the egress guarantees and their tests (T1–T8), which are re-run with the extension loaded.

## 5. The bridge (D1, D3)

**Listener.**
- It binds `127.0.0.1:0` when the browser launches and closes when the browser exits (the managed listener's lifecycle). A non-loopback address is refused in code.
- **Before the upgrade**, each refusal is counted in the browser's Jobs item:
  - `Host` must be `127.0.0.1:<port>`, otherwise 403 (DNS rebinding);
  - `Origin` must be exactly `chrome-extension://<hexglass id>`, otherwise 403.
- **The extension id** is fixed by a public `key` in the manifest. The id is derived from that key, so it is stable across launches (**U**: unpacked + `key` gives a fixed id, BX2 spike).
- **Limits:**
  - one live connection;
  - text frames only, 1 MiB per frame;
  - 50 messages/s;
  - a 10 s answer budget.
- Hostile input never panics: the codec is proptest-ed.

**Handshake.**
1. The server sends `challenge {nonce}`.
2. The client sends `hello {mac = HMAC-SHA256(secret, nonce ‖ "hexe-bridge-v1"), versions:[1]}`.
3. The server replies `welcome {version}` and pushes `event.status`.

A bad MAC closes the connection with 4003. The secret lives only in `bridge.json` (0600, in the 0700 profile) and in HEXE's memory, and it changes every launch.

**Protocol v1.** UTF-8 JSON, one message per text frame. Unknown fields are ignored, and **unknown `type`s fail loudly**.

```json
{ "v": 1, "id": 17, "type": "intercept.set", "body": { "on": false } }       // request
{ "v": 1, "re": 17, "type": "ok", "body": { "on": false, "forwarded": 3 } }   // reply
{ "v": 1, "re": 17, "type": "error", "body": { "code": "unsupported_type", "message": "…", "detail": { "type": "…" } } }
{ "v": 1, "type": "event.intercept", "body": { "on": true, "pending": 2 } }   // push
```

**Versioning.**
- The client names the versions it speaks in `hello`. If HEXE speaks none of them, it replies `error unsupported_version` and closes with 4001.
- Additive changes keep `v: 1`.
- HEXE writes the extension at every launch, so the two halves always ship together. The version check guards against stale files, not against skew in the field.

| Type (client → HEXE) | Body | Reply |
|---|---|---|
| `hello` | `mac`, `versions` | `welcome {version}` |
| `ping` | `{}` | `{t}` |
| `status` | `{}` | `project`, `example: bool`, `scope_generation`, `intercept {on, pending}`, `menu {letters…}` (section 7), `capabilities [...]` |
| `scope.check` | `urls [≤64]` | `[{url, status: in, out, excluded, refused}]` |
| `scope.add_host` | `host`, `subdomains: bool` | `pending_operator`, then `event.scope_decision {host, accepted}` |
| `intercept.set` | `on: bool` | `{on, forwarded}` |
| `hexe.go` | `to: traffic, held, map, findings, signals, jobs, apprentice, recast, ritual, settings`; `context {url, host}?` | `ok` (the TUI navigates; section 7) |
| `history.find` | `method`, `url`, `started_ms`, `window_ms ≤ 10000` | `[{history_id, status, started_ms}]` (≤ 5) |
| `traffic.show` | `history_id` | `ok` |
| `recast.open` / `ritual.open` | `{history_id}`, `{link: {url}}` or `{form: {...}}`; plus `provenance` | `ok` (a preloaded tab, never sent) |
| `capture.state` | `origin`, `cookies`, `storage {local, session}`, `endpoints`, `values: bool` | `recorded {…, dropped_out_of_scope}` |
| `canary.watchlist` | `{}` | `generation`, `ids [...]` |
| `canary.sighting` | `id`, `url`, `frame_url`, `where`, `snippet ≤ 512`, `stack ≤ 2048`, `when_ms` | `recorded` or `unknown_id` |

**Pushes:**
- `event.status`;
- `event.intercept {on, pending}`;
- `event.scope_changed {generation}`;
- `event.scope_decision`;
- `event.canary_changed {generation}`;
- `event.closing` (the project is closing or the browser is stopping).

**Error codes:**

| Code | Meaning |
|---|---|
| `unsupported_version` | no common protocol version |
| `unsupported_type` | unknown message type |
| `bad_body` | a field fails validation (`detail.field`) |
| `unauthorized` | not authenticated |
| `out_of_scope` | the URL is outside the project scope |
| `not_recorded` | a refused request has no history row |
| `no_project` | no project is open |
| `too_large` | over a size cap |
| `rate_limited` | over the message rate |
| `busy` | HEXE cannot answer in time |
| `denied` | the operator refused |
| `internal` | a HEXE-side error |

Every error is logged HEXE-side. **No message is a silent no-op**: a test enumerates every `type` and asserts a reply.

## 6. Trust and consent

| Data or action | Default | Gate |
|---|---|---|
| Extension and bridge | on with HEXE's browser (`[browser] extension = true`) | the launch confirm dialog names it. Off means the Q10 argv as today |
| Routing | always through HEXE (Q10) | no `proxy` permission: the extension cannot change it |
| Scope change | — | always Target's confirm and undo in the TUI. The browser only asks |
| Intercept on/off | — | the same as `Ctrl+T`. Its effect is HEXE-wide, and the menu row says so: `Intercept  on · all of HEXE` |
| Recast / Ritual | — | a preloaded tab, never sent |
| Cookies and storage | not captured | an explicit Capture on an in-scope page. Values are digested unless "Capture values" is ticked |
| Endpoint discovery | records nothing | the fetch/XHR hook buffers in the tab while it is in scope, and **sends only on Capture** |
| Canary watch | on for in-scope pages when the project has active canaries | a per-tab switch in the menu. It reports only HEXE's own tokens plus a ≤ 512-byte snippet (**please confirm**: passive within scope, but no user data) |
| Out-of-scope pages | no reporting script | content scripts are registered dynamically for in-scope patterns only (`chrome.scripting.registerContentScripts`) and rebuilt on `event.scope_changed` |
| Page-originated data | **untrusted** | MAIN-world hooks can be forged by the page. Everything is bounded, escaped like traffic in the TUI (`ui::escape`), and labelled "page-reported" |
| Permissions | — | `storage`, `contextMenus`, `cookies`, `webRequest` (observe only), `webNavigation`, `scripting`, `tabs`; host access `<all_urls>`. It is HEXE's own profile, so in-scope gating happens in code. **No `proxy`, `debugger`, `management`, `nativeMessaging` or `downloads`** |

## 7. Shortcuts and the HEXE menu (D11)

### 7.1 Direct shortcuts (Chrome `commands`)

Chrome lets an extension suggest **at most four** default keys. More commands can be declared
with no key and bound by the user at `chrome://extensions/shortcuts` (**U**: the limit and the
allowed modifiers, BX3 spike). The defaults mirror HEXE's own chords with `Alt` instead of `Ctrl`.
`Ctrl+G`, `Ctrl+T` and `Ctrl+R` are the browser's find-next, new tab and reload.

| Default | Command | Mirrors in HEXE |
|---|---|---|
| **`Alt+G`** | **open the HEXE menu** (`_execute_action`) | `Ctrl+G` navigation menu |
| `Alt+T` | intercept on/off | `Ctrl+T` |
| `Alt+R` | this page's request → Recast | `Ctrl+R` |
| `Alt+A` | add this host to scope | Map's `a include` |
| *(no default)* | Ritual, Traffic, Held, Capture state, Watch canaries | — |

**`keymap.toml` stays the source.**
- A new context **`[browser]`** holds these four bindings.
- HEXE writes them into the manifest's `suggested_key` when it writes the extension at launch.
- Chrome may apply suggested keys only at first install (**U**). If so, HEXE also writes the
  profile's stored shortcut entries during seeding, the same way it re-asserts preferences
  (**U**, BX3 spike). If neither works, the menu's footer shows the live key Chrome reports
  (`chrome.commands.getAll`), so the menu never shows a binding that is not real.
- HEXE's help overlay and palette get a section **"HEXE's browser"** listing them.

### 7.2 The HEXE menu (the extension's popup)

It opens with `Alt+G` or the toolbar icon. Its shape and rules follow L20: two columns, the
letter highlighted **inside** the name, one letter runs the row and closes the menu, `Esc` closes,
every row is clickable, a disabled row shows its reason where the count would be, and letters are
unique.

```
┌ HEXE ─ shop.example · in scope · Intercept on (all of HEXE) · 2 held ───────────┐
│ Go to in HEXE            │ This page                                            │
│  Traffic   this page  t  │  Recast            r                                 │
│  Held      2          h  │  Ritual            i                                 │
│  Map       this host  m  │  Intercept off     n   forwards 2 held               │
│  Findings  3          f  │  Add to scope      d   (asks in HEXE)                │
│  Signals   1 sighting s  │  Capture state…    c                                 │
│  Jobs      0          j  │  Watch canaries    w   on                            │
│  Apprentice           a  │  Settings          e                                 │
├──────────────────────────┴──────────────────────────────────────────────────────┤
│ Alt+G menu · Alt+T intercept · Alt+R Recast · Alt+A scope        letter · Esc   │
└─────────────────────────────────────────────────────────────────────────────────┘
```

- **The left column is HEXE's Lenses column, with the same letters** (`t h m f s j a`), so the
  muscle memory carries over.
  - Each row moves **the TUI** to that place, focused on the current page where that makes
    sense: Traffic filtered to this page's host, Map on this host's entity
    (`graph.entity_focus`), Signals on this page's sightings, Held as is.
  - HEXE cannot raise its terminal window, so it toasts `From the browser · Map › shop.example`
    and the user switches windows. The popup says `Opened in HEXE` and closes.
- **The right column is "This page".** It reuses HEXE's letters where the meaning is the same
  (Recast `r`, Ritual `i`, Settings `e`). The new rows take a letter inside their name that is
  free in the menu:
  - Intercept `n` (`i` belongs to Ritual);
  - Add to scope `d` (`a` belongs to Apprentice);
  - Capture `c`;
  - Watch `w`.
- **Counts and state come from `status` and the pushes**, never from a page.
- **Letters are HEXE's.** They live in a new keymap context **`[browser_menu]`** (rebindable,
  linted unique, listed in help), are sent in `status.menu`, and the popup draws what it
  receives.
- **Keys are read only by the popup**, never by a page `keydown` listener. Pages cannot see,
  steal or collide with them.
- **Disabled reasons**, in HEXE's wording:
  - `HEXE's page` on `http://hexe/`;
  - `refused · not recorded` on a refused page;
  - `out of scope` for Capture;
  - `no canaries` for Watch;
  - `not connected` for everything while the bridge is down, with the header saying why.
- **Right-click context menus** offer the same verbs on a link, a form, a selection or the page:
  `HEXE › Send to Recast`, `… Ritual`, `… Show in Traffic`, `… Add host to scope`.

**Rules 10 and 11 (CLAUDE.md, HEXE 0.3.1).** Everything the bridge does to the TUI is an
**`Action` dispatched through the one dispatcher, on a node of the semantic tree**
(`docs/arch/semantic-tree.md`). This covers `hexe.go`, `intercept.set`, `scope.add_host`,
`traffic.show`, `recast.open` and `ritual.open`.
- The bridge never pokes `AppState` or a tool directly. It is one more input source next to keys,
  mouse, palette and agents. So every browser-triggered change is also visible and replayable as
  a node action.
- It never gets a path the tree's agent surface is denied. Scope changes stay behind Target's
  confirm, and nothing the bridge can dispatch sends traffic.
- `docs/ux/hexglass.md` (BX3) carries a **tree schema**: the HEXE-side nodes (Settings › Browser ›
  Extension row, the browser Jobs item's bridge line, the toasts) and which actions arrive from
  the bridge. Browser-reported text (sightings, page titles, hosts) is marked
  **target-controlled**.
- G7's "lens with a context" is built as node actions of the lens subtree. There is no
  classic-shell variant (rule 11).

**TUI-side Gap G7 (TUI only, not core).** A request to open a lens *with a context*:
- Traffic with a host filter;
- Map focused on an entity;
- Signals on sightings.

`lens.*` actions exist today but take no context.

## 8. Sink instrumentation (BX7)

| Sink | Hook | Note |
|---|---|---|
| `innerHTML` / `outerHTML` setters (Element, ShadowRoot) | wrap the prototype's property descriptor | |
| `insertAdjacentHTML`, `Range.createContextualFragment`, `DOMParser.parseFromString` | wrap the method | |
| `document.write` / `writeln` | wrap | |
| `eval`, `Function`, string `setTimeout` / `setInterval` | wrap the global, keeping `name` and `length` | |
| `setAttribute` / `setAttributeNS` for `on*`, `src`, `href`, `srcdoc`, `action`, `formaction`, `xlink:href`; the `.src` / `.href` setters | wrap | |
| `location` assignment | **not hookable**: `[LegacyUnforgeable]` (**U**) | `webNavigation.onBeforeNavigate` with the canary in the URL; sink `navigation` |
| DOM text and attributes by any route | MutationObserver + an initial walk | sink `dom-text` / `dom-attr`, no stack |

- **Install time.** Hooks run in the MAIN world at `document_start`, in all frames including
  `about:blank` and `srcdoc` (`world: "MAIN"`, `match_origin_as_fallback`; **U**: Chromium ≥ 111).
- **Relay.** Hooks relay to the isolated-world script by `window.postMessage` with a per-page
  random channel id. That id is not a secret from the page; it only avoids collisions.
- **Cost.** A hook tests its string argument against one precompiled regex of the watch list. If
  it does not match, it calls the original at once.
- **Detection.** Pages can detect the wrappers. That is acceptable for testing, and is said in the
  extension's README.

## 9. Extension source layout (D7)

```
crates/hexe-core/src/browser/hexglass/        embedded with include_str!; written to <P>/hexglass at launch
  manifest.json            MV3, Chromium; `key` fixes the id; commands from [browser] (templated)
  browser.js               the one alias module (chrome.* today; webextension-polyfill later)
  background/  bridge.js  status.js  menus.js  webrequest.js  capture.js
  content/     relay.js (isolated)  hooks.main.js (MAIN)  dom-watch.js  forms.js
  ui/          menu.html  menu.js  menu.css           # the popup = the HEXE menu
  test/        *.test.mjs  (node --test: protocol, scope match, form serialisation, menu letters)
```

- A Rust test asserts that the embedded file table equals the directory, so no file is
  forgotten or stale.
- A second Rust test checks the manifest: the permission list in section 6, and no `proxy`.
- `/gate` gets an optional `node --test` step that is skipped with a message when `node` is
  absent.
- **No npm dependency at all** in this phase. If one is ever wanted, it goes through `dep-vetter`.
- **End-to-end tests.** The container's Chromium can run them through the managed-browser test
  builder, which may add `--remote-debugging-pipe` in tests only (`managed-browser.md` §11 T3).

## 10. HEXE-side changes (⚠ core: approval needed)

| Id | Where | What | Size |
|---|---|---|---|
| **G1** | **core** `hexe-core/src/bridge/{mod,protocol,auth}.rs`; TUI `engine/bridge.rs` | codec, HMAC handshake, listener with the browser's lifecycle, BridgeApi over `EngineHandle`, the no-target-send assertion | large |
| **G1b** | **core** `browser/{args,guard,profile,launch}.rs`, `browser/hexglass/` | the Q10 changes of section 4, embedded extension files, `bridge.json`, the `[browser] extension` key, confirm-dialog line | medium |
| G2 | TUI `tools/mod.rs`, `tools/target` | `AppRequest::IncludeHostAndSubdomains` | small |
| **G4** | **core** browser-observation store + `graph/feed.rs` `browser` + sitemap source | capability 3 | medium |
| **G5** | **core** `canary/` | sightings with no `txn` | medium |
| **G6** | **core** `canary/config.rs`, engine, findings adapter | pairing, correlation, self-trigger guard | medium |
| G7 | TUI `shell/`, `app.rs` | go to a lens with a context (host filter, entity focus) | small |
| G8 | TUI `keymap/` | contexts `[browser]` and `[browser_menu]`, help section, lint | small |
| ~~G3~~ | — | ~~HTTPS self-probe for CA trust~~: not needed in HEXE's browser (pin). Appendix A keeps it for later | — |

## 11. Phases (checklist proposal, prefix `BX`, unused today)

> Proposed text for `PROJECT_CHECKLIST.md`. It is not added until you approve.

- [ ] **BX0**: this design (revision 2) approved; decisions recorded in `docs/design/decisions.md`; `managed-browser.md` gets a "Decided by the user (2026-12-13)" entry for the Q10 changes.
- [ ] **BX1**: the bridge (G1). Ephemeral loopback listener; Host/Origin gate; HMAC handshake; codec v1 with loud `unsupported_type`; `ping`/`status`; caps; no-target-send assertion. Tests: codec round-trip and proptest no-panic, the Origin/Host matrix, a bad MAC, a reply for every type. *Spike: `tokio-tungstenite` 0.30 accept with header callback.*
- [ ] **BX2**: extension in HEXE's browser (G1b) + skeleton. Q10 argv/guard/profile changes; embedded files; `bridge.json`; bypass for the bridge port; confirm-dialog line; `[browser] extension`; the popup showing connection status; a round-trip ping. Tests: the extended `guard` tests, the embedded-table test, the manifest-permissions test, the egress tests T2/T7 with the extension loaded. *Spikes: fixed id from `key`, host:port bypass syntax, branded Chrome and `--load-extension` (D12), no update calls.*
- [ ] **BX3**: **shortcuts and the HEXE menu** (D11, G7, G8). `Alt+G` menu with both columns, live counts, disabled reasons; `Alt+T`/`Alt+R`/`Alt+A`; `[browser]` and `[browser_menu]` keymap contexts; help section; context menus; `hexe.go`. UX spec `docs/ux/hexglass.md` first, with its **tree schema** (rule 10, tree gate) and tutorial checklist. Bridge-driven changes are dispatched as node actions. *Spikes: the commands limit and modifiers, re-applying changed keys on a kept profile.*
- [ ] **BX4**: **capability 1: scope and intercept**. `scope.check`/`add_host` (G2); **turn intercept on/off from the browser** (`intercept.set`, `event.intercept`, held badge, `forwarded: N` toast; D14); Go to Held.
- [ ] **BX5**: **capability 2: send to HEXE**. `history.find`, Traffic, Recast, Ritual; link and form templates; `1 of N`; refused-request reasons.
- [ ] **BX6**: **capability 3: capture state** (G4). Store + feed; digests vs values; "Save as credential"; fetch/XHR/form/in-page discovery.
- [ ] **BX7**: **capabilities 4 and 5** (G5, G6). Sightings store; MAIN-world sink hooks + DOM watch; canary ↔ Oracle pairing, correlation, self-trigger guard, finding draft.
- [ ] **BX8** *(parked)*: the user's own browsers and Firefox (appendix A).

Each phase follows CLAUDE.md's definition of done and is **committed after the phase**, with a
Conventional Commit naming its `BX` id.

## 12. Manual end-to-end tests (one per phase)

Use a real project with the demo shop or a lab target in scope. The example project also works (D13).

**BX1.**
1. Start the bridge from a test harness on an ephemeral port.
2. `websocat` with no Origin: 403. With `Origin: https://evil.example`: 403. With the right Origin and a wrong MAC: closed with 4003.
3. With the right MAC: `welcome`. Send `{"v":1,"id":2,"type":"nope","body":{}}`: `error unsupported_type`, and HEXE's log names it.

**BX2.**
1. Run `browser.launch`: the dialog shows the `Extension` line. Launch: the toolbar icon is present, and the popup reads `connected · <project>`.
2. Close the browser: the bridge port is closed (`ss -ltn`).
3. Relaunch: a new port and secret; it connects.
4. Set `[browser] extension = false`: the argv equals Q10's, and there is no icon.
5. From a page, `new WebSocket("ws://127.0.0.1:<port>")`: refused (403).

**BX3.**
1. `Alt+G` opens the menu. `t` moves HEXE to Traffic filtered to the host. `m` moves it to Map on the host. `Esc` closes.
2. Click a row: the same result as its letter.
3. On `http://hexe/`, the page rows are disabled with `HEXE's page`.
4. Rebind a menu letter in `keymap.toml` and relaunch: the menu shows the new letter. HEXE's help lists the browser keys.
5. `Alt+T`, `Alt+R` and `Alt+A` work. If Chrome shows a different key at `chrome://extensions/shortcuts`, the menu footer shows that key.

**BX4.**
1. `Alt+T` turns intercept on: HEXE's status shows it. Load a page: the badge shows `1` and the menu shows `Held 1`. `h` moves HEXE to Held.
2. `Alt+T` turns it off: the page loads, and the toast says `forwarded 1`.
3. An edited held request goes out with the edit.
4. On an out-of-scope page, `Alt+A`: HEXE asks. Accept: the menu header says `in scope`. Undo in Target: back to `out`.

**BX5.**
1. `Alt+R` on a page: a Recast tab with the exact wire bytes, and nothing sent.
2. Right-click a link: Recast from the template. Right-click in a form: fields, method and enctype are correct (multipart included).
3. On a refused page, the Recast row reads `refused · not recorded`.

**BX6.**
1. Capture on an out-of-scope page is disabled.
2. On an in-scope page: Map shows the cookies (HttpOnly included) and storage digests. "Capture values" adds the values. "Save as credential" puts the JWT in Map › creds.
3. Unvisited fetch paths become never-requested Map nodes.
4. Reopen the project: all of it is still there.

**BX7.**
1. A lab DOM-XSS writes the canary via `innerHTML`: Signals shows a sighting with sink, URL and stack.
2. A page that forges an unknown id: dropped and counted.
3. Pair the canary with an Oracle payload and trigger the lab's blind callback from another client: one finding draft.
4. HEXE's browser loads the payload itself: the draft is marked self-triggered.

## 13. Open questions

1. Canary watch on by default in scope (section 6): yes or no?
2. Should the `Alt+*` defaults be different? Chrome on Linux leaves `Alt+letter` mostly free (**U**). `Alt+G` mirrors `Ctrl+G` most directly.
3. Should a sighting link to the history row of the page that carried it, as "page"? (Recommendation: yes, as a link. Hits stay wire-only.)

## Appendix A: later, the tester's own browsers and Firefox (BX8, parked)

Revision 1's design for a *store-installed* extension in the user's own Chrome or Firefox profile,
pointed at the main proxy, is kept here for when BX8 is taken up:

- **Pairing.** A one-time code shown in HEXE plus a TUI `Allow` naming the extension origin, then
  an HMAC challenge, then a hash-only `paired-browsers.toml` in the user state dir with revoke.
  It is needed because HEXE does not write that profile.
- **Proxy routing.**
  - **Firefox:** `proxy.onRequest` gives real per-tab and per-container routing (`details.tabId`,
    `cookieStoreId`). In-scope hosts are always routed, so service-worker requests
    (`tabId = -1`) are not lost. Loopback targets need `network.proxy.allow_hijacking_localhost`,
    which an extension cannot set (**U**).
  - **Chromium:** `chrome.proxy` with a PAC script, which is **profile-wide**: no per-tab routing,
    and https paths are stripped (**U**). The modes are scope-PAC or everything, with the badge
    reading "profile" and a dedicated profile recommended.
- **Sending.** An unproxied request goes to Recast only, marked "rebuilt" (not wire bytes), and
  never to Traffic.
- **CA trust detection.** Needs G3: the proxy accepts `CONNECT hexe:443` and serves
  `https://hexe/ca-check` with the CA fingerprint (today it is refused at `proxy/session.rs:891`).
  On Firefox, `webRequest.getSecurityInfo` is an additional check (**U**).
- **Code.** The same tree. `browser.js` switches to `webextension-polyfill`, Firefox gets its
  manifest variant (event page instead of service worker), and the build gains an esbuild step
  only then (via `dep-vetter`).
