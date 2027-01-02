# Replay as

Send one request as several identities and compare what each gets: access
control testing on systems the user may test. Checklist BK 1.1, with the shared
table of P0.6. Code: `crates/hexe-core/src/replay/` (identities, the byte edit,
the sends), `crates/hexe-tui/src/engine/replay.rs`,
`crates/hexe-tui/src/tools/replay/` (the view),
`crates/hexe-tui/src/ui/roles/table_state.rs` (the shared table).

## 1. Words

- **Identity**: a name and what it changes in a request: headers and cookies it
  sets, and ones it removes. It belongs to the origins it was made for, and to
  the `Host` it was made with.
- **`logged out`**: built in, for every origin. It sets nothing.
- **Original**: the request the replay starts from, and the answer it got.
- **Same as original / differs**: the only two verdicts. The view never says
  that an answer is a problem or that it is fine.

## 2. Layout

One surface, a tab outside the rail (menus, palette and `{replay.show}`):

```
━ ▸ Replay as · GET /admin/export · https://shop.test ━━━━━━━━━━━━━━━━━━━━━━━━━━
     Identity     Status  Length    Time  Compared with original
     original        200    3120   41 ms
▸[x] admin           200    3120   38 ms  same as original
 [x] user            200    3120   40 ms  same as original
 [x] logged out      302       0   12 ms  differs · status, location, body
  Send 3…   Open in Recast   Compare   New identity…   Show credentials
─ Request · sent as user ───────────────────────────────────────────────────────
  sets cookie session · removes Authorization · keeps cookie theme
  HEXE lists what it recognises · the request itself is the reference
  GET /admin/export HTTP/1.1
  Host: shop.test
  Cookie: theme=••• (4 B); session=••• (32 B)
```

The table takes the rows it needs, at most half of the height; the rest is the
request exactly as it is sent, with the answer beside it from 100 columns. Below
that one pane shows the request, and the answer while Tab is on it. The
buttons give way from the right. On a narrow screen the comparison
shortens (`differs · status +2`, then `differs`), then Time and Length go; Identity, Status and Compared stay.

**By keyboard.** `Tab` goes list, buttons, request, answer. `Down` on the last row goes on to the
buttons as well, with `Send` first; `Left` and `Right` choose, `Enter` presses, `Up` is back in the
list. The button with the keys has the `▸` marker in front of it (Send is filled either way) and
never gives way on a narrow screen. While the view is open the palette leads with its actions, also
for a typed word: `send` finds this view's Send before the `Send to …` of other tools. A button
that cannot be pressed says why there too.

## 3. Flow

1. **Replay as…** (`{replay.as}`) on a request in Traffic, Recast or a path of the
   Map opens the view with every identity of that origin ticked. Nothing is sent.
2. The lower pane shows the request of the row under the cursor, byte for byte,
   with the credentials masked. `{replay.reveal}` shows them until the view is
   left.
3. **Send N…** (`{replay.send}`) asks: how many requests, to where, as whom; also the Host and the
   TLS name when they are not the target's, and what was kept of the original. A method other than
   GET, HEAD, OPTIONS or TRACE adds that it can change data, once per request,
   and Cancel is then the default. The same key pressed again never answers the
   question, nor the one about scope: only `Enter`, `Y` or its button does.
4. Requests go one after the other, at least 100 ms apart, and rows fill as
   answers arrive. `Esc` or **Stop** sends no more.
5. `Enter` on an answered row opens that exchange in Recast. **Compare** opens
   Scry on the marked row and this one, or on the original and this one.

What is confirmed is what is sent: variables and pre-send hooks ran when the
requests were built, the identity is put on after them, and a changed identity
builds them again.

## 4. Identities

`{replay.identity_from}` on a request, or **New identity…** in the view, opens a
form: a name, and the request's headers and cookies with those that look like its
session ticked. Saving under a name the origin already has for that Host
replaces it (a new login); an `admin` of another Host stays. `Also remove` takes further names (`X-Debug-User cookie:beta`).

Every identity first takes the request's own session away: headers and cookies
that look like credentials, and whatever another identity of the origin names.
Otherwise the original's session would answer for the new one. Each header and
cookie is one of three:

| | Example | |
|---|---|---|
| Session | `Authorization`, `DPoP`, `X-JWT`, any header with a JWT or `Bearer …`, a cookie with a telling name or a made-up value | removed |
| Plain | `Accept`, `User-Agent`, `Content-Type` | stays |
| Not sure | `X-User`, cookie `role`, a URL or body field `access_token` | stays and is **listed**, beside the request and in the question |

A field on the list goes from every request of the origin once one identity names
it under `Also remove`. The list also has what HEXE never removes, because it may
be what is tested: `;jsessionid=` and a JWT in the path, `user:pass@` in the URL,
query and form fields, JSON strings and numbers, XML elements and attributes. Of
a body the first 256 KiB are searched, a compressed one not at all; the list says
so.

`Referer` and `Origin` are listed when their URL holds one of these.

**The list is what HEXE recognises, not a promise.** A session under a plain name,
in a free text or nested in another value is not on it. The view and the question
say so (`HEXE lists what it recognises · the request itself is the reference`);
known gaps are REPLAY-2 to REPLAY-4 in `docs/qa/ISSUES.md`.

Only a name is shown as a name. A cookie, query part or body without one, or whose
name looks like a value, reads `a cookie without a name (24 B)`. A short word that
could be either (`abcdef=1`) is taken for a name. Until `Show credentials`, the
value of all that is session or on the list is masked, in the path too, and so
are the values of the cookies an answer sets.

**The head has to be plain HTTP.** Servers read odd lines in different ways, so a
request is refused, for every identity and before anything is sent, unless it has:

1. a request line `METHOD target version`,
2. then `name: value` lines: a valid name, no space before or after it, no folded
   line, no line without a colon, no `:authority`, no control character,
3. the same line ending throughout and an empty line at the end,
4. exactly one `Host`,
5. a target that is a `/path`, `*` for OPTIONS, or an absolute URL with the
   connection's scheme and that Host and port, without `user@` and without a
   backslash before the path. `@other.test/x` or `http:other.test/x` leads some
   servers to another host.

The view says which line is wrong (`line 3 has no colon`); clean it in Recast.
Requests of browsers pass, HTTP/2 ones too: HEXE writes their `:authority` as
`Host`. A credential inside `Host`, `Connection` or a length header is refused as
well.

An identity made from a Recast tab takes the values that were **sent**. When the
request holds `{{token}}` and was not sent yet, saving says so: an identity's
values go out as they are.

They live in `<project>/identities.toml` (user decision 2026-12-30: no
keychain). **The file is not encrypted**: it is owner-only (0600, from the
moment it is created), and whoever can read it has the sessions. No export reads
it and it is never part of a Coven sync. A file that does not parse is
reported with its line number, never its text, and is not written over.

**Not the credential store.** Target › Credentials keeps one secret per entry in
the system keychain, for tools, with hosts as hints and no fallback: without a
keychain it is off. An identity is a set of headers and cookies bound to exact
origins and has to work without a keychain, so it is kept as variables are. The
same sessions stand in the project's history already.

### 4.1 Ways in for other parts of HEXE (Hexglass, BX9)

- `EngineHandle::identity_create(name, origin, headers, cookies, cookie_paths,
  replace)` makes an identity without a Traffic row. A name the origin has is
  refused unless the user agreed to replace it. A cookie with a path goes only
  to requests under it; the request's own cookie of that name goes everywhere
  else too, and the preview shows both.
- `AppRequest::ReplayAs { source: Row(id), identity: false, from: Some(label) }`
  opens this view on a history row with `from <label>` in its title. It sends
  nothing: Send and its question stay the user's. While a run or the form is
  open it changes nothing and says so.

Neither gives a value, or an identity, back.

## 5. Rules

- An identity is refused for any origin but its own (scheme, host and port), when
  the requests are built and again before each send. A redirect is the answer
  shown: it is never followed.
- It is also refused for a request with another `Host` line, another host in an
  absolute URL, or another TLS name (SNI) than it was made with: one address may
  serve several tenants. Its row says `not sent · made for Host …` and cannot be
  ticked; the others go. Without `hosts` in the file the origin's own host counts.
  `shop.test.` is `shop.test`; the bytes are sent as written.
- Scope is the single cast's gate, on the bytes that go out: out of scope asks,
  excluded is refused. It and its enforcement are read before each send.
- Results belong to one history row and its answer: the same request of another
  row starts empty.
- **Same as original** needs equal status, `Location` and decoded body; without a
  body (a `HEAD`) equal `Content-Length` and `Content-Type`. A complete answer
  shorter than the recorded part of a cut one differs. Another `ETag` without a
  body, and a cookie only one of the two sets or deletes, are no difference by
  themselves but are always told: `same as original · deletes cookie sid`, on a
  narrow screen `same · 1 note`.
- The answers in the view hold at most 128 MiB of bodies, also when rows are sent
  one by one. One past that is compared
  and is in Traffic, but not opened or compared from here.
- Values are masked (`••• (32 B)`) and never in the tree, a log, an error or the
  text of a notice. No action here is offered to agents or plugins.
- A request recorded only in part is not replayed.
- Each answer is a Traffic row (Recast, `replay:<run>/as:<name>`), without the
  original's tags, and is noted on the endpoint's node: identity, status, same or
  not, date (`Reach`). `{tag.edit}` tags the row under the cursor, the original's
  too; a row not sent yet says so.

## 6. The shared table (P0.6)

`TableState` holds the behaviour of the `Table` role: the sort (a click on a
heading, again reverses; pinned rows stay on top), the selection (by row, so it
survives a sort), the window (only drawn rows become nodes, so 100,000 rows cost
as much as 40), user-set column widths and hidden columns, and which columns give
way on a narrow screen. A view declares its columns and hands over cells.
Traffic, Ritual, Quick Cast and Jobs keep their own state for now.

## 7. States

| State | Shown |
|---|---|
| Nothing chosen | `No request chosen` · how to start |
| Building | `Building the requests…` |
| Refused | `Not ready to replay` · the reason, no Send |
| Only `logged out` | the button `New identity…` is the way on |
| Sending | `sending…` in the row, **Stop** in place of Send |
| Failed | `failed` in Status, the reason under Compared |
| Not sent | `not sent` and why |
| Head is not plain HTTP | `Not ready to replay` · `line 3 has no colon`, no Send |
| Made for another Host | `not sent` · `made for Host …`, no tick |

## 8. Commands

`alt+y` is `replay.as`, everywhere a request is selected or edited (user
decision 2026-12-30); without a request it says why and stays. `ctrl+space` is
`replay.send` in this view (context `[replay]`), the chord that casts in Recast
(user decision 2026-12-31): it asks and never sends by itself. The rest has no
default key: everything is in the palette, the row menu and, where it fits, a
button.

| Action | |
|---|---|
| `replay.as` | Replay as… on the selected request |
| `replay.identity_from` | New identity from this request… |
| `replay.show` | Go to Replay as |
| `replay.send` / `replay.stop` | Send the ticked rows / send no more |
| `replay.toggle` | Tick or untick this identity |
| `replay.reveal` | Show or mask credentials |
| `replay.open` | Open this answer in Recast |
| `replay.mark` / `replay.compare` | Mark a row / compare with it, or the original |
| `replay.identity_new` | New identity from the request shown… |
| `replay.identity_delete` | Delete this identity… |

`Enter` ticks a row with no answer and opens one that has it.

## 9. Tree schema

`«…»` is text the target wrote.

```text
Window "HEXE"                                                        #root
└─ Lens(replay) "Replay as" {replay.send | replay.stop, replay.open, replay.compare, replay.identity_new, replay.reveal, replay.toggle, replay.mark, replay.identity_delete} ctx=replay  #replay
   ├─ Region "Replay as" = «GET /admin/export · https://shop.test»   #request
   ├─ Table "Identities" count ctx=list [focused?]                   #identities
   │  ├─ Row "Columns"                                               #header
   │  │  └─ ColumnHeader "Status" = "ascending"? {mouse.table_sort}  #status
   │  └─ Row "user" = ticked|not ticked [selected? focused?] {replay.toggle | replay.open}  #as-<n>
   │     └─ Cell "Status" = "200" …
   ├─ Toolbar "Actions"                                              #verbs
   │  └─ Button "Send 3…" {replay.send} · "Open in Recast" · "Compare" · "New identity…" · "Show credentials"
   ├─ Document "Request" = "Request · sent as user" (what changed) [read-only]  #sent
   ├─ Document "Answer" = "Answer · as user" [read-only]                 #answer
   └─ Dialog "New identity" (while open)                             #form
      ├─ Field(Text) "Name" · CheckBox "cookie session" [checked] … · Field(Text) "Also remove"
      └─ Toolbar → Button "Save" · Button "Cancel"
```

Contexts: `replay` around everything but the form; in it the table and the buttons
`list`, the request and the answer `editor`. The form is `text_input` alone. Every node action has agent
exposure none. A credential's value is in no node, only its name and length.

## Tutorial checklist
- Main tutorial:  none
- First visit:    none (the empty state names the way in)
- Live tip:       none
- Practice task:  none
- Last-card row:  none
