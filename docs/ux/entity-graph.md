# Entity graph on the world: what you will see [EG5]

Owner: ux-engineer. **Status: approved by the user on 2026-11-27, all six
proposals (P1 to P6) as recommended.** Answers to the questions of section 4:
1 `expand` · 2 `no` (no tags on tree rows) · 3 `later` (P5b, editing tags and
notes, is its own item EG5b right after EG5) · 4 `live` · 5 `tags` (the
Apprentice sees tags, never notes) · 6 `fold` · 7 `yes` (a recorded name the
scope normaliser accepts joins its host). Being built as EG5. **P5b built as EG5b
(2026-11-27).** Source design: `docs/arch/entity-graph-ecs.md`
(sections 1, 3.4, 5.3 to 5.5, 5.11, 5.13 to 5.15, 10, 15; phase EG5 in
`PROJECT_CHECKLIST.md`). Surfaces it touches: `map.md` (the Map lens and its
card), `docs/wiki/sub/graph.md` and `tools/target/graph.rs` (the Graph view,
classic shell), `menu-layout.md` §7 (the pivot section of context menus),
the `derived · …` line above the Proxy request editor, `shell.md` (L5 to L7,
L18), `tour.md` (the tutorial).

**How to read this.** Section 1 says what changes and why. Section 2 has six
proposals, **P1 to P6**, each one answerable with a yes or a no, and each
written so that a no leaves the others coherent. Where one needs another,
the dependency is named in its first lines. P5 has a second half, **P5b**
(editing tags and notes), that you can decline on its own. Section 3 covers
the Apprentice's `get_entity`. Section 4 has the questions I could not settle
for you (seven, one word each). Section 5 is the proposed key-table addition,
section 6 lists what must not change, section 7 what I could not verify,
section 8 the acceptance lines, section 9 the tutorial checklist.

**Rules this doc follows.** Keys are `{action.id}` placeholders; no default
chord is chosen (the suggested ones live on the table in section 5, which is
meant to be pasted into `keybindings.md` §3.11). Existing theme tokens and
glyphs only. Text that comes from the network or from a file is untrusted
and goes through the escape model (control characters shown as visible
escapes, bidi and zero-width marks shown as escapes, a length cap, never
wrapping past three rows).

**Mock conventions.** Mocks are plain text at the stated width. Under the
lens shell the Map card opens whole under 100 columns (row 0 the Map's
context line, row 1 the card's rule, last row the status line) and as a
column from 100 columns; wide mocks show the **card column alone** (79 cells,
the 160-column layout of `map.md` §3.4) because the tree beside it does not
change. Blank rows are left out. A key in a status line is whatever the live
keymap gives that action; new actions show only their verb. Names like
`shop.acme.test` are the same demo data as the existing Map snapshots.

---

## 1. What changes and why

Until now the entity graph was worked out from the project database every
time a screen asked for it. EG1 to EG4 built something different underneath
and changed nothing you can see: an in-memory **world** that holds one entry
for each host, port (with what a scan learned about its service), endpoint,
parameter, credential and finding, and keeps them up to date as traffic and
scan results arrive. The proxy and a scan that talk about the same host now
land on one entry. The world also already knows things the old code never
did: which entries are in or out of scope, what technology a server claims
to run, which Canary tokens came back and where, when and from which tools
each entry was seen, and the tags and notes you may attach (they are saved in
the project file).

EG5 is the step where the screens start reading from the world, and the old
code that rebuilt the same answers from the database is deleted for hosts,
ports, endpoints, parameters, credentials and findings. Requests, parameter
values, JWTs, insertion points and sessions are not in the world and keep
coming from the database as they do today. The Map's tree is not touched
(it is built from the site map and does not read the graph).

Why bother: one answer in one place instead of two that can disagree, and the
extra facts above reach you for free. The price is that some things you are
used to get **different**: a request to `GET /login` and one to `POST /login`
become two things instead of one, a parameter called `id` becomes one per
endpoint, and a screen that reads a live world can change while you look at
it. Each such change is a proposal below, because you said you want to be
asked first. Nothing here changes how scope is enforced, how anything is
sent, or what the Apprentice is allowed to touch.

### Tokens and glyphs used by every proposal

Tokens (all exist): `text`, `text_muted`, `text_disabled`, `border`, `warn`,
`ok`. `accent` stays the focus colour only. Glyphs (all exist): `▸ ▼ ▶ ● ○ ×
▄ ─ ━ │ ┄ · … ! ↻`, plus the plain characters `+` and `#`. **No token or
glyph is missing.** Every new cue is also a word or a plain character, so it
survives `[ui] color = "none"` and 16 colours.

---

## 2. The proposals

### P1. Merged hosts

**Needs nothing. Is needed by:** P4's host rows read well only if P1 is in
(otherwise a host's facts are split over two nodes).

**Today.** The Map's tree already joins a scanned host and a browsed host
when the browsed name is a recorded, syntactically valid name of the scanned
one. The **card**, the **Graph view** and the **pivot menu** do not use that
join: they key a host by its lowercase name string
(`NodeId::Host("shop.acme.test")`), so standing on the traffic name gives a
card with its requests but may give none of the scan's services, and standing
on the scanned address gives the services but not the requests. (In the
code, `host_services` compares a traffic name with every name a scanned host
has. I read this in `derive.rs`, I did not run it.)

**What "validated" means here.** On a host name it is a **syntax check**
(`assets::validate::hostname`: letters, digits, hyphens, dots, lower-cased),
not a verification that the name belongs to the host. A PTR name or a
certificate name is a **claim made by the target's side**; if it is
syntactically valid it joins, exactly as it does today. So P1 does not make
anything wait for confirmation. It makes an existing join visible as **one
node**, and says **which name made it and where that name came from**.

**Proposed.** Everything that shows a host reads one entry. A host entry has
addresses and names. A recorded name that passes the syntax check joins the
address-keyed host it was recorded for, whatever its source (user, scan,
certificate, ptr). The tree's rule and the card's rule are then the same rule.
Names that fail the syntax (for example one with `_`) are the one open
point, below.

What you see:

- **Facts › Names** keeps one line per name with its source and now adds
  `seen in traffic` when that name was browsed. A `ptr` or `certificate`
  source carries a muted `· claimed` (a word, no colour: it is the target
  side's statement, not yours or your scan's). Existing card copy for names
  is otherwise untouched.
- A new **Facts › Joined** row appears only when the host came from two or
  more kinds of source. It names the **name that joined them and where that
  name came from**: `by name shop.acme.test (certificate · claimed): scan +
  traffic`. This is how you spot a join made through a name you do not
  trust. It is a quiet factual row, no warning colour; the `claimed` word is
  the only marker, shown for `ptr` and `certificate` only, because those are
  the sources an outside party controls.
- A new **Facts › Sources** row lists the tools that reported the host
  (`nmap import scan1.xml · proxy · ffuf`), from the world's `Provenance`.
- The join happens **by itself** when a name is recorded (a scan, a
  certificate, a name you gave a scan target). The separate entry vanishes
  from the Graph view and from pivots; the tree's row already merged.
  Selection, the card's breadcrumb trail and expansion memory **follow the
  merge** (a selected `www.acme.test` becomes the joined host, no jump to
  the top). A join caused by a background scan has no toast (P6 announces it
  quietly).

**A join you do not want.** The world is derived, so this phase has **no
"unjoin" action**: nothing is stored that could be undone. What exists today:
I found **no flow in Target or the asset store to edit or remove a recorded
host name**. Names arrive from imports, scans, certificates and scan targets
you typed, and the only related controls are scope rules (they do not change
a name). So the honest answer is: read the `Joined` row to see which name did
it; the fix would be removing or correcting that name where it came from
(re-importing without it), which has no UI. A "forget this name" action on
the Names row is a **follow-up item, not proposed here**.

**Names that fail the syntax (open, question 7).** A recorded name such as
`web_01.corp.test` is kept exactly as reported and is **not** `validated`.
Today's lookup still joins traffic to it; the world as built does not alias
it. Which way is the user's call. How the card reads under each answer:

```text
 yes, joins:  Names       web_01.corp.test  scan · seen in traffic
 no, separate name-only host:  Not joined  192.0.2.20 records this name (scan)
```

Lens shell, 80 columns, the joined host (whole card):

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ shop.acme.test ───────────────────────────────────────────── host · in scope ─
─ Facts ────────────────────────────────────────────────────────────────────────
 Address     192.0.2.10
 Names       shop.acme.test  certificate · claimed · seen in traffic
 Joined      by name shop.acme.test (certificate · claimed): scan + traffic
 Sources     nmap import scan1.xml · proxy · ffuf
 Seen        Nov 17 10:02 to Nov 19 14:53 UTC
 Scope       rule *.acme.test
─ Services 4 ───────────────────────────────────────────────────────────────────
▸ 22 ssh  OpenSSH 9.7p1
  443 https  nginx 1.24.0 · 23 requests  HIGH
─ Findings 2 ───────────────────────────────────────────────────────────────────
  HIGH  Order quantity accepts negative va…  F-1  evidence #23
 Map │ Intercept off             Enter open · Esc back · ^P palette · Space menu
```

Classic shell, the Graph view (80 columns, stacked form), standing on the
joined host:

```text
┏ ▸ Graph · shop.acme.test ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Hosts › shop.acme.test                                                       ┃
┃ joined by name shop.acme.test (certificate · claimed): scan + traffic        ┃
┃ open port (2)                                                                ┃
┃   → 22 ssh  OpenSSH 9.7p1                                                    ┃
┃   → 443 https  nginx 1.24.0                                                  ┃
┃ request to (23)                                                              ┃
┃   → GET /a?id=1  200 · shop.acme.test                                        ┃
┗━ facets (graph-wide): hosts 3 · requests 23 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Target › Graph │ Intercept off    Enter focus · . pivot · Esc back · ^P palette
```

**Wide (160+):** the same rows in the 79-cell card column; only the `Names`
and `Joined` values stop being cut. No other layout difference.

**States.** Loading: the card keeps its last answer and dims (map.md §12 rule
1). A host the world does not hold (key refused: a name that fails the host
grammar): the card reads `Not tracked as a host · <reason>` and still lists
its requests (they come from the database). Truncated: a host with more than
5 000 endpoints on a port shows `endpoints 5 000+` and a `Truncated` row
(P2). Error: the card's existing error state with `{target.rebuild}` retry.

**Mouse.** Unchanged: rows are the same hit rows. The `Joined` and `Sources`
rows are facts (not selectable), like `Names`.

**Narrow.** `Sources` drops first, then `Joined` (its words cut at `+`), then
the `seen in traffic` tail. Names and Address never drop.

**Recommend: yes.** It removes a visible inconsistency (two answers for one
machine) and the tree already behaves this way.

**Cost of saying no.** Keep the store-side name matching in `derive.rs`
(`host_services`, the host arms of `neighbors`/`pivots`/`card`), the EG2
mirror components `AssetHost`/`AssetService` and the facade that guards them,
so the Graph view, card and pivot menu still need the two-node emulation and
the name-matching rule that differs by surface. The EG5 deletion for hosts does not happen, and P4's
host rows would have to be assembled from two entries.

---

### P2. Endpoints carry a method

**Needs P1? No.** **Needed by:** P3 and P5's endpoint tags.

**Today.** An endpoint is `origin + path`. The tree already shows a path's
methods as text (`42  GET PUT DELETE`); the card's title is the path; the
Requests section folds the method column when constant.

**Proposed.** `GET /login` and `POST /login` are two endpoints. The tree
keeps **one row per path** (it is built from the site map and keeps its
structure); a path with **two or more methods** gets an arrow and **expands
into one child row per method**. A path with one method is exactly as today
(no arrow, method as detail). Why this form and not the others:

| Option | Tree height | What it costs |
|---|---|---|
| **Expand multi-method paths (recommended)** | unchanged until you open a row; +1 row per method when open | one new row kind; `*` expand-all gets longer; a method row needs a card |
| Method child rows always | +1 row per endpoint, about double | the tree you know halves in usefulness at 80×24 |
| Chips only, no children | unchanged | the per-method card is unreachable from the tree; only from the path card's Methods section |

The recommended form keeps what you see today at first open (collapsed rows,
same heights, same `GET PUT DELETE` detail) and gives the method entries a
place only where a path actually has several. The path row's `Req`, `Status`
and `Sev.` are the sums of its methods (as the tree already computes); a
method row shows its own. `→`/`←`, the arrow click, double-click and `*` work
as on any folder. Compact folders do not swallow a method row.

Tree column, 62 cells (rail │ tree │ card at 160), collapsed then expanded:

```text
 Host, service, path                          Req Status Sev. 
       ▼ users                                  5 ▄▄▄▄▄▄      
           1  GET                               1 ▄▄▄▄▄▄      
         ▶ 42  GET PUT DELETE                   3 ▄▄▄▄▄▄      
           9001  GET                            1 ▄▄▄▄▄▄      
```

```text
 Host, service, path                          Req Status Sev. 
       ▼ users                                  5 ▄▄▄▄▄▄      
           1  GET                               1 ▄▄▄▄▄▄      
         ▼ 42  GET PUT DELETE                   3 ▄▄▄▄▄▄      
             GET                                1 ▄▄▄▄▄▄      
             PUT                                1 ▄▄▄▄▄▄ MED  
             DELETE  unseen · ffuf 403                        
           9001  GET                            1 ▄▄▄▄▄▄      
```

A method that a tool found and nobody requested shows as `unseen · <tool>
<status>` in `text_disabled`, **never as a method chip** (the world keys a
discovered URL under `GET`, so this must be drawn from its `Discovered` data,
not from its key). A path with traffic for `POST` and a discovered `GET`
reads `POST` in its detail and has two children when opened.

**The card.** The title gets the method: `POST /api/v1/cart` (`text` bold;
method never cut before the path). A multi-method **path** row's card is the
path (today's `endpoint:` node) with a new first section **Methods N**, one
row per method, `Enter` drills into that method's endpoint card; Requests
below it shows the method column (not constant). A single-method path's card
is that endpoint's card directly, no Methods section.

Whole card, 80 columns, a path with three methods:

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ /api/v1/users/42 ────────────────────── path · shop.acme.test:443 · in scope ─
─ Methods 3 ────────────────────────────────────────────────────────────────────
▸ GET     1 request    200
  PUT     1 request    200  MED
  DELETE  unseen · ffuf 403
─ Requests 2 ───────────────────────────────────────────────────────────────────
  #14  GET  200  412 B  proxy
  #15  PUT  200  388 B  proxy
─ Next ───────────────────────────────────────────────────────────── · r run ▸ ─
  these 2 requests in Traffic
 Card › 42 │ Intercept off       Enter open · Esc back · ^P palette · Space menu
```

Wide card column (79), one method's endpoint card:

```text
 PUT /api/v1/users/42                 endpoint · shop.acme.test:443 · in scope 
─ Requests 1 ──────────────────────────────────────────────────────────────────
▸ #15  200    388 B  proxy
─ Params 1 ────────────────────────────────────────────────────────────────────
  json  role  admin
─ Findings 1 ──────────────────────────────────────────────────────────────────
  MED   Role can be set by the caller  F-4  evidence #15
─ Next ──────────────────────────────────────────────────────────── · r run ▸ ─
  recast #15
  these requests in Traffic
```

**Counts.** The Graph view's facet `Endpoints` counts method + path, so it is
higher than today's number for the same project (a path with three methods
counts three). The tree's `Req` and the card's request counts do not change.
The Graph view's host groups gain an `endpoint (n)` group of `METHOD /path`
rows (classic):

```text
┃ endpoint (5)                                                                 ┃
┃   → GET /login  4 requests                                                   ┃
┃   → POST /login  1 request                                                   ┃
┃   → GET /search  3 requests                                                  ┃
┃   → PUT /api/v1/users/42  1 request                                          ┃
┃   → DELETE /api/v1/users/42  unseen · ffuf 403                               ┃
```

**States.** Past the cap (5 000 endpoints per port, 200 000 in the project)
the port gets a `Truncated` marker: the service card says `endpoints 5 000+ ·
more are not tracked one by one`, the group chip reads `5 000+`, and a tree
path row beyond the cap, whose entity does not exist, opens a **path card
built from the database** (title the path, no Methods section, a muted note
`not tracked per method · N requests`). Loading and error as P1. A method
the world rejects (not a valid token, more than 16 bytes) is filed under
`OTHER` and drawn `OTHER` with its raw text in the Requests rows.

**Mouse.** A method row is a tree row (`Row`), arrow toggles, double-click
toggles its parent; Methods rows in the card are `Row`s (click drills, as any
node row). **Narrow.** Under 100 cells the method child rows are the same
rows at 80 columns (indent two cells more); the `unseen · <tool>` detail
gives way before the method name. **Keys.** No new action; `target.expand`,
`target.collapse`, `target.expand_all`, `nav.confirm` as today.

**Recommend: yes, with the expand form.** Two methods on one path are two
different attack surfaces; the tree's first-open height does not change.

**Cost of saying no.** The world still stores per method, so every reader
must **fold methods back to a path** at read time (a card merges N endpoint
entries; Canary and tags have to pick or union methods). That fold is code
the deletion was meant to remove, and P3 (per-endpoint params) and P5's
endpoint tags become path-level emulations.

---

### P3. Params per endpoint and location

**Needs P2** (a param belongs to an endpoint, and an endpoint has a method).
Declining P2 means emulating path-level params (see Cost).

**Today.** A param node is a **name across the whole project**: `id` is
every `id` on every host. The Proxy `derived ·` line counts `param \`id\`
appeared in 6 other requests` by a text search for `id=` over all rows.
Cookies are listed on an endpoint card.

**Proposed.** A param is **`id` in the query of `GET /user`** (key: endpoint,
location, name; location is `query`, `form`, `json`, `multipart`, `xml` or
`cookie`). The old whole-project view is not lost: it becomes **"same name
elsewhere"**, a count on the param that opens the list. Values stay what
they are today (virtual nodes per name, masked by the existing secret rules).
Cookies become their own location under the **port** (a cookie is not per
path).

- **Endpoint card › Params** rows: `location  name  value summary` and, right
  aligned, `+N elsewhere` when the same name is carried by other endpoints.
  Enter drills into the param (its own card). The row count is capped at 24
  as today; the world holds at most 64 params per endpoint (`Truncated`
  marker beyond).
- **Param card** sections: `Values` (as today), `Same name elsewhere N` (one
  row per other endpoint: `METHOD /path  location  N requests`, capped 25
  with `+N more`), `Requests`, `Canary` (P4), `Findings`, `Next`.
- **Service card › Cookies N** is new (HTTP services): cookie name, `in N
  requests`, value masked as today. The endpoint card keeps its `Cookies`
  section (what that endpoint's requests carried), unchanged.
- **Pivot menu.** The existing param rows keep their wording, counts and
  order (they stay the whole-project question: "requests carrying `id`").
  One row is **added at the end of the same group**: `Same param on this
  endpoint (n)`. Standing on a param entity, `Same name elsewhere (n)` joins
  the Related group, also last.
- **Selecting a param in a request editor** (`node_for_selection`, Proxy and
  Recast): resolves to the param **of that request's endpoint** when the
  world has it; when it does not (an edited Recast request to a URL never
  sent) it falls back to the whole-project name node, exactly today's
  behaviour, and the menu title says which (`id · GET /user` or `id · any
  endpoint`). A cookie selection resolves to the cookie under the port.
- **Proxy `derived ·` line.** The old part becomes two clauses, in the same
  place in the line: `id seen 41 times here · same name on 6 other endpoints`.
  Other clauses (lineage, open ports, JWT cookie) and their order are
  unchanged; the line still drops clauses from the right when short.
- **Graph view, "appeared in" group** on a param: rows `METHOD /path ·
  location · N requests`; the old group of requests moves to a `request`
  group under the endpoint. The whole-project node is reached from a
  `same name elsewhere (n)` row (classic) / section (lens).

Whole card, 80 columns, an endpoint:

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ GET /search ─────────────────────── endpoint · shop.acme.test:443 · in scope ─
─ Params 3 ─────────────────────────────────────────────────────────────────────
▸ query  q      3 values: a · b · c                                 +2 elsewhere
  query  page   1 · 2 · 3
  query  sort   name                                                +1 elsewhere
─ Cookies 1 ────────────────────────────────────────────────────────────────────
  sid  ••• (10)  in 3 requests                                     click reveals
─ Next ───────────────────────────────────────────────────────────── · r run ▸ ─
  scan points on #31
 Card › search │ Intercept off   Enter open · Esc back · ^P palette · Space menu
```

The param's own card, wide column (79):

```text
 q                              query param · GET /search · shop.acme.test:443 
─ Values 3 ────────────────────────────────────────────────────────────────────
▸ a
  b
  c
─ Same name elsewhere 2 ───────────────────────────────────────────────────────
  GET /api/v1/export  query  12 requests
  POST /login  form  1 request
─ Requests 3 ──────────────────────────────────────────────────────────────────
  #31  200  1.2 kB  proxy
─ Next ──────────────────────────────────────────────────────────── · r run ▸ ─
  ritual on q · #31
```

The `derived ·` line only (its place above the request editor is unchanged),
80 columns:

```text
 derived · id seen 41 times here · same name on 6 other endpoints · cookie sid…
```

Classic Graph view, standing on the param (80, stacked):

```text
┏ ▸ Graph · q ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Hosts › shop.acme.test › GET /search › q                                     ┃
┃ appeared in (3)                                                              ┃
┃   → GET /search · query · 3 requests                                         ┃
┃ same name elsewhere (2)                                                      ┃
┃   → GET /api/v1/export · query · 12 requests                                 ┃
┃   → POST /login · form · 1 request                                           ┃
┃ value (3)                                                                    ┃
┃   → a                                                                        ┃
┗━ facets (graph-wide): requests 23 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

**States.** A param past the per-endpoint cap: the endpoint card's Params
title reads `Params 64+` and its last row `more… · not tracked one by one`.
`+N elsewhere` counts use the bounded `N+` form (500 cap) and never block.
A param whose value looks secret keeps the existing mask. A hostile name is
escaped and cut at the label column. **Narrow:** `+N elsewhere` drops first
(it stays reachable from the param card), then the value summary.
**Mouse:** param rows are `Row`s (click drills); `+N elsewhere` is part of
the row, not a separate target (a click on it drills to the param, whose
first section is the list), so there is no hidden hit region.

**Recommend: yes, if P2 is yes.** It matches how a tester thinks (this
endpoint's `id`), and the whole-project count survives as a pivot, so
nothing you can do today is lost.

**Cost of saying no.** Keep the text-search derivation for params (a store
query per param each time a request opens, `name=` matching any host and
location), the `ParamName` arms in `derive.rs`/`card.rs`, and the old
`derived ·` clause. The world's per-endpoint params stay unused, so P4's
Canary-on-param and P5's param tags have nowhere to attach.

---

### P4. New read-only rows

**Needs:** none for host/service rows; Canary and scope rows on endpoints and
params need P2/P3, otherwise they show on the path (a union).

Four kinds of fact, all derived by the world, none editable.

| Row | Where it sits (existing section order kept) | What it says | Pivot |
|---|---|---|---|
| **Tech** | host and service card `Facts`, after `Product` | items, each `name version · where read`; where read is `scan`, `Server header` or `X-Powered-By header`; header-read items end `· claimed` (the server says so) | the pivot menu's Related group gets `Requests mentioning <name>` (a text search over heads; it may include non-header hits, and says so) |
| **Canary** | a new `Canary N` section on endpoint and param cards, after `Params`/`Values` and before `Findings`; host and service cards get one `Facts › Canary` line `N endpoints reflect a canary` only when N > 0 | per canary: label, id, `N hits`, `request` or `response`, `last #id` | `Enter` opens that canary in the Canary tab (and its hit row when the tab can select it; if it cannot filter by endpoint, only the canary opens and I say so in the build note) |
| **Scope** | `Facts` of host (exists), now also service, endpoint | the **reason only** (the context line already says in/out): `rule *.acme.test`, `no rule includes it · tools ask first`, `rule <text> · tools never run`; no row when no include rule is enabled | none |
| **Seen / Sources** | `Facts` of host (Seen exists), now also service, endpoint, param | `first to last UTC · N requests` and `Sources proxy · nmap import scan1.xml` | none |

Rules for **untrusted text** (Tech, Canary labels, source names): every cell
through the escape model, 48 cells then `…`, at most 3 items then `+N`, each
item on its own row with a hanging indent. An item identical to the
service's `Product` row is not repeated.

Whole card, 80 columns, the 443 service (shows a hostile header):

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ 443 https on shop.acme.test ───────────────────────────── service · in scope ─
─ Facts ────────────────────────────────────────────────────────────────────────
 Product     nginx 1.24.0
 Tech        PHP 8.2.3 · X-Powered-By header · claimed
             nginx/1.24.0\x1b[2J · Server header · claimed
             +1 more
 Seen        Nov 17 10:02 to Nov 19 14:53 UTC · 23 requests
 Sources     nmap import scan1.xml · proxy
 Scope       rule *.acme.test
 Canary      2 endpoints reflect a canary
─ Cookies 1 ────────────────────────────────────────────────────────────────────
  sid  ••• (10)  in 17 requests                                    click reveals
 Card › 443 │ Intercept off      Enter open · Esc back · ^P palette · Space menu
```

Wide card column (79), an endpoint with a Canary section:

```text
 GET /search                          endpoint · shop.acme.test:443 · in scope 
─ Facts ───────────────────────────────────────────────────────────────────────
 Seen        Nov 18 11:06 to Nov 19 14:53 UTC · 3 requests
 Sources     proxy · recast
 Scope       rule *.acme.test
─ Canary 1 ────────────────────────────────────────────────────────────────────
▸ search probe  cnry_7f3a  3 hits  response  last #88
─ Params 3 ────────────────────────────────────────────────────────────────────
  query  q      3 values: a · b · c                                +2 elsewhere
─ Findings 1 ──────────────────────────────────────────────────────────────────
  MED   Reflected input in search  F-2  evidence #88
```

The Proxy `derived ·` line gains **one** optional clause at its end:
`canary cnry_7f3a reflects here`. Tech and tags do not go there (that line is
one muted row).

**States.** No data: the row is not drawn (a card with nothing says
`Nothing recorded here yet`, as today). Still reading history: counts read
`N+` and P6's hint shows. Scope with no enabled include rule: no `Scope` row
and no marker (decision 2 of `map.md`). The Canary row for a canary you
deactivated disappears (the world clears it). **Mouse:** Canary rows are
`Row`s; Tech, Scope, Seen, Sources are facts, not selectable (they cannot
look clickable). **Narrow:** `Sources` drops first, then `Seen`'s count, then
`Tech` items after the first; `Scope` and `Canary` stay.

**Scope reading.** The `InScope`/`Excluded` marker the world holds is shown,
but **nothing that sends, scans, runs a tool or cages the Apprentice reads
it**; those paths keep asking `hexe_core::scope` (EG4 checked this). The
`Scope` row's rule text is looked up at render-build time through the
existing rule lookup, so a stale marker can show a stale reason for a moment
(P6 refreshes it), never grant anything.

**Recommend: yes.** The facts are already computed and cost nothing to show;
all four are read-only, so there is no new action or key.

**Cost of saying no.** The Tech, Canary and Scope components keep running in
the background (about 1 µs per recorded exchange; the Canary system reads on
each hit) for data no screen shows. They can be switched off, but then EG4
would be partly deleted.

---

### P5. Tags and notes on entities (display), and P5b (editing)

**P5 needs P2 for endpoint tags** (an endpoint is method + path); host,
service and param tags need nothing. **P5b needs P5.** P5 and P5b are
**separately approvable**: P5 alone shows tags and notes that exist (written
by a later plugin or a future build) but gives you no way to make one.
That is a coherent state but a thin one; see the recommendation.

#### P5. Display

Tags are stored, saved with the project and visible nowhere today. Proposed:

- **Card `Facts`:** `Tags  #prod #login` (muted) and `Note` (first three
  lines of the note, hanging indent, then `…`; the full note is the dialog in
  P5b, or `Note  812 bytes · open to read` until P5b exists, which opens the
  card's read-only note view). Both rows are drawn only when set.
- **Graph view (classic):** a muted `tags  #prod #login` line under the
  breadcrumb; a note shows as `note  first line…`.
- **Tag spelling:** `#` + the tag. A tag starts with a letter, so `#23` (a
  request) can never be mistaken for one.
- **Tree rows:** **not** in this phase unless you say yes to question 2 (it
  needs a second reader on the site-map tree and crowds a row that already
  carries detail).
- **Pivot menu:** the title line names the tags (`Pivot · shop.acme.test
  #prod`), no rows.
- Untrusted: a tag or note from a plugin or an imported project goes through
  the escape model like any text.

Whole card, 80 columns, a host with tags and a note:

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ shop.acme.test ───────────────────────────────────────────── host · in scope ─
─ Facts ────────────────────────────────────────────────────────────────────────
 Address     192.0.2.10
 Names       shop.acme.test  certificate · seen in traffic
 Tags        #prod #login-flow #reviewed
 Note        Staging copy of prod. Login rate limit is 5/min;
             ask Sam before running ffuf.
 Scope       rule *.acme.test
─ Services 4 ───────────────────────────────────────────────────────────────────
▸ 22 ssh  OpenSSH 9.7p1
 Map │ Intercept off             Enter open · Esc back · ^P palette · Space menu
```

**States.** No tags or note: rows not drawn (and no `add` prompt in P5; P5b
adds the way in, section below). Overlay unavailable (a newer project format,
or a failed load; the project still opens): the rows are not drawn and the
card's context line shows `tags unavailable` (`warn`) with the reason on the
palette's `Why`. Over-cap values are cut when loaded (256 tags, 16 KiB note);
a value that cannot be read is left alone on disk and not shown. *(As built,
EG5b fix round, QA-EG5b-1/3:)* the card keeps the `Tags` and `Note` rows and
says why on them instead of `click to edit` (`tags unavailable`, `note
unavailable`); a part whose saved row this build keeps untouched (a newer
HEXE wrote it, or it is unreadable) says `saved by a newer HEXE` / `saved
data unreadable` on its row and in the Graph view, its menu row is disabled
with that reason, and the palette or a click toasts `Can't edit the tags ·
saved by a newer HEXE · not changed`: such an edit is never shown as saved.
**Deleting
history does not delete tags or notes**: the world keeps a tagged entity's
data aside and re-attaches it when the same host, endpoint or param is seen
again (the persisted rows stay until you remove them). There is no screen for
orphaned notes; I list this so it is not a surprise.

**Narrow.** The note collapses to its first line, then to `Note  open to
read`; `Tags` cut with `+N` after the first two. **Wide:** the note shows up
to three lines either way.

**Recommend: yes, together with P5b.** Display without a way to edit is
nearly empty; I recommend taking P5 only if P5b follows soon (question 3).

**Cost of saying no.** The overlay (EG3) stays as built but unreachable;
nothing is lost or migrated. A later plugin API (EG6) that writes tags would
have no place to show them.

#### P5b. Editing tags and notes (separate, declinable)

New actions (names only; chords in the section 5 table): `graph.tag_add`,
`graph.tag_remove`, `graph.note_edit`. Reached by: the right-click and context
menu (an `Edit` group: `Tags…`, `Note…`), the palette, and a click on the
`Tags` / `Note` fact rows (they become buttons while editing exists, with a
muted `click to edit` note when the row is empty and selected). **Not** in
the Space menu's Act group (it is full at six rows, L11). Which entities:
host, service, endpoint, param (cookie params included). **Not** findings
(they have their own fields) and not credentials in this phase.

Interaction: a small modal dialog (`surface`, `border_focus` frame, bold
accent title, screen dimmed, like the quick menus); `Esc` cancels with no
change; the dialog never shows a secret (it does not read the entity's
values).

```text
┏ Tags · shop.acme.test ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃   prod                                                       ┃
┃ ▸ login-flow                                      [ Remove ] ┃
┃   reviewed                                                   ┃
┃ ──────────────────────────────────────────────────────────── ┃
┃ Add: stag                                                    ┃
┃ a-z 0-9 - _ . : · starts with a letter · 3 of 256 tags       ┃
┃                                                     [ Done ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

```text
┏ Note · shop.acme.test ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Staging copy of prod. Login rate limit is 5/min;             ┃
┃ ask Sam before running ffuf.                                 ┃
┃                                                              ┃
┃ 77 of 16 384 bytes                      [ Save ]  [ Cancel ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

Validation (shown on the dialog's hint line, `warn`, nothing is saved until
it passes): a tag is 1 to 32 characters, starts with a letter, then letters,
digits and `- _ . :`; compared **case-insensitively** and stored lowercase
(question 6); `Tag already set`; `256 tags is the limit`; the note is up to
16 384 bytes (the counter turns `warn` near the limit; over it `Save` is
disabled with `812 bytes over the limit`). A tag already on the entity that
breaks the rule (written by a plugin) shows escaped, can be removed, not
edited. Saving is off the UI thread through the overlay writer; on failure a
toast `Could not save the note · <reason>` and the dialog stays open with
your text (never lost). While the overlay is unavailable the actions are
disabled with the reason. `graph.tag_remove` on the selected tag row asks
nothing (it is one tag; `graph.tag_add` re-adds it); clearing a **note**
(saving it empty) asks `Remove the note?` with Cancel the default.
**Fast input and pastes (CQ-12).** Every key is taken in order: keys typed
while a tag is being saved wait (16 384 at most, 1 MiB of pasted text) and
run when the answer is in. If that ever overflows, or a save fails, the hint
line says how many (`12 keys typed while saving were lost · check the tag
list`); nothing is dropped silently. `Enter` on a tag already set says `Tag
already set · selected` (plain, not `warn`), clears the field and selects
that row; any other refusal keeps the text. At 256 tags the hint is `256 tags
is the limit` whatever is typed. A paste with line breaks into `Add:` is one
tag per non-empty line (what was typed joins the first line; at most 1 024
lines are read), each through the same checks; when lines were refused the
hint reads `Not added: 2 of 5 lines · <first line>: <reason>` (and `· 50
more lines past the 1 024 limit` for a longer paste). A line with a
control character is refused, never joined. **Closing over typed input
(QA-CQ3-T3).** `Esc`, `[ Done ]` or `[ Cancel ]` pressed while typed input
still waits to be saved does not drop it: the dialog reads `Saving what you
typed · closes when done · Esc closes now`, runs what was typed, then
closes. A tag refused on the way keeps the dialog open with the reason, and
what was typed behind it is dropped and counted (`A tag is 1 to 32
characters · 9 typed keys lost · check the tag list`), never typed onto the
refused text (QA-CQ3-T5).
Pressed again it closes at once and a toast says `Closed · N typed keys not
saved`. With nothing waiting the way out works at once, as before.
**Mouse:** every control is a button (`[ Remove ]`, `[ Done ]`, `[ Save ]`,
`[ Cancel ]`, tag rows are `Row`s). **Narrow:** the dialog is 64 cells wide
at most and the screen minus 4 below that; the note field scrolls.

**Recommend: later (question 3).** It adds three actions and therefore keys;
display first lets you see whether tags earn their place. If you want editing
in this phase it is one more item, not a rewrite.

**Cost of saying no to P5b.** None: tags stay read-only (P5) or invisible.

---

### P6. Live refresh

**Needs nothing.** It changes how P1 to P5 behave over time.

**Today.** The Graph view and the Map card are answered when you open or
re-ask them (select another row, drill in) and do not change after. A scan
that finishes while the card is open is not visible until you re-select.

**Proposed.** The engine sends one **coalescing** notice when the world
changes (latest wins, at most one every 250 ms, carrying a version and which
kinds of data changed). A view that shows graph data re-asks its query only
when the version moved **and** the changed kinds intersect what it shows.
The rules, so nothing moves under your cursor:

1. **Selection and scroll stay on the same entity**, not the same row number.
   A selected row that is still there stays selected at the **same screen
   row**; rows added above it push the others, not it. A selected row that
   vanishes falls to the nearest row above, then below. A merge (P1) carries
   selection to the survivor.
2. **Existing rows never reorder.** Sort keys stay what they are today
   (services by port, findings by severity, requests by time). New rows go
   to their sorted place; nothing is re-sorted because a count changed.
3. **A click acts on the row you saw.** A press records the row's entity; if
   an update lands between press and release, the click still acts on that
   entity, never on whatever now sits under the pointer. (Hit regions are
   re-recorded every frame; the rule is that an update applies between
   frames and a click is resolved against the last drawn frame.)
4. **Updates are held while you are mid-gesture:** a mouse button is down, a
   drag or a wheel burst is under way (300 ms), a menu or dialog is open
   (the menu keeps its own reply), or the card's text is being selected.
   They apply right after, as one refresh.
5. **At most two applied refreshes a second per view.** A burst (a scan
   importing 10 000 hosts) shows as one or two refreshes, never a flicker.
6. **No toast per change.** New rows are announced quietly: a row that
   appeared since you last looked carries a `+` in the marker column
   (`ok`; the selection's `▸` wins on a selected row, whose note says
   `new`), cleared by your next key or click, or after 8 seconds. When new
   rows are off screen the card's context line shows `N new ↓` (the
   existing badge form of `shell.md` L7; `↑` when above). The section rule's
   count changes in place (`Services 4` to `Services 5`).
7. **Counts that grew past a cap say so** (`Requests 500+`), never flip
   between exact and capped while you read.
8. **While the world is still reading history** (opening a big project; 2.4
   to 2.6 s for 100 000 rows, usually well under 1 s) a view that needs
   traffic data shows what the world has so far, **counts with a trailing
   `+`**, and the hint `↻ reading history` on the card's context line (the
   slot of the other state badges, before `kind · where · scope`, which give
   way first) or, in the classic Graph view, on the bottom border's facet
   text. It appears only if the read is still running after 400 ms (no
   flicker for small projects) and disappears with one quiet refresh when
   the read ends. If the world cannot start, the surfaces show
   `Graph unavailable · <reason>` with `{target.rebuild}` retry, and the
   tree still works (it does not read the world).

Lens shell, whole card, 80 columns, the first seconds of a big project:

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ GET /search ──────────────────────── ↻ reading history · endpoint · in scope ─
─ Requests 12+ ─────────────────────────────────────────────────────────────────
▸ #31  200    1.2 kB  proxy
  #32  200    1.2 kB  proxy
─ Params 3 ─────────────────────────────────────────────────────────────────────
  query  q      3+ values
─ Next ───────────────────────────────────────────────────────────── · r run ▸ ─
  these 12+ requests in Traffic
 Card › search │ Intercept off   Enter open · Esc back · ^P palette · Space menu
```

A refresh while you read (scan finished; selection on `443`, new row above it):

```text
 Map  surface  scope 3  creds   / filter…     in scope hide:404 hide:static   3 
─ shop.acme.test ─────────────────────────────────── 1 new ↓ · host · in scope ─
─ Services 5 ───────────────────────────────────────────────────────────────────
  22 ssh  OpenSSH 9.7p1
+ 80 http  nginx
▸ 443 https  nginx 1.24.0 · 23 requests  HIGH
  8080 http  Jetty 11
─ Findings 2 ───────────────────────────────────────────────────────────────────
 Map │ Intercept off             Enter open · Esc back · ^P palette · Space menu
```

Classic Graph view, while reading (80 columns, bottom border):

```text
┗━ facets (so far): hosts 3 · requests 12+ · ↻ reading history ━━━━━━━━━━━━━━━━┛
```

**Wide (160+):** the same, in the 79-cell card column; the `N new ↓` badge
and `↻ reading history` are on the card's own context line. Under the rail
(150+) the bench is untouched.

**Narrow.** The hint and the `N new` badge outrank `where` and the scope
word and give way only before the title; at 60 columns the context line
keeps title and badge.

**Mouse.** The `N new ↓` badge is a button (scrolls to the first new row,
selection unchanged). The `↻` hint is text. Wheel scrolling never moves the
selection (unchanged).

**Recommend: yes, live** (question 4 offers `ask`). With the world the data
is already current; making you re-open to see it would be the odd part.

**Cost of saying no.** Views keep today's re-ask-on-open. The world is still
current, so a re-select always shows the truth, but an open card goes stale
without telling you; and the "reading history" state needs a hint anyway
(rule 8 survives as its own small item), because the old database derivation
that hid the world's gap is gone.

---

## 3. The Apprentice's `get_entity` (follows P1 to P5)

`get_entity` reads the graph and returns a bounded digest (`NodeView`,
neighbour groups, pivots, enrichment lines). It moves to the world with the
rest. The **`node_ref` strings are an external contract and stay stable**:
every string emitted today is emitted for the same node (`host:<name>`,
`service:<host>:<port>`, `endpoint:<origin><path>` meaning the *path*,
`param:<name>` meaning the whole-project name node, `value:`, `cookie:`,
`jwt:`, `cred:`, `finding:`, `session:`, `point:`, `request:`), and
`parse_node_ref` accepts all of them. New refs are **additions** with an
unambiguous shape (for example an endpoint with a method: `endpoint:GET
<origin><path>`, which cannot clash because today's refs start with a
scheme). A host reached by two names answers to both refs and returns the
same entity. The digest stays bounded (sample and row caps unchanged), has no
raw request or response bytes, and never touches the target.

New fields in the digest, all derived and bounded: tech items (escaped, same
caps as the card), scope reason, first/last seen, sources, canary counts. **Whether
tags and notes are in it is your call (question 5):** a note is your private
writing and may hold anything; the agent's own notes stay a separate
quarantined layer.

---

## 4. Open questions for the user

One word each. Chords are not asked.

1. **P2, how does the tree show methods?** `expand` (recommended: a path with
   several methods opens into one row per method) / `always` (a child row for
   every endpoint, about double the height) / `chips` (no child rows; the
   per-method card only from the path card's Methods section).
2. **P5, do tree rows show `#tags`?** `yes` / `no` (recommended: no for now;
   cards and the Graph view show them, the tree is not touched).
3. **P5b, editing tags and notes:** `now` (built in the same item) / `later`
   (recommended: a follow-up item, after you have seen P5).
4. **P6, how do updates arrive?** `live` (recommended: applied by the rules
   above) / `ask` (a `N new` badge only; rows change when you press an
   action to apply them; adds one action).
5. **Does the Apprentice see your tags and notes in `get_entity`?** `tags`
   (recommended: tags yes, notes never) / `both` / `neither`.
6. **Tag spelling:** `fold` (recommended: typed `Prod` is stored `prod`, one
   tag) / `keep` (case is kept, `Prod` and `prod` are two tags).
7. **P1: a scanned host's recorded name with unusual characters (an
   underscore): join traffic to that name with the host, as today?** `yes` /
   `no`.

---

## 5. Proposed addition to the provisional key table (`keybindings.md` §3.11)

Paste-ready rows. Only P5b and question 4 add actions; **no chord is
suggested for any of them**, the user decides in the layout pass.

| Action id(s) | Suggested chord (source) | Known conflicts and notes | Default |
|---|---|---|---|
| `graph.tag_add`, `graph.tag_remove`, `graph.note_edit` (P5b, only if accepted) | none (menu `Edit` group rows, palette, click on the `Tags`/`Note` rows; EG5) | not in the Space menu's Act group (full, L11); the dialogs' own keys (`Esc` cancels, the button letters) are in the dialog context, not global | to be decided by the user |
| `graph.updates_apply` (only if question 4 is `ask`) | none (the `N new` badge click, palette; EG5) | would act on the focused graph view only | to be decided by the user |

P1 to P4 and P6 (`live`) add **no** action: they use `target.expand`,
`target.collapse`, `target.expand_all`, `nav.confirm`, `nav.cancel`,
`graph.pivot_open`, `map.show_in_traffic`, `target.rebuild`, which exist.

---

## 6. Things that must not change (verify list)

1. **Pivot menu:** the six groups (Send, Scan, Related, Evidence, Enrich,
   Orchestrate), every existing row's wording and its order **within its
   group**. New rows are appended at the end of an existing group. The one
   section stays the first of a context menu; `graph.pivot_open` still opens
   it; a `loading…` row still precedes the reply.
2. **Send to … never sends** (rule 9): `Send to Recast`, `Send to Ritual`,
   `Send to Comparer` open a preloaded tab and stop. One action, one name,
   listed once (QA-2321).
3. **Scope confirms on run rows are untouched:** an Orchestrate row still
   runs the ordinary prepare, scope-confirm, argv-review path; an out-of-scope
   target still reads `asks first · not in scope`; an excluded one still
   refuses. The world's `InScope`/`Excluded` markers gate **nothing**; send,
   scan, tool and Apprentice paths still call `hexe_core::scope`.
4. **Apprentice:** `node_ref` strings (section 3), the bounded digest, no raw
   bytes, Tier 1 touching the target zero times, the cage unchanged.
5. **Keyboard and mouse parity:** every new row, badge, dialog and menu
   entry has a recorded hit target and a palette action; right-click on a
   card row opens the same pivot-first menu as the tree row; wheel scrolls
   without moving selection; Tab order and the one-focus-cue rule (`map.md`
   §10) hold.
6. **The terminal is restorable:** a panic in a graph query, a system or a
   dialog is contained; the surface shows its error state, never a broken
   terminal.
7. **Existing keys keep their meaning:** `Enter` opens a row (does not
   toggle), `→`/`←` expand and collapse, `v` peeks, `.` pivots, `Esc` goes
   back, `/` filters, `a`/`e`/`u`/`r` scope and run as shipped.
8. **The tree is the authority for what is listed:** `Req`, `Status`, `Sev.`,
   scope markers, filters, chips and counts of the tree come from the site
   map exactly as today (except P2's method rows under multi-method paths).
9. **Untrusted text** from headers, tags, notes, names and plugins goes
   through the escape model with length caps; secrets stay masked by the
   existing name and value rules.
10. **Both shells work:** classic keeps its Graph view and tabs, lens its Map
    and card; each proposal says what differs.
11. **Data survives:** a project saved with tags or notes opens in an older
    build (it ignores the overlay tables; the tags are invisible there, not
    lost); history deletes do not erase tags (P5).
12. **No new network, no new write to the target.** Nothing here sends.

---

## 7. What I could not verify, and what contradicts the design doc

- **Resolved:** my earlier note that the old Graph view joins on names
  "validated or not" contradicted design 3.5; the design doc's dated
  correction there settles it (`validated` is a syntax check, not a
  verification). The one remaining open point is question 7.
- **Design 3.4 says** the Graph view is `View::Graph` of Target. Under the
  lens shell it is not a view any more (`map.md` §1: `target.show_graph` opens
  `surface` and focuses the card), so the classic Graph view and the lens card
  are the two surfaces; each proposal gives both.
- **Design 5.3 shows** the world setting `Tech` "for ports". The card shows
  tech on a host or service card only; there is no per-endpoint tech.
- **No `EngineNotice::GraphChanged` exists in the code yet** (design 5.6
  describes it); P6 assumes EG5 builds it, with the mask and rate limit stated
  above. The world's progress ("history covered") exists as `Coverage`; whether
  it can give a fraction is unknown, so the hint says only `reading history`.
- The **example project's seed** was not checked for a multi-method path
  (section 9).
- The Canary tab's ability to select a hit by endpoint was not checked (P4).
- Whether a multi-line dialog with a Save button already exists to reuse for
  the note editor was not checked (P5b); the implementer should reuse one.
- Label wording of the pivot rows is illustrative (`menu-layout.md` §7.2);
  the real rows are read from `derive.rs` at build time and keep their text.

---

## 8. Acceptance lines

Each is checkable by keyboard and by mouse unless it says otherwise.

**P1**
1. A scanned host also browsed by one of its recorded names (valid syntax, any source): the Graph view, card and pivot menu show one host; `Joined` names the joining name and its source (`ptr` and `certificate` carry `claimed`). Mouse: the same after a click on the host row.
2. When a name is recorded that joins two entries, the separate one vanishes and selection, trail and expansion follow to the survivor. A name that fails the syntax follows question 7: joined with a `Names` line (`yes`) or its own host with a `Not joined` row (`no`).
3. Standing on the traffic name or the scanned address gives the same services, requests, findings and credentials.
4. `Sources` lists each reporting tool once; a hostile source or name is escaped and cut.

**P2**
5. `GET /login` and `POST /login` are two endpoints in the Graph view and two Methods rows on the path card; the tree shows one row (collapsed), expandable with `{target.expand}`, the arrow click and double-click.
6. A single-method path has no arrow and an unchanged card; `cart` in the example project is one row.
7. A discovered-only method is drawn `unseen · <tool> <status>`, never as a method chip; a later request to it turns it into a method row in place.
8. Past 5 000 endpoints on a port the `Truncated` note shows and a tree row beyond it opens a path card marked `not tracked per method`.

**P3**
9. The same name on two endpoints is two params; `+N elsewhere` on each opens the other's list; Enter on a row drills in.
10. Selecting a param in a Proxy request resolves to that endpoint's param; in a Recast request to an unsent URL it resolves to the name node and the menu title says `any endpoint`.
11. The Proxy `derived ·` line shows the per-endpoint and elsewhere counts and still drops from the right at 60 columns.
12. Existing param pivot rows keep wording and order; the one new row is last in its group.
13. A service card lists its cookies, values masked; the endpoint card's Cookies section is unchanged.

**P4**
14. A `Server` header with control characters shows as visible escapes, cut at 48 cells, marked `claimed`; an nmap product shows `scan`.
15. A canary that came back shows on the endpoint and param card with hits and last row; `Enter` opens it in the Canary tab; deactivating the canary removes the row.
16. `Scope` shows the rule text, and no row (and no marker) when no include rule is enabled; an out-of-scope Run row still asks first.
17. `Seen` and `Sources` appear on host, service and endpoint cards; none of these rows is selectable.

**P5**
18. A host with tags and a note shows both on its card, escaped; with none, neither row. Closing and reopening the project keeps them.
19. A project opened by a build that predates the overlay still opens; one with an unavailable overlay shows `tags unavailable`.

**P5b (if accepted)**
20. `graph.tag_add` (menu row `Tags…`, palette, click on the row) opens the dialog; a tag with a space, one over 32 characters, a duplicate and the 257th each refuse with a visible reason and save nothing; `Esc` changes nothing.
21. The note dialog counts bytes, refuses over 16 384, asks before clearing, and a failed save keeps the text and says why.
22. Every dialog control works by click as well as keyboard.

**P6**
23. A scan finishing while a card is open adds its rows without moving the selected row on screen; the new row has `+` until the next key or 8 s; no toast.
24. While a mouse button is down, a menu or the dialog is open, no refresh applies; it applies right after.
25. A burst of 10 000 imported hosts causes at most two refreshes a second and no reorder.
26. A click that lands as an update arrives acts on the entity under the press, not the new row there.
27. Opening a 100 000-row project shows `↻ reading history` only if the read passes 400 ms, counts with `+`, and settles to exact counts when it ends.
28. At 80×24, 100×30 and 200×60 the new rows, badge and dialog fit; below 60×16 the existing too-small state shows.

**Cross-cutting**
29. Every Apprentice `node_ref` string emitted before this item parses and answers after it; `get_entity` stays bounded and sends nothing.
30. Every new row, badge and menu entry is in the palette or the hit map; `color = "none"` and 16 colours keep every cue as text.

---

## 9. Tutorial checklist

Covers P1 to P6 as proposed; lines that apply only if a proposal is accepted
say which. The existing Map chapter (`tour.md`, "Chapter Map", steps 1 to 7
and the Map first-visit tour) keeps its steps: **no anchor or word changes**,
because the demo shop's `cart` row is a single-method path (so it stays one
row, its card is the endpoint, `selection is path /api/v1/cart` still holds),
`/backup` stays the unseen row (drawn without a method chip), and the actions
it completes on are unchanged. One thing to check at build time: step 5's
words say "this path"; with P2 the card title also names the method (`POST
/api/v1/cart`), which does not contradict it.

- Main tutorial:  chapter Map (data id `map`), after step 5: `region(card facts)`, else `region(map card)` · Facts says when HEXE first and last saw this, which tools reported it and which scope rule covers it; things read from a server's headers say claimed · `tutorial.next` (a Look step; needs the card to record `region(card facts)`, which this item adds; shown whether or not the card has a Tech row, since the demo cart endpoint has Seen, Sources and Scope). **If P2 is `expand`:** after step 3, `row(map tree, <the first multi-method path>)` · a path with several methods opens into one row per method · `{target.expand}` then `target.expand` (needs the example project's seed to hold one multi-method path, for example `GET` and `POST /login`; the seed script must be checked and, if it has none, one request added, since a step whose anchor is missing fails the test). **Built (EG5 D2):** the seed has one, `/api/v1/users/42` (GET, PUT, DELETE); a Press step after step 3 selects that path (the tree names no per-path row region, so it lights `row:selected`) and completes on `target.expand` or its arrow (`mouse.target_toggle`), played headlessly and by mouse.
- First visit:    Map (the first host exists): the tree · the card and `{nav.confirm}` · scope (look only) · what `unseen` means (as today) · **new, look only:** Facts, Tech and Canary rows say where a fact came from (anchor `region(card facts)`). If P5b is accepted, Tags and Note: where they show and how to edit (`button(graph.tag_add)` on the card's `Tags` row).
- Live tip:       P5b only, the first time a host card opens with five or more requests and no tags → Tags stay with this project. Click Tags, or `{graph.tag_add}`, to tag it (worded per §11 item 4). (Harmless action, shown at most three times, `tip.dismiss_forever` applies.) P1 to P4 and P6: none, the new rows explain themselves in words (`claimed`, `reading history`) and a tip would repeat them.
- Practice:       P5b only: `Tag a host you will come back to` · hint: open the host's card, then add a tag · done when: `entity has tag` (a new fixed state check: the shown entity carries any tag; closed set, like `finding count is`). P1 to P4 and P6: none (read-only changes with nothing to do).
- Last card/help: `graph.pivot_open` — the next actions for what is selected (already listed once, QA-2321; the wording stays); `graph.tag_add` — add a tag to what is selected (P5b only). Never a hard-coded key.
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the new Look step, the optional method step and the `entity has tag` check are in the tutorial data and played headlessly; the Map chapter's existing steps are replayed unchanged)

---

## 10. UX review of the build (EG5)

Reviewed at `c5593475` by ux-engineer (read-only), from the snapshots
(`card_world__*`, `methods__*`, `graph_view__world__eg5_*`, the changed
card snapshots) and a live run of `hexe --example` in tmux at 160×45, 80×24
and 60×16, keyboard and mouse (captures under `target/ux-eg5/`).

**Verdict: UX CHANGES REQUESTED [EG5].** P1, P2's tree, P3, P4, P5 and the
P6 machinery (holds, `+`, badge, `↻ reading history`, sorted inserts) match
the spec closely and read well. Four must-fixes: a stale count, wrong `+`
marks, the title give-way order, and the escape model.

### Must fix

1. **Path card counts do not update.** Live, on `/api/v1/users/42`, after a
   PATCH and an OPTIONS through the proxy, the card lists 5 request rows
   under `Requests 3`, and Next says `these 3 requests in Traffic`, while
   Traffic opens 5. This stays wrong after selecting the row again. Spec P6
   rule 6 says "the section rule's count changes in place". Fix: take the
   section total and the Traffic row's count from the same query that
   lists the rows (the store card's `Requests` total), and add a
   regression test.
2. **False `+` marks.** In the same refresh, `insertion points on #16`,
   `recast #16` and `ritual on #16` got a `+` although they were already
   there. Rule 6 says only "a row that appeared since you last looked"
   gets one. Fix: key Next rows by their pivot action plus target, not by
   position or generation, and add a test where Next stays the same.
3. **The title gives way in the wrong order.** In
   `map_card_world_reading_80x24` the title reads `─ /api/v1/cart ── ↻
   reading history · endpoint · shop.acme.test:443 · in scope ─`, so the
   method dropped while `where` stayed. P6 Narrow says hints "outrank
   `where` and the scope word and give way only before the title", and the
   P6 mock keeps `GET /search` and drops `where`. Fix: in
   `title_give_way`, try the full title against each meta variant (fullest
   first) before the path-only title, and cut only after both fail.
4. **World text escaping.** The card shows `nginx/1.24.0·[2J · Server
   header` (the snapshot for `map_card_world_service_80x24`). Acceptance
   line 14 asks for visible escapes, P4's mock shows `\x1b[2J`, and the
   Graph view already uses `ui::escape` for the same data. A `·` loses the
   byte and looks the same as the field separator. Fix: pass world text
   (Tech, Names, Joined, Sources, Tags, Note, Canary) through
   `ui::escape::escaped_text` with the same 48-cell cap. Old card rows can
   stay as they are.

### Should fix

5. Put the methods in one order. The tree shows `GET PUT PATCH DELETE
   OPTIONS`, the card's Methods section sorts them alphabetically
   (`DELETE GET OPTIONS…`), and the Graph view does the same. Use the
   tree's order everywhere.
6. Align the Requests columns: `#7  GET  200` and `#16  DELETE  200` do not
   line up. Pad the id and method to the widest in the section, as P2's
   mock does.
7. A Methods row has no status. Add it, as in the mock: `GET  1 request
   200`.
8. The Map first-visit tour step changed. Its anchor is now `region:card
   facts` and its words gained a sentence, but §9 said to *add* a look-only
   step and keep the existing one. Restore the old step (`region:context
   line`) and add a new step for Facts.
9. The Facts step says "what a server claims says claimed", but the cart
   card has no Tech row, so nothing on screen is marked claimed. Suggested
   words: "Facts: when HEXE saw this, which tools reported it and which
   scope rule covers it."
10. Sources reads `proxy · scan` for the example's ffuf import, while the
   tree says `ffuf import` and the Imports section says
   `example-ffuf.json`. Name the import as P1 does (`ffuf import
   example-ffuf.json`).
11. Repeated time: `Nov 27 17:01 to Nov 27 17:01 UTC`. When first and last
   seen are the same, show one time.
12. Param locations use two words for the same thing. The path card says
   `body.json.value  name` and the method card next to it says `json
   name`. Pick one (P3 uses `json`).
13. Canary rows have no label. P4 asks for the label and the id; the TUI can
   look the label up in the canary snapshot.
14. The method step's anchor is `row:selected`, so a stray click moves the
   light to another row. Completion still accepts `target.expand` on any
   folder. Make the completion a state check (`/api/v1/users/42` is
   expanded), or keep the anchor on that row.
15. The setup runs `target.expand_all`, which leaves `/static` open after
   the step. Expand only the path's ancestors.
16. Copy: `same name on 1 other endpoints` should be `1 other endpoint`.
17. The card fixtures land `GET /search` data under a `POST /api/v1/cart`
   title (`Requests 4 · GET`, query params). Use one subject so the
   snapshots can be trusted as evidence.
18. `the_map_method_step_opens_users_42_into_its_methods` fails under load.
   Wait for the tree build (the rebuild loop) before the step's setup, not
   only before the chapter.

### Notes

- Mouse parity holds: the arrow click expands a method row, clicking a
  method row loads its endpoint card, and `Take me back` restores the step.
- No other proxy product is named in shipped text.
- The 80×16 badge snapshot drops the `Facts` rule but keeps its rows. That
  is acceptable, but check it is the intended give-way.

### Builder decisions

- (a) Agree. Sorted inserts are rule 2. Seen live: OPTIONS and PATCH
  landed in their sorted places.
- (b) Agree that the method may go when nothing else is left to drop.
  Disagree with dropping it first (must-fix 3).
- (c) Agree. A folder's own methods belong to it, so they come before its
  children.
- (d) Agree. The tree stays the authority (§6.8).
- (e) Agree. This follows P4's table; the endpoint mock was the error.
- (f) Agree. This is where §9 put it ("after step 3").
- (g) Agree. This is rule 6 (seen: marks clear after 8 s and on a key).
- (h) Disagree (must-fix 4).
- (i) Agree. No new action (§5); arrow keys reach the new rows, and the
  badge is a button.
- (j) Agree. Answer 5 was about the Apprentice; the read-only observer
  getting less is safe.
- Tutorial gate: the steps are in the data, are anchored on recorded
  regions and can be played by keyboard and mouse. Open: items 8, 9, 14
  and 18.

---

## 11. UX review of EG5b

Reviewed at `8e681ec4` by ux-engineer (read-only): the seven `entity_edit_*`
snapshots, the changed card/Graph/menu snapshots, and a live
`hexe --example` in tmux at 80×24 (lens and classic), keyboard and mouse.
Seen working: add, `Prod` → `prod`, the four refusals with their reasons
(space, 33 characters, `1x`, duplicate `PROD`), remove by click and
`Delete`, `Esc` changes nothing, a long note that scrolls, `812 bytes over
the limit` with `[ Save ]` muted, clearing with `Remove the note?` (Cancel
default, both buttons by click), card, Graph view, context menu and
palette, the live tip, and the practice task completing.

**Verdict: UX CHANGES REQUESTED [EG5b].**

### Must fix

1. **No first-visit card for Tags and Note.** §9 First visit says that once P5b is accepted, the tour shows "Tags and Note: where they show and how to edit". Smallest fix: add a sentence to the `map-facts` tour, e.g. "Tags and Note are yours: click the row or {graph.tag_add}." Keep its anchors.
2. **Menu rows that are offered, then refused.** On `/api/v1/users/42` the Edit group shows `Tags…`, and choosing it toasts `Can't tag this · pick one of its 3 methods`. P5b says "disabled with the reason", and the same menu already has the pattern (`open its card first`). Fix: draw the Edit rows disabled with their reason (`pick one method`, `tags unavailable`). The palette and the card click can keep the toast.
3. **The help row is hard-coded.** `Add a tag to what is selected (graph.tag_add) ·· Click Tags palette` sits in the Site map legend and would not show a key the user binds. Fix: make it a generated action row for `graph.tag_add`, `tag_remove` and `note_edit` that shows the live binding, with "click Tags · palette" only while none is bound. Take the raw id out of the label.

### Should fix

4. The tip reads `…this project. palette › Add a tag… adds a tag.` Reword it so the sentence still works when no key is bound: "Click Tags, or {graph.tag_add}, to tag it."
5. `CANT_TAG` leaves out params. It should say "not a host, service, endpoint or param".
6. After you save a note, its continuation lines get `+`. Your own edits should not get P6 marks.
7. The dialog re-centres when a tag is added or removed, so `[ Remove ]` moves out from under the pointer. Keep its top row fixed while it is open.
8. The note opens scrolled to its end, with no sign of the lines above. Open it at the top, or add a muted `↑ N lines` marker.
9. In `Remove the note?`, the unfocused `[ Remove ]` is drawn muted, so it looks disabled. Draw it like the unfocused `[ Cancel ]`.
10. The status hint is only `Tab next · Esc close`. Use `Enter add · Tab next · Esc close` in Tags and `Tab Save · Esc cancel` in Note.

### Notes

- Tags are escaped, cut, folded to lowercase, and the grammar hint is live as you type. Good.
- P5 gap (from EG5): the pivot title does not name the tags (`Pivot · 127.0.0.1`, mock `… #prod`).

### Builder decisions

- (a) Agree. This is exactly P5b's list. Refusing multi-method paths is right; only the way it is shown changes (item 2).
- (b) Agree. This is the reuse §7 asked for; items 8 and 10 apply.
- (c) Disagree for menus (item 2). Agree for the palette and the card click.
- (d) Disagree. P5b was accepted, so the card is required (item 1).
- (e) Acceptable. Edit is the lowest-priority group, and `▾ 1 more` is the menu's existing way to give way. Do not move it into the Space menu.
- (f) Agree. The values stay in the fact column, and the indent is the selectable-row gutter.
- (g) Agree on the card: shown only while selected, as verified. In the Graph view the lines cannot be selected, so the hint shows twice all the time. Merge them into one line: `tags · note  none · click to edit`.
- Tutorial gate: the tip, the practice task and the `entity has tag` check work. Item 1 is still open.
