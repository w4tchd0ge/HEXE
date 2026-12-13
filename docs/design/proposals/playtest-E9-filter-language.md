# E9 · One filter language for every list (proposal)

Status: approved 2026-12-13 (user: all as recommended). No code. Folds in E1 (hide duplicates), E2 (last
N / last minutes) and B8's hide list.

## 1. The problem

1. Traffic › proxy has text search plus separate toggles (status classes,
   `static`, `assets`, `scope`, `params`, a `mime:` cycle). The Logger alone
   parses `host:`, `port:`, `path:`, `method:`, `status:`, `source:`, `scan:`
   (`tools/proxy/filter.rs`), and the proxy view does not.
2. There is no NOT, OR, regex, quoting, size, time, or text scoped to a field.
3. People who do not want to type a language have no way to see what is
   possible, and no way to keep a filter.

## 2. The grammar

One parser in `hexe-core` (pure, no I/O), used by Traffic proxy/all and later
by Map and Jobs results. Plain text with no `field:` stays a substring search,
so nobody has to learn anything to keep today's behaviour.

```
query   = or
or      = and { "OR" and }          # OR is upper case, also "|"
and     = unary { unary }           # juxtaposition = AND
unary   = [ "-" | "NOT " ] atom     # -host:cdn.example.com
atom    = "(" or ")" | term | text
term    = field ":" [cmp] value     # cmp: > >= < <= = ; ranges 100..200
value   = word | "quoted string" | /regex/[i]
```

Values: `a,b` is any-of. `*` is a glob in `host:`/`path:`. Quotes allow spaces
and `:`; `\"` escapes. Case-insensitive unless a regex says otherwise.
Examples: `host:*.example.com -status:404 size:>10k`,
`method:POST resp.body:/token=[a-z0-9]{8}/`, `(status:4xx OR status:5xx) since:5m`.

## 3. Fields

| Field | Type | Notes |
|---|---|---|
| `host` `path` `url` | text/glob/regex | host exact or glob; `path` prefix or regex |
| `port` | int | `port:8000..8999` |
| `method` | enum list | `method:POST,PUT` |
| `status` | int/class/range | `200`, `4xx`, `400..499`, `>=500` |
| `mime` | enum list | the stored classes; `mime:json` |
| `ext` | text list | from the path: `ext:js,map` |
| `size` | bytes | response length; `10k`, `2M`; `reqsize:` for the request |
| `time` | duration | upstream total time: `time:>2s` |
| `source` `scan` | enum/id | as the Logger today |
| `title` | text | HTML title |
| `req` `resp` | text/regex | whole message (headers + body) |
| `req.header` `resp.header` | text/regex | `resp.header:set-cookie` |
| `req.body` `resp.body` | text/regex | slow: full scan, see §5 |
| `param` | text | name or `name=value` |
| `scope` `params` `static` `assets` | flag | today's toggles as terms: `scope:yes` |
| `tag` `note` | text | row annotations |
| `since` | duration | `since:5m` (also `since:14:30` same day) |
| `last` | int | `last:500`: the newest 500 matching rows |
| `dedupe` | key list | `dedupe:method,host,path,status` |

`dedupe:` keys: `method host path query status body`. `dedupe:static` is a
preset (same method + host + path without query + status, applied only to
`ext:js,css,map,png,…` and to classes in the hide list), so repeated `.js` and
`.js.map` collapse while API calls never do. The first row of each group stays;
a count chip `×7` shows on it. `dedupe:` alone = `method,host,path,status`.

## 4. Mapping onto `HistoryQuery`

`HistoryQuery` today holds one value per field (host, port, path prefix,
method, status ranges, mime, sources, flags, a text with optional body scan).
That is an AND of simple terms. The new layer parses to an AST, then:

- **Pushed to SQL (indexed, cheap):** host/port/method/status/mime/source/
  scan/size/time/since/last/ext and any AND of them, including negation of an
  indexed term. `since` uses the existing start-time index; `last:N` reuses the
  Logger's hidden-id-range idea (an id lower bound found by `ORDER BY id DESC
  LIMIT 1 OFFSET N`). Needs a small extension: `HistoryQuery` gains an
  expression tree (`Expr { And, Or, Not, Term }`) compiled to a `WHERE`; the
  flat fields stay as the fast path and are produced from the AST when it is a
  pure AND.
- **Needs an index or SQL function:** `ext` (a stored column, added by a
  migration), `size` ranges (existing length columns, plus a composite index
  with host if profiles show scans), glob (`GLOB`/`LIKE` on the NOCASE host).
- **In-memory post-filter over a bounded page:** regex on url/title,
  `dedupe:`, and any `OR` mixing a slow term. The store returns a page in
  keyset order (500 rows, as today), the filter walks pages until the view's
  window is full or a cap of 20,000 rows scanned is reached, then says
  `scanned 20,000 of 143,210 · refine or press … to continue`.

Performance notes: `req.body`/`resp.body`/`resp.header` regex read blobs (piece
store) and are the slow terms. They run after every indexed term has cut the
set, in a background task, with a cap on bytes read and a progress count in the
count slot; typing again cancels the run. `dedupe:` on 100k rows is a streaming
hash set of small keys (a body hash is the stored one; no body reads),
~10 bytes of key per distinct row, capped at 200k groups. Nothing runs on the UI
thread; results arrive as the existing coalesced notices. A regex is compiled
with `regex` (linear time, size-capped); a pattern that fails to compile is an
error shown under the filter, the previous result stays.

## 5. Errors and live typing

The filter line parses on every key. A parse error does not clear the list: the
last good result stays, dimmed, and the error shows under the line with a
position mark and the field's expected type:

```
 filter  host:*.example.com size:>10kk -status
         ───────────────────────^ size: expected a size like 10k, 2M
```

Themed with `danger` for the mark and `text_muted` for the hint; unknown field
names suggest the nearest one (`stat:` → `status:`). Counting and sorting are
unchanged.

## 6. Discoverability

- **Filter builder** (opens from the filter line; also from the palette).
  It edits the query text; the text is the truth, the builder only writes it.

```
 Filter ─────────────────────────────────────────  80×24
 Text    [login                                  ]
 Host    [*.example.com      ]  Method [POST ▾]  Status [4xx,5xx ▾]
 Size    [>10k  ]   Time [<5m ▾]   Last [500 ]
 [x] In scope   [ ] Has params   [x] Hide assets   Hide duplicates [static ▾]
 ── Query ─────────────────────────────────────────────────────────
 login host:*.example.com method:POST status:4xx,5xx size:>10k
 [ A̲pply ]  [ C̲lear ]  [ S̲ave as… ]  [ L̲oad ▾ ]
```

At ≥120 columns the same fields sit in two columns with a field list (name,
type, example) on the right. Fields apply as you type; Esc closes without a
change.
- **Completion** in the filter line: field names after a space or `-`, values
  per field (hosts from the store, methods, statuses, mimes, saved filters),
  `Tab` accepts, a menu shows type and example.
- **Chips** for active terms under the line (`host:*.example.com ×`, `size:>10k ×`);
  click or the remove action drops one term from the text.
- **Saved filters:** named, in the project (`[filters]` in `project.toml`) and
  user (`config.toml`); the quick menu lists them; built-ins `Only errors`,
  `Last 5 minutes`, `No static duplicates`, `With params`.
- **Existing toggles** stay as buttons and chips. Each one writes or removes
  its term (`static` → `static:yes`, `assets` → `assets:yes`, `scope` →
  `scope:yes`, status classes → `status:4xx`, `mime:` cycle → `mime:json`). The
  text is the one state; a toggle is a view of it. Old session filters and
  `[proxy] history_hide` keep working.

## 7. Actions (names only)

`filter.edit`, `filter.builder`, `filter.clear`, `filter.complete`,
`filter.chip_remove`, `filter.save`, `filter.load`, `filter.dedupe_toggle`,
`filter.last_toggle`, `filter.continue_scan`, `filter.cancel_scan`. Chords are
settled in `keybindings.md` §3.11.

## 8. Semantic tree (brief)

`search` (filter line; value = query text, state: error + position) › `chip`
per term (action: remove) · `status` (count / scanned-of-total / progress) ·
`dialog` (builder) › `field` nodes (same ids as the term names) · `menu`
(completion, saved filters). Host and title text from traffic is
target-controlled and escaped.

## 9. Out of scope

Full-text indexing of bodies; saved-filter sharing between users; filter
language in Ritual/Recast (reuse later); sort syntax; `JOIN`s across findings;
changing what a "duplicate" is for Jobs results (keys only for history rows).

## 10. Phases and size

1. **Small, useful alone (S–M):** parser + AST + errors; fields that
   `HistoryQuery` already holds (host, port, path, method, status, mime,
   source, scope) with NOT, quotes, ranges, `since:`, `last:`; used by Traffic
   proxy and all; toggles map to terms; completion of field names.
2. **(M):** `size`, `time`, `ext` (migration), OR/groups via the expression
   tree, regex on url/title, chips, saved filters, built-ins.
3. **(M–L):** `dedupe:` with the static preset and `×N` counts; the builder.
4. **(M):** body/header text and regex with the background runner and caps;
   reuse in Map and Jobs.

## Decisions for the user

1. One language for every list, with plain text staying a substring search? Yes (recommended) / Logger-style terms only. → decided: Yes.
2. `OR` upper case or `|`; `-term` for NOT? Both OR spellings, `-` and `NOT` (recommended) / `OR` only. → decided: Both OR spellings, `-` and `NOT`.
3. The toggles stay as buttons and write terms into the text? Yes (recommended) / remove the toggles. → decided: Yes.
4. `dedupe:` default key set `method,host,path,status` and `dedupe:static` as the preset? Yes (recommended) / other keys: say which. → decided: Yes.
5. Row cap for post-filters: 20,000 rows scanned, then ask to continue? Yes (recommended) / other number. → decided: Yes.
6. Regex flavour: linear-time `regex` syntax with `/…/i`? Yes (recommended) / glob only. → decided: Yes.
7. Saved filters live in the project and in the user config? Both (recommended) / project only. → decided: Both.
8. Ship phase 1 first, on its own? Yes (recommended) / wait for phase 2. → decided: Yes.

## Tutorial checklist
- Main tutorial:  none
- First visit:    Traffic › proxy filter line: type `status:4xx` · see the chip · open the builder
- Live tip:       first time the filter is used with plain text → "Try `host:` or `status:4xx`; {filter.builder} opens the builder"
- Practice:       none
- Last card/help: filter.builder — opens the filter builder (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (owed until built)
