# Example project and demo shop: design note (Q7)

**Status: awaits the user's approval; no code exists.** Revision 2 — aligned with the tutorial brief. Q7 starts only after a go. Written 2026-11-18 against `feat/lens-shell`. Briefs: `docs/design/tutorial.md` (§2 mission and shop, §9 practice, §10 settings, §11 must-not-go-wrong, §12 data and tests; it replaces §6 of the additions brief where they differ) and `docs/design/lens-shell-additions.md` (Phase Q items Q6–Q8, acceptance 9 and 10). UX: `docs/ux/onboarding.md`, `docs/ux/tour.md`. Section 13 lists what needs the user; the note assumes each recommendation.

**What changed from revision 1:** the demo *site* is now the **Acme demo shop** with four deliberate, safe flaws (rev. 1 had none); the shop and the example project **stay available after the tutorial** (`Open example project`), not only for the length of a tour; settings are `[tutorial] mode` and the remembered tutorial state of brief §10 (rev. 1's `enabled`/`first_visit`/`asked` keys are gone); the action is `tutorial.start` (was `tour.start`); new sections on the tutorial as data and as a test (§8) and on the practice checks (§9); the Settings chapter is previewed and put back.

## 1. Summary

`Full tutorial` at first start, `tutorial.start`, or `Open example project` restarts HEXE into a fresh **example project**: a temporary project with an example marker. That process starts the **demo shop** on loopback, makes the shop the project's only scope, and fills Traffic with a scripted ~20-request browsing session sent through HEXE's own proxy listener. The process runs with a **loopback-only connect policy**, so it cannot open a socket to anything but loopback and never resolves a name. The shop runs as long as the example project is open and stops with it. Leaving (the tutorial's end card, `Open a project`, the navigation menu's project switch, quit) restarts HEXE back into the user's project and discards the example project. Leaving the *tutorial* with `Esc` does not leave the example project: the user keeps exploring the shop.

What exists today:

| Piece | Where | Note |
|---|---|---|
| Temporary projects | `project/temporary.rs:88` `create`, `:109` `discard`, `:152` `sweep` | real project dirs under `<data>/temporary/`; crash leftovers swept after a day |
| Switching projects = re-exec | `hexe-tui/src/project.rs` module docs, `:474` `exec_into`; `main.rs:262` | **off unix there is no exec** (`project.rs:572`) |
| The previous project on a switch | `main.rs:249` | `None` for a temporary project, and `discard_if_temporary` (`project.rs:270`) **deletes it on the switch** |
| Project lock | `project/lock.rs:47` `ProjectLock` | released on drop with an explicit `flock(LOCK_UN)` |
| Proxy listener | `proxy/mod.rs:202` binds `config.listen`; default `127.0.0.1:8080` (`assets/config.default.toml:117`) | the self-host `http://hexe/` (`proxy/session.rs:108`) |
| HTTP pieces | `net/h1.rs:113` `read_head`, `BodyReader`, `request_framing` | hand-rolled; **hyper is not a dependency** (only `reqwest`, behind `render-chromium`, pulls it) |
| Outbound dial | `net/client.rs:276` `connect_tcp` | `lookup_host` on any name, so DNS for any non-literal host |
| Loopback server precedent | `render/chromium/bridge.rs:81` | `TcpListener::bind(("127.0.0.1", 0))` |
| Panic containment | `contain.rs:36` `contained` | the panic hook only logs inside it |
| Remembered flag | `[startup] walkthrough_seen` (`assets/config.default.toml:139`), written via the J5 queue; not shown for `--temp` (`main.rs:245`) | the model for §7's tutorial state |
| Built-in checks the script uses | `scanner/checks/reflected-probe.toml` (`hexeR3Fl3ct0rZ9` and `hexeR3Fl3ct0rZ9<>"'`), `error-dialect-stacktrace.toml` | benign markers only |
| Oracle default | `backend = "none"` (`assets/config.default.toml:155`) | a user may have set interactsh |

## 2. The example project

- **Recorded at start through HEXE's own proxy, not shipped as pre-recorded rows.** The brief says the project "already holds about 20 recorded requests"; from the user's side it does: the list is filled before the first tutorial step is shown (§5, `Seeded`), in under a second on loopback. Reason: rows carry the shop's real `Host` and port (§4: the port may differ per run), and rewriting stored bytes would break "raw bytes are authoritative". Rows produced by really sending them are normal `ToolSource::Proxy` rows with ordinary lineage, so every surface treats them as real traffic.
- **Ids match the brief.** The project is fresh, so the scripted order gives the row ids the script and storyboards name (§5's table): `#1 GET /`, `#11 POST /api/v1/cart`, `#16 DELETE /api/v1/users/42`, `#20 GET /search?q=shoes&sort=name&page=2`. The seed sends one request at a time and waits for each row's insert, so ids never interleave.
- **What ships** (`include_str!`/`include_bytes!` in `hexe-core/src/demo/assets/`): the shop's pages (`index.html`, `app.js`, `site.css`, product and account templates), the scripted session (a Rust table, §5), and a Recast seed (`/login`, `/account`, `/search` as a group `login flow`, built in code after the port is known) for the practice task "cast two requests as a group". Proposed binary growth: **≤ 48 KiB**.
- **Opened as a temporary project with a marker.** `temporary::create` makes the directory, then `project.toml` gets `[example] shop = 1`. Reason: a crashed example project reopened with `--project` still knows what it is, and the sweep removes it as any temporary project.
- **Forced settings in the example process** (`EngineOptions`, `engine/mod.rs:278`, gains `example: Option<ExampleOptions>`):

| Setting | In the example project | Reason |
|---|---|---|
| `listen` | `127.0.0.1:8080` if free, else `127.0.0.1:0`; shown on the proxy chip | the user's browser can be pointed at it (brief §2); never `0.0.0.0` |
| `oracle` | `None` | interactsh would reach a server |
| `apprentice` | off, `apprentice.start` refused | no MCP listener; no model endpoint |
| `plugins_dir` | `None` | third-party code stays out of a teaching run |
| checks | built-ins only | deterministic scan results |
| Jobs / Run ▸ / external tools | refused with `not available in the example project` | nmap or ffuf would leave the machine |
| intercept on start | off | a held request would stall the seed |
| upstream client | loopback-only policy (§3) | the guarantee |
| Chromium render | unchanged | it already runs in a network namespace (R5) |

- **Scope: the shop and nothing else.** After the shop binds, the engine writes the project scope with one include, `http://127.0.0.1:<port>` (strict, no other rule). The user's global scope file is never read or written. Browsing anything else through the proxy is refused by §3, so out-of-scope traffic cannot even be relayed.

### The user's project and the restart

- **Two restarts.** Entering → `RunExit::SwitchProject(example_dir)` with `HEXE_EXAMPLE=1` in the exec environment (beside `SWITCHED_ENV`, `project.rs:489`) and the user's project as `previous`. Leaving → `SwitchProject(previous)`; the example project is discarded on the way out. Reason: switching is a restart by decision (the `project.rs` module docs).
- **The user's project is closed normally first**: engine shutdown, history flushed, Recast saved, the lock released. While the example project is open the user's project is unlocked (open question 2).
- **A temporary user project is never deleted by entering.** Today a switch discards it (`main.rs:262`). For an example switch Q7 keeps it: no discard, `previous = Some(dir)`; on the way back it reopens as the same temporary project.
- **Not on unix:** no exec. `Full tutorial` / `Open example project` say `This needs a restart · start hexe with --example` and do nothing else; `hexe --example` opens the example project directly and quitting ends it (open question 3).
- **A `--temp` run and a run without a config directory** are never asked the first question (same rule as the walkthrough, `main.rs:245`); `tutorial.start` still works there, since nothing it writes is needed.

## 3. Nothing leaves the machine

**The guarantee is code, not configuration**: `net::ClientConfig` gains `connect: ConnectPolicy { Any, LoopbackOnly }`. `connect_tcp` (`client.rs:276`) is the one place every engine-side dial goes through: Recast, the scanner, the proxy's upstream (`proxy/mod.rs:201` builds its `Client` from `config.client`), Ritual and templates. Under `LoopbackOnly`:

- a host that is not an IP literal is refused **before** `lookup_host`, so no DNS query is made (`localhost` included: the shop origin is written as `127.0.0.1`);
- an IP literal that is not loopback (`IpAddr::is_loopback` after `to_canonical()`) is refused;
- `peer_addr()` is checked to be loopback after connect;
- the refusal is `NetError::Refused("the example project only reaches this machine")`. The proxy turns it into its normal error page, so a user's browser pointed at the example proxy fails visibly for any other site, CONNECT included.

Other paths, each closed by §2's forced settings: OAST, the Apprentice driver (its own client), plugins and jobs. A test lists every `Client::new` call site, so a new one is a review stop.

**Tests:**

- unit: `LoopbackOnly` refuses `example.com` without calling the resolver (resolver injected for the test), refuses `10.0.0.1` and `::ffff:10.0.0.1`, accepts `127.0.0.1` and `::1`;
- **egress integration** (`crates/hexe-tui/tests/example_offline.rs`, the same sandbox approach as `tests/pdf_worker.rs`): run the example engine under `unshare --user --net` (only `lo`), seed, cast the `login flow` group, run `reflected-input` on `/search?q=`, play the tutorial headless (§8), and assert every step succeeds. That is acceptance 9's "network unplugged". Skipped with a message where namespaces are unavailable;
- a second integration test without a namespace: an example-mode client asked for a non-loopback address returns `Refused` and opens no socket.

## 4. The demo shop

**Where:** `hexe-core/src/demo/` (`shop.rs` routes, `server.rs` the listener, `assets/`). It is a network server like the proxy and needs no terminal. Engine ⟂ TUI holds.

**How it serves:** a `tokio::net::TcpListener` bound to **loopback only** (never `0.0.0.0`, never a configured address), HTTP/1.1 keep-alive, built on `net::h1::read_head` and `BodyReader` — **no new dependency**. Port: `127.0.0.1:9000` (the storyboards' address, easy to type into a browser) when free, else `127.0.0.1:0` (open question 6). Caps: head 16 KiB, body 64 KiB, 32 connections, 10 s idle, reflected `q` ≤ 256 bytes. Routing is a pure, synchronous `shop::respond(&HttpMessage, &mut ShopState) -> HttpMessage` run under `contain::contained`; a panic becomes a `500` and a log line, never the app's panic hook.

**Browser hardening** (the shop is reachable by any local browser, not only through HEXE): a request whose `Host` is not `127.0.0.1:<port>` gets `421` (no DNS-rebinding page); every response carries `Content-Security-Policy: default-src 'none'; style-src 'self'; img-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'` (the last three are not covered by `default-src`; added in QA review so injected markup cannot re-point links, post a form off the machine or frame the shop) and `X-Content-Type-Options: nosniff`, so the planted reflection is visible in the bytes and to the scanner but inert in a browser; the session cookie is `HttpOnly; SameSite=Strict`.

**Determinism:** fixed bodies, `Server: shopd/2.4`, a fixed `Date: Wed, 18 Nov 2026 13:46:10 GMT`, no randomness. Session ids and CSRF tokens come from a counter in `ShopState`: `sid=demo-0001`, `csrf=t-0001-…`, the same on every run. The signed-in user is **42** (`Ada Demo`). `prefs` is a base64 JSON cookie (`eyJ0aGVtZSI6ImxpZ2h0In0=`) so Cast Settings has something to decode.

### The four planted flaws

Deliberate behaviours of this local server, each fixed and safe; none needs the network, none ships a working exploit string.

| Lead | Route | Behaviour | Found with |
|---|---|---|---|
| 1 · stack trace | `GET /api/v1/export?fmt=csv&from=…` | `500 text/plain` with a fixed, fictional trace (`Traceback … File "shopd/export.py", line 88, in render_csv … ValueError: unsupported range`); no real paths, versions or secrets | filter `5xx` / `export`, peek; `error-dialect-stacktrace` also fires |
| 2 · negative amount | `POST /api/v1/cart` (JSON) | any integer `qty`, negative included, is accepted: `201 {"ok": true, "items": <qty>}`; stateless per request so every attempt answers the same; bad JSON → `400` | Recast edit, cast, compare attempts |
| 3 · echoed input | `GET /search?q=&sort=&page=` | `200 text/html` with `q` placed **unescaped** in `<p>Results for …</p>` (capped, CSP above) | `F9`, `reflected-input` (its `hexeR3Fl3ct0rZ9<>"'` marker comes back raw) |
| 4 · readable account | `GET /api/v1/users/{40..45}` | every id answers `200` with that user's record, whatever the session; records of users other than 42 carry `"account":"acme-<id>"` with a distinct name and email | Practice (§9), unguided |

### Other routes

| Route | Behaviour | What it teaches |
|---|---|---|
| `GET /`, `/static/app.js`, `/static/site.css` | static pages | Traffic, the size bar, types |
| `GET /login` | form with a hidden `csrf` input; a new token per GET, tied to `sid` | capture between group members |
| `POST /login` (form) | correct token → `302 /account` + `Set-Cookie: sid=…`; stale or missing → `403 token expired` | the redirect for practice; why capture is needed |
| `GET /account` | `200` with the name when the session is valid, else `302 /login` | the cookie jar |
| `GET /products?cat=`, `GET /products/{sku}` | fixed HTML | browsing |
| `GET /api/v1/cart`, `GET /api/v1/orders` | fixed JSON | JSON views |
| `PUT /api/v1/users/42` | `200` echoing the accepted `name` as a JSON string | methods |
| `DELETE /api/v1/users/{id}` | `200 {"deleted": false, "reason": "demo accounts cannot be deleted"}` | methods; nothing is lost |
| `GET /admin` | `401` | a 4xx |
| `GET /favicon.ico`, anything else | `404` | |

## 5. The scripted session (about 20 requests)

Sent in this order by the seed task with a plain `net::Client` (loopback policy) **through the proxy listener's real `local_addr`**, as a browser would, with the storyboards' browser headers (`User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0`). All twenty rows follow `lens-shell.md` mocks 1/3 (`demo::session::SCRIPT`; table synced in QA review, the earlier draft differed in rows 4–14).

| # | Request | Status | Used by |
|---|---|---|---|
| 1 | `GET /` | 200 | ch. 1 |
| 2 | `GET /static/app.js` | 200 | |
| 3 | `GET /static/site.css` | 200 | |
| 4 | `POST /login` | 302 | practice "find the request that redirects" (the only 3xx) |
| 5 | `GET /account` | 200 | |
| 6 | `GET /search?q=hexe&sort=name&page=1` | 200 | ch. 5 `GET /search?q=hexe…`, ch. 6 |
| 7 | `GET /api/v1/users/42` | 200 | the hint for lead 4 |
| 8 | `GET /api/v1/users/1` | 403 | |
| 9 | `GET /api/v1/users/9001` | 404 | |
| 10 | `GET /api/v1/orders` | 200 | |
| 11 | `POST /api/v1/cart` `{"sku":"A-1001","qty":3,"coupon":"WELCOME10"}` | 201 | ch. 4, lead 2 |
| 12 | `GET /api/v1/export?fmt=csv&from=2026-01-01` | 500 | ch. 2, lead 1 (the only 5xx) |
| 13 | `GET /admin` | 401 | |
| 14 | `GET /search?q=%3Cscript%3E&sort=price` | 200 | |
| 15 | `PUT /api/v1/users/42` | 200 | |
| 16 | `DELETE /api/v1/users/42` | 200 | |
| 17 | `GET /favicon.ico` | 404 | |
| 18 | `GET /api/v1/orders` | 200 | |
| 19 | `GET /account` | 200 | |
| 20 | `GET /search?q=shoes&sort=name&page=2` | 200 | |

Storyboard bytes that are mock artefacts are not copied: B/E show a second `Server: BaseHTTP…` header and a varying `Date`; the shop sends one `Server` and the fixed date.

## 6. Lifecycle: after the tutorial

- **The shop runs as long as the example project is open** and stops with it: started by the engine when `example` is set, before the seed; stopped by its `CancellationToken` at engine shutdown; on a panic or quit the OS closes the socket. Nothing outlives the process.
- **`Open example project`** (navigation menu, palette, Settings › Tutorial, the last card's `[ Keep exploring ]` keeps it open) enters the example project again from any project, with a fresh seed.
- **Its address is shown** while it runs: the rail's project entry reads `example shop · 127.0.0.1:<port>`, and the bottom line reads `example project · nothing leaves this machine` (only while `example()` is `Some` **and** the client policy is `LoopbackOnly`; never on the strength of a flag alone).
- **A browser**: the last card offers `[ Open HEXE's browser ]` first (HEXE's own, already pointed at the proxy; playtest B4) and `[ Set up my own browser ]` second, which shows the proxy address; browsing `http://127.0.0.1:<port>/` through it records real `Proxy` rows. Any other site gets the §3 refusal page.
- In the example project: Intercept starts off (a tutorial step may turn it on and turns it off before the next step); Oracle, Apprentice, Jobs and Extensions show `not available in the example project` with their menu rows disabled; Findings work normally and are discarded with the project; "Save project as…" is hidden (a saved copy would keep a scope rule for a port that no longer exists).

## 7. Tutorial state and settings

- **Config** (`config.toml`, validated, hot-reloaded, in Settings and `docs/CONFIG.md`): `[tutorial] mode = "full" | "tips" | "off"`, replacing rev. 1's `enabled`/`first_visit`. No `mode` key = the first question has not been answered. `off` hides the first question, tips and first-visit tours; `tutorial.start` and `Open example project` still work in every mode (brief §3).
- **Remembered state**, written through the J5 queue the way `walkthrough_seen` is, in a `[tutorial.state]` table: `answered` (bool), `chapters_done` (list of chapter ids), `toured` (lens ids whose first-visit tour has run), `tips` (per tip id: `count` ≤ 3, `dismissed`), `practice_done` (task ids). `Esc` at the first question writes nothing (it returns next start).
- **Progress inside a chapter** is session state; `chapters_done` is written when a chapter ends. Reason: a crash mid-chapter should not resume in a half-built project; the tutorial map offers `[ Continue ]` at the next undone chapter.
- **`Reset tutorial progress`** (Settings › Tutorial, palette) clears `[tutorial.state]` in one write; `mode` is kept.
- **Action** `tutorial.start` (replaces `tour.start`) opens the tutorial map, entering the example project first if needed. `tutorial.practice` opens the practice list; `example.open` is `Open example project`.
- **The Settings chapter writes nothing.** Its theme change is a **preview** held in app state over the loaded config (no J5 write; the user's `config.toml` is never touched) and is put back when the chapter ends, is skipped or `Esc` leaves. A test asserts the config file's bytes are unchanged after playing chapter 7.

## 8. Tutorial data and the tutorial as a test

**Data, not code** (`hexe-tui/src/tutorial/data.rs`, or one embedded TOML file read at build time by a test): one table each for steps, first-visit tours, tips and practice tasks.

| Field | Steps | Tours / tips / practice |
|---|---|---|
| `chapter`, `index` | yes | tour: lens id; tip: moment id; task id |
| `kind` | `Look` / `Press` / `Do` | — |
| `anchor` | a named `HitTarget` (or two: target + its bottom-line key) | tour/tip: anchor or none |
| `words` | ≤ 2 lines; keys as `{action:id}` placeholders resolved from the live keymap | same |
| `completes` | `Action(id)` or `Check(StateCheck)` | practice: `Check` |
| `allowed` | extra actions allowed beside movement, scroll, help, `Esc` | — |

**Named state checks** are a fixed enum, never free code; each is a pure function of `AppState` plus an engine read where noted:

| Check | Reads | Engine support needed |
|---|---|---|
| `SelectionIs(row predicate)` | the focused list's selected row (method/path/status) | none (rows are in UI state) |
| `FilterShows { count, all_match }` | the list's current filter result | none; the count is the list's own |
| `BodyContains { side, needle }` | the open editor's bytes (request edit) or the open response | none for on-screen; the **store** variant (§9) needs a bounded off-thread `history().any_body_contains(origin, side, needles, path_prefix)` → `EngineNotice` |
| `AttemptCountIs { tab, n }` | the Recast tab's attempts | none |
| `ViewIs(view id)` | the active lens / view / exchange mode (`raw`, `brief`, Findings with N rows) | Findings count via the existing findings list notice |

**The tutorial is a test** (`crates/hexe-tui/tests/tutorial_play.rs`): a headless `TestBackend` app on the example engine plays every chapter with the test driver — for each step it resolves the anchor in the frame's hit map (missing → fail with chapter/step), resolves every `{action:id}` and `Action` completion against the live keymap/registry (missing → fail), fires the step's own action (or `[ Show me ]` for `Do`), and asserts the step completes. Tours, tips and practice tasks are checked for anchors and ids the same way. Run under §3's namespace where available; otherwise against the loopback shop with `LoopbackOnly`. Snapshots per brief §12.

## 9. Practice tasks and what the shop exposes

| Task | Check | The shop must expose |
|---|---|---|
| Find the request that redirects | `ViewIs(exchange)` + open row status 3xx | `#4 POST /login` → `302`; `GET /account` without a session → `302` |
| Read an account you should not | `BodyContains { side: Response, store, needles: shop::FOREIGN_ACCOUNT_MARKERS }` — any recorded 200 response from the shop origin under `/api/v1/users/` | users 40–45 with stable `"account":"acme-<id>"` markers; 42 is the user's own and is not a marker |
| Cast two requests as a group | `AttemptCountIs` on a group cast = 2 | `GET /login` + `POST /login` (or the seeded `login flow`) answering deterministically |
| Run the scan again with a recipe | a second scan task with a recipe (scanner task list) | `/search` reflecting `q` after a transform (the raw reflection survives URL/HTML-entity recipes) |
| Decode a value and edit it | `BodyContains { side: Request }` after a Cast Settings edit | the base64 `prefs` cookie |

## 10. Failure modes

| Failure | Where it is caught | What the user sees |
|---|---|---|
| Temporary dir cannot be created | before the restart, off the UI thread | toast `The example project cannot start · <reason>`; no restart |
| A preflight `bind(127.0.0.1:0)` fails (no loopback) | before the restart | same toast |
| The shop fails to bind in the example process | engine start | the tutorial runs as a **read-only walkthrough**: chapters 1, 3 and 7 run, the others show `The demo shop did not start · <reason>`; `[ Leave ]` |
| Port 9000 / 8080 busy | engine start | silently fall back to an ephemeral port; the shown address is the real one |
| The proxy listener fails | engine start | the seed goes straight to the shop and rows are `ToolSource::Recast`, labelled honestly; chapter 2 says the proxy is down |
| Seeding fails part way | seed task | the rows it got stay; `example traffic incomplete`; steps whose row is missing offer `[ Skip ]` |
| The way back fails (project locked elsewhere) | after the restart | the existing message with `hexe --project <dir>` |

## 11. Engine API and notices

- `EngineOptions::example: Option<ExampleOptions { seed: bool }>`, set by `main` from `HEXE_EXAMPLE` / `--example`.
- `EngineHandle::example() -> Option<ExampleInfo { shop: Target, proxy: SocketAddr }>` (sync accessor, like `scope()`).
- `EngineNotice::Example(ExampleUpdate::{ Ready { shop }, Seeded { rows }, Degraded(String) })`, delivered, not coalesced.
- `history().any_body_contains(…)` (§8) for the store-side practice check, bounded like the M9 graph queries.
- `RunExit::SwitchProject` with an example flag in `app.rs:633`.

## 12. Tests and bounds

- Core: `shop::respond` table tests per route; **each planted flaw answers exactly as §4 says** (500 + trace; `qty:-3` → `201 … -3`; raw `q` reflection; foreign record readable); CSRF stale → 403; `Host` mismatch → 421; CSP on every page; `contained` panic → 500; caps (oversized head → 431, too many connections refused, `q` truncated).
- Server: binds only on loopback (`local_addr().ip().is_loopback()`); unreachable through a non-loopback local address (skipped when the host has none); **stops when the project closes** (cancel → port free).
- Seed: a fresh project gets rows 1–20 in §5's order with §5's statuses.
- §3's egress and offline tests; §8's tutorial play test; the chapter 7 config-bytes-unchanged test.
- Restart: entering from a temporary project keeps it; `HEXE_EXAMPLE` round-trips through `exec_into`'s args (`restart_args` test).
- TUI: `mode = "off"` hides the question, tips and first-visit tours but keeps `tutorial.start` (acceptance 10); `Reset tutorial progress` clears `[tutorial.state]`.

## 13. Open questions for the user

1. **Two restarts.** Entering and leaving the example project each restart HEXE, as switching projects does. *Recommendation:* accept, and say so in the first question's `Full tutorial` row (`HEXE restarts into an example project and comes back after`).
2. **Your project is unlocked while the example project is open** — now possibly for a long time, since the shop stays available after the tutorial. *Recommendation:* accept; the way back already handles a lost race with the `hexe --project …` message. Alternative: keep a read-only lock file in the user's project from the example process (more code, a stale lock after a crash).
3. **Windows/non-unix.** No restart there. *Recommendation:* `hexe --example` only, with the in-app entries explaining it.
4. **Seed without the proxy.** *Recommendation:* rows sent directly and tagged `recast`, never faked as `proxy`.
5. **Pre-recorded vs recorded at start.** *Recommendation:* recorded at start (§2); the user still sees 20 rows before the first step.
6. **Port in the text.** The storyboards show `127.0.0.1:9000`. *Recommendation:* try `9000` (and the proxy on `8080`) first so the address is easy to type into a browser, fall back to an ephemeral port when busy; tutorial words never name the port, the rail and bottom line show the real one.
7. **A local reflected-input flaw is reachable by any local browser.** *Recommendation:* the §4 hardening (Host check, CSP, `SameSite=Strict`); the bytes stay unescaped for the lesson.

## 14. Build plan

1. Core `ConnectPolicy::LoopbackOnly` in `net::Client` and its unit tests (useful on its own, reviewed first).
2. Core `demo::shop` (pure routes, the four flaws, assets) and `demo::server` (loopback listener, caps, hardening, `contained`); table and server tests.
3. Engine `ExampleOptions`: forced settings, the scope rule, the seed through the proxy, `EngineNotice::Example`, `any_body_contains`, the offline integration test.
4. Startup: the example project (`create` + marker), `HEXE_EXAMPLE`/`--example`, the two-way restart, keeping a temporary previous project, `Open example project`, failure toasts, the address on the rail and bottom line.
5. `[tutorial] mode` and `[tutorial.state]` in config, Settings › Tutorial, `Reset tutorial progress`, the Settings-chapter preview. Q6 (the tutorial engine, data and play test) and Q8 (the first question, tips, tours, practice) build on this.

## Decided by the user (2026-11-18)

Approved with this answer; the note's other recommendations stand.

- **Port fallback:** if the preferred port is taken, try port + n, up to a maximum of n = 999, then report that the demo shop cannot start. The address actually bound is the one shown on screen and used for the example project's scope.

## As built (Q7, 2026-11-19)

- **Entering / leaving** as §2: `RunExit::EnterExample { tutorial }` →
  `project::exec_example` (args without `--project`/`--temp`, plus
  `--example`; `HEXE_SWITCHED_PROJECT` = the project left, kept even when
  temporary; `HEXE_EXAMPLE=1|tutorial`, taken and removed first thing in
  `main`). `RunExit::LeaveExample` (`example.close`, and quitting the example
  project) discards it and `exec`s into the way back; without one HEXE
  exits. `temporary::create_example` writes `[example] shop = 1`.
- **Engine** (`hexe-tui/src/engine/example.rs`): `EngineOptions::example:
  Option<ExampleOptions { shop_port, seed, probe }>`; `force_options` (Oracle,
  plugins, config checks/recipes, intercept, intrusive checks off; the proxy
  on loopback `8080`, any free loopback port when taken; the recipe library is
  the example project's own `recipes/`, seeded with `url-encode.toml` so
  practice task 4 has a recipe to pick, QA-2081). The shop starts
  first (`DemoShop`, its token a child of the engine's shutdown token; stopped
  and awaited in `Engine::shutdown`, dropped on a panic). Every engine client
  gets `ConnectPolicy::Guarded { loopback_only: true, guard: the shop's
  address }`: stricter than `LoopbackOnly` (another local service is refused
  too); the managed browser's listener keeps that guard and asks its own
  after it (`AddrGuard::and`). The scope is set to the shop's origin and
  saved to the example project's own `scope.toml`. `EngineHandle::example()`,
  `EngineHandle::refuse_in_example`, `EngineNotice::Example(ExampleUpdate::
  { Ready, Seeded, Degraded })`.
- **QA-1700 paths:** the proxy upstream, Recast, Ritual, the scanner, the
  managed browser's listener and `actions/replay.rs` (its own resolver call
  now refuses a name under a loopback-only client) are under the guarded
  policy; replays, Jobs/external tools and the Apprentice (`start_tier`, so
  the driver too) are refused with `unavailable in the example project`;
  Oracle is off (`oracle = None`); the Chromium render bridge is unchanged
  (its own loopback socket, Chromium in a network namespace). There is no
  update check.
- **Egress test** (`tutorial/headless_tests.rs`
  `nothing_leaves_this_machine_in_the_example_project` + `engine/
  example_tests.rs`): `net::DialProbe` on `ClientConfig::probe` records every
  resolution, dial and refusal of every client of the example engine; the
  whole tutorial plays, then a free play casts to a sink on the host's
  non-loopback address, a name, `localhost` and another loopback service,
  goes through the proxy (plain and `CONNECT`), scans at the sink, submits a
  job, replays, starts the Apprentice at both tiers and asks for an Oracle
  payload: the resolver is never called, every dialled address is loopback,
  the sinks see nothing. The namespace variant of §3 (`unshare --net`) is not
  built: the probe gives the same assertion without a namespace.
- **Not built / differs:** the seed sends with a plain loopback client (not
  `play_session`, which goes straight to the shop); a Recast seed (`login
  flow` group) is not created; the action is `example.open` / `example.close`
  as this note names it (the specs' `project.example` is the same action);
  the rail row is `example :<port>` (17 cells cannot hold
  `example shop · 127.0.0.1:<port>`).

## 15. The full example project (DEMO2, 2026-12-22)

The user, P1: "more synthetic data to play around: nmap scans, nxc smb file
tree, scanner checks on the demo shop etc etc".

**Two example projects.** The tutorial's steps name rows (`#11`), counts ("one
request failed") and a Map with one host, so it keeps the twenty requests of §5
unchanged (`ExampleOptions::full = false`, `HEXE_EXAMPLE=tutorial`). `Open
example project` and `hexe --example` open the **full** one. `tutorial.start`
in the full one asks to restart into the tutorial's, `example.open` in the
tutorial's asks to restart into the full one; the user's own project stays the
way back in both directions.

**Where the data comes from.** Nothing is a stored database. Every piece is
generated and takes the road real data takes:

| View | Data | Road |
|---|---|---|
| Map: hosts | 7 made-up machines, a few `subfinder` names, the shop | nmap XML → importer; job output → parser → `file_job_results` |
| Map: shares | 8 SMB shares, 2 NFS exports, 1 FTP root; two passes, so `+ − ~` show; refused folders; folders not opened yet | `demo/lab/trees.txt` → what nxc would print → browse gate → parser → `rtree` |
| Jobs | nmap, subfinder, sslscan, ffuf, nxc; one failed, one cancelled | `insert_job` / `finish_job` |
| Traffic | the twenty, then 280 requests from a fixed seed (`demo/browsing.rs`) and a WebSocket chat | HEXE's own proxy |
| Scans | seven runs of built-in checks; passive issues | the real checks against the running shop |
| Findings, marks, notes, tags | 4 findings, 7 marked rows, 2 tagged hosts | the stores |
| Oracle | 3 payloads, 3 made-up callbacks | an in-process `MemoryBackend`, no socket |
| Signals | 1 canary planted in the traffic, 1 sighting, paired with a payload | the canary engine |
| Recast, Ritual | a `login flow` group with a capture, two single requests; one Ritual tab | `recast.json`; `Send to Ritual`. Nothing is sent |

**Names and addresses** are reserved ones only: `acme.example`, 192.0.2.0/24,
198.51.100.0/24, 2001:db8::/32. They are in the example's scope so that the views
treat them as targets; the connect policy of §3 still refuses every address but
the shop's, before a socket or a DNS question.

**Listing a folder, fetching a file.** nxc is never looked up or started. The
gate runs as always (scope, the confirm, the grant), the confirm adds `Example
project: nxc is not started, made-up data answers.`, and `demo::lab::browse`
answers from the trees: the job, the listing and the evidence file with its
SHA-256 are filed as after a real run. Every made-up file starts with `EXAMPLE
FILE`, every made-up job ends with `nothing was started`. All other tools (Run ▸,
the Jobs form, rerun, replay, the Apprentice) stay refused.

**More planted flaws** (`demo/shop/annex.rs`; none is on a route the tutorial
visits):

| # | Route | Flaw | Found by |
|---|---|---|---|
| 5 | `/api/v2/stock?supplier=` | database error after a quote | `error-dialect-sql` |
| 6 | `/go?next=` | open redirect, to `.example` and `.test` hosts only | `open-redirect` |
| 7 | `/download?file=` | `../etc/passwd` answers with made-up text, no file is opened | by hand (`path-traversal` is a template without real payloads) |
| 8 | `/.git/HEAD`, `/.git/config` | repository metadata | `vcs-metadata-exposed` |
| 9 | `/static/app.js.bak` | old copy | `backup-file-probe` |
| 10 | `/crossdomain.xml` | allows every domain | `crossdomain-policy-probe` |
| 11 | `OPTIONS /legacy/` | advertises write methods | `broad-allow`, `http-methods-probe` |
| 12 | `/static/` | directory listing | `directory-listing` |
| 13 | `/api/v2/config` | a made-up payment key | `secret-in-response` |
| 14 | `/api/v2/me` | reflects `Origin` with credentials | `cors-reflected-origin` |
| 15 | `/reset?token=` | token in the address | `jwt-in-query`, `credentials-in-url` |
| 16 | `/legacy/login?password=` | password in the address | `password-in-get` |
| 17 | `/newsletter` | form without a token | `form-without-csrf-token` |
| 18 | `/static/shop.js` | names its source map | `source-map-reference` |
| 19 | `/api/openapi.json` | API description | `api-description-exposed` |

**The same every time** except the clock of recorded rows and hosts, the shop's port and
Oracle's payload names (fresh from its key). **Time:** see the decisions line.
Tests: `hexe-core/tests/demo_lab.rs`, `hexe-tui/src/engine/engagement_tests.rs`.
