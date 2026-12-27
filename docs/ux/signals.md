# Signals

One view for everything the user planted, canaries and Oracle payloads, and for
what came back. Layout B ("Bursts") of `docs/design/signals-layouts.md`. Code:
`crates/hexe-core/src/signals/` (the join), `crates/hexe-core/src/oast/planted.rs`
(which request carried a payload), `crates/hexe-tui/src/tools/signals/` (the view).
The Oracle client itself (server, consent, copying, polling, hit toasts) stays in
`oracle.md` §7 to §13 and §19; what the browser watches in `hexglass.md` §10.

## 1. Words

- **Token**: a canary or an Oracle payload.
- **Planted**: seen in a request HEXE sent or proxied.
- **Came back**: an Oracle callback, a canary in a response, or a canary in a
  page's DOM (a *return*).
- **Hit**: one row of what came back. Callbacks of one payload within 10 s of each
  other are one hit (a resolver's lookups and the request after them). A canary has
  one row, however many responses echo it.
- **Waiting**: planted or copied, nothing came back.

## 2. Layout

With the left bar (the view's page, 36 cells):

```
  ← Places                     │ Planted · #212 · Recast · 22:21:07  │ Came back · 203.0.113.7 · +2m 25s
                               │ raw  pretty  hex                    │ DNS +2m 24s  HTTP +2m 25s
  / filter                     │ POST /api/import HTTP/1.1           │ GET /x HTTP/1.1
  1 hit · 2 waiting            │ Host: shop.test                     │ Host: ssrf1.c58bduhe….oast.fun
                               │                                     │ User-Agent: curl/8.5.0
  Hits                         │ {"url":"http://ssrf1.c58bduhe….…"}  │
▸ HTTP DNS 203.0.113.7 22:23:32│                                     │
    ssrf1 · POST /api/import   │                                     │
  Waiting                      │                                     │
  admin-id  not seen       35m │     Show in Traffic  Send to Recast  Create finding
```

Without the bar the list stands above the messages, one row a token, at most a
third of the height (never less than 3 rows).

| Size | List | Messages |
|---|---|---|
| 200x60, 120x40 | left bar | side by side |
| 100x30 | above, unless the bar is wide enough | side by side |
| 80x24 | above | one at a time, `Planted  Came back` in the rule |

Under 80 cells the two messages stack; under 24 rows one shows at a time. The
split is dragged and kept like every other (`[layout.oast]`).

## 3. The list

- Hits first, newest on top, then waiting tokens. Sorting orders inside each group.
- A hit on the bar has two lines: what came back, who called and when; then the
  token's name and its request. `your own request` replaces the caller when HEXE
  itself loaded the payload just before.
- A payload with a custom response has its status after the name: `ssrf1 [302]`. `↻`,
  `•`, `✗` or `!` in the brackets say that it is not confirmed live (§12.3).
- Ritual payloads that wait fold into one line per attack (`Ritual 2 · 3 of 240 hit`).
  Scanner probes are not listed: their hits belong to their scan (Jobs › scans).
- The filter matches a token's name, note, text and its requests' method, host and
  path. Kinds, one token, form and source filters show as chips; a press clears one.
- A payload another tool asks for (`Open Oracle` on a scan issue, `Show interactions` in
  Ritual) is shown whoever made it, and read deeper than the others.
- Every payload keeps its first and newest calls, so a noisy one does not push the
  others out; what is not read or kept is counted as `N older not listed`.
- A new hit is selected by itself only while the user has chosen, typed and filtered
  nothing. After that the selection and the return being read stay where they are; the
  title says `2 newer`.
- Notes under the list say what is missing: `1200 older request links dropped`,
  hidden rows, and why Oracle does not listen.

**Times** are UTC, as in Traffic, and say so (the top bar's clock is local): `UTC` stands
over the times on the bar, `22:23:32 UTC` in the rows above the panes, the titles and the
lists, `10-30 22:23 UTC` on another day.

**From the waiting line** (`no-dashboard.md`): `payload called back` opens Signals on the
newest hit it counted: its card is selected and Came back shows that hit. The user's
filter stays: when it hides the hit, what is shown stays and a toast says `The filter
hides 2 new hits · {oast.filter.clear} clears it`. The selection waits for the snapshot that has it unless the user chooses
something first. A hit of a scan's payload gets its card here for this too. A hit that is
no longer stored gives its payload's newest card.

## 4. Planted

The request that carried the token, with the token marked, in the shared message
viewer. A payload in several requests keeps them all (up to the store's cap) and
steps with `‹ 2 of 3 ›`. Which one is shown first is decided per hit:

**A request is named only when no other can be behind the hit.** An earlier request may
call back late (a queue, a page rendered again), clocks may be off and fetches late, so
every request sent before HEXE had the hit (and up to 5 s after, in case our own clock
was set) stays possible. With two or more:

- **`probably #213`** when one clearly stands out. The threshold: it was sent **at most
  60 s before the hit** and **every other possible request at least 10 minutes before
  it**, the hit has a time from the Oracle server, and no request without a row is
  possible. Planted then shows that request, `‹ 2 of 3 ›` steps to the others, whose
  title ends in `the hit probably leads to #213`. The row reads `probably POST /path`.
  It is never treated as certain (`Cause::Probably`, constants `LIKELY_WITHIN` and
  `OTHERS_BEFORE` in `hexe-core/src/signals/mod.rs`).
- **`not sure which request`** when none stands out. The pane lists the possible ones,
  the likeliest first: the last before the hit, then older ones. `‹ – of 3 ›` steps
  through all that carried the token, from the likeliest; one sent later says `sent
  after the hit`.

**Canaries follow the same rule**, for echoes in the traffic and for DOM sightings. An
echo is dated by the end of its exchange, a request by its start, so one that ran at the
same time counts. When the request that got the echo, or loaded the page, carried the
canary itself, it is the one that stands out whatever the times: `probably`, because an
earlier one may have been stored. Rows without times (older sessions) name a request
only when it is alone and before the echo.

**Only where the answer is not certain** one line says how to get a certain one: `A
fresh payload per request makes the answer certain` under the possible requests, or
`1 payload per request = certain` under the list while a request is shown (`canary` for a
canary).

- The Oracle server's clock only orders that list and dates the hits. A clock ahead of
  ours is corrected when two fetches at least 5 s apart, within an hour, agree.
- A request counts from the moment it is sent: HEXE's clients and the proxy tell of it
  when its first byte goes out. One still on its way, or one that leaves no history row
  (a cancelled cast), is a doubt until its link is written.
- What was given to others is a doubt from then on: a tool (its arguments, environment
  and the files of up to 4 MiB its arguments name), a command bytes were piped to, a
  plugin's own fetch. HEXE's own load of the payload and a payload older than the links
  are doubts too. The list of possible requests then ends in `or one without a row: on
  its way, or sent by a tool`.
- A request that never left HEXE (dropped, answered by a hook, no connection) is never
  linked. Neither is one the upstream proxy refused before the request was written: no
  tunnel, or a login already refused. One that got no answer counts as sent: a candidate too
  many is better than one that is missing.
- **A 407 without a tunnel may be the proxy's or the target's.** The request stays a
  candidate, marked `the proxy or the target refused it` in the list, the title and a
  finding. It is never named itself, not even as `probably`, and no other request is
  certain beside it. The same holds for a canary's request. The mark is kept in the
  project: `planted.refused` for a payload, the line `refused: 407` of the row's
  `wire_facts` for a canary. Through a tunnel (`CONNECT`, SOCKS5) a 407 is the target's
  own answer, and the request did arrive.
- **HEXE cannot see everything**: a payload pasted into another program leaves no trace.
  A single request is therefore called `only recorded request`, not the cause, and the
  list says `Sends outside HEXE are not seen` under the hits.

A finding from the likely request says so in its title (`HTTP callback, probably after
POST /path`) and text. One from a request the user stepped to says that others are
possible; one from the only request says that HEXE knows of no other. A DOM sighting's
finding pins a request without a page row only when it is certain or the user's choice.

While Planted has the keys, its request stays even if a new link changes what the hit
leads to; the title then ends in `the hit leads to #213` or `not sure which request`.

| State | Text |
|---|---|
| copied, in no request | the token, its note, `copied · in no request seen` |
| several requests possible and none stands out, or one without a row | `not sure which request`, the possible ones, `A fresh payload per request makes the answer certain` |
| HEXE loaded the payload itself just before | `probably HEXE's own request` |
| only sent after the hit | `no earlier request recorded` |
| made before links were recorded, links were dropped, or its request has no row | `no request recorded` |
| the row was deleted | `That request is no longer in Traffic`, then method, host, path and time from the link |

A deleted request is never replaced by another one.

## 5. Came back

- Up to four callbacks get a tab each (`DNS +2m 24s`, or the time of day when no request
  is named); more, and a canary's
  returns, step with `‹ 3 of 7 ›`.
- HTTP callback: the request it made; `{canary.view_next}` shows the Oracle server's
  answer, which can be rendered. DNS: the query. SMTP: the conversation.
- Canary: the response with the token marked, or the DOM sighting (sink, page,
  snippet, stack).
- Nothing yet: `Nothing came back yet` and whether HEXE is listening.

## 6. Empty and problem states

Nothing planted: what a payload and a canary are for, with the two keys that make
one. Oracle off: `Oracle is off · turn it on in Settings › Oracle`; canaries still
work, and what the project has from earlier sessions is read from its own files:
no server is asked, nothing is fetched. Stopped or unreachable: the reason, cleaned. With tokens in the list the same
line stands under them.

**Kept off** (a question of `oracle.md` §12.2 was answered with `Keep it off`): the
config is already set, so the view does not teach it. It reads `Oracle is off` /
`You kept it off: <which question>` / `Nothing was sent or changed. Hits on payloads
you already placed are not fetched while it is off.` / `[ Turn on… ] or Enter asks
again`. With tokens in the list: `Oracle kept off · hits are not fetched` under them
and `Turn on Oracle…` on the context line. All three run `oast.consent`, which has no
default key; the other Oracle actions toast `Oracle kept off · Go to Oracle asks
again`. The button is never offered to agents.

## 7. Findings

`{findings.create_from}` pins the request that planted the token, adds the callback's
exchange or the canary's response, and a note that lists the callbacks. It is refused
with the reason when nothing came back or when every callback was HEXE's own.

## 8. Commands

| Action | Does |
|---|---|
| `signals.focus`, `signals.search` | the list, its filter |
| `signals.places`, `signals.page` | the left bar shows the places, or this page |
| `signals.return_next`, `signals.return_prev` | step through what came back |
| `signals.request_next`, `signals.request_prev` | step through the requests |
| `oast.copy_payload`, `oast.copy_payload_url`, `oast.copy_payload_custom` | a new payload |
| `canary.new` | a new canary |
| `canary.copy` | copies the selected token again |
| `canary.toggle_active` | pauses a canary; on a payload it opens the Space menu |
| `oast.payload_note`, `canary.rename`, `canary.delete`, `canary.pair` | the selected token |
| `oast.edit_response` | what the selected payload's link answers (§12) |
| `oast.save_response`, `oast.reset_response`, `oast.reload_response` | in its form: save, the default response, the server's version |
| `oast.filter.*`, `oast.sort.*`, `canary.form.*`, `canary.hits.*` | filter and sort |
| `exchange.show_in_traffic`, `recast.send`, `findings.create_from` | the shown exchange |
| `oast.poll_now` | asks the Oracle server now |

`oast.show` and `canary.show` both open this view. Sending a callback to Recast
targets the Oracle server it reached and never sends by itself.

## 9. Tree schema

`«…»` is target-written text. No node action is offered to agents except the
message view switches, which change only what is shown.

```text
Lens(signals) "Signals"  ctx=oracle                                   #signals
├─ TextInput "Filter" {signals.search}  ctx=text_input while typing    #filter    (list above the panes)
├─ Status "Listed" = "1 hit · 2 waiting"                               #count
├─ Group ctx=… (the rest of LIST_CHAIN) └─ List "Tokens" ctx=list      #…/tokens
│  ├─ ListItem «name» = "HTTP DNS 203.0.113.7 22:23:32" [selected]     #<token>-<first>
│  │  description «POST shop.test» | «probably POST shop.test»; press: select
│  └─ Status "<attack>" | "Note"                                       #attack-<n> | #note-<n>
├─ Status "Signals" = "Nothing planted yet"   (empty view only)        #empty
├─ Group "Oracle is off" = «which question» (empty view, kept off)     #off
│  └─ Button "Turn on…" (not offered to agents)                        #off/consent
├─ TabList "Planted" | "Came back"            (one message at a time)  #pair
├─ Region "Planted"  ctx=canary                                        #planted
│  ├─ Group "Requests with this token" = "2 of 3" ‹ ›                  #steps
│  └─ the message role's node, or Document «what stands in its place»  #message
├─ Region "Came back"  ctx=canary                                      #back
│  ├─ TabList "Returns" (≤ 4 callbacks) | Group "3 of 7" ‹ ›           #steps
│  └─ as above                                                         #message
├─ Group "Actions"                                                     #verbs
│  └─ Button "Edit Oracle's Response" [disabled] = "<reason>" (a payload) | "Show in Traffic"
│     | "Send to Recast" | "Create finding" | "Copy again"
├─ Dialog "New canary" | … [modal]                                     #dialog
│  └─ TextInput «prompt» ctx=text_input · Button <verb> · Button "Cancel"
└─ Dialog "Edit Oracle's Response" [modal]  ctx=oracle                 #response
   ├─ Paragraph "Link" = "c58bduhe….oast.example.com"                  #link
   ├─ Status "State" = "live on the server since 22:23:32 UTC"         #state
   ├─ Field(text) "Status" = «302 Found»  ctx=text_input; press: focus #status
   ├─ MultilineTextInput "Headers" = «Location, Content-Type»  ctx=editor; press: focus  #headers
   ├─ MultilineTextInput "Body" = "6 B"  ctx=editor; press: focus      #body
   ├─ Alert | Paragraph "<note>"  (Alert carries the reason when refused) #note
   ├─ Toolbar "Buttons"                                                #buttons
   │  └─ Button "Save" {oast.save_response} · "Reset to default" {oast.reset_response}
   │     | "Overwrite" {oast.save_response} · "Use the server's" {oast.reload_response}
   │     · "Cancel" {nav.cancel}
   └─ Paragraph "<keys hint>"                                          #hint
```

The one `#note` node is an `Alert` when a save was refused (it carries the reason and the
field with the problem takes the focus), a `Paragraph` otherwise (the standing note:
`204`, a shared rule, or what the server adds).

A list row with a custom response says it in its description: `custom response 302, live`.

On the left bar the filter, the count and the list are the page's entry
`signals-tokens`, below `signals-places`.

## 10. Hostile content

Every string a target or a caller wrote is cleaned of control, bidi and zero-width
characters before it reaches a cell, a title or the tree. Paths recorded with a link
may hold secrets: they stay in the project file and are not written to logs or toasts.
The tree has the method and host of a row's request, not its path. That is the one thing
a row draws that its node does not say; a test compares the rest.
A response read from the server or the project file is untrusted: it is checked like a
typed one before it is shown, shown in the escaping editor, and its status text and header
names are marked as target text in the tree.

## 11. Known limits

- A payload sent in a WebSocket frame is not recognised as planted.
- A token in more than one request is at best `probably` for every hit after the second
  one: a new one for each request is what keeps hits certain. `probably` can be wrong: a
  job that answers an old request late, just after a new one, looks the same.
- A canary in a request that left no row, or was given to a tool, is not known as a doubt.
- Our own clock set back by more than 5 s between a request and its hit can hide a
  request from the list.
- Not known as a doubt: a list file over 4 MiB or one named in an unusual way given to a
  tool, a recipe's own command, a request body streamed past the proxy's buffer, links
  dropped by the cap (the list says how many).
- Sends without a row, and what tools were given, are remembered for the session only.
- Of a payload called more than 272 times the first 16 and the newest 256 returns are
  read. They share one card, and a return being read is let go when 256 newer ones
  came.
- In a big project the view looks for changes less often (ten times what the last
  look took, 15 s at most).
- A project opened with this version runs Oracle in memory only in 0.4.1 and older
  (`oast.sqlite` version 3); nothing is lost, and this version reads it again.
- A payload the sender encoded (base64, for example) is not recognised as planted.
- Sent to an HTTP upstream proxy without a tunnel, the proxy's own error page (403, 502)
  looks like the target's answer, so that request counts as sent. It stays a candidate,
  without a mark, and can be called the only recorded request.
- Rows recorded before `refused: 407` was kept have no mark: a canary's request with such
  a 407 can still be named as certain there. Deleting the row deletes the mark too.
- A saved `[layout.canary]` has no view any more and is ignored.
- A custom response belongs to the link's host name. A request that carries the payload only
  in its path, a query or a header gets the default response, as does every request to the
  server's own names and to `/_oracle/` (`docs/ORACLE.md`).
- One response per link: not by path, method or host, no placeholders, no delay, no DNS or
  SMTP answers (follow-ups of K10).
- What the user edited in the form is lost when HEXE is closed before saving.

## 12. A link's response (K10)

The user decides what an Oracle link answers: status, headers and body. It works on the
user's own hexe-oracle server. Without a custom response a link keeps the fixed one
(`200 OK`, `hexe-oracle`).

**Words.** The *response* is what the Oracle server sends to whoever opens the link. A
*custom* response is one the user set; every other link has the *default* response.

### 12.1 Opening the form

`{oast.edit_response}` (`Edit Oracle's Response`) opens the form for the payload selected
in Signals: the button stands first in the row of verbs, the row is in the token's menu,
the action in the palette. Copying a new payload in Signals selects it at once, so copy,
then `Edit Oracle's Response`, always means the link just copied. (Targeting a payload
just copied in another tool, without switching to Signals, is a follow-up; from another
tool the action switches to Signals and edits its selection.)

The row of verbs is drawn at 80x24 too, for a payload: the button has to be on screen.

Where it cannot work the button stays, disabled, and carries the reason (the `#verbs`
button's value in the tree). The menu row and the palette entry stay too; a press of any of
the three says why as a toast.

| Case | Reason |
|---|---|
| no token selected | `Select an Oracle payload first` |
| a canary | `Only an Oracle payload has a response` |
| Oracle off | `Oracle is off` |
| interactsh, a plugin's provider | `This Oracle server has no editable responses · hexe-oracle has them from version 0.4.3` |
| a server without the feature | the same |
| switched off by its operator | `Switched off on the Oracle server` |
| switched off there because it has no access token | `Off: the Oracle server has no access token` |
| the server has not answered yet | `The Oracle server has not said yet whether it can` |
| a payload of an earlier client | `This payload belongs to an earlier Oracle client` |

Whether a server can do it is read from `features` in its `health` answer
(`docs/ORACLE.md`), never guessed from an error or a version number. A payload that has a
custom response in the project can also be opened while the server has not answered yet.

### 12.2 The form

At 80x24:

```text
┏ Edit Oracle's Response ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃   Link       c58bduhe2kqj0f7m1a90k3v8xw2qz5jrt.oast.example.com            ┃
┃   State      ✓ live on the server since 22:23:32 UTC                       ┃
┃                                                                            ┃
┃ ▸ Status     302 Found                                                     ┃
┃   Headers    3 lines                                                       ┃
┃     Content-Type: text/plain                                               ┃
┃     Location: https://example.org/landing                                  ┃
┃     Cache-Control: no-store                                                ┃
┃                                                                            ┃
┃                                                                            ┃
┃   Body       6 B                                                           ┃
┃     moved                                                                  ┃
┃                                                                            ┃
┃                                                                            ┃
┃                                                                            ┃
┃                                                                            ┃
┃   The server adds Content-Length and Connection itself                     ┃
┃   [ Save ]  [ Reset to default ]  [ Cancel ]                               ┃
┃   Tab next field · Enter in Status saves · Esc cancels                     ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

At 200x60 the same form, 100 cells wide and 34 rows high; the body gets the added rows.

- **A link without a custom response starts with the default one**, all of it: `Server`,
  `Content-Type` and `Cache-Control` are lines the user can change or delete. A custom
  response is sent exactly as the form shows it. The server adds only `Content-Length`
  and `Connection`.
- **Status** takes `302` or `302 Found`. Without a text the standard one is sent.
- **Headers**: one `Name: value` per line, empty lines are skipped. `Content-Type` comes
  first; without one `text/plain` is sent, and the line stands first again after saving.
- **Body**: the bytes as typed or pasted. `Enter` types `\n`, a pasted `\r\n` stays. Bytes
  that are not text show as `\xNN` and are kept.
- With `204`, `205` and `304` the note under the body says `A 204 is sent without a body`.
- **Refused before anything is sent**, with the line: a status outside 200 to 599, a line
  without `:`, an invalid header name, a control character, `Content-Length`,
  `Transfer-Encoding`, `Connection` and the other headers that frame a message,
  `Clear-Site-Data`, `Set-Cookie` with `Domain`, a second `Content-Type`, more than 32
  headers, a value over 4096 bytes, a body over 1 MiB. The reason stands under the body
  and the field with the problem gets the focus.
- What only the server knows it says itself, with the number: `The body has 90.0 KiB, the
  server takes 64.0 KiB`, `The server keeps 64 edited links per project`.

**Keys.** `Tab` / `Shift+Tab` go through Status, Headers, Body and the buttons. `Enter`
saves from Status, presses a focused button, and types a line break in Headers and Body.
`{oast.save_response}` saves from anywhere; it has no default key. `Esc` closes. With
unsaved edits the first `Esc` (or a press on `Cancel`) says `Unsaved edits · again to
drop them`, the second drops them; any other key takes it back. **Mouse:** a press on a
field or button does what the key does; the wheel scrolls the editor under it; a press
beside the form does nothing.

### 12.3 States

The State line says what is true on the server, never what is only hoped for. `live`
appears only after the server confirmed exactly this response.

| State | Line | Mark in the list |
|---|---|---|
| no custom response | `default response` | none |
| edited | `• not saved yet` | |
| held: saved on this machine, not sent yet | `• saved in the project, not sent · Save sends it` | `[302 •]` |
| on its way | `↻ saving…` | `[302 ↻]` |
| confirmed | `✓ live on the server since 22:23:32 UTC` | `[302]` |
| saved, HEXE has not heard from the server since it started | `• saved in the project, not confirmed yet` | `[302 •]` |
| failed, nothing was live | `✗ not live · <reason>` | `[302 ✗]` |
| failed, another response is live | `✗ not saved · <reason> · the one before stays live` | `[302 ✗]` |
| someone else changed it | `! changed on the server meanwhile` | `[302 !]` |

- **Resetting to the default** runs the same way: while it is on its way the line is
  `↻ saving…` and the mark `[default ↻]`; a failed reset shows as a failure row above with
  the mark `[default ✗]`.
- A failure that can pass (server not reachable, rate limited) is tried again with the
  next successful poll, and the reason ends in `HEXE tries again`. A refusal is not.
- **Changed on the server meanwhile**: someone with the same key (another HEXE on a copy
  of the project, a script) changed this link's response after the user opened it. HEXE
  overwrites nothing. The buttons are then `[ Overwrite ]  [ Use the server's ]
  [ Cancel ]`.
- Rules on the server that HEXE cannot show stay as they are. When one of them also
  matches this link, the note says `Another rule on the server also matches this link`.
- When the form is closed, the result comes as a toast: `✓ Response is live · 302` or
  `✗ Response not live · see Signals`.

### 12.4 Restarts

The response is kept with the payload in the project (`oast.sqlite`) and on the server
(`state_dir`), so a callback gets it while HEXE is closed. On its first contact with the
server, and after every restart of the server, HEXE compares both. What the server lost
is sent again; what was changed there is taken over; what was never confirmed is sent.

### 12.5 Not for agents

Opening, saving, resetting and loading are offered to people only (rule 10): a saved
response is served to third parties from the user's domain. The tree has the status, the
names of the headers and the size of the body; header values and the body are not in it,
because they can hold a secret.

## Tutorial checklist

- Main tutorial:  none
- First visit:    Signals: what a payload is · copy one with `{oast.copy_payload}` ·
  a hit shows the request that carried it (one card, `tours.toml` `signals`)
- Live tip:       none
- Practice:       none (it would need an Oracle server the user runs)
- Last card/help: none
- Data and test:  the step is in the tutorial data; the tutorial test runs in phase 2
- A link's response (K10): none. It needs an Oracle server the user runs, which the tutorial
  cannot assume; the button stands where a payload is selected and says why when it cannot
  be used.
