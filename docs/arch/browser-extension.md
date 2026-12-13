# Browser extension: HEXE's eyes and hands in a real browser

Status: **Phase 0 design. Not approved, nothing built.** Waiting on D1–D10 (section 1).
Verified against `main` at `b4078b4` ("HEXE 0.3.0") on 2026-12-13. `main` is the only branch on the
remote, so the entity-graph API below is `main`'s (D10).
Paths are under `crates/` (`hexe-core/src/…`, `hexe-tui/src/…`) unless they start with `docs/`.
Marks follow `docs/design/managed-browser.md`. **V** means checked in this repository's code. **U**
means a claim about Firefox or Chromium made from memory, not checked today. Each **U** is a spike
item in the phase that first relies on it (section 11).

Working name in this note: **the extension**. "Scryer" is D5, and it collides with an existing name.

## 0. What the inventory changed (read this first)

Four findings change the brief's shape. They are why D3, D6, D7 and D8 exist.

1. **HEXE already has a managed browser (Q10), and it forbids extensions on purpose.**
   `hexe-core/src/browser/` launches the installed Chromium with a per-project profile, a
   per-project CA pin and its own scoped loopback listener.
   - Its argv carries `--disable-extensions`.
   - Its refusal list includes `--load-extension`.
   - Its threat model says HEXE "reads nothing from the browser but its stderr … and its proxied
     traffic", and that the browser has "no control channel" (`docs/design/managed-browser.md`
     §5, §12).

   An extension inside the managed browser therefore reverses approved Q10 decisions (D6). This
   design targets **the tester's own Firefox or Chromium profile**, which they point at the main
   proxy by hand, as the walkthrough already describes.
2. **No browser can speak HEXE's only external API today.**
   - The Apprentice MCP server is newline-delimited JSON-RPC over a raw loopback TCP socket
     (`hexe-core/src/apprentice/protocol.rs:6`, bound in `hexe-tui/src/engine/apprentice.rs:3724`).
   - It has no authentication; it relies on being loopback-only.
   - A WebExtension cannot open raw TCP. Every localhost port is also reachable from any web page
     through WebSocket or fetch, so an authenticated, Origin-checked channel is a **Gap** (G1).
3. **Plugins cannot host this.** A plugin gets no network client and cannot send
   (`hexe-core/src/plugin/mod.rs:38-40`). It cannot create entities and cannot make a scope decision
   (`docs/EXTENSIONS.md` "What a plugin cannot do"). The HEXE-side half listens on a socket, adds
   scope rules, opens Recast tabs and writes stores, so it **must be core + engine, like the
   Apprentice** (D3). ⚠ **That means modifying HEXE core**, which needs your approval (section 9).
4. **The graph world is derived from stores, never written directly.** The graph module says
   "the store rows stay the truth; the world is derived from them and rebuilt when they go"
   (`hexe-core/src/graph/mod.rs`). The edit path also guarantees that "the world never holds a
   value that is not saved" (`hexe-tui/src/engine/graph.rs:353`).
   - Calling `Commands::upsert` from the extension would vanish at the next rebuild.
   - Browser state therefore needs a **store plus a feed function** (G4), not a direct upsert.
   - Corollary: when the tab is proxied, cookies and requested endpoints **already** reach the
     graph through traffic ingest (`graph/feed.rs`). Capability 3 only adds what the wire never
     shows: storage, and endpoints the page names but has not requested.

## 1. Decisions for you

| # | Question | Recommendation |
|---|---|---|
| D1 | Control transport | **Localhost WebSocket** `ws://127.0.0.1:<port>`, off by default and started by an action (the Apprentice's "opt-in and loud" pattern). Pairing needs **both** a one-time code shown in HEXE **and** a TUI `Allow` prompt naming the extension origin. After pairing, the extension proves a stored secret by HMAC challenge, and the secret never crosses the wire again. Origin and Host are checked before the upgrade. The channel is separate from the MITM proxy, on a different listener and port. Native messaging was considered and rejected (section 5.1). |
| D2 | Firefox vs Chromium proxying | **Firefox:** real per-tab, per-container and per-host routing with `proxy.onRequest`. **Chromium:** no per-tab routing exists. The toggle becomes **profile-wide**, with two modes: *scope PAC* (in-scope hosts go to HEXE, the rest direct) and *everything*. The toolbar says "profile-wide" on Chromium and never pretends otherwise. A dedicated Chromium profile for testing is recommended. Section 7. |
| D3 | HEXE-side home | **Core + engine service, the "bridge"**, modelled on the Apprentice: the pure codec and stores in `hexe-core/src/bridge/`, and the listener bound to `EngineHandle` in `hexe-tui/src/engine/bridge.rs`. **Not a plugin**: plugins may not hold a network handle, create entities or decide scope (finding 3). ⚠ This touches core. |
| D4 | State-capture consent | **Confirmed as briefed, with additions.** Capture only for in-scope hosts, only on an explicit action, never passively. Storage values are **not stored by default**: keys, sizes, a SHA-256 and a JWT-shape flag only. "Capture values" is a second, explicit choice. A token found in storage goes to the credential store (OS keychain) only through "Save as credential". |
| D5 | Name, and the HEXE-side surface | **"Scryer" collides**: Scry is HEXE's comparison overlay (`hexe-tui/src/scry/`, `Action::Scry`, keymap context `[scry]`). Recommendation: **Hexglass**, with ids `glass.*`, no collision found, and a witch's looking-glass. Alternatives with no collision: *Lantern*, *Seer*. **No new lens and no Bench tool** (Bench is the rail's tool list, `shell/app_rail.rs:267`). The bridge gets a Settings section (port, pair, paired browsers, revoke), a status-bar chip while it runs, and its output lands in the existing lenses: Traffic, Map, and Signals (canary sightings). |
| D6 | *(found)* Allow the extension in HEXE's managed browser? | **No, not in v1.** It reverses Q10's "extensions off / no control channel". The managed browser already provides capability 1 natively. Revisit as its own design note if you want it. |
| D7 | *(found)* "Drop into Traffic" for a request HEXE did not proxy | **Only proxied requests go to Traffic.** Raw bytes are authoritative (rule 2), and a request rebuilt from `webRequest` is not wire bytes. A proxied request is already a Traffic row, so "Send to Traffic" jumps to and highlights it (`AppRequest::ShowInTraffic`). An unproxied one goes **to Recast only**, as a preloaded tab marked as rebuilt (`AppRequest::SendToRecastAs { caution }`, which exists). |
| D8 | *(found)* Where canary DOM sightings live | **A new store of "sightings"** (G5). Today every canary hit needs a history transaction id (`canary/mod.rs` `CanaryHit.txn`). A DOM-only reflection, which is the whole point of capability 4, has no transaction. Sightings show in Signals › canary next to traffic hits, marked "browser · page-reported". |
| D9 | *(found)* Registrable domain | **No public-suffix list.** HEXE has none, and it deliberately avoids guessing (`scanner/passive/util.rs:333`). The popup offers each parent of the host down to two labels and the user picks one: e.g. `a.b.shop.co.uk` offers `b.shop.co.uk` and `shop.co.uk`, each as `Exact` + `Wildcard`, because `Wildcard` excludes the apex (`scope/host.rs:380`). Adding a PSL crate is the alternative, through `dep-vetter`. |
| D10 | *(found)* Entity-graph branch | The brief says to build against the branch you name. **Only `main` exists**, and EG0–EG6 are ticked (`PROJECT_CHECKLIST.md:494-501`). Recommendation: build against `main`'s `graph::world` and feed APIs. **Please name another branch if there is one.** |

## 2. Inventory (what HEXE has today)

### 2.1 External control surfaces

| Surface | Where | Fit for the extension |
|---|---|---|
| `EngineHandle`, the one method API the TUI and the Apprentice share (CLAUDE.md rule 1) | `hexe-tui/src/engine/mod.rs:624` | **The bridge binds here**, as the Apprentice does |
| Apprentice MCP server | protocol `hexe-core/src/apprentice/protocol.rs`; listener `hexe-tui/src/engine/apprentice.rs:3724` (`start_tier`); default socket at `:208` | Pattern to copy: opt-in, loopback-only, refused in the example project, tiered tools. **Not usable as-is**: raw TCP, no authentication, MCP-shaped |
| Managed browser | `hexe-core/src/browser/`, `hexe-tui/src/engine/browser.rs`, `docs/design/managed-browser.md` | Not a target for the extension (D6). Reused ideas: refusal page, "always refused" own-port and metadata rule, self-host `http://hexe/` |
| WebSocket library | `tokio-tungstenite 0.30`, `handshake` feature (`hexe-core/Cargo.toml:243`) | Server accept with header inspection (`accept_hdr_async`) is in that feature (**U** for the exact name in 0.30; checked in BX1). **No new Rust crate** |

### 2.2 MITM proxy and CA

- **Listener.** `ProxyServer::start` is in `hexe-core/src/proxy/mod.rs`.
  - `DEFAULT_LISTEN` is `127.0.0.1:8080` (`:82`).
  - It is configured as `[proxy] listen` (`hexe-tui/src/config/settings.rs:399-416`, `docs/CONFIG.md:918`), with `127.0.0.1:0` meaning ephemeral.
  - Restarts go through `EngineHandle::restart_proxy_on` (`engine/mod.rs:1743`).
  - It has **no proxy authentication** (no key exists).
- **CA.** `CertAuthority` (`hexe-core/src/cert/mod.rs`) uses ECDSA P-256.
  - The files are `hexe-ca-key.pem` (0600) and `hexe-ca-cert.pem` in the config `ca/` dir.
  - It computes `fingerprint` and `spki_sha256` (`:198-200`).
  - The managed browser additionally has a **per-project** CA (`<project>/browser/ca/`). The main listener uses the user-level CA.
- **How the CA is surfaced.** `http://hexe/cert` and `http://<listen>/cert` serve the PEM (`proxy/session.rs:192-212`). Self-host names are `SELF_HOSTS = ["hexe"]` (`:167`).
- **Gap G3.** `CONNECT hexe:443` is **refused** ("refusing to CONNECT to the proxy itself", `session.rs:891-897`). So no HTTPS self-probe exists, and Chromium has no other way to test CA trust (section 8).

### 2.3 Scope

- **Model.** `Scope { include, exclude: Vec<ScopeRule> }`, where exclude wins (`scope/mod.rs:234`).
  - `ScopeRule { enabled, protocol, host: HostMatcher, port, path, comment }` (`scope/rule.rs:518`).
  - `HostMatcher::{Any, Exact, Wildcard, Regex, Ip, Cidr}` (`scope/host.rs:380`). `Wildcard` is strict subdomains only.
- **Runtime owner.** `EngineHandle::scope() -> &SharedScope`, `scope_view()`, and `set_scope(Scope)`, which notifies, informs the graph and saves (`engine/mod.rs:708-743`).
- **Adding a host.** There is **no `add_rule` engine method**. The operator path is `AppRequest::IncludeHost(String)` (`hexe-tui/src/tools/mod.rs:409`), handled by Target's `include_host` (`tools/target/mod.rs:5007`).
  - It asks on the first include and is undoable.
  - Q10's refused-hosts list already uses it.
  - **The bridge uses this same path (Adapter)**, so the operator sees and can undo every scope change the browser requests.
- **Registrable domain:** none (D9).

### 2.4 Recast and Traffic

- **Recast.** `RecastTab::from_message(request: HttpMessage, target: Target)` builds a tab and never sends (rule 9; `hexe-core/src/recast/tab.rs:588`).
  - The UI routes `AppRequest::SendToRecast { request, target }` and `SendToRecastAs { request, target, title, caution }` (`hexe-tui/src/tools/mod.rs:283`) to `tools/recast.rs:1990`.
  - The template for a discovered URL (L7: same-origin session headers, else a bare `GET`) is `hexe-core/src/recast/template.rs`. **This is the link path.**
  - There is no `EngineHandle` method to open a tab, because opening a tab is a UI act.
- **Traffic** is a **lens**, not a tool (`hexe-tui/src/shell/lens.rs:28`). Its views are `All` (Logger), `Proxy` (HTTP history) and `Sockets`, all over `HistoryStore`.
  - Inserts go through `HistoryStore::insert(Vec<NewEntry>)` (`hexe-core/src/history/store.rs:478`).
  - `ToolSource` is `Proxy | Recast | Ritual | Scanner | Apprentice | Extension | Tool(String)` (`history/mod.rs:91`).
  - Jumping to a row uses `AppRequest::ShowInTraffic` (`hexe-tui/src/app.rs:5192`).

### 2.5 Entity graph

- **Upsert by natural key.** `Commands::upsert(impl Into<KeySpec>) -> Handle` is idempotent and creates the parent → child `Contains` relation (`hexe-core/src/graph/world/commands.rs:252`). The helpers are `host`, `port`, `endpoint`, `param` and `upsert_durable(&DurableKey)`.
  - These commands are applied **only by the engine's world task**, through `feed` functions over store rows (`graph/feed.rs`: traffic, assets, findings, credentials).
- **Kinds.** `KeyKind::{Host, Port, Endpoint, Param, Credential, Finding, Plugin}` (`graph/world/key.rs:25`).
  - A cookie is a `Param` with `ParamLocation::Cookie` under the port's cookie-root endpoint (`components/endpoint.rs:79`).
  - **There is no kind for client storage.**
- **Plugins.** A plugin can only add namespaced components and relations on existing entities (`plugin/graph.rs:908-915`). It cannot upsert.
- **Discovered, never requested endpoints** exist for tool output: `SiteMap::discover` (L6/U8, `hexe-core/src/sitemap/mod.rs:972`) via `EngineHandle::discover_sitemap` (`engine/mod.rs:848`). Persistence of a new source is part of G4.

### 2.6 Canary

- **Token.** `cnry_` + 10 base62 characters, from the ring CSPRNG (`hexe-core/src/canary/mod.rs:60-79`).
  - The definitions live in `<project>/canary.toml` (`canary/config.rs:34`).
  - The engine API is `EngineHandle::canary_create/remove/set_active/rename/add_form` (`engine/canary.rs:69-115`).
- **Matching.** A single Aho-Corasick automaton scans history inserts (`CanaryEngine::scan`, `:685`).
  - A hit is `CanaryHit { canary, txn, source, side, form_index, form_label, byte_range, exchange }` (`:248`).
  - **Every hit is tied to a traffic transaction**, so DOM sightings need G5.

### 2.7 Oracle (OAST)

- **Payload label.** `<correlation 20, 0-9a-v><nonce 13, a-z2-7><custom 0..16, a-z0-9>` (`hexe-core/src/oast/payload.rs:5-11`), followed by the server domain.
  - Payloads come from `EngineHandle::oast_generate_payload(_noted)` (`engine/mod.rs:1507-1681`).
- **Interactions.** `Interaction { id, kind, at, client_ip, client_port, dns, http, smtp, payload_id, custom_data, server }` (`oast/interaction.rs:251`).
  - They are queried with `OastQuery` from `oast.sqlite` (`oast/store.rs:259`) and `InteractionFilter` (`oast/filter.rs:12`).
  - `hexe-oracle/src/correlate.rs` maps a hit to its client key.
- **Canary ↔ Oracle pairing: none exists** (G6).

### 2.8 Findings

- **Creating one.** `FindingsStore::create(draft, Vec<NewEvidence>)` (`hexe-core/src/findings/store.rs:676`). A finding holds up to 200 evidence items.
- **Evidence kinds.** `Exchange | Note | Attachment | JobRun` (`findings/evidence.rs:207`). Provenance is `Origin { kind: OriginKind::Oracle | … }` (`model.rs:217`).
- An OAST interaction is **not** an evidence kind. Capability 5 uses an **Adapter**: an Exchange (the injecting request, if any) + a Note (the sighting) + an Attachment (the interaction as JSON) + an Oracle origin. Section 4.

### 2.9 Plugin and contributions system

- **The API.** `hexe-core/src/plugin/` is a native trait plus a Rhai bridge, versioned (`API_VERSION`), with registry handles.
- **The rules.** The approved Phase PC design keeps the rule that **plugins get no net client and cannot send**, except as an effect answering a user action (`docs/arch/plugin-contributions.md` D2, and the "Confirmed" row at line 56).
- **Conclusion: D3.**

### 2.10 Agents available (`.claude/agents/`)

| Purpose | Agents |
|---|---|
| Build | `implementation-engineer` |
| Review | `qa-engineer`, `ux-engineer` |
| Testing | `qa-tester`, `playtester`, `chaos-playtester` |
| Dependency vetting | `dep-vetter` (for the npm toolchain, section 10) |
| Roadmap | `roadmap-surveyor`, `roadmap-gap-analyst`, `roadmap-risk-reviewer`, `roadmap-synthesizer`, `roadmap-verifier` |

Each phase follows CLAUDE.md's definition of done:

1. `implementation-engineer` builds the phase.
2. `qa-engineer` and, for the TUI parts, `ux-engineer` review in parallel.
3. One fix round.
4. `qa-tester` runs the real app.
5. `/gate` passes.

## 3. Architecture

```
 Tester's own browser profile                                HEXE process
┌─────────────────────────────────────────┐        ┌───────────────────────────────────────┐
│ page (MAIN world): sink hooks, fetch/XHR │        │ main proxy listener 127.0.0.1:8080    │
│   │ window.postMessage (untrusted)        │  HTTP  │  (unchanged; MITM; CA)               │
│ content script (isolated): relay, forms,  │──────▶│                                       │
│   DOM marker scan                         │ proxy  │ bridge listener 127.0.0.1:8099 (G1)  │
│   │ runtime.sendMessage                   │        │  Origin+Host check → pair/HMAC        │
│ background (SW / event page):             │  WS    │  codec (core) → BridgeApi             │
│   proxy routing (FF onRequest / CR PAC)   │══════▶│  → EngineHandle: scope (via TUI       │
│   webRequest observation, cookies API     │control │    confirm), history lookup, Recast   │
│   bridge client                           │        │    (AppRequest), stores G4/G5/G6      │
│ popup · options · context menus           │        └───────────────────────────────────────┘
└─────────────────────────────────────────┘
```

- **Two channels, never mixed.**
  - The proxy carries the target's traffic and knows nothing about the extension.
  - The bridge carries control messages and never carries target traffic for sending: it has no
    "send this request" message at all (rule 9).
- **The bridge never makes HEXE touch the target.** Every message either reads HEXE state, records
  an observation, or asks the operator (scope, Recast). That is the same guarantee as Apprentice
  Tier 1, and the bridge's tool table is asserted the same way (`exposes_no_target_tool`).

## 4. The five capabilities mapped

Legend: **Direct** = an existing API used as-is. **Adapter** = existing pieces with thin bridge
glue in the engine or TUI. **Gap** = needs a new HEXE-side piece (section 9).

### Capability 1: Proxy toggle + scope

| Item | Class | Entry point |
|---|---|---|
| Know the proxy address and CA fingerprint | Adapter | `status` message, from `[proxy] listen` and `CertAuthority::fingerprint` |
| Route the tab or profile through HEXE | (extension) | D2, section 7 |
| Scope-aware routing (PAC or host filter) | Adapter | `scope.snapshot`: the include and exclude rules serialised. Only the parts a browser can evaluate (protocol, host, port) are sent. Path rules are ignored on Chromium, where PAC cannot see https paths (**U**) |
| Add host to scope | Adapter | `scope.add_host` → `AppRequest::IncludeHost` (Target's confirm + undo). The reply is `pending_operator` until the user answers in the TUI |
| Add registrable domain | Adapter + D9 | user-chosen parent → an `Exact` + `Wildcard` pair. A **small Gap**: `IncludeHost` takes one literal host, so a sibling `AppRequest::IncludeHostAndSubdomains` is needed (TUI only, not core) |
| Know whether the active tab is in scope | Adapter | `scope.check { urls }` → `Scope::in_scope_or_everything` |

### Capability 2: Send to HEXE

| Item | Class | Entry point |
|---|---|---|
| Proxied request → Traffic | Adapter | `history.find { method, url, started_ms ± window }` → `HistoryQuery` → `AppRequest::ShowInTraffic`. These are the **authoritative wire bytes** |
| Proxied request → Recast | Adapter | the same lookup, then the row's request → `AppRequest::SendToRecast` |
| Unproxied request → Recast | Adapter | rebuilt from `webRequest` (`onBeforeRequest` body + `onSendHeaders` headers) → `SendToRecastAs { caution: "rebuilt from the browser's view, not wire bytes" }`. Known losses: header order, HTTP/2 pseudo-headers, exact form-body bytes when the browser hands `formData` instead of `raw` (**U**) |
| Link → Recast | Adapter | `recast::template` (L7): the same-origin session headers from history, else a bare `GET` |
| Form → Recast | Adapter | the content script serialises per the form's method, action and enctype. Sent as `SendToRecastAs` with the caution "built from the form, not sent" |
| Current page → Recast | Adapter | as "proxied request" for the top-level navigation, else the link path |
| Unproxied → Traffic | **refused** (D7) | error `not_wire_bytes` with the reason, shown in the popup |
| Request list to pick from | later (optional) | a DevTools panel over `devtools.network` HAR entries: proposed BX4b, not in v1 |

### Capability 3: Capture browser state (in scope, on action: D4)

| Item | Class | Entry point |
|---|---|---|
| Cookies (incl. HttpOnly via `cookies.getAll`) | **Gap G4** | `capture.state` → the browser-observation store → `feed::browser` → `Param(Cookie)` upserts under the port's cookie root. Attributes (Secure, HttpOnly, SameSite, expiry, partition) go in a component. If traffic already holds the cookie, the same natural key means the same entity |
| localStorage / sessionStorage | **Gap G4** | the same store. The graph form is a `client_storage` **component** on the origin's port entity (keys, size, SHA-256, JWT-shape flag; values only with "Capture values"). No new `KeyKind`, since storage keys are not endpoints or params |
| Token in storage → credential | Adapter | "Save as credential" → `creds` store (keychain; `hexe-core/src/creds/`). Then the existing credentials feed |
| Endpoints from fetch/XHR hooks, `<form action>`, in-page URLs | **Gap G4** | the store → `SiteMap::discover` (never-requested nodes, own budget) + `Endpoint` upsert with a `seen: browser` component. Same-origin and in-scope only. Third-party URLs are counted, not stored |

### Capability 4: Canary markers + DOM sinks

| Item | Class | Entry point |
|---|---|---|
| Watch list | Adapter | `canary.watchlist` → the active canary ids (`CanaryEngine`). Raw and URL-decoded forms only. The DOM shows decoded text, and the other forms stay HEXE-side |
| Marker in DOM text or attributes | (extension) | MutationObserver + an initial walk, in-scope tabs only |
| Sink instrumentation | (extension) | MAIN-world hooks at `document_start`, section 6 |
| Report | **Gap G5** | `canary.sighting` → the sightings store → Signals › canary. **Unknown tokens are dropped and counted**: HEXE verifies the id is an active canary before recording |

### Capability 5: Canary + Oracle

| Item | Class | Entry point |
|---|---|---|
| Pair a canary with an Oracle payload | **Gap G6** | an optional `oast = "<payload id>"` field on a canary in `canary.toml`, plus an action "Pair with Oracle payload". The pair is generated together with `oast_generate_payload_noted` |
| Correlate | **Gap G6** | an engine rule: a sighting of C, plus an interaction on payload P paired with C, plus (optionally) a canary traffic hit of C gives **one finding draft**. The draft holds Exchange evidence (the injecting request), a Note (sink, URL, frame, page-reported stack), an Attachment (the interaction as JSON) and `Origin::Oracle`. A draft, never written silently (the hooks and findings pattern) |
| Self-trigger guard | **Gap G6** | if the interaction came from the tester's own browser, the draft is marked **"self-triggered"** and not raised as a finding. The signal is an HTTP interaction whose request also appears in HEXE history from the proxy within the window, or whose client IP matches. Example: the page put `//<payload>.oast…` in an `<img>`, so the browser hit Oracle itself. Without this guard every reflected OAST URL looks like a blind hit |

## 5. D1: the control channel

### 5.1 Why WebSocket

| Option | Verdict |
|---|---|
| **Loopback WebSocket** | Works in both browsers from the background context with no install step. Risk: any web page can also connect to localhost, so the defences below are mandatory |
| Native messaging | Browser-mediated and has no open port. But the browser **spawns** the host binary, which would need a relay process reaching the running HEXE anyway (a Unix socket). It also needs a per-browser manifest written into the user's browser config dirs, which is the kind of write outside the project HEXE avoids (`managed-browser.md` §4.2 "Never"). **Rejected for v1** |
| HTTP polling | Strictly worse than WebSocket for server → extension events |

### 5.2 Listener rules

- **Address.** `[bridge] listen = "127.0.0.1:8099"` by default. A non-loopback address is refused in code, as in `start_tier`. The bridge is **off by default** and started by `bridge.start`.
- **Never in the example project.** `refuse_in_example`, as the Apprentice does.
- **Checks before the upgrade**, each refusal counted and shown in the bridge's status:
  - `Host` must be `127.0.0.1:<port>` or `localhost:<port>` (DNS rebinding).
  - `Origin` must be `moz-extension://…` or `chrome-extension://…`. Anything else, including a missing Origin, gets 403.
- **The managed browser's "always refused" list gains the bridge port**, exactly as it already lists the MCP port (`managed-browser.md` §12).
- **Limits:**
  - one live connection per paired client;
  - text frames only, 1 MiB per frame;
  - bodies for Recast are capped at 8 MiB total across continuation frames;
  - 50 messages/s per connection, after which an error is returned and the connection closed;
  - 10 s per request for an answer.
- **Hostile input** never panics: it is the protocol codec's job, under test (proptest).

### 5.3 Pairing and authentication

1. **Code.** The operator runs `bridge.pair` in HEXE. HEXE shows a one-time code: 128-bit, base32, valid 5 minutes, single use.
2. **Pair request.** The operator pastes the code into the extension's options page. The extension connects and sends `pair`.
3. **Operator prompt.** HEXE shows `Allow Firefox extension moz-extension://3f2a… (Hexglass 0.1.0) to control HEXE? It can add scope rules (you confirm each), open Recast tabs and record browser observations.` with buttons `[ Allow ] [ Deny ]`, Deny focused.
4. **Secret.** On Allow, HEXE returns `client_id` and a 256-bit `secret`. The extension keeps it in `storage.local`. HEXE keeps only the SHA-256 of the secret plus the pinned Origin, in the user state dir (`paired-browsers.toml`, 0600). It is not in the project, because one browser serves many projects.
5. **Reconnect.** The server sends `challenge { nonce }` first. The client answers `hello { client_id, mac = HMAC-SHA256(secret, nonce ‖ "hexe-bridge-v1") }`. HEXE checks the MAC and the pinned Origin, and the secret never crosses the wire again. `ring` (already a dependency) provides HMAC.
6. **Revoke.** Settings › Bridge lists the paired browsers (name, origin, last seen) with `[ Revoke ]`.

Firefox's `moz-extension://` UUID is random per install (**U**), so reinstalling means pairing again. That is acceptable.

### 5.4 Protocol (version 1)

**Envelope.** UTF-8 JSON in a text frame. Unknown fields are ignored, and unknown `type`s fail loudly.

```json
{ "v": 1, "id": 17, "type": "scope.add_host", "body": { ... } }      // client → HEXE request
{ "v": 1, "re": 17, "type": "ok",    "body": { ... } }                 // reply
{ "v": 1, "re": 17, "type": "error", "body": { "code": "unsupported_type", "message": "…", "detail": { "type": "scope.add_hots" } } }
{ "v": 1, "type": "event.status", "body": { ... } }                    // HEXE → client push
```

**Versioning.**
- The first client message (`pair` or `hello`) carries `"versions": [1]`. HEXE answers with the version it picked, or sends `error unsupported_version` and closes with code 4001.
- Additive changes keep `v: 1`. A changed meaning or a removed field bumps `v`.
- The codec is in core (`hexe-core/src/bridge/protocol.rs`), as pure types with serde.

| Type (client → HEXE) | Body | Reply body |
|---|---|---|
| `pair` | `code`, `versions`, `browser {name, version}`, `extension {name, version}` | `client_id`, `secret`, `version`, or the error `denied` / `code_invalid` |
| `hello` | `client_id`, `mac`, `versions` | `version`, then an `event.status` push |
| `ping` | `{}` | `{ "t": <server ms> }` |
| `status` | `{}` | `project`, `proxy {listen, running}`, `ca {sha256, spki_sha256, cert_url}`, `bridge {version}`, `capabilities [...]` |
| `scope.snapshot` | `{}` | `generation`, `include [rule]`, `exclude [rule]`, where `rule = {enabled, protocol, host {kind, value}, port, has_path}` |
| `scope.check` | `urls [≤64]` | `[{url, status: in, out, excluded}]` |
| `scope.add_host` | `host`, `subdomains: bool` | `pending_operator`, then `event.scope_decision {host, accepted}` |
| `history.find` | `method`, `url`, `started_ms`, `window_ms ≤ 10000` | `[{history_id, status, started_ms}]` (≤ 5) |
| `traffic.show` | `history_id` | `ok` (the TUI jumps; nothing else) |
| `recast.open` | one of: `{history_id}`; `{rebuilt: {method, url, headers [[n,v]], body_b64}}`; `{link: {url}}`; `{form: {method, action, enctype, fields}}`; plus `provenance {tab_url, frame_url, when_ms}` | `ok` (a preloaded tab; **never sends**) |
| `capture.state` | `origin`, `cookies [...]`, `storage {local [...], session [...]}`, `endpoints [...]`, `values: bool` | `recorded {cookies, storage_keys, endpoints, dropped_out_of_scope}` |
| `canary.watchlist` | `{}` | `generation`, `ids [...]`, `oast_domain?` |
| `canary.sighting` | `id`, `url`, `frame_url`, `where {sink or "dom-text" or "dom-attr", attr?}`, `snippet ≤ 512`, `stack ≤ 2048`, `when_ms` | `recorded` or `unknown_id` (counted) |
| `bye` | `{}` | (closes) |

**HEXE → client events:**
- `event.status` (proxy restarted, project changed or closed);
- `event.scope_changed {generation}`, after which the client re-pulls `scope.snapshot`;
- `event.canary_changed {generation}`;
- `event.scope_decision`;
- `event.revoked`, after which HEXE closes with 4003.

**Error codes:**

| Code | Meaning |
|---|---|
| `unsupported_version` | no common protocol version |
| `unsupported_type` | unknown message type |
| `bad_body` | a field fails validation, named in `detail.field` |
| `unauthorized` | not paired or not authenticated |
| `out_of_scope` | the URL is outside the project scope |
| `not_wire_bytes` | D7: an unproxied request cannot go to Traffic |
| `no_project` | no project is open |
| `example_project` | the bridge does not run in the example project |
| `too_large` | over a size cap |
| `rate_limited` | over the message rate |
| `busy` | HEXE cannot answer in time |
| `denied` | the operator refused |
| `internal` | a HEXE-side error, with the message |

Every error is also logged on the HEXE side. Rule: **no message is ever a silent no-op**, and a test enumerates every `type` and asserts a reply.

## 6. Trust and consent model

| Data or action | Default | Gate |
|---|---|---|
| Control channel | off | `bridge.start`, plus pairing (code + TUI Allow) |
| Proxy routing | off per tab (Firefox) or per profile (Chromium) | the toolbar toggle. The badge shows the state |
| Scope change | — | always the TUI confirm and undo (Target's path). The browser only *asks* |
| Recast tab | — | a preloaded tab, never sent (rule 9) |
| Cookies and storage | not captured | an explicit "Capture state" on an **in-scope** tab only. Values are digested unless "Capture values" is ticked for that capture |
| Endpoint discovery | not captured | the same explicit action. The fetch/XHR hook *records* while the tab is in scope and "Discover" is on for that tab. It **sends** nothing until the user presses Capture |
| Canary watch | on for in-scope tabs while paired, **only if** the project has active canaries | a per-tab switch in the popup. It reports only sightings of HEXE's own tokens, never page content beyond a 512-byte snippet around the token (**please confirm**: this is passive within scope, which D4 forbids for state; canary watching carries no user data, so the recommendation is to allow it) |
| Out-of-scope pages | nothing injected that reports | content scripts are registered dynamically (`scripting.registerContentScripts`) for in-scope match patterns only, and rebuilt on `event.scope_changed` (**U**: Firefox MV3 parity) |
| Data from the page | **untrusted** | MAIN-world hooks are visible to and forgeable by the page. HEXE treats every sighting and endpoint as hostile input: bounded, escaped like traffic in the TUI (`ui::escape`), labelled "page-reported" |
| Extension permissions | minimal | `proxy`, `storage`, `contextMenus`, `cookies`, `webRequest`, `scripting`, `tabs`. Host permissions are requested at runtime (`permissions.request`) per in-scope host, not `<all_urls>` at install (**U**: Chromium's `webRequest` with optional host permissions) |

## 7. D2: Firefox ↔ Chromium matrix

| Concern | Firefox (MV3) | Chromium (MV3) |
|---|---|---|
| Routing API | `proxy.onRequest(details) → ProxyInfo`, per request (**U** MV3 availability; it is in MV2) | `chrome.proxy.settings.set` with a `pac_script` (data URL), **global to the profile**. `incognito_persistent` is separate (**U**) |
| Per-tab routing | **Yes**: `details.tabId`, and also `cookieStoreId` (Firefox containers) | **No.** PAC sees only `(url, host)`, with no tab |
| What the toolbar toggle means | this tab: all its requests go to HEXE | the whole profile: *scope PAC* or *everything*. The badge reads "profile" |
| Requests with no tab (service workers, beacons after close, prefetch) | `tabId = -1` (**U**). Rule: **in-scope hosts always go to HEXE when the extension's routing is on**, so a page's service worker is not lost. Out-of-scope `-1` requests go direct | PAC decides by host, the same outcome as the rule on the left |
| Container option | "Route this container" makes a Firefox container the testing identity. **Recommended** | n/a. A dedicated profile is the equivalent (**recommended**) |
| `https` paths in the routing decision | yes | no: PAC gets the URL stripped to the origin for https (**U**), so path-scoped rules cannot route |
| localhost and loopback targets | not proxied by default; needs `network.proxy.allow_hijacking_localhost`, which an extension cannot set (**U**). The popup warns | PAC results for loopback are subject to implicit bypass rules (**U**; spike) |
| Another proxy extension active | `onRequest` listeners chain (**U**) | `levelOfControl` ≠ `controlled_by_this_extension`, so the badge shows "!" and the popup names the conflict |
| Was this request proxied? | `webRequest` details carry `proxyInfo` (**U**) | not exposed. Inferred from `history.find` hits |
| Request bodies for Send to HEXE | `onBeforeRequest` `requestBody` (`raw` or `formData`) | the same, plus `extraHeaders` needed to see `Cookie` and friends in `onSendHeaders` (**U**) |
| Certificate info | `webRequest.getSecurityInfo` (blocking listener) gives the chain (**U**) | none |
| Background | event page (`background.scripts`) | service worker. **The bridge connection must survive SW suspension**: reconnect on wake, with a keepalive `ping` every 20 s while paired (**U**: MV3 WebSocket keepalive extends SW lifetime since Chrome 116) |
| MAIN-world content script | `world: "MAIN"` in `content_scripts` (Firefox 128+, **U**) | `world: "MAIN"` (Chrome 111+, **U**) |

**What degrades on Chromium, stated plainly in the popup and the README:**
- no per-tab proxying;
- no path-scoped routing;
- no "was this proxied?" per request;
- no certificate-chain check (the CA check needs G3).

## 8. CA trust: a prerequisite, and how it is detected

**Prerequisite, manual and never done by the extension:** import `hexe-ca.pem` from `http://hexe/cert` into the browser's trust store.
- Firefox uses its own NSS store unless enterprise roots are enabled (**U**).
- Chromium on Linux uses `~/.pki/nssdb`. On macOS and Windows it uses the OS store (`managed-browser.md` §4.1, **V** there).

The options page links the existing walkthrough and shows the CA's SHA-256 from `status`.

**Detection**, shown as a line in the options page and the popup (`CA trusted · ✓`, `CA not trusted · fix`, `unknown`):
1. **Both browsers, needs G3.** Through the proxy, `fetch("https://hexe/ca-check")`.
   - If it succeeds and the body's fingerprint equals `status.ca.sha256`, the CA is trusted **and** it is this HEXE.
   - If `http://hexe/` works but the https probe fails at the network layer, the CA is not trusted.
   - **G3** is that the proxy accepts `CONNECT hexe:443`, terminates TLS with a leaf for `hexe`, and serves the self pages plus `/ca-check` (JSON: CA SHA-256 and SPKI hash). No upstream socket is ever opened.
2. **Firefox, extra.** On the first in-scope https response, `getSecurityInfo` gives the root's fingerprint, compared with HEXE's. This also catches "proxied through a *different* MITM".
3. **Without G3** (if you refuse it): Chromium shows `unknown`. The extension never probes a target host to find out.

## 9. HEXE-side changes proposed (⚠ core: approval needed)

| Id | Where | What | Size |
|---|---|---|---|
| **G1** | **core** `hexe-core/src/bridge/{mod,protocol,pairing}.rs`; TUI `engine/bridge.rs`, Settings › Bridge, status chip, actions `bridge.start/stop/pair/revoke` | codec, pairing store (hash-only), listener, BridgeApi facade over `EngineHandle` | large |
| G2 | TUI `tools/mod.rs`, `tools/target` | `AppRequest::IncludeHostAndSubdomains` (D9) | small |
| **G3** | **core** `proxy/session.rs` | `CONNECT hexe:443` served locally with TLS; `/ca-check` JSON | small |
| **G4** | **core** `hexe-core/src/browser_obs/` (store in the project SQLite, a new table) + `graph/feed.rs` `browser` function + sitemap discovery source; TUI engine glue | browser observations → graph and Map | medium |
| **G5** | **core** `canary/` | `Sighting` records with no `txn`, persisted beside canary hits; Signals › canary shows them | medium |
| **G6** | **core** `canary/config.rs` (the `oast` field), engine rule, findings-draft adapter | pairing + correlation + self-trigger guard | medium |
| — | `scope/hooks.rs`, `browser/policy.rs` | add the bridge port to "HEXE's own listeners, always refused" | tiny |

None of them gives the extension a way to make HEXE send to a target. The Apprentice's
`exposes_no_target_tool`-style assertion is repeated for the bridge.

## 10. The extension codebase

- **Location.** `browser-extension/` at the repo root: **one source tree**, built per browser.
  ```
  browser-extension/
    src/background/  bridge-client.ts  routing-firefox.ts  routing-chromium.ts  webrequest.ts  menus.ts
    src/content/     relay.ts (isolated)  hooks.main.ts (MAIN)  dom-watch.ts  forms.ts
    src/ui/          popup.html/.ts  options.html/.ts
    src/shared/      protocol.ts (types mirroring hexe-core bridge v1)  scope-match.ts
    manifest/        base.json  firefox.json  chromium.json   # merged by build.mjs
    test/            node:test unit tests (scope-match, protocol, form serialisation)
    build.mjs        esbuild → dist/firefox, dist/chromium
  ```
- **Browser differences.** They live in exactly two modules (`routing-*`), selected by a build flag. All other code uses `browser.*` through `webextension-polyfill`.
- **Toolchain** (npm; HEXE's first JS dependencies): `typescript`, `esbuild`, `webextension-polyfill`, and `web-ext` (Firefox lint and run). Each one goes through **`dep-vetter`** first, with a committed lockfile and `npm ci --ignore-scripts`. Unit tests use the built-in `node:test`, not a test framework dependency.
- **The gate.**
  - Cargo's `/gate` is unchanged.
  - `browser-extension/` gets `npm run check` (tsc, `web-ext lint`, `node --test`).
  - Whether `/gate` should call it is your call. The recommendation: yes, skipped with a message when `node` is absent.
- **Chromium end-to-end tests.** They can drive the preinstalled Chromium with Playwright (`launchPersistentContext` + `--load-extension`, test-only, and never the managed browser's argv). Firefox end-to-end is manual (`web-ext run`).

## 11. Phases (checklist proposal, prefix `BX`, unused today)

> Proposed text for `PROJECT_CHECKLIST.md`. It is not added until you approve.

- [ ] **BX0**: this design note approved; D1–D10 recorded in `docs/design/decisions.md`.
- [ ] **BX1**: bridge control channel (G1 core + engine). The listener with the Host/Origin gate, pairing (code + TUI Allow), HMAC hello, the versioned codec, `ping`/`status`, the loud `unsupported_type`, revoke. Settings › Bridge, status chip, UX spec `docs/ux/bridge.md` (tutorial checklist). Tests: codec round-trip and proptest no-panic, the Origin/Host matrix, pairing expiry and single use, a reply for every type, rate and size caps. *Spike: the `tokio-tungstenite` 0.30 header-callback accept.*
- [ ] **BX2**: extension skeleton. A shared tree, both manifests, `dist/{firefox,chromium}`, options (pair, status, CA line from `status` without the probe yet), popup, a round-trip `ping`. *Spikes: Firefox MV3 `proxy.onRequest`, SW keepalive, `moz-extension` Origin on WebSocket.*
- [ ] **BX3**: capability 1. Firefox per-tab and container routing; Chromium scope-PAC and everything modes; badge; `scope.snapshot`/`check`/`add_host` (G2); the bridge port in the always-refused list; G3 + CA detection. *Spikes: PAC https stripping, loopback bypass, `allow_hijacking_localhost`.*
- [ ] **BX4**: capability 2. Context menus (link, form, page, selection), `history.find`, `traffic.show`, `recast.open` (all four shapes), D7 refusal. *(BX4b, optional: the DevTools panel.)*
- [ ] **BX5**: capability 3. G4 store + feed; capture action; digests vs values; "Save as credential"; fetch/XHR/form/in-page URL discovery.
- [ ] **BX6**: capabilities 4 and 5. G5 sightings; MAIN-world sink hooks + DOM watch; G6 pairing, correlation, self-trigger guard, finding draft.

Each item follows CLAUDE.md's definition of done, and is **committed after the phase** with a Conventional Commit referencing its `BX` id.

### 11.1 Sink instrumentation (BX6 detail)

| Sink | How it is hooked | Note |
|---|---|---|
| `Element.prototype.innerHTML` / `outerHTML` setters | wrap the property descriptor on the prototype | also `ShadowRoot.prototype.innerHTML` |
| `Element.prototype.insertAdjacentHTML`, `Range.prototype.createContextualFragment`, `DOMParser.prototype.parseFromString` | wrap the method | |
| `document.write` / `writeln` | wrap | |
| `eval`, `Function`, `setTimeout` / `setInterval` with a string | wrap the global, keeping `name` and `length` | |
| `Element.prototype.setAttribute` / `setAttributeNS` for `on*`, `src`, `href`, `srcdoc`, `action`, `formaction`, `xlink:href` | wrap | plus the `.src` / `.href` property setters on `HTMLScriptElement`, `HTMLIFrameElement`, `HTMLAnchorElement` |
| `location` assignments | **cannot be hooked**: `Location` members are `[LegacyUnforgeable]` (**U**) | detected instead by `webNavigation.onBeforeNavigate` / `webRequest` with the canary in the URL, reported as sink `navigation` |
| DOM text and attributes by any route (parser, frameworks) | MutationObserver on the document, plus an initial walk | sink `dom-text` / `dom-attr`, no stack |

- **Install time.** Hooks are installed at `document_start` in `all_frames`, including `about:blank` and `srcdoc` frames (`match_origin_as_fallback`, **U**).
- **Cost.** A hook only tests the string argument for a watch-list id (one precompiled regex of the ids). If it does not match, it calls the original at once.
- **Detection.** Pages can detect the wrappers, which is acceptable for testing and noted in the README.

## 12. Manual end-to-end test scripts (one per phase)

Use the demo shop or an in-scope lab target. The example project refuses the bridge by design.

**BX1, control channel.**
1. Open a real project. Run `bridge.start`: the chip shows `bridge :8099`.
2. Run `websocat ws://127.0.0.1:8099` with no Origin: refused (403), and the refusal count goes up.
3. With `-H 'Origin: https://evil.example'`: 403.
4. With `-H 'Origin: chrome-extension://abc'`, send `{"v":1,"id":1,"type":"ping","body":{}}` before authenticating: `error unauthorized`.
5. Run `bridge.pair`, then send `pair` with the code: the TUI prompt names the origin. Deny: `denied`. Pair again and Allow: `client_id` and `secret` arrive.
6. Send `{"v":1,"id":2,"type":"nope","body":{}}`: `error unsupported_type`, and the TUI log names it.
7. Reuse the old code: `code_invalid`. Revoke: the socket closes with 4003.

**BX2, skeleton.**
1. Build both targets. Load `dist/firefox` via `about:debugging` and `dist/chromium` via `chrome://extensions` (developer mode).
2. In each, pair through the options page: status `connected · project <name>`. Ping shows a round-trip time.
3. Stop the bridge in HEXE: `disconnected`. Start it again: reconnects within 5 s.
4. In Chromium, wait 2 minutes idle: still connected.

**BX3, proxy and scope.**
1. Firefox: toggle tab A on and leave tab B off. Browse the target in both: only A's rows appear in Traffic.
2. An in-scope service-worker fetch from tab B still appears (the rule in section 7).
3. Chromium: in scope-PAC mode, in-scope hosts appear and out-of-scope hosts do not. In everything mode, all hosts appear. The badge reads "profile".
4. Popup › Add host: the TUI asks. Accept: the popup shows "in scope". Undo in Target: the popup updates (`event.scope_changed`).
5. With the CA removed from the browser: `CA not trusted`. With it imported: `✓`.

**BX4, send to HEXE.**
1. Proxied tab: right-click page › Send to Traffic: the TUI jumps to the row.
2. Send to Recast: the tab holds the exact wire bytes, and nothing was sent.
3. Unproxied tab: Send to Traffic is refused with the reason. Send to Recast opens a tab with the "rebuilt" caution.
4. Right-click a link: a Recast tab from the template carrying the session headers.
5. Right-click inside a form: method, action, enctype and fields are correct, including multipart.

**BX5, state capture.**
1. Out-of-scope tab: Capture is disabled, with the reason shown.
2. In-scope tab: Capture. Map shows the cookies (HttpOnly included) as params, and a storage component on the origin with digests only.
3. Capture with "values": the values are present.
4. Save a JWT from storage as a credential: it appears in Map › creds.
5. Page fetch calls to unvisited paths appear as never-requested Map nodes after Capture.
6. Reopen the project: everything is still there (the store-backed feed).

**BX6, canary and Oracle.**
1. Create a canary and inject it into a reflected DOM-XSS lab parameter. The page writes it through `innerHTML`: Signals › canary shows a sighting with sink `innerHTML`, the URL and a stack.
2. A server-side reflection also shows the traffic hit.
3. A page that forges a sighting of an unknown id: dropped and counted.
4. Pair the canary with an Oracle payload. Trigger a lab blind callback from a different client: one finding draft carrying the DOM sighting, the interaction and the injecting request.
5. Repeat where the tester's own browser loads the payload URL: the draft is marked self-triggered and not raised.

## 13. Open questions beyond D1–D10

1. Should a sighting **also** create a history-linked canary hit when the document response that delivered the page is in history? (Recommendation: no. Link the sighting to that row as "page", and keep hits = wire.)
2. The default bridge port: is 8099 acceptable, or would you prefer an ephemeral port with the address shown in the pairing code?
3. Does the extension ship in releases (AMO / Chrome Web Store listing) or only as a dev build in the repo? This affects signing and the update channel, and is out of scope until BX2.
