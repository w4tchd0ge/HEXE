# Hexglass: HEXE's eyes and hands inside HEXE's own browser

Status: **revision 3. BX0 and BX1 done, BX2 built (awaiting review)** on `feat/hexglass`.
- Started on the user's go-ahead (2026-12-13: "just start on your own here?").
- The recommendations below are the plan. The three open questions (section 13) were answered
  as recommended; the user confirmed them on 2026-12-13 ("ok, commit it and continue with BX2").

Based on `main` at `d001d9421` ("version 0.3.1"). Revision 2 was checked against `b4078b4`
("HEXE 0.3.0"). Paths are under `crates/` (`hexe-core/src/…`, `hexe-tui/src/…`) unless they start
with `docs/`.

Marks follow `docs/design/managed-browser.md`:
- **V**: checked in this repository's code.
- **U**: a claim about Chromium made from memory, not checked today. Each **U** is a spike in the
  phase that first relies on it (section 12).

**BX2 spikes (2026-12-13, Chromium 156.0.8078.79, Debian 13, headless):** the results are marked
**V** where they stand and summarised in "BX2: what was measured" after section 12.

## Revision 3: what changed since revision 2

| # | Change | Where |
|---|---|---|
| R3-1 | **Content scripts cannot send control verbs.** The background accepts only `canary.sighting` and the capture buffer from content scripts. Every verb that acts (`intercept.set`, `scope.add_host`, `recast.open`, `ritual.open`, `traffic.show`, `hexe.go`, `capture.state`, `credential.offer`) is sent only from the popup, a `commands` shortcut or a context menu. The allow-list is code (`background/origin.js`) and has a test | §6, §9 |
| R3-2 | **Mutual authentication.** The client sends its own nonce in `hello`. `welcome` carries HEXE's MAC over it, with a different label. The extension closes the connection on a wrong server MAC, so a process that took the port after HEXE died gets nothing | §5 |
| R3-3 | **MV3 worker lifetime.** The extension sends a keepalive `ping` every 20 s (Chrome stops an idle worker after about 30 s; an active WebSocket keeps it alive from Chrome 116, **U**; with the 20 s ping one session held a 60 s idle run, **V** BX2). One live connection still holds, but **a new authenticated connection replaces the old one** rather than being refused | §5 |
| R3-4 | **Menu letter for Capture is `p`**, not `c`. `c` is Comparer in HEXE's navigation menu, so `c` would break the "same letter, same meaning" rule | §7.2 |
| R3-5 | **The browser may outlive HEXE** (PT-C2, decided 2026-12-13, not built yet). The bridge belongs to HEXE, not to the keeper. While HEXE is gone the extension shows `not connected · HEXE is not running` and retries with back-off. The design for adoption is in §5 "Lifetime". Until PT-C2 lands, Q10's "the browser dies with HEXE" holds and the ephemeral port is enough | §4, §5 |
| R3-6 | Open questions 13.1–13.3 answered as recommended (confirmed 2026-12-13). D10: `main` at `d001d9421`. Other branches exist, but none touches the bridge, the browser or the graph feed | §1, §13 |

## Revision 2: what the user decided (2026-12-13)

Verbatim:
> "i first want the extention to be only built into the hexe browser (chromium). Make it also have
> shortcuts and especially a HEXE-Shortcut that would be similar to our GoTo Submenu. Also add
> 'turn intercept on/off' to the roadmap list"

What follows from it:

1. **Target: HEXE's managed browser only** (Q10, `hexe-core/src/browser/`), which means **Chromium
   only**.
   - The tester's own Firefox or Chromium profile is parked (appendix A).
   - This **reverses two approved Q10 rules**:
     - "extensions off": `--disable-extensions` is in `browser/args.rs`, and `--load-extension` /
       `--disable-extensions-except` are refused in `browser/guard.rs`;
     - "no control channel" (`managed-browser.md` §12).

     Section 4 lists exactly what changes in Q10 and what stays.
2. **Shortcuts, and a HEXE menu shaped like the navigation menu** (`shell.go_menu`, `Ctrl+G`,
   `docs/ux/shell.md` L20). Section 7.
3. **Intercept on/off from the browser** joins the phase list (BX4) and the protocol.

Things that get **simpler** because the browser is HEXE's own:

| Revision 1 problem | Answer |
|---|---|
| Pairing codes and a TUI Allow prompt | HEXE writes the extension and a **per-launch secret** into the profile when it launches the browser. The launch confirm dialog *is* the consent |
| Firefox vs Chromium proxy asymmetry | Gone. Every request already goes through the managed listener, scope-enforced (`managed-browser.md` §8) |
| CA-trust detection (G3) | Gone. Trust is the project CA's SPKI pin on the command line (`managed-browser.md` §4.2). G3 is dropped |
| "Send to Traffic" for unproxied requests | Gone. Every page request has a history row with the managed `listener_port`, so "send" always uses **wire bytes** |

## 0. Findings that shape the design

1. **The bridge's connection must not go through the managed proxy.**
   - HEXE's browser sends everything, loopback included, through its listener
     (`--proxy-bypass-list=<-loopback>`).
   - That listener **always refuses HEXE's own ports** (`managed-browser.md` §12, QA-1770).
   - Fix: one bypass entry for exactly the bridge's `127.0.0.1:<port>` (**V**, BX2: with
     `--proxy-bypass-list=<-loopback>;127.0.0.1:<port>` the extension's WebSocket goes straight to
     the bridge; without the entry it reaches the proxy as `CONNECT 127.0.0.1:<port>`; other
     loopback ports, such as a local test page, stay proxied).
   - Pages can then reach that port directly. The Origin check and the handshake (section 5) are
     what stop them.
2. **Plugins cannot host this** (`plugin/mod.rs`; `docs/EXTENSIONS.md` "What a plugin cannot
   do"). The HEXE side listens on a socket, asks for scope changes, toggles intercept and writes
   stores. So it is **core + engine, built like the Apprentice** (D3). ⚠ That modifies HEXE core.
3. **The graph world is derived from stores** ("the store rows stay the truth", `graph/mod.rs`).
   Browser state needs a store plus a feed (G4), never a direct `Commands::upsert`.
   - Cookies and requested endpoints of HEXE's browser **already** reach the graph through
     traffic ingest (`graph/feed.rs`).
   - Capture adds only what the wire never shows: storage, and endpoints the page names but has
     not requested yet.
4. **Intercept is one switch for both listeners.**
   - The managed listener uses the same `inner.intercept_hooks` (`engine/browser.rs`).
   - The TUI toggles through the Proxy tool, so edited held messages go out *with* their edits.
   - So "Intercept off" from the browser turns intercept off **for HEXE**. Turning it off forwards
     every held request without a prompt and toasts the count (decision 2026-12-06). The menu
     shows both facts.

## 1. Decisions

| # | Question | Decision |
|---|---|---|
| D1 | Control transport | **Localhost WebSocket** on `127.0.0.1`.<br>**Provisioning:** HEXE writes `bridge.json` (port, 256-bit secret) into the extension directory in the 0700 profile. It is not web-accessible; the extension reads it with `fetch(chrome.runtime.getURL(...))`.<br>**Authentication:** mutual HMAC challenge (R3-2); the secret never crosses the wire. The Origin must equal the extension's fixed id.<br>The control channel is a separate listener and never carries target traffic. |
| D2 | Per-tab proxy toggle | **Dropped.** The extension gets **no `proxy` permission**, so it cannot weaken routing. Capability 1 is **status + scope + intercept**. |
| D3 | HEXE-side home | **Core + engine service, "the bridge"**: codec, auth, gate and listener in `hexe-core/src/bridge/`; the `Handler` over `EngineHandle` in `hexe-tui/src/engine/bridge.rs`. ⚠ Touches core. |
| D4 | State-capture consent | In-scope hosts only, explicit action only, never passive. Storage **values are not stored by default** (keys, size, SHA-256, JWT-shape flag). "Capture values" is a second explicit choice. Tokens reach the credential store only through "Save as credential". |
| D5 | Name | **Hexglass**, ids `glass.*`. "Scryer" collides with Scry (`hexe-tui/src/scry/`). No new lens: output lands in Traffic, Map and Signals. |
| D6 | Where it runs | **HEXE's managed browser (Chromium) only** (user, 2026-12-13). The user's own browsers and Firefox: appendix A. |
| D7 | Extension code | **Plain JavaScript (ES modules, MV3), no build step, no npm dependency.** Embedded in the binary with `include_str!` and written into the profile at launch. Tests use `node --test`; optional in `/gate` when `node` is absent. One `browser.js` alias module keeps it ready for Firefox. |
| D8 | Canary DOM sightings | **A new sightings store** (G5): today every canary hit needs a traffic transaction. |
| D9 | Registrable domain | **No public-suffix list.** The menu offers each parent of the host down to two labels as `Exact` + `Wildcard`; the user picks. |
| D10 | Branch | `main` (`d001d9421`). Work on `feat/hexglass`. |
| D11 | The HEXE shortcut and menu | **`Alt+G` opens the HEXE menu**, shaped like the navigation menu: the same letters for the same places, plus a "This page" column. Direct shortcuts `Alt+T` intercept, `Alt+R` Recast, `Alt+A` add host to scope. Letters come from HEXE's keymap (`[browser_menu]`). |
| D12 | Branded Google Chrome | Branded builds ignore `--load-extension` (**U**, since Chrome 137; not checkable here: no Google Chrome in the build container, so BX2 builds the rule as written and leaves the claim **U**). The browser still launches there without the extension, and the confirm dialog says `Extension  unavailable on Chrome (ignores --load-extension) · use Chromium`. |
| D13 | The example project | **Bridge allowed**; captures die with the temporary project. |
| D14 | Intercept from the browser | **A real toggle of HEXE's one switch**, through the same app path as `Ctrl+T`. The menu row and the toast name the held count. The toolbar badge shows `N` held. |

## 2. Inventory (what HEXE has)

### 2.1 Control surfaces

| Surface | Where | Fit |
|---|---|---|
| `EngineHandle` (CLAUDE.md rule 1) | `hexe-tui/src/engine/mod.rs` | the bridge binds here |
| Apprentice MCP server | `hexe-core/src/apprentice/protocol.rs`; listener `hexe-tui/src/engine/apprentice.rs` | the pattern to copy (opt-in, loopback, "no target-touching tool" assertion) |
| Managed browser (Q10) | `hexe-core/src/browser/`; engine `hexe-tui/src/engine/browser.rs` | **the host of the extension** (section 4) |
| WebSocket server | HEXE's own frame codec (`websocket::frame`) + the CDP bridge's hand-rolled upgrade (`render/chromium/bridge.rs`) | reused in `bridge/ws.rs` (**V**). `tokio-tungstenite` is a dev-dependency only. **No new crate** |
| HMAC | `ring` (`oast/payload.rs` uses `ring::hmac`) | the bridge's challenge |

### 2.2 Proxy, the managed listener and the CA

- The managed listener binds an ephemeral loopback port while the browser runs, has its own scope
  mode, refuses outside scope once an include rule exists, never tunnels blind, and records rows
  as `ToolSource::Proxy` with `listener_port`.
- The per-project CA lives in `<project>/browser/ca/`; its SPKI pin is on the command line.

### 2.3 Scope

- `Scope { include, exclude }`, exclude wins. `EngineHandle::scope()`, `scope_view()`,
  `set_scope()`.
- Adding a host goes through `AppRequest::IncludeHost(String)` → Target's `include_host`: it asks
  on the first include and is undoable. **The bridge uses the same path.**

### 2.4 Recast, Ritual, Traffic

- `RecastTab::from_message` never sends. The TUI routes `AppRequest::SendToRecast` /
  `SendToRecastAs { caution }`. Ritual: `ritual.send_to`. Link template: `recast/template.rs`.
- Traffic is a lens over `HistoryStore`; `AppRequest::ShowInTraffic` jumps to a row.

### 2.5 Intercept

- `InterceptHandle` (`EngineHandle::intercept()`): `is_enabled`, `set_enabled`, `toggle`,
  `pending`.
- `Action::ToggleIntercept` goes through the Proxy tool first. Bound to `ctrl+t`.

### 2.6 Navigation menu (what D11 mirrors)

- `shell.go_menu`, `ctrl+g` (`docs/ux/shell.md` L20).
- **Lenses**: Traffic `t`, Held `h`, Map `m`, Findings `f`, Signals `s`, Jobs `j`, Apprentice `a`.
  **Tools and pages**: Recast `r`, Ritual `i`, Transmuter `u`, Comparer `c`, Settings `e`,
  Extensions `x`, Bench `1`–`9`.
- The letter sits inside the name, highlighted; one letter runs the row; every row is an `Action`;
  letters live in `[go_menu]` and are unique (lint test); a disabled row shows its reason.

### 2.7 Entity graph, Canary, Oracle, Findings

- Graph: `Commands::upsert` is applied only by the world task, through `feed` functions over store
  rows. A cookie is a `Param` with `ParamLocation::Cookie`; there is no storage kind.
  Never-requested endpoints use `SiteMap::discover`.
- Canary: `cnry_` + 10 base62 characters; definitions in `<project>/canary.toml`; every hit has a
  `txn`.
- Oracle: `Interaction { … payload_id }`; no canary ↔ Oracle pairing today.
- Findings: `FindingsStore::create(draft, evidence)`; provenance `OriginKind::Oracle`.

### 2.8 Agents

Each phase follows CLAUDE.md's definition of done: `implementation-engineer` builds;
`qa-engineer` and `ux-engineer` review in parallel; one fix round; `qa-tester` runs it by keyboard
**and** mouse; the tutorial gate; `/gate`.

## 3. Capabilities

Legend: **Direct** = an existing API. **Adapter** = existing pieces plus bridge glue. **Gap** = a
new HEXE-side piece (section 10).

### Capability 1: status, scope and intercept

| Item | Class | Entry point |
|---|---|---|
| Menu header: project, scope (`in`, `out`, `refused`), intercept, held count | Adapter | `status` + `scope.check` + `event.intercept` |
| Add host to scope (`Alt+A`, menu `d`) | Adapter | `scope.add_host` → `AppRequest::IncludeHost` (Target's confirm + undo) |
| Add a parent domain (D9) | Gap G2 (TUI) | `AppRequest::IncludeHostFromBrowser {host, subdomains}` (BX4: one request for the exact host and the wildcard, always asked) |
| **Intercept on/off** (`Alt+T`, menu `n`) | Adapter | `intercept.set {on}` → the `Ctrl+T` app path. The reply carries `forwarded: N` |
| Held badge | Adapter | `event.intercept {on, pending}` |
| Go to Held (menu `h`) | Adapter | `hexe.go {to: "held"}` |

### Capability 2: send to HEXE (wire bytes, always)

| Item | Class | Entry point |
|---|---|---|
| Page or request → Traffic | Adapter | `history.find {method, url, started_ms, window_ms}` on the managed `listener_port` → `ShowInTraffic` |
| Page or request → Recast (`Alt+R`, `r`) / Ritual (`i`) | Adapter | the same lookup → `SendToRecast` / `ritual.send_to`. Never sent (rule 9) |
| Link → Recast | Adapter | `recast::template` |
| Form → Recast | Adapter | serialised by method, action and enctype → `SendToRecastAs { caution: "built from the form, not sent" }` |
| Refused request | — | row disabled: `refused · not recorded`, offers "Add host to scope" |
| Several identical requests | Adapter | closest in time wins; the menu says `1 of N` |

### Capability 3: capture browser state (D4)

| Item | Class | Entry point |
|---|---|---|
| Cookies (incl. HttpOnly) | **Gap G4** | `capture.state` → browser-observation store → `feed::browser` → `Param(Cookie)` (same natural key as traffic) |
| localStorage / sessionStorage | **Gap G4** | a `client_storage` component on the origin's port entity |
| Token → credential | Adapter | "Save as credential" → `creds` |
| Endpoints from fetch/XHR, forms, in-page URLs | **Gap G4** | `SiteMap::discover` + `Endpoint` with `seen: browser`. In scope only; third-party URLs counted, not stored |

### Capability 4: Canary markers and DOM sinks

| Item | Class | Entry point |
|---|---|---|
| Watch list | Adapter | `canary.watchlist` |
| Sink hooks + DOM watch | extension | section 8 |
| Report | **Gap G5** | `canary.sighting` → sightings store → Signals › canary. Unknown ids dropped and counted. A sighting **links** to the history row of the page that carried it, labelled "page" (13.3) |

### Capability 5: Canary + Oracle

| Item | Class | Entry point |
|---|---|---|
| Pair | **Gap G6** | `canary.toml` gets `oast = "<payload id>"`; action "Pair with Oracle payload" |
| Correlate | **Gap G6** | sighting of C + interaction on P paired with C (+ the canary's traffic hit) → **one finding draft** (Exchange, Note, Attachment, `Origin::Oracle`) |
| Self-trigger guard | **Gap G6** | a managed-listener row to the Oracle domain inside the window marks the draft **self-triggered** |

## 4. What changes in Q10 ⚠ core

| Q10 today | Revision 3 |
|---|---|
| `--disable-extensions` | replaced by `--disable-extensions-except=<P>/hexglass` + `--load-extension=<P>/hexglass`, HEXE's own path only, built from typed values |
| `--load-extension`, `--disable-extensions-except` refused (`guard.rs`) | **still refused in `extra_flags`** and for any other path. `check_managed_argv` allows exactly one pair naming `<P>/hexglass`. Existing tests extended, not removed |
| `--disable-component-extensions-with-background-pages`, `--disable-default-apps` | kept |
| `--proxy-bypass-list=<-loopback>` | `<-loopback>;127.0.0.1:<bridge port>` (**V**, BX2). The guard allows only these two bypass lists |
| Profile seed re-asserted every launch | the extension files and `bridge.json` are re-written every launch; 0700 directory, 0600 files |
| "No control channel" | **one** control channel, authenticated both ways, that **exposes no message that makes HEXE send to a target** (asserted, as `exposes_no_target_tool` does for the Apprentice) |
| `[browser]` config keys | adds `extension = true` (global only) |
| Confirm dialog | one more line, one row at 60 columns: `Extension  Hexglass 0.1 · channel 127.0.0.1:<port>` (the `Proxy` line already says "this browser only"), or why it is unavailable (`off ([browser] extension = false)`, the D12 line, `unavailable · control channel did not start · see the log`). BX3 decides whether `Alt+G` joins it without pushing the argv below the fold |
| Self-traffic list | unchanged: an unpacked extension with no `update_url` makes no update calls (**V**, BX2: the T2 idle run with Hexglass loaded shows only the known `*.hexe.invalid` residue, and the browser's sockets go to the listener and the bridge only; `b_startup_and_idle_with_hexglass_nothing_leaves`) |
| Always-refused list | the bridge port is added to "HEXE's own listeners"; only the bypass reaches it |
| *(PT-C2, R3-5)* the keeper holds the fixed project port | the keeper also holds a **fixed bridge port** for the browser's lifetime, and the secret lives in the keeper's state file (0600). An adopting HEXE takes over both, so `bridge.json` stays valid. Built with PT-C2.1/C2.2, not before |

Kept unchanged: the sandbox; no CDP and no debugging port in production; the pin; the egress
guarantees and tests T1–T8. Re-run with the extension loaded (BX2): T2 idle (8 s and 60 s), T3
typing and the WebRTC check, each with a `…_with_hexglass` variant; T4 by
`b_hexglass_menu_connects_and_a_page_is_refused` (a loopback page on another port is still
proxied). Not re-run, and why: **T0** is pure argv and guard tests, extended for the pair and the
bypass; **T1** needs the network namespace (§10 of `managed-browser.md`), which is not built;
**T5** is the positive control, which by design runs without HEXE's flags, so no extension; **T6**
checks the pin and the system trust stores, which the extension (no certificate API, no
`nativeMessaging`) cannot reach; **T7** runs without a browser (`listener_tests`); **T8**
(lifecycle) is covered for the bridge by `engine::browser::tests::the_bridge_lives_and_dies_with_the_browser`;
**T9** snapshots were re-taken with the new line.

## 5. The bridge (D1, D3)

**Listener.**
- Binds `127.0.0.1:0` when the browser launches; closes when it exits. A non-loopback address is
  refused in code.
- **Before the upgrade**, each refusal is counted in the browser's Jobs item:
  - `Host` must be `127.0.0.1:<port>`, else 403 (DNS rebinding);
  - `Origin` must be exactly `chrome-extension://<hexglass id>`, else 403.
- The extension id is fixed by a public `key` in the manifest (**V**, BX2: Chromium 156 registers the
  unpacked extension as `oepedfibnkakchpgiaefhmoefgpfgkep`, the id a Rust test derives from the key).
  The extension's WebSocket carries `Origin: chrome-extension://<id>` and `Host: 127.0.0.1:<port>`
  (**V**, BX2), and a page's WebSocket to the port reaches the bridge and gets the 403 (**V**,
  `b_hexglass_menu_connects_and_a_page_is_refused`).
- **Limits:** one live connection (**a new authenticated one replaces it**, R3-3); text frames only,
  1 MiB per frame; 50 messages/s; a 10 s answer budget. The codec is proptest-ed: hostile input
  never panics.

**Handshake (mutual, R3-2).**
1. Server → `challenge {nonce}` (32 random bytes, hex).
2. Client → `hello {mac, client_nonce, versions:[1]}`, where
   `mac = HMAC-SHA256(secret, "hexe-bridge-v1 client" ‖ 0x00 ‖ nonce ‖ client_nonce)`.
3. Server checks it in constant time and replies
   `welcome {version, mac = HMAC-SHA256(secret, "hexe-bridge-v1 server" ‖ 0x00 ‖ client_nonce ‖ nonce)}`,
   then pushes `event.status`.
4. The client checks the server MAC and closes with 4003 if it is wrong.

A bad client MAC closes with 4003. The two labels differ, so neither side's MAC can be replayed as
the other's. The secret lives only in `bridge.json` (0600, in the 0700 profile) and in HEXE's memory.

**Lifetime (R3-3, R3-5).**
- The extension sends `ping` every 20 s, so the worker stays alive while it is connected.
- On close it retries with back-off (1 s, 2 s, 4 s … capped at 30 s), re-reading `bridge.json`
  each time.
- While HEXE is not there the popup says `not connected · HEXE is not running` and every row is
  disabled with `not connected`.

**Protocol v1.** UTF-8 JSON, one message per text frame. Unknown fields are ignored; **unknown
`type`s fail loudly**.

```json
{ "v": 1, "id": 17, "type": "intercept.set", "body": { "on": false } }
{ "v": 1, "re": 17, "type": "ok", "body": { "on": false, "forwarded": 3 } }
{ "v": 1, "re": 17, "type": "error", "body": { "code": "unsupported_type", "message": "…", "detail": { "type": "…" } } }
{ "v": 1, "type": "event.intercept", "body": { "on": true, "pending": 2 } }
```

- `id` is an integer in `1..=2^53-1`, so JavaScript numbers are exact.
- If no version is shared, HEXE replies `error unsupported_version` and closes with 4001. Additive
  changes keep `v: 1`.

| Type (client → HEXE) | Body | Reply |
|---|---|---|
| `hello` | `mac`, `client_nonce`, `versions` | `welcome {version, mac}` |
| `ping` | `{}` | `{t}` |
| `status` | `{}` | `project`, `example`, `scope_generation`, `intercept {on, pending}`, `menu {letters…}`, `capabilities`. *BX1 sends `version`, `project`, `example`, `intercept`, `capabilities`; `menu` came with BX3, `scope_generation` with BX4* |
| `scope.check` | `urls [≤64]` | `{generation, results: [{url, status: in, out, excluded, refused, why?}]}` *(BX4: an object, so it can grow; `why` names the listener's refusal)* |
| `scope.add_host` | `host`, `subdomains` | `pending_operator {host, subdomains}`, then `event.scope_decision {host, subdomains, accepted}`; `ok {status: "in"}` when already in, `denied` when excluded, `busy` under a dialog |
| `intercept.set` | `on` | `{on, forwarded}` |
| `hexe.go` | `to: traffic, held, map, findings, signals, jobs, apprentice, recast, ritual, settings`; `context {url, host}?` | `ok` |
| `history.find` | `method`, `url`, `started_ms`, `window_ms ≤ 10000` | `[{history_id, status, started_ms}]` (≤ 5) *(BX5: an object `{rows, total}`, this browser's rows only; refused is `not_recorded {why}`)* |
| `traffic.show` | `history_id` | `ok` |
| `recast.open` / `ritual.open` | `{history_id}`, `{link}` or `{form}`, plus `provenance` | `ok` (never sent) |
| `capture.state` | `origin`, `page_url` (required since the BX6 review; the scope is checked on it), `cookies`, `storage {local, session}`, `endpoints`, `values` | `recorded {cookies, storage_keys, endpoints, values, dropped_out_of_scope}` *(BX6: strict scope, an empty scope holds nothing; never `busy`; `docs/ux/hexglass.md` §9.3)* |
| `credential.offer` | `origin`, `page_url` (scope checked on it), `from: cookie, local, session`, `name`, `value ≤ 2048 chars` | `pending_operator {name}` once Target's prefilled add form is open (nothing saved until the operator saves), `busy` under a dialog *(BX6, a control verb; §9.5)* |
| `canary.watchlist` | `{}` | `generation`, `ids` |
| `canary.sighting` | `id`, `url`, `frame_url`, `where`, `snippet ≤ 512`, `stack ≤ 2048`, `when_ms` | `recorded` or `unknown_id` |
| `replay.open` | `history_id`, `origin` (the row's), `provenance` | `ok` (the Replay-as view, never sent), `busy` *(BX9, a control verb; `docs/ux/hexglass.md` §11.1)* |
| `identity.save` | `origin`, `page_url` (strict scope), `name`, `replace`, `cookies: [{name, value ≤ 4096, path? ≤ 1024}] ≤ 64`, `tokens: [value ≤ 4096] ≤ 16` | `ok {name, cookies, headers, replaced, unused_tokens, skipped}`: counts, never a value; `exists` when the name is taken *(BX9, a control verb; §11.2)* |
| `tag.known` | `{}` | `ok {tags ≤ 256}` *(BX9; §11.3)* |
| `tag.add` | `history_id`, `tag`, `origin` (the row's) | `ok {tags}` *(BX9, a control verb; §11.3)* |

**Pushes:** `event.status`, `event.intercept`, `event.scope_changed {generation}`,
`event.scope_decision`, `event.canary_changed {generation}`, `event.closing`.

**Error codes:** `unsupported_version`, `unsupported_type`, `bad_body` (`detail.field`),
`unauthorized`, `out_of_scope`, `not_recorded`, `no_project`, `too_large`, `rate_limited`, `busy`,
`denied`, `exists` (BX9), `internal`.

Every error is logged HEXE-side. **No message is a silent no-op**: a test enumerates every `type`
and asserts a reply.

## 6. Trust and consent

| Data or action | Default | Gate |
|---|---|---|
| Extension and bridge | on with HEXE's browser | named in the launch confirm dialog. `[browser] extension = false` gives Q10's flags (the same flags; their order differs) |
| Routing | always through HEXE | no `proxy` permission |
| Scope change | — | Target's confirm and undo in the TUI |
| Intercept on/off | — | the same as `Ctrl+T`; the row says `Intercept  on · all of HEXE` |
| Recast / Ritual | — | a preloaded tab, never sent |
| Cookies and storage | not captured | an explicit Capture on an in-scope page; values digested unless "Capture values" |
| Endpoint discovery | records nothing | buffered in the tab while in scope; **sent only on Capture** |
| Canary watch | **on** for in-scope pages when the project has active canaries (13.1; reconfirmed by the user 2026-12-19) | the menu's Watch row (`w`) turns it off per site for the browser session; reports only HEXE's own tokens plus a ≤ 512-byte snippet |
| Out-of-scope pages | no reporting script | content scripts registered for in-scope patterns only, rebuilt on `event.scope_changed` |
| Page-originated data | **untrusted** | bounded, escaped like traffic, labelled "page-reported" |
| **Control verbs (R3-1)** | — | **only from the popup, `commands` and context menus.** A message from a content script can carry only `canary.sighting` or capture-buffer data; anything else is dropped and counted. Checked by `sender`: a content-script message has `sender.tab`, the popup has none. One of Hexglass's own pages opened in a tab (the menu as a tab) has `sender.tab` too but a `chrome-extension://<id>/` URL, which no page can have (nothing is web-accessible), so it counts as the popup (BX2) |
| Permissions | — | `storage`, `contextMenus`, `cookies`, `webRequest` (observe), `webNavigation`, `scripting`, `tabs`; host access `<all_urls>`. **No `proxy`, `debugger`, `management`, `nativeMessaging`, `downloads`** |

## 7. Shortcuts and the HEXE menu (D11)

### 7.1 Direct shortcuts (Chrome `commands`)

At most four suggested keys (**U**). More commands can be declared with no key.

| Default | Command | Mirrors |
|---|---|---|
| **`Alt+G`** | open the HEXE menu (`_execute_action`) | `Ctrl+G` |
| `Alt+T` | intercept on/off | `Ctrl+T` |
| `Alt+R` | this page's request → Recast | `Ctrl+R` |
| `Alt+A` | add this host to scope | Map's `a include` |
| *(no default)* | Ritual, Traffic, Held, Capture state, Watch canaries | — |

`Alt+*` kept as defaults (13.2). The BX3 spike checks that they do not collide with
Chromium's own Linux shortcuts.

**`keymap.toml` stays the source.** A context **`[browser]`** holds these four. HEXE writes them
into the manifest's `suggested_key` at launch. If Chrome applies them only at first install
(**U**), HEXE also writes the profile's stored shortcut entries while seeding. If neither works,
the menu footer shows the live key from `chrome.commands.getAll`.

### 7.2 The HEXE menu (the popup)

```
┌ HEXE ─ shop.example · in scope · Intercept on (all of HEXE) · 2 held ───────────┐
│ Go to in HEXE            │ This page                                            │
│  Traffic   this page  t  │  Recast            r                                 │
│  Held      2          h  │  Ritual            i                                 │
│  Map       this host  m  │  Intercept off     n   forwards 2 held               │
│  Findings  3          f  │  Add to scope      d   (asks in HEXE)                │
│  Signals   1 sighting s  │  Capture state…    p                                 │
│  Jobs      0          j  │  Watch canaries    w   on                            │
│  Apprentice           a  │  Settings          e                                 │
├──────────────────────────┴──────────────────────────────────────────────────────┤
│ Alt+G menu · Alt+T intercept · Alt+R Recast · Alt+A scope        letter · Esc   │
└─────────────────────────────────────────────────────────────────────────────────┘
```

- **Left column = HEXE's Lenses column, same letters** (`t h m f s j a`). Each row moves **the
  TUI**, focused on this page where that makes sense. HEXE cannot raise its terminal, so it toasts
  `From the browser · Map › shop.example`; the popup says `Opened in HEXE` and closes.
- **Right column = "This page".** It reuses HEXE's letters where the meaning is the same (Recast
  `r`, Ritual `i`, Settings `e`). New rows take a free letter inside their name: Intercept `n`, Add
  to scope `d`, Capture `p` (R3-4; `c` is Comparer), Watch `w`.
- Counts and state come from `status` and the pushes, never from a page.
- Letters live in the keymap context **`[browser_menu]`** (rebindable, linted unique, in help), are
  sent in `status.menu`, and the popup draws what it receives.
- Keys are read only by the popup, never by a page `keydown` listener.
- Disabled reasons: `HEXE's page` on `http://hexe/`; `refused · not recorded`; `out of scope` for
  Capture; `no canaries` for Watch; `not connected` for everything while the bridge is down.
- Context menus: `HEXE › Send to Recast`, `… Ritual`, `… Show in Traffic`, `… Add host to scope`.
- **BX9** adds *Replay as…* `y`, *Save login as…* `l` and *Tag…* `g` (provisional letters) after
  Ritual, and the same three context items; the layout is `docs/ux/hexglass.md` §1.1, §11.

**Gap G7 (TUI).** Open a lens with a context: Traffic with a host filter, Map on an entity, Signals
on sightings.

## 8. Sink instrumentation (BX7)

| Sink | Hook |
|---|---|
| `innerHTML` / `outerHTML` setters (Element, ShadowRoot) | wrap the prototype's descriptor |
| `insertAdjacentHTML`, `Range.createContextualFragment`, `DOMParser.parseFromString` | wrap |
| `document.write` / `writeln` | wrap |
| `eval`, `Function`, string `setTimeout` / `setInterval` | wrap, keeping `name` and `length` |
| `setAttribute(NS)` for `on*`, `src`, `href`, `srcdoc`, `action`, `formaction`, `xlink:href`; `.src` / `.href` setters | wrap |
| `location` assignment | not hookable (**U**); `webNavigation.onBeforeNavigate`, sink `navigation` |
| DOM text and attributes | MutationObserver + initial walk; sink `dom-text` / `dom-attr`, no stack |

Hooks run in the MAIN world at `document_start` in all frames (**U**: Chromium ≥ 111); relay by
`window.postMessage` with a per-page channel id (not a secret). A hook tests its argument against
one precompiled regex and otherwise calls the original at once. Pages can detect the wrappers; the
README says so.

## 9. Extension source layout (D7)

```
crates/hexe-core/src/browser/hexglass/        embedded with include_str!; written to <P>/hexglass at launch
  manifest.json            MV3; `key` fixes the id; commands templated from [browser]
  browser.js               the alias module
  protocol.js              envelope codec + handshake MACs (WebCrypto)
  background/  main.js (the worker's entry, BX2)  bridge.js  origin.js  status.js  menus.js  webrequest.js  capture.js
  content/     relay.js (isolated)  hooks.main.js (MAIN)  dom-watch.js  forms.js
  ui/          menu.html  menu.js  menu.css
  test/        *.test.mjs   (node --test)
```

- A Rust test asserts the embedded file table equals the directory.
- A Rust test checks the manifest permissions (section 6, no `proxy`).
- **Shared test vectors**: `hexe-core/src/bridge/testdata/handshake.json` is read by both the Rust
  tests and `test/protocol.test.mjs`, so the two MAC implementations cannot drift.
- `/gate` gets an optional `node --test` step, skipped with a message when `node` is absent (BX2).
- No npm dependency. End-to-end tests may use `--remote-debugging-pipe` in tests only.
- A module service worker may not use top-level `await` (Chromium 156 stops evaluating it; found
  in the BX2 spike): the worker's start-up is a plain call.
- The key pair was generated once with `openssl`; only the public key is in the manifest. The
  private key was not kept: an unpacked extension loaded from the command line needs none, and a
  packed `.crx` is not planned.

## 10. HEXE-side changes (⚠ core)

| Id | Where | What | Size |
|---|---|---|---|
| **G1** | core `bridge/{mod,protocol,auth,gate,ws,server}.rs`; TUI `engine/bridge.rs` | codec, mutual HMAC handshake, listener, BridgeApi over `EngineHandle`, no-target-send assertion | large |
| **G1b** | core `browser/{args,guard,profile,launch}.rs`, `browser/hexglass/` | section 4 | medium |
| G2 | TUI `tools/` | `AppRequest::IncludeHostFromBrowser` (exact, or exact + `*.host`; always asks) | small |
| **G4** | core browser-observation store + `graph/feed.rs` `browser` + sitemap source | capability 3 | medium |
| **G5** | core `canary/` | sightings with no `txn` | medium |
| **G6** | core `canary/config.rs`, engine, findings adapter | pairing, correlation, self-trigger guard | medium |
| G7 | TUI `shell/`, `app.rs` | go to a lens with a context | small |
| G8 | TUI `keymap/` | `[browser]`, `[browser_menu]`, help section, lint | small |

## 11. Phases (`BX`)

- [x] **BX0**: design recorded (this file, revision 3); decision in `docs/design/decisions.md`; checklist entries. *(done 2026-12-13)*
- [ ] **BX1**: the bridge (G1). Codec v1, mutual handshake, shared test vectors, ephemeral loopback listener, Host/Origin gate, `ping`/`status`, caps, replace-on-reconnect, no-target-send assertion. *Spike answered 2026-12-13 (**V**): `tokio-tungstenite` is a **dev**-dependency only, so the bridge does not use it. The transport is HEXE's own RFC 6455 codec (`websocket::frame`) with a hand-rolled server upgrade, the same pattern as the CDP bridge (`render/chromium/bridge.rs`); `sha1` and `base64` are already normal dependencies. Codec, gate, handshake, dispatch and listener live in core (`bridge/{protocol,auth,gate,ws,server}.rs`); the engine only implements `Handler` (`engine/bridge.rs`). No new crate.*
- [ ] **BX2**: extension in HEXE's browser (G1b) + skeleton (connection status, round-trip ping). *Spikes: fixed id from `key` (**V**), bypass syntax (**V**), branded Chrome (D12, still **U**: no Google Chrome here), no update calls (**V**). Built 2026-12-13, awaiting review.*
- [ ] **BX3**: shortcuts and the HEXE menu (D11, G7, G8). UX spec `docs/ux/hexglass.md` first.
- [x] **BX4**: scope and intercept (G2, D14). *(done 2026-12-14, 919ee545)*
- [x] **BX5**: send to HEXE. *(done 2026-12-15, 4233bfda)*
- [x] **BX6**: capture state (G4). *(done 2026-12-19, 1040f927)*
- [x] **BX7**: Canary sightings and Oracle pairing (G5, G6). *Done 2026-12-19 (d5d06da00, 5500aa124); watch is opt-in per site, see `docs/ux/hexglass.md` §10.*
- [x] **BX9**: logins, Replay as and tags from the browser. `docs/ux/hexglass.md` §11.
- [ ] **BX8** *(parked)*: the user's own browsers and Firefox (appendix A).

## 12. Manual end-to-end tests (one per phase)

**BX1.** Start the bridge on an ephemeral port. `websocat` with no Origin: 403; `Origin:
https://evil.example`: 403; right Origin, wrong MAC: closed 4003; right MAC: `welcome` with a server
MAC that verifies; `{"v":1,"id":2,"type":"nope","body":{}}`: `error unsupported_type`, named in
HEXE's log. A second authenticated client replaces the first.

**BX2.** `browser.launch` shows the `Extension` line; the popup reads `connected · <project>`.
Closing the browser closes the bridge port (`ss -ltn`). Relaunch: new port and secret. `extension =
false`: Q10's argv, no icon. A page's `new WebSocket("ws://127.0.0.1:<port>")`: 403. Kill HEXE with
the browser kept (after PT-C2): `not connected · HEXE is not running`; start HEXE: reconnects.

**BX3.** `Alt+G` opens the menu; `t` → Traffic on the host; `m` → Map on the host; `Esc` closes;
clicks equal letters; `http://hexe/` disables page rows; a rebound letter shows after relaunch;
`Alt+T/R/A` work, or the footer shows Chrome's real key.

**BX4.** `Alt+T` on: a page load gives badge `1` and `Held 1`; `h` → Held; off: page loads, toast
`forwarded 1`; an edited held request goes out edited; `Alt+A` on an out-of-scope page asks in
HEXE; undo returns `out`. A page script that posts `{type:"intercept.set"}` to the relay: dropped
and counted (R3-1).

**BX5.** `Alt+R`: Recast with exact wire bytes, nothing sent; link and form (multipart) templates;
refused page shows `refused · not recorded`.

**BX6.** Capture disabled out of scope; cookies (HttpOnly) and storage digests in Map; "Capture
values"; "Save as credential"; unvisited fetch paths as never-requested nodes; all of it survives a
reopen.

**BX7.** `innerHTML` sink sighting with sink, URL, stack and a "page" link; forged unknown id
dropped and counted; paired canary + blind callback → one finding draft; self-load → self-triggered.

**BX9.** Two logins on a loopback shop: save each by name; a third save with a taken name asks;
*Replay as…* opens HEXE's view and sends nothing until confirmed; *Tag…* shows on the row; a page out
of scope has all three off.

### BX2: what was measured (2026-12-13, Chromium 156.0.8078.79, Debian 13, headless)

- **Id from `key`:** `extensions.settings` in the profile lists `oepedfibnkakchpgiaefhmoefgpfgkep`
  (location: command line), equal to the id computed from the manifest key in Rust.
- **Bypass:** `<-loopback>;127.0.0.1:<port>` sends the extension's WebSocket directly to the
  bridge; with `<-loopback>` alone the same socket arrives at the proxy as a `CONNECT`.
- **Handshake end to end:** the menu page (opened as a tab over the test-only pipe) reads
  `connected · <project>` and `Ping HEXE` answers; a page's own WebSocket to the bridge is refused
  before the upgrade (one session, one refused upgrade, no failed handshake).
- **Egress with Hexglass (T2):** 8 s and 60 s idle runs: only `accounts.hexe.invalid` and
  `update.hexe.invalid` (the known residue, refused as self-traffic), sockets to the listener and
  the bridge only, one bridge session for the whole run. T7 (never tunnelled) runs without a browser
  (`listener_tests`), so the extension cannot change it; it passes unchanged.
- **Not measurable here:** D12 (no Google Chrome binary), and the real toolbar popup (headless has
  no toolbar; the same page was driven as a tab).

## 13. Open questions (answered as recommended; confirmed by the user 2026-12-13)

1. Canary watch on by default in scope: **yes** (reconfirmed by the user 2026-12-19, "on by default as I confirmed"; `WATCH_BY_DEFAULT = true` in `background/watch.js`). BX7 had shipped opt-in from a wrong brief.
2. `Alt+*` defaults: **kept**, pending the BX3 collision spike.
3. A sighting links to its page's history row: **yes, as a link**; hits stay wire-only.

## Appendix A: later, the tester's own browsers and Firefox (BX8, parked)

- **Pairing.** A one-time code in HEXE plus a TUI `Allow`, then the HMAC challenge, then a
  hash-only `paired-browsers.toml` with revoke.
- **Proxy routing.** Firefox: `proxy.onRequest` per tab and container; loopback targets need
  `network.proxy.allow_hijacking_localhost` (**U**). Chromium: `chrome.proxy` PAC, profile-wide.
- **Sending.** Unproxied requests go to Recast only, marked "rebuilt".
- **CA trust detection** needs G3 (`CONNECT hexe:443` → `https://hexe/ca-check`).
- **Code.** Same tree; `browser.js` switches to `webextension-polyfill`; Firefox manifest variant;
  esbuild only then (via `dep-vetter`).
