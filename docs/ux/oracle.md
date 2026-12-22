# Oracle spec (K5 tab, K6 insert payload, K7 settings)

Owner: ux-engineer. Status: **spec, written before K5 at `bc71582`;
review of K5–K7 at `bf74892` (§16) requested changes; signed off at
`2650919` (§17)**.
Shared rules live in `interaction.md`, `shell.md`, `editor.md`,
`proxy-history.md` and `theme.md`. This file records only what is specific
to the Oracle surfaces and the deviations from those files.

Engine facts this spec builds on (K1, K2, K4): `EngineHandle::{
oast_generate_payload(_noted), oast_poll_now, oast_reset_client,
oast_status, query_oast, count_oast, load_oast, oast_payloads}`,
`InteractionSummary`, `PayloadRecord`, `OastHealth::{Off, Starting, Ok,
Unreachable{since, error}, Stopped{reason, new_client}}`, the status-bar
`OAST ✓/✗` indicator, and the palette actions `oast.poll_now`,
`oast.new_client`, `oast.status`. Engine additions this spec needs are
listed in §12.

## 1. What it is

The Oracle tool: generate a payload, put it somewhere a target may
resolve or fetch it, and watch the DNS, HTTP and SMTP interactions it
causes. A payload is `<custom>.<id>.<domain>` (interactsh places custom
data in its own label) or `<id>.<domain>`; the id is what ties a hit back
to the payload.

**Name (decision 1).** The user-facing name is **Oracle** everywhere:
the tool tab, the status-bar path, palette category, toasts, help, empty
states. The tool tab is renamed from `OAST` to `Oracle` (see
`interaction.md` §2). `OAST` survives only as the 4-cell status-bar
indicator (`OAST ✓`), where the width matters, and in action ids
(`oast.*`). Oracle is the `oracle` view of the Signals lens (`shell.md`);
the tool switch is titled `Go to Oracle (tool 11)`.

## 2. Layout

```
 Signals ▾ oracle ▾  │ Interactions 12 ▾ · oast.fun ✓ 22:23:32 UTC [ Poll now ]  ← row 1: context line: view + server status
 Payload  c58bduhe008dovpvhvugmz6kfa5gdtrb7.oast.fun              [ Copy new ]   ← row 2: payload bar
┏ ▸ Interactions · 3 of 12 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ dns http smtp  payload:…5gdtrb7x  clear                                       ┃ ← chip row (§3.3)
┃    #  UTC      Type Payload    Custom   Client IP       Detail                ┃
┃ ▸ 10  22:23:30 DNS  …5gdtrb7x  —        192.0.2.53      NS query              ┃ ← muted: likely QNAME minimisation (§3.4)
┃   11  22:23:31 DNS  …5gdtrb7x  ssrf1    192.0.2.53      A query               ┃
┃   12  22:23:32 HTTP …5gdtrb7x  ssrf1    203.0.113.7     GET /x HTTP/1.1       ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 2 new ↓ ━┛ ← badge (§3.5)
┌ Interaction #12 · HTTP ───────────────────────────────────────────────────────┐
│ from 203.0.113.7:51544 · ssrf1 · Recast #3 · server clock +41 s             │ ← facts row (§4.1)
│ Request  Response                                                             │ ← view chips (HTTP only)
│GET /x HTTP/1.1                                                                │ ← read-only C3 editor
└ 1:1 · 0/312 B ────────────────────────────────────────── read-only · HTTP ────┘
```

- **Two views** on the context line's view switcher (`shell.md`):
  **Interactions** (default) and **Payloads**, with counts:
  `Interactions 12` (total stored, not filtered), `Payloads 5`. While the
  Interactions view is not shown, unseen hits make its count `warn` bold.
- **Row 1, after the view: server status** (tool-wide, not a pane, no
  focus; §3.1). **Row 2: payload bar** (§3.2). Both are mouse targets and every
  control in them is also a palette action.
- **Interactions view panes**, in reading and Tab order: **Interactions**
  (table) and **Interaction** (detail), `Rows` 55/45 at every width. The
  table needs the full width, so there is no `Cols` split and nothing to
  stack below 80 columns. Splitter draggable when the shared `PaneSet`
  splitter lands (as Proxy, `proxy-history.md` §2).
- **Payloads view:** one pane, **Payloads**, full body (§5).
- **Small terminals.** Below 24 rows the payload bar is hidden (copying
  still works by key, palette and the Payloads view). At 60×16 the body
  keeps the context line + table (chips, header, 3 rows) + detail (facts, 2 rows),
  the same density as Proxy history at 60×16. Oracle off uses one
  full-body pane (§6.1). In the other states the views stay and the table
  shows the state when it has no rows (§6).

Sizes at 80×24: context line 1, payload bar 1, table pane 11 (chips, header,
7 rows), detail pane 9 (facts, chips, 5 editor rows; editor status in the
bottom border per `proxy-history.md` §8).

## 3. Interactions view

### 3.1 Server status (row 1, after the view)

Format: `<server> <state> [ Poll now ]`, right-aligned, 1 cell from the
edge. The server is the configured host (scheme and default port dropped).
It is cut from the left (`…example.internal`) when long, because the
registrable domain is the part that identifies it.

| Health | Text | Style | Control |
|---|---|---|---|
| `Starting` | `oast.fun … connecting` | `text_muted` | none |
| `Ok` | `oast.fun ✓ 22:23:32 UTC` (time of the last successful poll) | `✓` `ok`, rest `text_muted` | `[ Poll now ]` |
| `Ok`, poll in flight | `oast.fun ✓ polling…` | as above | `[ Poll now ]` inert |
| `Unreachable` | `oast.fun ✗ unreachable since 22:10:05 UTC` | `✗ unreachable` `warn` | `[ Retry now ]` (same action) |
| `Stopped`, `new_client` | `oast.fun ✗ stopped` | `danger` | `[ Start new client ]` |
| `Stopped`, other | `✗ stopped · <reason>` | `danger` | none |
| `Off` | (no server status; §6.1) | | |

- The `✓`/`✗` glyphs plus words carry the state without colour.
- Insecure configuration (§8.1) adds `! plain http` or `! no cert check`
  in `warn` after the server name, at every width that shows the server.
- Narrowing order: drop ` UTC`; drop the time (`since …` for unreachable);
  shorten `[ Poll now ]` to `[ Poll ]`; shorten the markers (`! http`)
  and tighten them (`!http !no cert`); cut the server name to 12 cells;
  then drop the server name (the short button, `[ Retry ]`, outlasts it:
  ST0 U4); then the button (both markers named outrank it, §12.1; the
  crumb's click still retries); then `!insecure` with the button, then
  `! insecure` alone. The state glyph and word are never dropped.
- Times are absolute, never a countdown, so the header needs no timer
  (`recast.md` §3 tick rule). It updates on the engine's poll heartbeat
  (§12 E1).

### 3.2 Payload bar (row 2)

```
 Payload  c58bduhe008dovpvhvugmz6kfa5gdtrb7.oast.fun              [ Copy new ]
 Payload  none yet · Alt+C copies a new one                        [ Copy new ]
```

- Shows **the payload you last copied**, in full, as plain text on one
  row, so a terminal's own selection (Shift+drag) can lift it into a
  browser while hexe has only an internal clipboard (E2). After a
  restart it shows the newest payload record whose note is `Copied` (§7).
- Label `Payload` `text_muted`; the value `text` bold; it is not a button.
  `[ Copy new ]` is `accent` and runs `oast.copy_payload`.
- If the value does not fit, it is cut in the middle with `…` (never
  silently shortened) and the label is dropped first.
- Hidden with Oracle off, stopped or starting (no client yet).

### 3.3 Table

**Columns.** `# UTC Type Payload Custom Client IP Detail Note`, with a
2-cell prefix (`▸` selected, `accent` bold).

| Column | Content | Width |
|---|---|---|
| `#` | arrival number (`OastSeq`), `text_muted`, right-aligned | 4–6 |
| `UTC` | receive time `HH:MM:SS` (local clock, so a skewed server cannot reorder rows). When any loaded row is not from today (UTC), all rows use `MM-DD HH:MM:SS` | 8 / 14 |
| `Type` | `DNS`, `HTTP`, `SMTP`, `text` bold | 4 |
| `Payload` | `…` + the last 8 chars of the payload id. Interactsh ids share a 20-char client prefix, so the **tail** is what tells payloads apart. The domain is in the header | 9 |
| `Custom` | custom data, or `—` `text_muted` | 6–16 |
| `Client IP` | the address; IPv6 cut in the middle | 15–22 |
| `Detail` | the summary line (`A query`, request line, first SMTP line) | rest, ≥ 16 |
| `Note` | the payload's note (`Recast #3`) | 12–24 |

**Row cap (review decision).** The table holds the newest 5000 rows of
the current filter; there is no paging beyond them in v1. The title count
stays the full total (`count_oast`), so `Interactions · 12000` with 5000
rows held is expected. Narrowing by kind or payload is the way to older
rows. Pending (fold, §16 #6): while rows are held back, the first table
row is a muted, non-selectable line `7000 older not shown · filter by
payload or kind`, so scrolling to the top is never a silent dead end.

Priority: `UTC`, `Type`, `Payload`, `Detail` always; then `Client IP`,
`Custom`, `#`, `Note` while they fit at their minimum. Leftover width goes
to `Detail`, then `Note`. At 80 columns `#` and `Note` are hidden; at
200 columns everything shows. Headers `text_muted` bold. No column sorting
in v1: rows are in arrival order, newest last (the order of events is the
point).

**Chip row** (row 1 of the pane, the history filter-bar style of
`proxy-history.md` §4, without a text field):

```
dns http smtp  payload:…5gdtrb7x  clear
```

- `dns http smtp`: a group, none on = all kinds. On: `key` fg, bold,
  reverse. Off: `text_muted`.
- `payload:all` / `payload:…<tail>`: set by `p` on a row or by Enter in
  the Payloads view. Click while set clears it; click on `payload:all`
  opens the Payloads view.
- `clear`: shown while any filter is active, never dropped.
- Title: `Interactions · 12`, filtered `Interactions · 3 of 12`
  (`count_oast`).
- No text filter in v1 (`OastQuery` has none). `/` is not bound here;
  `shell.md` §4's `/ filter` for OAST is withdrawn.

**Cell hygiene:** §9.

### 3.4 Query-minimisation NS hits

A resolver with QNAME minimisation often asks for the NS of
`<id>.<domain>` before the full name, so one lookup shows up as an `NS`
hit with no custom data followed by the real `A`/`AAAA` hit.

- **Shown, never hidden by default.** A lone NS hit is still evidence the
  name was resolved, and a tester must see that.
- A DNS row with qtype `NS` and no custom data is drawn entirely in
  `text_muted` (except while selected), so real hits stand out. Custom
  shows `—`.
- The detail facts row adds a muted second line:
  `Likely a resolver's NS lookup (query minimisation)`.
- They count like any other hit (badge, indicator, toast).

### 3.5 Live updates, follow mode, badge

Exactly `proxy-history.md` §6: follow pins the viewport to the newest end;
new rows never move the selection; the ` 3 new ↓ ` badge sits in the
table's bottom border, right-aligned, `accent_fg` on `accent`, bold, and
its click runs `Select newest interaction` (also `End`/`G`). With nothing
selected the detail pane is empty, so a stream of hits never triggers
record loads.

**Unreachable with rows:** the table's bottom border, left side, shows
`! <error>` in `warn` (cleaned, fitted, leaving room for the badge). The
error never goes into a toast (§9).

## 4. Interaction pane (detail)

Title: `Interaction #12 · DNS`, `· HTTP` / `· HTTPS`, `· SMTP` / `· SMTPS`
(protocol from the record). Read-only C3 editor below a facts row, with
wrap on, line numbers off and `EditorStatus` in the bottom border
(`proxy-history.md` §7–8). Large messages follow the 256 KiB truncation
caveat of `proxy-history.md` §8.

### 4.1 Facts row

`from <ip>:<port> · <custom> · <note> · <UTC time>[ · server clock ±N s]`
in `text_muted` with values in `text`. Parts drop right to left; the
client address is never dropped. `server clock` appears only when the skew
is over 2 s. The full payload string is on a second facts line when the
pane has ≥ 8 rows: `payload ssrf1.c58bd…7x.oast.fun` (fitted from the
middle).

### 4.2 Body by kind

| Kind | Body shown in the read-only editor | View chips |
|---|---|---|
| DNS | the raw query as received: text when it is text (interactsh sends a dig-style dump), hex view when binary (`editor.md` §7). Facts add `A (1)`-style query type. Binary today: a synthetic head line `; binary DNS query, N bytes` above the hex body (accepted; fold §16 #7 moves it to the facts row) | none |
| HTTP | the request; `Response` shows what the Oracle server answered (`No response recorded` when absent) | `Request` `Response` |
| SMTP | the conversation transcript | none |
| details missing (untrusted server) | `No details recorded for this interaction` (empty-state style) | none |

- View chips use the shared sub-tab style (`selection_fg` on `selection`,
  bold; 16 colours and `none`: bold + underline). Click switches;
  `Alt+→`/`Alt+←` switch from anywhere in the view (§10).
- Send to Recast / Copy actions act on the shown message, as in Proxy.
- **`Ctrl+R` on an HTTP hit (review decision R2: kept, labelled).** It
  preloads Recast with the request bytes unchanged (rule 2: the payload
  `Host` stays). The target is the Oracle server's real host and
  port from the record (falling back to the configured `server_url`),
  never parsed back out of display text. There is no "original target":
  the request came *from* the target. Because the Host still names the
  payload, pressing Send records a new hit from the tester's own IP,
  which would read as evidence. So:
  - the Recast tab is named `Oracle #<seq>` (the interaction number,
    the link back), not the default number; the target bar shows the
    server;
  - the toast (Info) replaces the usual `Sent to Recast #N · …` one:
    `Recast #4 · Send adds a hit from you` (39 with a 2-digit number,
    ≤ 41);
  - nothing is sent (rule 9). DNS/SMTP keep
    `Only HTTP interactions go to Recast`.
  Dropping the feature was considered: editing and replaying a callback
  against a self-hosted server is a real workflow (checking what the
  server answers, crafting a follow-up), and a labelled tab is enough.

### 4.3 States

| Situation | Headline | Teaching |
|---|---|---|
| nothing selected | `No interaction selected` | `Select one in Interactions` |
| loading | `Loading #12…` | none |
| load failed | `Cannot show #12` | the error, cleaned |

## 5. Payloads view

One pane, `Payloads · 5`, chain `global > oracle > payloads > list`.
Newest first (`oast_payloads` order), paged.

| Column | Content |
|---|---|
| `UTC` | created (`HH:MM:SS`, or `MM-DD HH:MM:SS` when not today) |
| `Payload` | the full injectable string (`Display`), cut in the middle only when it cannot fit |
| `Custom` | custom data or `—` |
| `Note` | where it went: `Copied`, `Copied as URL`, `Recast #3`, `Intercept · shop.test`, `Ritual #2` |
| `Hits` | interactions for this payload (`—` when 0), right-aligned (§12 E3) |

- `Enter` or double-click: **Show interactions for this payload**: switch
  to Interactions with the payload chip set.
- `Esc`: back to Interactions, filters unchanged.
- `Ctrl+C`: copy the selected payload (no new payload is made).
- `n`: **Copy new payload with custom data…**: a one-line field
  `Custom data: ` (`[text_input]`), up to 16 letters and digits, lowercased.
  Invalid input shows `Letters and digits only, up to 16` in `warn` under
  the field and Enter does nothing. Enter copies, Esc cancels.
- `c`: **Edit payload note** (`Enter save · Esc cancel`, history comment
  rules; §12 E2).
- Bottom border, left, until E2 ships: `Shift+drag selects text for your
  terminal's copy` in `text_muted`.

Empty: `No payloads yet` / `{oast.copy_payload} copies one · {oast.insert_payload} inserts one in an editor`.

## 6. Empty and problem states

Every state keeps exactly one focused pane. Teaching lines use live keys
and values (`shell.md` §6). Stored interactions are shown in every state
except Off whenever the store is readable; the states below are what the
**table** shows when it has no rows.

### 6.1 Oracle off

No server status, no payload bar: one full-body pane titled `Oracle`
(status bar: `Oracle › Off`). This is the tool's main teaching
surface, so it may use more than 2 teaching lines; lines are dropped from
the bottom when short, but the snippet is kept whole or not at all.

```
Oracle is off

Payloads that report DNS, HTTP and SMTP callbacks from targets
Turn it on in {config.dir}/config.toml, then restart hexe:

  [oracle]
  backend = "interactsh"
  server_url = "https://your-server.example"

Public interactsh servers (oast.fun, oast.pro) are run by a third party
who sees every hit. Self-host interactsh-server for sensitive work.
Details: docs/CONFIG.md, section [oracle]
```

- Headline bold `text`; prose `text_muted`; the snippet `text` (it is
  meant to be copied with Shift+drag).
- **Declined variant** (`Keep it off` was chosen, §12.2): the config is
  already set, so the config prose and snippet are wrong there. Pending
  (fold, §16 #4) it reads `Oracle is off` / `Turned off for this
  session` / `{oast.consent} or [ Turn on… ] asks again` / the privacy
  lines. `oast.consent` *Turn on Oracle…* (palette, global)
  reopens the §12.2 dialog. Today the declined state adds only the
  `Turned off for this session` line above the config teaching
  (accepted until the fold).
- The snippet does **not** name a public server as the value. The
  privacy line names them as an option with their cost.
- `{config.dir}` is the live path. At 60×16 the lines after the snippet
  collapse to `Public servers see every hit · see docs/CONFIG.md`.

### 6.2 Starting

`Connecting to {server}…` / `Payloads work once the server answers`.

### 6.3 On, no payloads yet

`No payloads yet` / `{oast.copy_payload} copies a new payload · {oast.insert_payload} inserts one in an editor`
/ `Hits appear here within {poll_interval} s`.

### 6.4 On, payloads, no interactions

`No interactions yet` / `{n} payloads waiting · last poll {time} UTC` /
`{oast.poll_now} polls now`.

### 6.5 Unreachable (no rows)

`Oracle server unreachable` / `{error}` (cleaned, one line, cut) /
`Retrying on its own · {oast.poll_now} retries now`. Payloads already
used keep working: the server holds their hits until hexe collects them.

### 6.6 Stopped

| Case | Headline | Teaching |
|---|---|---|
| `new_client` (saved client does not match the server) | `Oracle stopped` | `The saved client does not match {server}` / `Start new client (header button or palette) · old payloads stop reporting` |
| other | `Oracle stopped` | `{reason}` / `Details are in the hexe log` (accepted: the shell does not expose the log path yet; becomes `Details are in {log.path}` when it does, fold §16 #8) |

**Start a new Oracle client** dialog (exists): it is destructive
and irreversible (old payloads stop reporting), so it is answered like
the privacy notice (§12.2 R1): it defaults to `Cancel`, no letter and not
the action's own chord confirm it, input in the first second is
discarded, and its key line is
`Tab, Enter starts it · Esc keeps the current one`.

### 6.7 Filter matches nothing

`No matching interactions` / `{n} hidden by the filter` /
`{oast.filter.clear} clear filters`.

## 7. Copying payloads (K5)

**Decision 2: `Alt+C`, not `Ctrl+Shift+C`.**
- `Ctrl+Shift+C` is the terminal's own copy in GNOME Terminal, Konsole,
  Windows Terminal, kitty, Alacritty and WezTerm: it never reaches hexe.
  Without kitty negotiation it also arrives as `Ctrl+C` (copy selection).
  It must stay unbound.
- `Alt+C` arrives as `ESC c` on every terminal. It is a documented
  Alt+letter primary (as `Alt+Z`/`Alt+L` in `editor.md` §2): there is no
  deliverable Ctrl chord left (`Ctrl+C` is copy, `Ctrl+Shift+C` is the
  terminal's).
- **Global**, so a payload is one key away from any tool (in an editor the
  same key inserts instead, §8).

**What goes to the clipboard (decision 3).**
- **Default: the bare payload** (`<custom>.<id>.<domain>`, or `<id>.<domain>`),
  exactly the `Payload` `Display`. It works as a host name, in an e-mail
  address (`x@<payload>`), in a URL the user writes, and as a DNS name,
  which is what most OAST payloads need. This is the common default too.
- **As URL** (palette only): `http://` + the payload, no trailing slash.
  `http` because every interactsh and hexe-oracle server listens on 80,
  it has no certificate to fail, and old or restricted HTTP clients
  (SSRF, webhooks) follow it. Users who want to test TLS egress edit the
  scheme.
- Literal-IP servers already render as `<ip>/<label>`; the URL form is
  `http://<ip>/<label>`.
- Payloads are `[a-z0-9.]` (domain form), so they never need URL or HTML
  encoding where they are pasted.
- Every copy makes a **new** payload, recorded with the note `Copied` or
  `Copied as URL`. Copying the same payload again is `Ctrl+C` on a
  Payloads row.

**Toasts** (Success, ≤ 44 cells, measured):

| When | Until E2 | After E2 |
|---|---|---|
| `oast.copy_payload` | `Copied new payload · hexe clipboard only` (41) | `Copied new Oracle payload` (31) |
| `oast.copy_payload_url` | `Copied payload URL · hexe clipboard only` (41) | `Copied new payload as URL` (25) |
| `Ctrl+C` on a Payloads row | `Copied payload · hexe clipboard only` (37) | `Copied payload` (14) |
| with custom data | as the first row | `Copied payload with custom data` (31) |
| Oracle off | `Oracle off · turn it on in Settings › Oracle` (44, existing `OAST_OFF`) | same |
| no client yet (starting, unreachable at first start, stopped) | `Oracle not ready · nothing copied` (39), Warn | same |

The toast never contains the payload: it is up to 60 cells, and the
payload bar shows it.

## 8. Insert Oracle payload (K6)

**Actions.** `oast.insert_payload` *Insert Oracle payload*
(`Alt+C` in `[editor]`) and `oast.insert_payload_url` *Insert Oracle
payload as URL* (palette and E3 editor menu). Both are in the
**Oracle** category. One chord, one meaning: `Alt+C` is "a fresh
Oracle payload, here".

**Behaviour in an editable editor** (Recast request, intercepted
message, Ritual template, later any editable message editor):
- No selection: insert at the caret; the caret ends after the payload.
- Selection: replace it; the caret ends after the payload, no selection.
- One undo step. Intercept marks the message edited (`•`).
- Bytes inserted are the payload string only; nothing is encoded,
  quoted or fixed up (Content-Length is C5's concern, as for typing).
- In the Ritual template the payload is plain text. It is **not** a
  payload position (`Alt+I` on a selection still makes one).
- Payload note (the "where" in §5 and the table's Note column):
  `Recast #3`, `Intercept · <host>` (host cleaned, cut to 24),
  `Ritual #2`. The note is built from local state only.

**Read-only editors** (history panes, Oracle detail, Recast
response): the editor binding shadows the global copy, so per the
no-dead-end rule (`shell.md` §3, R6) the action falls through to
`oast.copy_payload` with the toast `Read-only · copied a payload instead`
(36). This shadowing is intended and goes into the keymap test's list of
intended shadows.

**Toasts:**

| When | Copy | Level |
|---|---|---|
| inserted | `Inserted Oracle payload` (29) | Success |
| inserted as URL | `Inserted Oracle payload URL` (33) | Success |
| read-only editor | `Read-only · copied a payload instead` (36) | Info |
| Oracle off | `Oracle off · turn it on in Settings › Oracle` (44) | Warn |
| no client yet | `Oracle not ready · nothing inserted` (41) | Warn |
| no editor focused (palette run from a list) | `Focus an editor to insert · Alt+C copies` (40) | Info |

The success toast is not "Sent to …"-style with a key: the payload is
visible where it was inserted.

**Ritual payload type (K6 second half, built).** "Oracle
payloads" (`ritual.md` §6.1): one fresh payload per request, note
`Ritual #2 · request 37` (payloads are recorded in batches, one store
transaction per 256). The results table gains an `Interactions` column
(`2 DNS HTTP`) and a `hits` chip, updated live as hits arrive; rows only
move when the table is sorted by that column (`ritual.md` §8.1). `i`,
the results menu or a click on the count opens this tab's Interactions
view filtered to the row's payload (`AppRequest::ShowOastPayload`, the
same filter as Payloads › `Enter`). The other way is by name only: the
Note column reads `Ritual #2 · request 37` and survives a restart, but
it is not a jump (Ritual tabs are session-only). Hit toasts from an
attack coalesce like any other (§11). Not built, decided (K6 review,
`ritual.md` §14): listing the interactions in the Ritual row's own
detail; the jump covers it. Disabled-type copy, the next-step line and
the refusal toasts are in `ritual.md` §6.1; they point at
`Alt+Shift+C`, whose §6.1 Off pane is the teaching surface.

## 9. Hostile content

Every string in an interaction is server-controlled, and the server
relays attacker-controlled input (a target can put anything in an HTTP
request or an SMTP session, and a hostile Oracle server can put
anything anywhere). The core already replaces control characters and caps
lengths; the renderer applies these rules again, because it never trusts
a type it did not build.

- **Table cells, facts row, chip labels, notes, the unreachable error,
  the bottom-border error:** one line; C0, C1, DEL, bidi controls
  (U+202A–202E, U+2066–2069, U+200E/F, U+061C), zero-width (U+200B–200D,
  U+2060, U+FEFF), LS/PS, tag characters, combining marks and anything
  not 1 or 2 cells wide become `·`; then fit with `…`. Same rule as the
  history table (`proxy-history.md` §3.1), widened to the editor's escape
  set (`editor.md` §4).
- **Detail editor:** byte-exact display per `editor.md` §4 (`\xNN`,
  `\u{XXXX}` in the `escape` token, hex view for binary). Nothing is
  rendered raw. 8 MiB UI cap and 256 KiB truncated view apply.
- **Toasts carry no server-controlled text at all**: only counts, kinds
  and local names. The unreachable error goes to the header/border and the
  event log, never a toast. (Today's `Oracle stopped ({reason})`
  uses a local reason; keep it local.)
- **Client IP** is a typed address, rendered by `Display`; safe.
- **Custom data** from the server may not match what was generated (a
  hostile server can send anything). It is cleaned like any cell and is
  never used to look up or create anything.
- Nothing from an interaction reaches the terminal title, OSC sequences,
  the clipboard (except by an explicit user copy of the shown text), a
  shell, or a file name.

## 10. Keymap additions

New contexts: `[oracle]` (tool), `[interactions]` and `[payloads]`
(pane kinds; bare letters live here per `interaction.md` §3.2). New chains
for `KNOWN_CHAINS`:
`global > oracle > interactions > list`,
`global > oracle > payloads > list`,
`global > oracle > payloads > list > text_input`,
`global > oracle > editor`.

| Action id | Title | Default | Context | Deliverability / conflict check |
|---|---|---|---|---|
| `oast.copy_payload` | Copy new Oracle payload | `Alt+C` | global | `ESC c`, universal. Free in every chain. |
| `oast.copy_payload_url` | Copy new Oracle payload as URL | (palette) | global | |
| `oast.copy_payload_custom` | Copy new payload with custom data | `n` | payloads | bare key, list-only context |
| `oast.insert_payload` | Insert Oracle payload | `Alt+C` | editor | intended shadow of the global copy; read-only falls through (§8) |
| `oast.insert_payload_url` | Insert Oracle payload as URL | (palette, E3) | editor | |
| `oast.show` | Go to Oracle | `Alt+Shift+C` | global | `ESC C`, universal. Free. Matches `Alt+Shift+R/I/H`. `Alt+Shift+O` is **never** used: `ESC O` is the SS3 prefix and gets mis-parsed |
| `oast.poll_now` (exists) | Poll Oracle now | `F5` | oracle | F5 is Send in `[recast]`; different tool, no shared chain. Refresh semantics |
| `oast.new_client` (exists) | Start a new Oracle client | (palette, header button) | global | destructive dialog; no chord on purpose |
| `oast.status` (exists) | Show Oracle status | (palette) | global | |
| `oast.view_next` / `oast.view_prev` | Show interaction response / request | `Alt+→` / `Alt+←` | oracle | `[editor]` binds no Alt+arrow; `Alt+←/→` is only bound in `[recast]` |
| `oast.show_payloads` | Show Oracle payloads | `P` (`shift+p`) | interactions | shift+letter arrives as the upper-case char |
| `oast.show_interactions` | Show Oracle interactions | `Esc` | payloads | shadows `nav.cancel`, which does nothing in a list |
| `oast.filter.payload` | Show interactions for this payload | `p` (interactions, toggles), `Enter` (payloads) | interactions, payloads | |
| `oast.filter.clear` | Clear Oracle filters | `x` | interactions | same key as history |
| `oast.filter.kind.*` | Toggle Oracle filter: DNS / HTTP / SMTP | (palette, chip) | oracle | |
| `oast.select_newest` | Select newest interaction | (`End`/`G`, badge) | oracle | |
| `oast.payload_note` | Edit payload note | `c` | payloads | same key as history comment |
| `editor.copy` (exists) | Copy selection | `Ctrl+C` | global | on an Interactions or Payloads row copies that row's payload |

Not bound on purpose: `Ctrl+Shift+C` (terminal copy, §7), `/` (no text
filter yet), `Del` (payloads and interactions are evidence; deletion is
not in v1). None of the new chords needs kitty, so all appear in the
status bar. Update `interaction.md` §3 (done in this commit),
`keymap.default.toml` comments and `docs/KEYBINDINGS.md`.

**Hints** (`shell.md` §4 rules, highest priority first):

| Pane, state | Hints |
|---|---|
| Interactions, rows | `M-C copy payload` · `F5 poll` · `p by payload` · `x clear` (only while filtered). At 80 columns the breadcrumb `Oracle › Interactions` leaves room for the first hint only; `F5 poll` usually drops (accepted: F5 is taught by the empty state, the `[ Poll now ]` button, help and palette) |
| Interactions, empty, client ready | `M-C copy payload` · `F5 poll` |
| Interaction (detail), HTTP | `M-Right response` / `M-Left request` (whichever is not shown) · `M-C copy payload` · `^R Recast` |
| Interaction (detail), DNS/SMTP | `M-C copy payload` |
| Payloads, rows | `Enter interactions` · `M-C new payload` · `n custom data` · `c note` |
| Payloads, empty | `M-C new payload` |
| custom-data or note field open | `Enter copy` / `Enter save` · `Esc cancel` |
| Off, Starting, Stopped | none (the pane teaches; hints follow state, rule 6) |
| any editable editor | unchanged: `M-C` is not added (no room; palette, help, E3 menu) |

## 11. Status bar and notifications

**Indicator** (exists, `status_bar::oast_indicator`). Changes:
- **Click runs `oast.show`** (Go to Oracle), not `oast.status`.
  Clicked while Oracle is already the active tool, it runs
  `oast.status` (toast) so the click is never dead.
- **Unseen count.** Hits that arrive while Oracle is not the active
  tool add a count: `OAST ✓ 3` wide, `OAST 3` narrow (`warn` bold number,
  `99+` cap). Cleared when the Oracle tool becomes active. With a
  count, the indicator is kept longer than the listener (dropped after
  it, before `N pending`), because it is the only lasting cue.

**Hit toast** (Info), only while Oracle is **not** the active tool:

| When | Copy |
|---|---|
| hits during the session | `1 Oracle hit · Alt+Shift+C shows it` (41) / `3 Oracle hits · Alt+Shift+C shows it` (42), `99+` cap (44) |
| first poll after start finds hits older than this run | `12 hits while away · Alt+Shift+C shows it` (41) |

Coalescing rule:
1. While a hit toast shows, new hits update its count in place; the timer
   is not restarted (`shell.md` §5).
2. After it expires, **at most one hit toast per 60 s**. Hits in between
   only raise the indicator count.
3. Any other toast replaces it as usual; the count lives on in the
   indicator.
4. No hit toast while the user is in a modal dialog; the indicator still
   counts.

**Engine-side notices** keep their rules: `OastStatus` changes are not
toasted except `Unreachable` after `Ok` (`Oracle unreachable ·
retrying`, existing copy, Warn) and `Ok` after `Unreachable`
(`Oracle reachable again`, Success). Both at most once per change.

## 12. Settings (K7) and engine requests

### 12.1 Until J2: `config.toml` is the UI

K7 adds `accept_invalid_certs = false` to `[oracle]` (the core
option exists) and documents it in `docs/CONFIG.md`.

**Startup warnings** (one toast for all, Warn, plus one event-log line
each, plus the header marker of §3.1, for as long as the config holds):

| Condition | Header marker | Event log line |
|---|---|---|
| `server_url` is `http://` and the host is not loopback (`localhost`, `127.0.0.0/8`, `::1`) | `! plain http` | `Oracle: server_url uses plain http. The poll secret, the auth token and every interaction cross the network unencrypted. Use https unless the server runs on this machine.` |
| `accept_invalid_certs = true` | `! no cert check` | `Oracle: accept_invalid_certs is on. Anyone on the path to the server can read and change interactions and see your token. Use it only for a self-hosted server with a self-signed certificate.` |

Toast: `Oracle over plain http · see event log` (44),
`Oracle TLS checks off · see event log` (42), or both:
`Oracle config is insecure · see log` (41).

### 12.2 Privacy notice (shown once)

When a backend is configured and **there is no saved client to restore**
(first enable for this project, or after Start new client switched
servers), hexe asks before registering, because registering already
shows the operator your IP address. The engine waits for the answer
(§12.4 E4).

```
┏ Turn on Oracle? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                            ┃
┃  Server: oast.fun (public interactsh server)               ┃
┃  Whoever runs it sees every hit on your payloads: the IP   ┃
┃  addresses of the systems you test and of their DNS        ┃
┃  resolvers, and full HTTP requests and SMTP sessions.      ┃
┃  Self-host for sensitive engagements. Test only systems    ┃
┃  you are authorised to test.                               ┃
┃       Tab, Enter turns it on · Esc keeps it off            ┃
┃                                                            ┃
┃           [ Turn on ]   [▸Keep it off ]                    ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- `(public interactsh server)` when the host ends in a known public
  domain (`oast.fun`, `oast.pro`, `oast.live`, `oast.site`,
  `oast.online`, `oast.me`); `(your server)` otherwise, and then the
  second sentence reads `The server's operator sees every hit…` and the
  `Self-host for sensitive engagements.` sentence is dropped (it is
  already self-hosted).
- **Body copy is word-wrapped** to the dialog's inner width (2-cell
  padding) and **left-aligned**, as in the mock: it is a paragraph, not a
  list of consequences. No line is ever cut with `…`; the dialog grows a
  row instead. (Review finding: the own-server variant hard-coded the
  public variant's line breaks and lost `the IP` to a `…` cut.)

**Answer safety (review decision R1).** The dialog arrives on its own,
seconds after start or after Start new client, while the user may be
typing in an editor. Accepting shares data with a third party, so no
stray keystroke may accept it:
1. **Default button is `Keep it off`** (Enter on open keeps it off).
   Declining is cheap and recoverable (§6.1 declined variant, `oast.consent`);
   accepting is not.
2. **No letter accelerators** on this dialog: neither `y` nor `n` (both
   are ordinary typed letters). Turning on takes `Tab` / `←` / `→` to
   `Turn on` and then `Enter`, or a click on `[ Turn on ]`.
3. **Input grace: 1 s.** Keys and mouse presses that arrive within 1 s
   of the dialog first being drawn are discarded (not queued, not passed
   to the editor below). No visual change is required; the buttons look
   normal throughout. Esc is the exception: the safe answer always
   works, inside the grace too; and a press swallowed by the grace is
   forgotten, so its release fires nothing and leaves no state behind
   (QA-37, shared dialog code).
4. Key line: `Tab, Enter turns it on · Esc keeps it off` (41).
5. Esc and `Keep it off` behave as before.

Other rules:
- `Keep it off` makes health `Off` for this session and shows §6.1 (the
  declined variant). The dialog returns next start until a client is
  saved.
- Answered once: once a client is saved, it is never shown again for
  that client. The dialog is a modal: no hints, status left
  `Oracle › Turn on Oracle?`.
- Like every tool dialog it waits its turn (`ConfirmWhenFree`, FIFO) and
  never replaces an open dialog.

### 12.3 With J2 (the settings screen)

Section `Oracle`: backend (none / interactsh public / interactsh
self-hosted / hexe-oracle), server URL, token (masked, `Show` toggle),
poll interval, accept invalid certificates (with the §12.1 warning inline
in `warn` under the field), "Use for Scanner", and a **Check server**
button that polls once and reports inline (`✓ reachable · 120 ms` /
`✗ <error, cleaned>`). The privacy paragraph sits at the top of the
section, always visible. Choosing "interactsh public" prefills nothing:
the user still types a server.

### 12.4 Engine requests (needed by K5/K7; QA confirms before build)

- **E1** A poll heartbeat: last successful poll time (and next attempt
  time while unreachable), through a `watch` or a cheap notice, so §3.1
  and §6.4 can show absolute times without a UI timer.
- **E2** `oast_set_note(payload_id, note)` for `c` in Payloads. If
  declined, notes are read-only and `c` is not bound.
- **E3** Hit counts per payload in `oast_payloads` (one query, not one
  per row). If declined, drop the `Hits` column.
- **E4** Registration waits for privacy consent when no saved client
  exists (§12.2): health stays `Starting` until the UI answers.
- **E5** `oast_poll_now` reports its outcome (new hits, or the error) so
  `Poll now` can toast `Polled · no new interactions` (28) or
  `Poll failed · see header` (24). Hits themselves need no toast in the
  Oracle tool: the rows appear.

## 13. Mouse and keyboard parity

| Capability | Keyboard | Mouse |
|---|---|---|
| switch view | `P`, `Esc`, `Enter` (payload), palette | view switcher click |
| copy new payload | `Alt+C`, palette | `[ Copy new ]` |
| copy as URL, with custom data | palette, `n` | context menu (E3, built) |
| poll now / retry | `F5`, palette | `[ Poll now ]` / `[ Retry now ]` |
| start new client | palette | `[ Start new client ]` |
| select row, newest | `↑↓ j k PgUp PgDn Home End g G` | click, badge |
| open detail | `Enter` | double-click |
| request / response | `Alt+←/→` | chip click |
| filter kind, payload, clear | palette, `p`, `x` | chip click |
| insert in editor | `Alt+C`, palette | editor menu › Insert Oracle payload ▸ (E3, built) |
| go to Oracle | `Alt+Shift+C`, palette | tab, status-bar indicator |

## 14. Snapshots the implementer must add

All at 80×24 unless noted; each also checked at 200×60.
1. Off (§6.1) at 80×24 and 60×16.
2. Starting; Stopped with `new_client` (header button, teaching).
3. Ok, no payloads (§6.3); Ok, payloads but no hits (§6.4).
4. Table with DNS, HTTP, SMTP and a muted NS-minimisation row, HTTP row
   selected showing Request; the same with Response chip active.
5. DNS detail (text dump) and binary DNS detail (hex view); SMTP detail.
6. 72×24 and 60×16 table (column dropping, payload bar hidden at 16 rows).
7. 200×60 with all columns including `#` and `Note`, and `MM-DD` dates.
8. Badge with a kept selection while following (regression test as
   `proxy-history.md` §11 #1).
9. Kind + payload chips active with `clear`; the no-match state.
10. Unreachable with rows (border error) and without rows.
11. Payloads view, with the custom-data field open and its validation
    error.
12. Hostile: a row and detail whose detail line, custom data and SMTP
    transcript contain ESC, U+202E, U+200B and a combining mark; assert
    `·` in cells and `\u{202e}`-style escapes in the editor, and that no
    raw control byte reaches the buffer.
13. Status bar: indicator with unseen count at 80 and 60 columns; a
    coalesced hit toast.
14. Privacy dialog (public and own server); plain-http header marker.
15. K6: Recast request after insert at the caret and after replacing a
    selection (undo restores in one step); the read-only fall-through
    toast.
16. A unit test asserting every toast string in this spec is ≤ 44 cells
    with the longest labels.

## 15. Decisions log

1. Tool renamed `Oracle`; `OAST` stays only in the indicator.
2. Copy is `Alt+C` (global), insert is `Alt+C` (editor); `Ctrl+Shift+C`
   stays unbound. Go to Oracle is `Alt+Shift+C`; `Alt+Shift+O` is
   banned (SS3).
3. Clipboard default is the bare payload; `http://` URL form via palette.
4. Two views (Interactions, Payloads) instead of a third pane; a payload
   bar shows the last copied payload in full for terminal selection.
5. NS minimisation hits are shown, muted, explained.
6. Toasts never carry server text; hit toasts coalesce, max one per 60 s,
   none inside the tool; the indicator keeps an unseen count.
7. Privacy dialog before the first registration; insecure config is
   flagged in the header, a toast and the event log.
8. (Review R1) The privacy dialog defaults to `Keep it off`, has no
   letter accelerators and discards input for 1 s after it appears.
9. (Review R2) `Ctrl+R` on an HTTP hit stays: tab `Oracle #<seq>`, real
   server host/port, toast `Recast #4 · Send adds a hit from you`.
10. (Review) Accepted deviations: no log path in the Stopped/other
    teaching; `F5 poll` drops from the 80-column hints; binary DNS shows
    a synthetic head line; the table holds the newest 5000 rows with no
    paging. `M-C` not hinted in editable editors was already §10.
11. (K6 review) Ritual results: chip `hits`, column `Interactions`;
    no in-row interaction list (the jump to this tab replaces it); the
    Oracle side names the attack in the Note but does not jump
    back. E3 menu folds 1–4 below carry to the next Oracle item.

## 16. Sign-off review K5–K7 (`bf74892`)

Checked against snapshots in `crates/hexe-tui/src/tools/oracle/
snapshots/` (all §14 states present at 80×24, 72×24, 60×16, 200×60),
`render.rs`, `mod.rs` (dialogs, Send to Recast), `dialog.rs` and the
engine consent path. Layout, focus, the table, chips, badge, states,
hostile-content cleaning, indicator and hit toast match the spec.

Requests:
1. **Fix now.** Privacy dialog answer safety per §12.2 R1 (default
   `Keep it off`, no `y`/`n`, 1 s input grace, new key line). Tests:
   Enter on open declines; `y` does nothing; a key within the grace is
   swallowed and not delivered to the focused editor.
2. **Fix now.** Privacy dialog body: word-wrap and left-align; own-server
   copy without the self-host sentence; snapshot both variants and assert
   no `…` in the body.
3. **Fix now.** `Ctrl+R` on an HTTP hit per §4.2 R2: tab `Oracle #<seq>`,
   real server host/port, the 39-cell toast; snapshot of the Recast tab
   strip and target bar after the send.
4. Fold into K5+. Declined Off variant (§6.1) and `oast.consent`
   *Turn on Oracle…* to ask again without a restart.
5. Fold into K5+. Off at 60×16: prose is cut mid-word (`then restart
   t…`). Word-wrap the prose and collapse the privacy lines to `Public
   servers see every hit · see docs/CONFIG.md` as §6.1 says.
6. Fold into K5+. Row-cap line at the top of the table (§3.3).
7. Fold into K5+. Binary DNS: move `binary · N bytes` into the facts row
   and give the viewer the exact packet, so the byte counter reads the
   packet size (today `0/55 B` for a 23-byte query) and select-all copies
   only received bytes.
8. Fold into J2 (or whichever item exposes the log path to the shell).
   Stopped/other teaching names `{log.path}`.


## 17. Sign-off re-check K5–K7 (`2650919`)

Evidence: the fix round (`f38aea7`) and the qa-tester's re-test at
`ea21033` (`scripts/qa/k5fix.py`, `docs/qa/ISSUES.md`), the
`oracle_consent_public_80x24`, `oracle_consent_own_80x24` and
`oracle_ctrl_r_recast_100x30` snapshots, and the consent dialog code
(`tools/oracle/mod.rs`).

§16 fix-now requests:
1. **Done.** Consent dialog: `Keep it off` selected, `accelerators =
   false`, a 1 s grace, key line `Tab, Enter turns it on · Esc keeps it
   off`. QA saw Enter decline, `y`/`n` inert, and a key burst and a click
   inside the grace swallowed.
2. **Done.** Body word-wrapped and left-aligned, no `…`; the own-server
   variant drops the self-host sentence. Both snapshots present.
3. **Done.** `Ctrl+R` on an HTTP hit opens Recast tab `Oracle #<seq>`
   with the real server host and port (`http://oast.fun:80`), not
   auto-sent, toast `Recast #1 · Send adds a hit from you` (38 cells).

**QA-31 (toast `Recast #1`, tab `Oracle #12`): by design, close it.**
`#1` is the Recast tab id, the `1` in the strip label ` 1 Oracle #12`.
Every Send-to toast names the tab id (`Sent to Recast #n`, `Ritual
#n`), and the user renames tabs freely, so the toast cannot name the
title. Folding the title in (`Recast #1 Oracle #12 · Send adds a hit
from you`) makes 49 cells, over the 44-cell limit. No change.

QA's observation that the grace is stamped when the dialog opens, not on
its first draw (0.7–1.0 s visible in a debug build), is accepted: the
next frame follows within one tick. It stays in the K5+ follow-up line.

The Ritual review copies this dialog pattern for its out-of-scope
confirmation (`ritual.md` §9).

**UX SIGN-OFF [K5-K7]**

Still open, unchanged: §16 #4–#8 (K5+, J2) and the E3 menu items above
(K6). K6's Ritual payload type *Oracle payloads* and K7's
settings screen are not built yet; they get their own review.

## E3 menu review (at `3a7a646`)

Built: Interactions and Payloads have a menu (Copy payload, Show
interactions for this payload, Edit payload note, then the three Copy new
payload rows, then the view rows); `M-M menu` shows when it has an
enabled row. Every message editor has `Insert Oracle payload ▸`
(Payload, Payload as URL). Fold into the next Oracle item (K6):

1. A keyboard-opened menu is centred (`Menu::new` with no anchor); anchor
   it at the selected row like Proxy history (`interaction.md` §8 rule 8).
2. Focus on the Interaction detail (HTTP): show the read-only editor menu
   (Send to Recast / Ritual, Copy, Select all, Expand selection,
   copy-as, toggles) before the payload rows, as in every other message
   viewer.
3. Ellipsis on rows that open a field: `Edit payload note…`,
   `Copy new Oracle payload with custom data…` (menu labels only;
   J1 does the sweep with `Rename tab…`).
4. A snapshot of the Interactions menu at 80×24, and add the Oracle
   rows to the `[menu]` table in `docs/KEYBINDINGS.md`.

## 19. Plugin providers [PC7]

Design: `docs/arch/plugin-contributions.md` §6.9 (provider, never a
silent fallback, threat model) and §6.10 (b) (host-performed fetch).

**Picking one.** Settings › Oracle › Backend lists the providers that
plugins registered after the three built-ins, as `◇ <title>   plugin <id>`
(menu rows). A provider is listed only while its plugin is loaded, not
faulted and holds `oracle.provider`. Picking one writes
`[oracle] backend = "plugin:<id>/<name>"`; like every backend change it
applies at the next start. The row then reads `◇ <title>` (as its chip, or in the
`‹ … ›` cycler when the chips do not fit); a value whose provider is not
there reads `◇ <id> · unavailable` with the row's `!` marker. Server URL, Token and Invalid
certs are the built-in backends' and do nothing for a provider; its own
fields are its plugin section (Settings › Plugins › ◇ <title>).

**Asking once more.** The privacy notice (§12.2) names the plugin and the
hosts it may reach instead of a server: `Server: ◇ example.line-oast
(127.0.0.1)`. It is asked before the first registration, as for any new
server; its answer is kept per plugin and host list, so a new granted host
asks again. (Design §6.9 has the second question at the pick; it sits at
the start because a backend change applies at the start, and the notice is
the one place that already guards the first registration.)

**Off with the reason.** Whatever keeps the provider from running stops
Oracle with the reason on the tab (§6.6, `other` row) and in the header's
`✗ stopped · <reason>`; hexe never uses another backend instead:

| Cause | Reason shown |
|---|---|
| plugin not loaded | `◇ <id> is not loaded` |
| loaded, no provider of that name | `◇ <id> has no provider "<name>"` |
| registration refused | `provider refused · needs oracle.provider · not granted` (or `not declared in plugin.toml`, …) |
| revoked | `provider not granted` |
| plugin faulted | `◇ <id> faulted` |
| unloaded while running | `◇ <id> was unloaded` |
| backend failed to build | `provider failed to start · <error>` |

When the provider comes back (enabled, reloaded, granted again) Oracle
starts on it by itself; a declined privacy notice stays declined. A
running client checks the provider at every poll, so a revoke or an unload
stops it at the next poll at the latest.

**What the tab shows.** The header names the provider's plugin where it
names a server (`◇ example.line-oast`); `! plain http` and `! no cert check`
are never shown for a provider (they are about `server_url`). Interactions
a provider reported carry its plugin id (`Interaction.provider`), kept in
the project's Oracle store.

**Fetches.** Every request a provider makes is one line in the Extensions
activity log: `◇ <id> fetch <METHOD> <host> · <status>` or `· ✗ <why>`
(`<host> in scope · use send`, `needs net:<host> · not granted`, `over 60
requests a minute`, `no answer within 5 s`, `answer larger than 2 MiB`).

### Tree schema (rule 10)

Settings and the Oracle tab are still Opaque views (no tree builder yet);
when they are ported these are their nodes for PC7:

```text
Field "Backend" (Choice)                              #settings/oracle/backend
├─ Option "none" | "interactsh" | "hexe-oracle"       …/none, …/interactsh, …/hexe-oracle
└─ Option "◇ <title>"  (one per registered provider)  …/plugin:<id>/<name>
   label: Origin::Plugin(<id>) text (the title, escaped, ≤ 48 chars)
   actions: settings.pick (writes config.toml; agent exposure: Confirm,
   it changes where payloads go)
Status "✗ stopped · <reason>" (live)                  #oracle/header/status
   reason: hexe's words; <id>/<name> come from config.toml (user text)
Row (interaction) … provider: Origin::Plugin(<id>)    #oracle/interactions/<id>
   content: Origin::Target (as before, escaped)
```

The provider's title and the interaction content are untrusted text
(plugin- and target-written). Picking a provider sends nothing by itself;
nothing in the tree's agent surface can pick one without the confirm.

## Tutorial checklist (plugin providers, PC7)
- Main tutorial:  none (the tutorial's Oracle stays `backend = "none"` and
  it loads no plugin; design §11)
- First visit:    none
- Live tip:       none
- Practice:       none (a practice task would need a provider plugin and a
  server the user runs)
- Last card/help: none
- Data and test:  not needed (the headless tutorial test runs unchanged)

## 20. Tree schema: the Signals lens [ST5, built]

Signals › oracle and Signals › canary on the semantic tree
(`docs/arch/semantic-tree.md` §16 WP-T5, D13; builders
`crates/hexe-tui/src/tools/oracle/tree.rs` and `tools/canary/tree.rs`, pinned by
`tree__signals__oracle` / `tree__signals__canary` in the tools' `snapshots/` and the
`tree__signals__*.txt` captures). Ported as they are (user 2026-12-17): the screens
did not change. Each frame builds the tree with the windows and columns it draws
(undrawn parts `HIDDEN`); titles, column headings, cells, chips, buttons, tabs and
rows are drawn from the nodes and every click region is placed as its node (a
control's press is its node's action; a row keeps its `Row` press, the viewers their
editor gestures). Keys after `#`, `«…»` is target-written text. No node action is
offered to agents (`exposure` is `Never` for every `oast.*` / `canary.*` action).
No core `NodeKey` names an interaction, a payload, a canary or a hit, so those rows
are slots spelled from their domain ids. A list is named apart from its region
(`Canary list` under `Canaries`) so the help overlay's node groups do not repeat a
title (QA-3049's pattern).

```text
Window "HEXE"                                                              #root
└─ Lens(signals) "Signals" = "oracle"  ctx=oracle                           #signals
   ├─ Region "Oracle" = "Oracle is off" [focused]                           #off   (only while off; nothing else then)
   ├─ Toolbar "Payload" [hidden below 22 rows or until ready]               #bar
   │  ├─ Label "Payload" = "<last copied payload>"                          #last
   │  └─ Button "Copy new" {oast.copy_payload}                              #copy
   ├─ Region "Interactions" = "Interactions · 4 [of N]" ctx=interactions     #interactions   (Interactions view)
   │  ├─ Toolbar "Filters"                                                  #filters
   │  │  ├─ CheckBox "dns" | "http" | "smtp" [selected = on] {oast.filter.<kind>}   #dns | #http | #smtp
   │  │  ├─ Button "payload:all" {oast.show_payloads} | "payload:…a5g00001" [selected] {oast.filter.payload}   #payload
   │  │  └─ Button "clear" {oast.filter.clear}  (while a filter is on)       #clear
   │  ├─ Button "3 new ↓" {oast.select_newest}  (while rows are unseen)     #newest
   │  └─ Table "Interaction list" count={rows, first shown} ctx=list            #table
   │     ├─ Row "Columns" → ColumnHeader "#" | "UTC" | "Type" | "Payload" | "Custom" | "Client IP" | "Detail" | "Note"
   │     │     = "ascending" | "descending" (the sorted one; default `#` ascending, arrival order) [selected: the sorted one, hidden when the width sheds it]
   │     │     {oast.sort.<column> (agent=read; none on Note, display only)}   #seq | #utc | … | #note
   │     └─ Row "#12" — "likely a resolver's NS lookup"? [selected, focused?]   #interaction-12
   │        └─ Cell … = «client IP», «detail», «custom data» (target) | HEXE's text
   ├─ Region "Interaction" = "Interaction #12 · HTTP"                        #interaction
   │  ├─ TabList "Part" (HTTP only) → Tab "Request" {oast.view_prev} | Tab "Response" {oast.view_next} [selected]
   │  └─ Document "Message" = «from 203.0.113.7 · 22:23:32» [read-only, focused?] ctx=editor   #message
   └─ Region "Payloads" = "Payloads · 2" ctx=payloads                        #payloads   (Payloads view)
      └─ Table "Payload list" count ctx=list                                    #table
         ├─ Row "Columns" → ColumnHeader "UTC" | "Payload" | "Custom" | "Note" [hidden when narrow] | "Hits"
         ├─ Row "<payload id>" [selected, focused?]                         #payload-<id>
         └─ TextInput "Custom data" | "Note" [focused, invalid?] — "<problem>" ctx=text_input   #field  (while open)

Window "HEXE"
└─ Lens(signals) "Signals" = "canary"  ctx=canary                           #signals
   ├─ Region "Canaries" = "Canaries · 4 new"? ctx=canary_list               #canaries
   │  └─ List "Canary list" count ctx=list                                     #list
   │     └─ ListItem "cnry_…" = "<label>" — "active" | "inactive" (+ " · paired", drawn ⇄; BX7) [selected, focused?]   #cnry_…
   ├─ Region "Forms" [focused?] ctx=canary_forms                            #forms
   │  └─ CheckBox "<form>" = "<hits>" [selected = shown] {canary.form.toggle.N (first nine)}   #form-N
   ├─ Region "Hits" = "Hits (3) · src all" ctx=canary_hits                   #hits
   │  └─ Table "Hit list" count ctx=list                                        #table
   │     ├─ Row "Columns" → ColumnHeader "#" | "Source" | "Side" | "Form" | "Request" | "Time" [hidden when narrow]
   │     │     = "ascending" | "descending" (the sorted one; default `#` descending, newest first) [selected: the sorted one]
   │     │     {canary.sort.<column> (agent=read)}
   │     └─ Row "#231" [selected, focused?]                                 #hit-<txn>-<req|resp>-<start>-<form>
   │        └─ Cell … "Request" = «GET shop.test/t/231» (target)
   │     (source `browser DOM`, BX7, `docs/ux/hexglass.md` §10.8: value "Hits (2) · browser DOM";
   │      columns when | where | page | link | ×; rows "sighting <n>" #sighting-<n>, page cell target)
   ├─ Region "Hit detail"                                                   #detail
   │  └─ Document "Hit detail" = "Hit detail · response" | "Sighting" [read-only, focused?] ctx=editor   #viewer
   └─ Dialog "New canary" | "Rename canary" | "Add form" | "Pair with Oracle" [modal]  (while open)   #dialog
      ├─ TextInput "<prompt>" [focused] ctx=text_input                      #field
      └─ Button "Create" {nav.confirm} · Button "Cancel" {nav.cancel}       #confirm · #cancel
```

- **Chain (pinned):** Oracle table `list` → `interactions` → `oracle`; interaction
  `editor` → `oracle`; payloads `list` → `payloads` → `oracle` (`text_input` first
  while the field is open); off `oracle`. Canary list `list` → `canary_list` →
  `canary`; forms `canary_forms` → `canary`; hits `list` → `canary_hits` → `canary`;
  viewer `editor` → `canary`; dialog `text_input` → `canary`.
- **Not nodes yet:** the context line's crumbs (the shell's), the response's
  Raw | Render chips (`render_view`, shared) and the scroll bars keep their own
  regions.

**Tutorial checklist (ST5 port).** Steps: none new. First-visit tour: none.
Tip: none. Practice task: none. Last-card row: none.
