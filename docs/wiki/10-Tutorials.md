# Tutorials & workflows

End-to-end walkthroughs you can follow start to finish. Each one lists its goal,
numbered steps with the **real keys and actions**, and what you should see.
Every step shows the **keyboard path** and, where it differs, the **mouse path** —
HEXE is keyboard-first but fully mouse-driven.

> New here? Read [Home](Home.md) first for the three core bets, then skim
> [Config & keybindings](12-Config-and-Keybindings.md) so the chords below make
> sense. Chords written `Ctrl+Shift+…` are the primary (kitty-protocol) bindings;
> the `Alt+…` form after them is the fallback a legacy terminal can send
> ([the no-ALT model](12-Config-and-Keybindings.md#the-no-alt-keymap-model)).

**Authorized use only.** Every tutorial assumes you own or are permitted to test
the target. HEXE respects scope and confirms before firing anything at a host.

Conventions used below:

- `Ctrl+Shift+P` / `Ctrl+P` opens the **command palette** — every action is there
  with its live binding, so you never need to memorise a chord.
- `?` or `F1` opens the **help overlay**, generated from the live keymap.
- The **status bar** shows contextual quick actions for whatever you're standing on.

---

## 1. First run: proxy, CA, capture, scope

**Goal:** get your browser's HTTPS flowing through HEXE and narrow the noise down
to the target.

1. **Start HEXE.** With no `--project`/`--temp`, HEXE asks which project to open
   (the startup prompt); pick *Temporary project* or *New project…* to begin.
   Then the **[first-run walkthrough](sub/tui-shell.md)** opens over the Traffic lens
   (the lens shell is the default; `[ui] shell = "classic"` brings back the tab bar)
   (`crates/hexe-tui/src/onboarding.rs`). It never touches your trust store or
   proxy settings — it only tells you how.
2. **Step 1 — Authorized use.** Read the statement, press **`Enter`** (`[ I
   understand ]`). Steps 2–4 unlock. Acknowledgement is remembered
   (`[startup] walkthrough_seen = true`), so it won't nag you next start.
   After it (and the *Your terminal* step) HEXE asks how much help you want:
   *Full tutorial*, *Live tips only* or *No tutorial* (`[tutorial] mode`;
   `Esc` asks again next start; Settings › Tutorial changes it).
3. **Step 2 — Trust the CA.** The overlay shows the CA file's absolute path
   (`~/.local/state/hexe/ca/hexe-ca-cert.pem`) and per-platform trust commands.
   `Tab`/`Shift+Tab` cycles platform tabs (Firefox, Chrome-Linux, Debian/Ubuntu,
   Fedora/Arch, macOS, Windows); **`c`** copies that tab's commands. **HEXE never
   runs them** — paste them into your own shell. Each tab has an undo line; remove
   the CA after testing.
4. **Step 3 — Proxy settings.** Point your browser at **`127.0.0.1` port `8080`**
   (HTTP proxy). The overlay gives Firefox's manual-proxy path and a Chromium
   launch line with its own profile. `[ Copy proxy address ]` copies the address.
   You can also fetch the CA through the proxy at **`http://hexe/cert`**.
5. **Step 4 — Check.** Three passive rows report what the proxy actually saw this
   session: *Proxy* (`✓ listening on …`), *Browser* (`✓ first request seen · <host>`
   once traffic arrives), *HTTPS* (`✓ decrypted · <host> · the CA is trusted`). If
   HTTPS shows `✗ a client refused hexe's certificate`, re-do step 2. Press
   **`Enter`** (`[ Done ]`).
6. **Capture.** Browse the target. Rows stream into **Proxy › HTTP history**
   (one `entries` table, `source = proxy`). Reopen the walkthrough any time from
   the palette (*First-run walkthrough*) or Help's *Getting started* row.
7. **Narrow the noise.** With the history table focused, press **`/`** and type a
   filter, e.g. `host:shop.example status:200 method:POST`; **`s`** sorts,
   **`h`** highlights a row, **`c`** comments it. *Mouse:* click a column header to
   sort, right-click a row for its menu.
8. **Set scope.** Go to **Target › Site map** (palette: *Go to Target*). Stand on
   a host or path and press **`a`** to add it to scope (**`e`** excludes); or go to
   **Target › Scope** and press **`a`** / **`e`** to write include/exclude rules by
   hand (`Enter`/`F2` edits, `Space` toggles a rule). From now on HEXE confirms
   before any tool or scan leaves the box for an out-of-scope host.

**You should see:** live HTTPS rows in HTTP history, a decrypted detail pane, and
a scope that marks in/out-of-scope hosts. More depth:
[Proxy & capture](sub/proxy.md), [Scope, net & certificates](sub/scope-net-cert.md).

---

## 2. Capture → pivot to a request (Send to Recast)

**Goal:** land on one interesting request and reach every sensible next action in
a single keypress.

1. In **HTTP history**, select the request (`j`/`k`, or click). The status bar
   shows its quick actions: `⏎ open · . pivot · ctrl+r Recast · ctrl+i Ritual ·
   F9 points`.
2. **Pivot.** Press **`.`** (`graph.pivot_open`) — or right-click / `Shift+F10` /
   `Alt+M` for the context menu. The **pivot popup** leads the menu's first
   section (`menu::pivot_entries`), computed off-thread from the entity graph
   (`EngineHandle::graph().pivots`). Rows group into **Send** (Recast, Ritual,
   Scry, Transmuter), **Related** (same host / param / session, with `Count`
   chips), **Evidence** (findings/canary/Oracle that cite this row), and
   **Orchestrate** for hosts/services.
3. **Send to Recast.** Press **`Ctrl+R`** (`recast.send_to`), or pick *Open in
   Recast* from the popup. A Recast tab opens **preloaded — nothing is sent**
   (architecture rule 9: send-to never auto-sends). See
   [Recast & send plans](sub/recast.md).
4. **Jump along an edge.** From the pivot popup, *Same host (14)* opens
   **Target › Graph** centred on the host; a *Finding* row opens the Findings tab;
   a *Related* row filters the Logger. This is the entity graph as a view — any
   node pivots to any other ([Entity graph](sub/graph.md)).

**You should see:** a Recast tab titled after the request, ready to edit and cast,
and a pivot popup that only ever shows edges that actually exist.

---

## 3. Hover → insertion-mode scan (F9 → point → quick-scan)

**Goal:** from a request, reveal attack points, pick one, fire a check whose
contexts match that point, and read the verdict.

1. Focus a request pane — a selected HTTP-history row's detail, or a Recast
   request editor.
2. **Reveal points.** Press **`F9`** (`insertion.toggle`; fallback `Alt+G`). The
   status bar shows the **`INSERTION`** mode chip, and discovered points get
   `[ ]` brackets. *Mouse:* hold **Ctrl** and move over the pane, or click the
   **`Points`** chip in the pane header (the reveal latches until you leave).
   Points are context-aware: query/body params, cookies, path segments, JSON
   values, multipart fields, and `header:Host`
   (`hexe_core::insertion::discover`).
3. **Move between points.** `Tab`/`Shift+Tab` (and arrows / `h`/`l`) step in
   document order; `j`/`k` (↓/↑) jump to the nearest point on the next/previous
   line. The legend names the **hot** point by its taxonomy label, e.g.
   `header.value:custom X-Forwarded-For`.
4. **Open the dropdown.** Press **`Enter`** or **`Space`** (`insertion.open`).
   The **checks∩context dropdown** lists only checks whose contexts intersect this
   point's — a join, not magic (`scanner::CheckRegistry::checks_for(context)`),
   severity-ordered as *Quick scan for …* rows.
5. **Mark more (optional).** `m` marks the hot point for a multi-point scan, `x`
   clears marks.
6. **Quick-scan.** Pick a row (digit / click), or press **`s`**
   (`insertion.quick_scan`) to re-run the last check on the hot point. The scan
   runs on a spawned task **with the project scope always attached**
   (`ScanRunner::with_scope`): an out-of-scope target is **refused before any
   probe is sent**. **Calibration runs first** (original value + benign controls)
   so dynamic-junk responses don't become false positives.
7. **Scope + confirm.** In scope, the scan runs after a one-line summary; out of
   scope, the standard confirm dialog appears with **Cancel as the default**.
8. **Read the results.** Press **`Ctrl+Shift+S`** (`scanner.show`; fallback
   `Alt+Shift+S`) for the **Scanner** tab. It has *Scan tasks*, *Issues*, and an
   *Issue-detail viewer* with the evidence overlay. An issue carries the matcher
   verdict — which of the six matchers fired, its confidence (`0..1`), and the
   `HitRecord` evidence (the exact transaction + byte span). A required-capture
   miss shows `inconclusive`. `Enter` opens an issue; `Ctrl+Shift+,`/`.` steps its
   request/response views; `Delete` cancels a running scan; `x` clears finished.
9. **Act on it.** From an issue, **`Ctrl+Shift+B`** (`findings.create_from`,
   fallback `Alt+F`) creates a finding, or `Ctrl+R`/`Ctrl+I` sends to Recast/Ritual.
10. **Leave** insertion mode with `Esc` or `F9` again.

**You should see:** bracketed points, a dropdown of only the relevant checks, a
calibrated scan, and an Issue with span-exact evidence. Depth:
[Scanner](sub/scanner.md).

---

## 4. Bind tabs → a Recast race (the four send modes)

**Goal:** drive several requests as one group and read the timing, including a
single-packet race.

> The shared **send-plan primitive** behind this (foundation F2,
> `hexe_core` send engine) is what lets Recast binding and scanner sequences use
> one code path. The four modes are its two orthogonal axes —
> `parallel`+`sync` and `repeat`+`rate`.

1. **Open the requests.** `Ctrl+R` from history to open each in a Recast tab;
   `Ctrl+N` for a blank tab; `F2` renames; `Ctrl+W` closes.
2. **Edit freely.** Each tab is a byte-exact editor. If `Content-Length` drifts
   from the body, the bottom border says `Content-Length … → … on cast`: the
   tab fixes it in the editor, as one undo step, just before each cast. Switch
   that off per tab (request menu, *Auto length*) to cast a
   wrong length on purpose; the border then warns `! Content-Length … ≠ body …
   · Alt+K fixes`, and **`Alt+K`** fixes it once.
3. **Bind the tabs** into an ordered group from the tab menu / bind icon; bound
   tabs show an order number and a shared group underline. Order them from the
   tab menu (*Move earlier/later*) — note `Alt+←`/`Alt+→` are Recast **history**,
   not reordering.
4. **Pick the send mode:** `single`, `sequence (1 conn)`, `sequence (N conns)`,
   or `parallel (single packet)`. For a race, set the parallel count and
   `sync = single_packet`.
5. **Cast.** `Ctrl+Space` / `F5` casts the **current tab only**; the group cast
   runs the whole group in its chosen mode. Out-of-scope hosts are refused
   (`recast/template.rs`), and a race confirms its summary first
   (`Race: N parallel to host:443`, Cancel default).
6. **Read the results.** Each tab shows its response; the group strip shows order,
   status, length, and time delta per request. `Ctrl+Shift+,`/`.` steps responses;
   `Ctrl+Shift+.`/`,` also walks a single tab's request history.
7. **Everything lands in the store** with `source = recast`, so the Logger and any
   active Canary see every cast.

**You should see:** a bound group with order badges, a mode chip that names what a
cast will do, and a per-request timing strip. Depth:
[Recast & send plans](sub/recast.md).

---

## 5. Create a Canary → inspect cross-surface reflections

**Goal:** mint a token, paste it anywhere you test, and see every place it comes
back — and in which encoded form — **without re-sending anything**.

1. **Open Canary.** **`Ctrl+Shift+M`** (`canary.show`; fallback `Alt+Shift+M`),
   the Signals lens's `canary` view (navigation menu `Ctrl+G` `S`), the tab bar in classic,
   or the `Canary` status chip. Empty state: `No canaries yet — n
   creates one`.
2. **Mint one.** In the token list press **`n`** (`canary.new`); give it a label.
   A token `cnry_…` is generated, copied, and armed (`hexe_core::canary`,
   `CanaryId`).
3. **Choose match forms.** The `defaults` preset tracks raw, url, url-all,
   double-url, base64, hex, html-entity, unicode-escape. Toggle forms live with
   **`1`–`9`** (`0` = all) in the forms row; **`a`** (`canary.form.add_chain`)
   adds a transform chain such as `base64 → url_encode` (forms are
   `transmuter::Chain`s).
4. **Paste it where you test.** Put the token into any request — a cookie, a
   param, a header — in Proxy, Recast, Ritual, or the scanner. You don't re-send
   for matching; every row is matched **at insert time**.
5. **How matching works.** Every active canary×form variant compiles into **one
   `aho-corasick` automaton** run over each inserted row's raw request+response in
   a single pass (tier 1), via the store's post-commit `InsertObserver`
   (`HistoryStore::set_insert_observer`). The automaton rebuilds only when the
   active set changes — never per insert, so the proxy path stays fast
   (architecture rule 5).
6. **Watch hits arrive.** The `Canary N new` status chip rises. The **hits table**
   shows `# source direction location form → where it came back`, e.g. `#204 proxy
   req Cookie raw → resp body base64` — telling you exactly **which form matched**
   and where.
7. **Toggle forms** with `1`–`9` and the table re-filters instantly.
8. **Add a form mid-engagement.** Press `a` → `hex`: a **retroactive sweep** (tier
   2) re-feeds existing blobs through the rebuilt automaton
   (`HistoryStore::for_each_message`), idempotent, with a progress chip — nothing
   is re-sent.
9. **Inspect a hit.** `Enter` opens request+response with the matched span
   highlighted in the form that matched (`OverlayKind::Match`). Pivot (`.`) to open
   the row in history/Recast or create a finding.

**You should see:** a hits table that proves reflection across surfaces and
encodings without a single extra request. Depth: [Canary](sub/canary.md).

---

## 6. Import an nmap scan → orchestrate from a host node

**Goal:** turn a port scan into graph nodes, fire tools straight from a host, and
watch their results become new neighbours.

1. **Import.** Go to **Target › Services** (palette: *Go to Target*, then the
   Services strip). Press **`i`** (*Import scan…*) and give it nmap XML/grepable,
   ffuf JSON, a glob (`~/scans/*.xml`), or an `-oA` basename; `Tab` completes the
   path. Services and hosts populate. Or scan live: **`n`** (*Scan with nmap…*)
   runs one of four profiles against the scope's hosts, showing the exact command
   and the scope gate before it runs.
2. **Everything is now a graph node.** Hosts, services, endpoints, params,
   cookies, findings and creds are all nodes derived on demand from the one
   converged store — no materialised graph table ([Entity graph](sub/graph.md)).
3. **Orchestrate from a host/service.** Stand on a host or service row and open
   its menu (`Shift+F10` / right-click) → **Run ▸** (or press `r` for the first).
   The menu offers one row **per matching, available service action** — 445 → nxc,
   80/443 → ffuf/sslscan — mapped by the `ActionRegistry` and filtered by the
   availability probe (`graph::Orchestration`).
4. **Fire it.** Selecting a row runs it through the **ordinary Run path**:
   prepare → scope-confirm → argv-review → job (`RunConfirm`). Out-of-scope hosts
   are never offered the pivot; a fired run still hits the scope-override confirm.
   Credentials reach tools through a `0600` job file, never argv (unless you opt
   in). See [Tools, Target & Services](sub/tools-target.md).
5. **Results become neighbours.** Tool output ingests into the asset/findings
   tables (`import_job_output`). Because the graph is a pure view, the new ports,
   creds and endpoints appear as neighbours on the **next derivation** — no sync
   step.
6. **Pivot the graph.** Open **Target › Graph** (`View::Graph`) from any host
   pivot. It shows the focused node, typed neighbour groups with `Count` chips,
   reverse-enrichment lines, and a clickable breadcrumb trail. **`Enter`** drills
   into a neighbour; **`Esc`** / **`←`** goes back; breadcrumbs are clickable. At
   ≥120 columns it uses a three-column layout.

**You should see:** an imported host tree, concrete tool rows on each service, and
fresh nodes appearing after a run — the graph as HEXE's north star. Depth:
[Entity graph](sub/graph.md), [Tools, Target & Services](sub/tools-target.md).

---

## 7. Drive the Apprentice, scope-caged

**Goal:** let a local LLM read the engagement and (only when you allow) send
in-scope requests, with the cage enforced **by code, not by prompt**.

> The Apprentice is **off by default, opt-in, and binds loopback only**. Tier 1 is
> read-only; Tier 2 (send) is a further, deliberate opt-in. See
> [Apprentice](sub/apprentice.md).

1. **Configure.** In **Settings › Apprentice** set your **local** model endpoint
   (loopback by default; a non-loopback endpoint is refused). `[apprentice]
   confirm` chooses which sends need your approval (`mutations` default / `all` /
   `none`); `timeout_secs` bounds each agent send. These keys are read at startup.
2. **Define scope** as in tutorial 1 — the cage reads it strictly.
3. **Start the server and open the drawer.** The MCP server starts via
   `apprentice.start` (palette / Settings — no default chord). Toggle the right-hand
   **drawer** with **`Ctrl+Shift+A`** (`apprentice.toggle`; fallback `Alt+Shift+A`).
   It always shows the connection state and a local-only banner.
4. **Tier 1 (read-only).** Ask the agent through your MCP client. It can call only
   five tools — `query_history`, `get_entity`, `list_insertion_points`,
   `add_note`, `cook_recipe` — and **touches the target zero times**
   (`exposes_no_target_tool()` asserts no send/run tool exists at this tier).
   Every result is a bounded digest (history capped at 50 rows, metadata only — raw
   bytes never cross).
5. **Agent notes are quarantined.** The agent writes only to a separate,
   attributed notes layer (`source = Apprentice`, `Quarantined`), never mixed with
   your notes. Accept/discard/delete each in the drawer. Recipes come back as
   `hexe:transmutation:v1:…` share strings for you to import — the agent never
   applies one.
6. **Tier 2 (scope-caged send).** Opt in (`apprentice.start_tier2` / Settings).
   Now `send_request` and `run_check` are exposed. Every agent send passes the
   deterministic **`ScopeCage`** (`hexe_core::apprentice::cage`): out-of-scope is
   **dropped before it leaves the box**, whatever `confirm` says. Out-of-scope
   CONNECT is **refused** (the agent's `ScopeMode::AgentCage`, unlike the
   operator's blind tunnel). A state-changing method is held for your approval —
   the drawer shows pending confirms with **Approve/Deny**.
7. **Everything is attributed.** Agent sends are stored as
   `ToolSource::Apprentice` with `listener_port = 8081`, so they're visible in
   Proxy/Logger and in Canary hits with the agent tag.
8. **Halt any time.** **`Shift+F9`** (`apprentice.halt`) stops the agent loop and
   denies all pending sends, fail-closed — it never asks.

**You should see:** a drawer showing the running tier, the tool-call log,
quarantined notes, and (at Tier 2) send proposals you approve one by one — with
out-of-scope attempts struck out as blocked. Depth: [Apprentice](sub/apprentice.md).

---

## 8. Set up self-hosted Oracle (OAST) and use the callback matcher

**Goal:** mint out-of-band payloads, insert them, and correlate the DNS/HTTP/SMTP
callbacks they trigger.

> **Oracle** is HEXE's clean-room OAST (no third-party server protocol). Today it
> speaks the open **interactsh** protocol (public or self-hosted); the native
> **`hexe-oracle`** DNS+HTTP server is **planned** (roadmap M8). See
> [Oracle / OAST](sub/oracle.md).

1. **Point Oracle at a server.** In `config.toml` set `[oracle] backend =
   "interactsh"` and `server_url = "https://oast.example"` (a self-hosted
   interactsh server for sensitive work — the operator sees every interaction with
   your payloads). Add `token` for a protected server. Read at startup, so restart
   HEXE.
2. **First start.** Before the first registration HEXE asks once `Turn on Oracle?`,
   naming the server and who sees your hits. *Turn on* is remembered for the
   project. The client (its keys) is stored `0600` under `<project>/oast/`.
3. **Confirm it's up.** The status bar shows `OAST ✓` (or `OAST ✗ unreachable`),
   plus the count of hits you haven't looked at. `http://` to a non-local host or
   `accept_invalid_certs = true` raises a visible insecure marker.
4. **Mint a payload.** **`Ctrl+Shift+Y`** (`oast.copy_payload`; fallback `Alt+C`)
   copies a fresh payload. Inside an editor the same chord
   (`oast.insert_payload`) **inserts** the payload at the caret instead of copying.
5. **Insert and fire.** Put the payload into a request (Recast, Ritual, or an
   insertion point) and send it. Each payload carries the frozen
   `hexe-oast-correlation-v1` correlation tag.
6. **Watch interactions.** **`Ctrl+Shift+O`** (`oast.show`; fallback `Alt+Shift+C`)
   opens the **Oracle** tab. *Payloads* lists what you minted (`Shift+P`);
   *Interactions* lists the callbacks (`Esc` returns), each with the server time
   and the local receive time. `Ctrl+Shift+,`/`.` steps views.
7. **Correlate with a scan.** The **`callback` matcher** (one of the six) consumes
   correlated `OastSignal`s, so a check that mints a payload at an insertion point
   and gets a hit reports a `callback` verdict in the Scanner (today's correlation
   ties to the firing request; the native server will tie it to check + point).
8. **From Ritual.** In a Ritual results row press **`i`** to jump to the Oracle
   tab filtered to that payload's interactions.

**You should see:** `OAST ✓` in the status bar, minted payloads in the Oracle tab,
and interactions arriving as your target resolves/fetches them. Depth:
[Oracle / OAST](sub/oracle.md), [Scanner](sub/scanner.md) (the `callback` matcher).

---

## Where to go next

- The chords and config behind every step: [Config & keybindings](12-Config-and-Keybindings.md).
- Why it's built this way: [Design decisions](11-Design-Decisions.md).
- Per-subsystem detail: the [`sub/` pages](Home.md#subsystems-sub) linked throughout.
