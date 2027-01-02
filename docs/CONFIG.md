# Configuring hexe

hexe reads three optional TOML files from one directory:

| File | Contents |
|---|---|
| `config.toml` | Settings: UI, mouse, external editors, proxy, logging, extra tools. |
| `keymap.toml` | Keybinding overrides, per context. |
| `theme.toml` | Colours: palette and token overrides over a built-in theme (see [`theme.toml`](#themetoml)). |

None of them is required, and hexe never creates them for you, unless you
change a setting in the Settings tool: the first change creates
`config.toml` (mode `0600`, with a two-line header comment) holding only that
key, and the first change in Settings › Keymap creates `keymap.toml` the
same way. With no files you get the built-in defaults.

## Location

| Platform | Directory |
|---|---|
| Linux, BSD | `$XDG_CONFIG_HOME/hexe`, usually `~/.config/hexe` |
| macOS | `~/Library/Application Support/hexe` |
| Windows | `%APPDATA%\hexe\config` |

`hexe --config-dir <path>` (or `--config-dir=<path>`) uses another directory,
for example a per-engagement setup or a test fixture.

A `recipes/` folder in the same directory holds saved transmutation recipes,
one `*.toml` file each (see [Transmutation recipes](#transmutation-recipes)).

To start a `config.toml`, print the built-in defaults, which are fully
commented and double as the reference for every key:

```sh
mkdir -p ~/.config/hexe
hexe --print-default-config > ~/.config/hexe/config.toml
```

Then delete what you don't change: your file only needs the keys that differ.

## Layering

1. **Built-in defaults.** `config.toml` defaults are compiled in from
   `crates/hexe-tui/assets/config.default.toml`; the default keymap from
   `assets/keymap.default.toml`.
2. **Your files**, merged on top:
   - `config.toml` is merged table by table. Setting `[mouse] scroll_lines`
     leaves `double_click_ms` at its default. Arrays and plain values
     replace the default as a whole.
   - `keymap.toml`: each `"action.id" = chord(s)` entry replaces that
     action's bindings in that context. An empty list (`[]`) unbinds it.
     Entries you don't mention keep their defaults.
   - `theme.toml` overrides are validated: unknown tokens warn, bad colours are errors (see [`theme.toml`](#themetoml)).
   - Each file may be at most 1 MiB; a larger one is an error (like a
     file that cannot be read).

### Errors and warnings

- **Unknown keys** in `config.toml` (a typo, or a key from a newer hexe) are
  reported as warnings and ignored. The rest of the file still applies.
- **Wrong types or values** (`scroll_lines = "three"`,
  `listen = "localhost"`, an unknown `key_labels` value) are errors that name the
  file, line and column, e.g.
  `~/.config/hexe/config.toml:5:16: invalid type: string "three", expected i64`.
- **keymap.toml**: invalid TOML, or a value that is not a chord string or a
  list of them, is an error naming the file, line and column; nothing from
  the file applies. Everything else is per line, like unknown keys above: an
  unknown context drops that table, and an unknown action id or an
  unparsable chord drops that one entry. That action keeps its default
  binding and a warning says why. A binding that **conflicts** with another
  one in the same context (two actions on one chord, so one can never fire)
  is handled the same way: your binding for that action is dropped, the
  default is kept, and a warning names both actions. Shadowing across
  contexts (a Recast binding hiding a global one inside Recast) is
  intended and not reported.
- **Renamed names / aliases** (keymap.toml): contexts and action ids of
  renamed tools are still read under their old names, with a deprecation
  warning naming the new one: `[decoder]` → `[transmuter]`, `decoder.*` →
  `transmuter.*` (incl. `decoder.apply.<transform-id>`); `[repeater]` →
  `[recast]`, `repeater.send` → `recast.cast`, other `repeater.*` →
  `recast.*`, `mouse.repeater_tab*` → `mouse.recast_tab*`,
  `logger.filter.repeater` → `logger.filter.recast`; `[intruder]` →
  `[ritual]`, `intruder.*` → `ritual.*`, `mouse.intruder_*` →
  `mouse.ritual_*`, `menu.intruder_interactions_set` →
  `menu.ritual_interactions_set`, `logger.filter.intruder` →
  `logger.filter.ritual`; `[collaborator]` → `[oracle]` (Oracle's actions
  were always `oast.*`, so no id changed). When both spellings
  bind one action, the new name wins and the old entry is ignored with a
  warning. See [KEYBINDINGS.md](KEYBINDINGS.md#renamed-names--aliases) and
  `crates/hexe-tui/src/keymap/legacy.rs`.
- **Renamed names / aliases** (config.toml and project files): `[editors]
  repeater` is read as `[editors] recast` with a deprecation warning (`recast`
  wins if both are set). A project's `repeater.json` (format `hexe.repeater`)
  is read when there is no `recast.json`; saves always
  write `recast.json` / `hexe.recast`, and a corrupt file is set aside under
  its own name (`repeater.json.bad`). History rows tagged `repeater` are
  migrated to `recast` (schema v3), findings with origin `repeater` load as
  `recast`, and the Proxy/Logger filter term `source:repeater` still means
  Recast. Likewise `[editors] intruder` is read as `[editors] ritual`
  (`ritual` wins if both are set), history rows tagged `intruder` are
  migrated to `ritual` (schema v4), findings with origin `intruder` load as
  `ritual`, and `source:intruder` still means Ritual. The table
  `[collaborator]` is read as `[oracle]` with a deprecation warning; if
  both are set, `[oracle]` wins **as a whole** and `[collaborator]` is
  ignored with a warning (never merged key by key, so an old `token` cannot
  reach a new `server_url`). Settings edits of an Oracle key in a file that
  only has `[collaborator]` rename that header to `[oracle]` in place (only
  the name changes; keys and comments stay); with both tables present they
  edit `[oracle]` and leave `[collaborator]` alone. Findings with origin
  `collaborator` load as `oracle`.
- At **startup**, an error never stops hexe (playtest #6, QA-2320): the file
  that does not load (a TOML error, a wrong type, an invalid `[[actions]]`
  entry, an unreadable file) runs on **its own built-in defaults**; the other
  files still apply. The message goes to stderr before the terminal is taken
  over, and the first frame shows a dialog naming the file, line and column
  with `[ Open Settings ]` (Settings › Problems, the reason read-only) and
  `[ Continue with defaults ]`. The file is left byte for byte as it is: no
  Settings edit, layout save, "Save as default" or first-start write goes
  into a `config.toml` that does not load (a Settings edit that fixes the bad
  value itself is the one exception, as on reload). hexe picks the file up
  as soon as it loads. While `config.toml` is on its defaults the first-run
  walkthrough waits for the next start. Only built-in defaults that do not
  load (a build bug) still refuse to start. Warnings go to the log file.
- On **reload**, a file that stops loading keeps the last good config (a
  toast and Settings › Problems say why); a file that was already on its
  defaults since startup stays so, and a change to another file applies.

## Transmutation recipes

A recipe is a saved, ordered chain of transmutations (Cauldron / the scanner's
`recipe`). Recipes live in `recipes/` next to `config.toml`, one `*.toml` file
per recipe (`0600`; the folder is `0700`). The format is TOML `[[steps]]`:

```toml
# recipes/double-url-upper.toml
id = "double-url-upper"       # display name + reference key (read alias: `name`)
description = "optional note"

[[steps]]
op = "url-encode"             # a registry operation id
mode = "all_chars"            # operation arguments are flattened siblings of `op`

[[steps]]
op = "upper-case"
enabled = false               # optional on/off switch (default true, omitted when true)
```

`op` and `enabled` are the only reserved keys in a `[[steps]]` table; every
other key is an argument for that operation. An operation id is written in
kebab-case; on reading, case, `_` and spaces are accepted too (`url_encode`), and
hexe writes the registry spelling back. Unknown top-level keys, a missing
or mistyped `id`/`steps`, an unknown operation, or an unknown/mistyped argument
are refused with a positioned error; malformed TOML never crashes hexe. A recipe
shares as a `hexe:transmutation:v1:…` token (gzip of the TOML, base64); a check
shares the same way as `hexe:check:v1:…`.

A scanner check references a recipe either by name (`recipe = "double-url-upper"`,
resolved from `recipes/`) or inline as `[[check.recipe.steps]]` using the same
step grammar.

## Scanner checks

Scanner checks are TOML files. hexe loads them in three layers, a later layer
replacing an earlier check with the same `id`:

1. the built-in checks,
2. `checks/*.toml` next to `config.toml` (yours, for every project),
3. `checks/*.toml` in the project directory (this engagement only).

They are read once, when hexe starts. A file that does not load (a TOML error,
an unknown key, a bad regex) is skipped with one warning; the reason, with its
line and column, is in the log. `*.profile.toml` files in the folder are not
read as checks.

`payloads = "@lists/names.txt"` reads one payload per line (blank lines and
`#` comments skipped) from a file **inside the same `checks/` folder**; an
absolute path or `..` is refused. A list is at most 4 MiB and 20 000 lines.

A check's `contexts` name where it is offered in the insertion dropdown: a
taxonomy label (`param.value`, `header.value:custom`, `header:Host`) or one
header, cookie or parameter by name (`header.Origin`, `cookie.session`,
`param.next`, `body.form.next`).

A `signature` pattern is a regex string, or `{ pattern = "…", weight = 0.4 }`
to rank a generic pattern below a specific one.

An issue's confidence reads in bands: certain ≥ 0.9, firm 0.6–0.9, tentative
< 0.6. `max_confidence = 0.5` on a `[[check.detect.of]]` member caps what it
contributes (a lead stays tentative); a `[[check.raise]]` table (`severity`
and/or `confidence`, plus one matcher under `[check.raise.if]`) raises a
matched payload's grade when its matcher holds too; `[check.run] corroborate =
true` keeps looking for a second matching payload and raises the issue to
certain when one is found; `[check.run] recheck = true` re-checks an in-band
match (one more control, then the same payload again) and drops it when the
payload does not match again. A response cut at the client's size limit is never
judged (the run is inconclusive).

**Passive checks.** `kind = "passive"` checks read recorded traffic and send
nothing (see `[scanner] passive`). They take no `payloads`, `contexts`,
`recipe`, `[[check.step]]` or `[check.run]`; their `[check.detect]` members are
`signature` matchers with three more keys: `in = "request" | "response"`
(default response), `header = "Name"` (match that header's value, the
evidence is the whole header line) and `missing = true` (with `header`: holds
when no such header is sent, or, with `patterns`, when no line of it
matches). `negate = true` makes a member a gate that adds no confidence.
`body_only = false` searches the whole message instead of the body (the first
1 MiB). `[check.when]` takes `scheme = ["https"]` and the response's
`media_type`; `dedup = "path"` keeps one issue per path template instead of
one per host. A passive file loaded from `checks/` sweeps the existing
history once when it is new or changed. The built-in profile
`passive-baseline` names every built-in passive check.

An active check may declare **scan hints**: `[check.hints]` with `name` and/or
`value`, regexes on the insertion point's name and on its current value (only
the first 4096 bytes are read). Where every declared hint holds, the check is
listed first in the insertion dropdown and the Quick Cast list, marked
`suggested`; inside the suggested group and after it the order stays severity,
then load order. Hints only reorder: no check is hidden and nothing is sent.
An unknown key, a bad regex (reported with its line) or an empty table is a
load error; a passive check takes no hints.

`time-delay` is time-based: no built-in profile runs it. Start it from the
insertion dropdown, and give it your own delay shapes with `payloads =
"@…"` in a copy under `checks/` (the built-in payload is a benign marker).

**Out-of-band checks.** A payload plants an Oracle payload with
`{{oast.host}}` (`<label>.<domain>`), `{{oast.url}}`
(`http://<label>.<domain>/`), `{{oast.payload}}` (the string the Oracle tab
copies) or `{{oast.id}}` (the bare label). Each payload line gets its own
freshly minted Oracle payload, noted in the Oracle tab as `Scan <n> ·
<check> · <point> · payload <k>`. After the payloads the run waits
`[check.run] oast_wait_secs` (default 10, at most 120) for interactions and
hands them to a `callback` member (`channels = ["dns", "http"]` by default;
`"smtp"` may be added). A run that sees no interaction is **inconclusive**,
never "not found": egress filtering, a slow resolver or a queue that sends
later all look the same as "not vulnerable". With Oracle off (`backend =
"none"`) or not registered yet, such a check is left out of the insertion
dropdown, and a run started another way is inconclusive and sends nothing. The built-in `oob-interaction` check is the benign example: it
plants only a host name under your own Oracle server.

## Hunt prompts (Apprentice Tier 3)

When the Apprentice Tier-3 harness is in use, hexe loads per-attack-class hunt
methodology (Markdown prose the agent reads, **not** scanner checks) in the same
three layers as checks, a later layer replacing an earlier prompt of the same id
(its file stem):

1. the built-in hunt prompts (`_core-discipline.md` plus ten class files),
2. `prompts/*.md` next to `config.toml` (yours, for every project),
3. `prompts/*.md` in the project directory (this engagement only).

Each file is one attack class; its first `# …` heading is the title and a
`## HEXE checks to lean on` section names the scanner checks the class drives via
`run_check`. A file over 256 KiB, not UTF-8, empty, or a link out of the folder is
skipped with a reason, never fatal. `_core-discipline.md` is the shared discipline
prepended to every hunt task. The bundled prompts are a verbatim MIT port of
Cloudflare's `security-audit-skill` (`prompts/LICENSE-MIT`); nothing here sends a
request or runs a model — it is methodology text and its loader only.

## Variables (`variables.toml`)

A request may name a variable as `{{name}}`; Recast fills it in when it
casts the request (the tab keeps showing `{{name}}`), and a scan fills it into
the request you scan. An unknown name is sent as typed.

There are two files, both optional and both plain TOML:

- `variables.toml` next to `config.toml`: yours, for every project
  (**global**);
- `variables.toml` in the project directory: this engagement's
  (**project**). With no project open the project scope lives in memory
  only, and Set variable says `this session only`.

```toml
[vars]
base = "https://staging.example.com"

[target."https://api.example.com"]   # only for requests to this origin
token = "eyJ…"
```

`[vars]` and `[target."scheme://host[:port]"]` are the only tables; any other
key is refused. A `target` table binds its variables to that one origin (the
key is matched case-insensitively, default ports left out).

**Only what you wrote is a variable.** A `{{name}}` you type or paste into a
request fills. One that came with a recorded request, an answer's cookie or a
redirect is text and is sent as it is; Recast says so
(`{{password}} came with the request · sent as text`), and a click on that note
(or `recast.make_variable`) makes it a variable. Requests saved before 0.5.3
do not say who wrote a name, so every `{{name}}` in them is text until you do
that.

**Where a variable is filled.** A response can plant `{{token}}` in a page you
later recast, so HEXE decides by where the request goes (the host, port and
path it is sent to, never its `Host` header):

- **`[vars]` fills only requests to in-scope hosts.** The project scope is read
  strictly: with no include rule nothing is in scope, so nothing from `[vars]`
  is filled. Out of scope the placeholder is sent as typed and the request
  border says why, as it was when the request was cast:
  `! {{token}} not filled · no scope rule` (the scope has no include rule),
  `! {{token}} not filled · host not in scope` (no rule names the host) or
  `! {{token}} not filled · request not in scope` (a rule names the host, but
  not this path, or an exclude rule covers it). A narrow pane says
  `! {{token}} not filled`, then `! vars not filled · scope`; the first such
  cast of a session also shows `{{token}} not filled: host not in scope` once.
  Click the note, or open Variables…, to see what applies to the request.
- **The rule holds for the bytes that are sent.** A value in the request line
  (`GET /app/{{p}}`) or a pre-send hook can move a request out of a rule that
  is limited to a path. HEXE checks the finished request again; when it is no
  longer in scope it is built again from what you wrote with the `[target]`
  tables only, and the note says `request not in scope`. The same check runs
  for every redirect hop and every member of a Recast group.
- **A `[target."origin"]` table fills only requests to that origin**, in scope
  or not: naming the origin is your permission. Keep a secret there. The
  origin is matched exactly: `https://api.example.com.` (trailing dot) and the
  server's IP address are other origins. A name that only another origin's
  table has is sent as typed, with
  `! {{token}} not filled · not this origin`.
- **Checks never see your variables.** A scan fills them into the request you
  scan, once, before any payload is placed; a check's own steps, payloads,
  captures and rewrites only get HEXE's names (`target.*`, `payload.*`,
  `oast.*`, the check's captures). A check file cannot read a variable.
- **Redirects are filled again per hop.** A hop to another origin (followed
  automatically or by hand) is built from the request as written and filled
  for that origin under the two rules above, so a value filled for the first
  origin never goes along. A hop to the same origin is sent as before while it
  stays in scope. A name a hop left as typed is in the same border note.

**Upgrading:** variables that filled before now need a scope include rule or a
`[target]` table.

Each member of a Recast group is filled for its own target. A hook's
`{{name}}` needs the hook's `host` filter (see Hooks), which names the host.

**Hooks are the exception to "in-scope hosts only".** A `{{name}}` inside a
hook value is filled from every table, `[vars]` included, for any request
the hook runs on: naming the host in the hook's `host` filter is your
permission to send that value there, the same as a `[target]` table, even
when that host or path is outside your scope. Only the request's own
`{{name}}`s follow the scope rule. If a hook should send a token only while
the target is in scope, do not put the token in the hook; put `{{name}}` in
the request instead.

```toml
# A token that may only ever reach the API, in scope or not:
[target."https://api.example.com"]
token = "eyJ…"
```

`Authorization: Bearer {{token}}` then goes out filled to
`https://api.example.com` and as typed (`{{token}}`) anywhere else.

**Precedence**, narrowest first: project · target, global · target, project,
global. Variables… (palette, Space ▸ App) lists the ones that apply to the
focused request with their scope, marks a shadowed one and marks `[vars]`
ones `scope only` and `[target]` ones `this origin`. With no include rule in
the scope its first line says `No include rule in scope yet, so [vars] fill
nowhere. Add one in Scope, or use a [target] table.`

**Names** start with a letter or `_` and hold letters, digits, `_`, `-` and
`.`. Names starting with `target.`, `payload.` or `oast.` are HEXE's own (the
target's host, port and so on, a check's payload, and a check's Oracle
payload) and are refused. A value may not
hold a line break where it lands in a request head.

**Limits:** a file is at most 256 KiB, 1024 variables, 64 KiB a value. A file
that does not parse is reported with its line and column and that scope
starts empty; HEXE then never rewrites it: fix it and press `[ Reload ]` in
Variables…, which re-reads both files.

Set variable (`Selection ▸ Set variable…` in an editor's menu) writes the
project file. HEXE writes the files atomically and owner-only (`0600`).
**Values are plain text** on disk, like the history database and Recast's
tabs: a token or cookie kept as a variable is readable by anyone who can read
the file. Do not commit `variables.toml` with a project or share it, and do
not use it as a home for credentials the tool runner needs (those belong in
the keychain, `credentials.toml` references only).

## Identities (`identities.toml`)

Who **Replay as…** can send a request as. `New identity from this request…`
and *Save login as…* in the menu of HEXE's browser write the file for you; it
is in the project directory only.

```toml
[[identity]]
name = "user"
origins = ["https://shop.example"]   # exact: scheme, host and port
# hosts = ["shop.internal"]          # only if made with a Host that is not the origin's
remove_headers = ["X-Admin"]         # besides the request's own session

[identity.headers]
Authorization = "Bearer eyJ..."

[identity.cookies]
session = "u-..."
cart = "c-..."

[identity.cookie_paths]        # optional; a cookie not listed goes to every path
cart = "/shop"
```

A cookie with a path goes only to requests under it (`/shop`, `/shop/x`, not
`/shopping`), never to a path with `..` in it. Elsewhere the request's own
cookie of that name is taken out and none is put in. HEXE before 2026-12-31
does not load a file that has `cookie_paths`.

An identity is sent to its `origins` and nowhere else, and only in a request
whose `Host` is the origin's own or one of its `hosts`. Values are sent as they
are: a `{{variable}}` in one is refused. `logged out` is built
in: it removes the session and sets nothing. The file is written atomically
and owner-only (`0600`). It is **not encrypted**: like variables, its values are
plain text, so do not commit or share it. No export of HEXE's contains it, but a
copy of the project folder does. A file that does not load is reported by line number,
never by its text, and HEXE does not write over it: fix it, then restart. At
most 64 identities, 16 KiB a value.

Before an identity is put on, the request's own session is taken out, and what
HEXE leaves in it is listed (`Kept from the original: …`). HEXE lists what it
recognises: a session in an unusual place can stay without being on the list, and
its value can then be read in the preview. The request shown is the reference;
read it before you send, and name what should go under `remove_headers` or
`remove_cookies`.

## Hooks (`hooks.toml`)

A hook runs on traffic without being asked each time. A **pre-send** hook
changes a request just before it goes out (add a header, drop one, a regex
replace); a **post-receive** hook looks at each recorded exchange and raises
a flag when a regex matches. Hooks are ordered, can be turned on and off,
and live in plain TOML, in two optional files:

- `hooks.toml` next to `config.toml`: yours, for every project (**global**);
- `hooks.toml` in the project directory: this engagement's (**project**).

```toml
[[hook]]
id = "pentest-header"          # letters, digits, _ - . ; unique in the file
on = "pre-send"                # or "post-receive"
enabled = true                 # default true
host = "api.example.com"       # optional: one host, or "*.example.com"
tools = ["recast", "scanner"]  # optional: which traffic; default all
set_header = { name = "X-Pentest", value = "alice" }

[[hook]]
id = "no-xff"
on = "pre-send"
remove_header = "X-Forwarded-For"

[[hook]]
id = "swap-env"
on = "pre-send"
replace = { pattern = "(?i)/v1/", with = "/v2/", fix_length = false }

[[hook]]
id = "stack-trace"
on = "post-receive"
match = "(?i)traceback|stack trace"
in = "response"                # or "request"; default response
finding = { title = "Stack trace in response", severity = "low" }
```

**Actions.** A pre-send hook has exactly one of `set_header` (sets the first
header of that name, added at the end of the head when absent),
`remove_header` (every header of that name) or `replace` (a regex over the
whole request, every match; `$1` and `${name}` in `with` expand, `$$` is a
`$`; a `replace` that would grow the request by more than 1 MiB is skipped
and reported). A `replace` may name the part it runs on with `in`:
`"request"` (the default, the whole request), `"first-line"`, `"headers"` or
`"body"`; with `literal = true` the pattern is plain text and `with` is copied
as written (no `$1`). `fix_length` says whether `Content-Length` is updated
to the new body length; it defaults to `true` for `in = "body"` and `false`
otherwise. A body `replace` is skipped, and the skip named, when the body is
chunked, compressed (`Content-Encoding`) or was too large to hold in memory:
its bytes there are not the body the rule means. A post-receive hook has `match` and, optionally, `in` and
`finding` (`severity`: `none`, `info`, `low`, `medium`, `high`, `critical`;
without `finding` the flag is titled `Hook <id> matched`, severity `info`).
Regexes are Rust `regex` syntax over bytes, at most 4 KiB, size-limited when
compiled, and may not match the empty string.

**Filters.** `host` limits a hook to requests to that host: the host HEXE
connects to, never the request's `Host` header (`*.example.com` is its
subdomains, not `example.com` itself). `tools` names the traffic by
its Logger source: `proxy`, `recast`, `ritual`, `scanner`, `apprentice`,
`extension`. A pre-send hook with `in_scope = true` runs only on requests in
the project scope (read strictly: with no include rule nothing is in scope).
`name` is an optional display title (Settings lists it beside the id).

**Order.** Hooks run in file order, the global file's first, then the
project's; each sees what the one before it made.

**Where they run.**

| | pre-send | post-receive |
|---|---|---|
| Recast (a cast, each followed redirect hop, group casts) | yes, as `recast` | yes |
| Scanner (Quick Cast, insertion scans) | yes, as `scanner`; the scope check sees the hooked request, so a hook that moves the path out of scope gets nothing sent | yes |
| Proxied traffic | yes, as `proxy`, **only** for a hook whose `tools` names `proxy` (see Match and replace) | yes, as `proxy` |
| Ritual | no (its own sender; a later item) | yes |
| The Apprentice's sends | **never** (it gets no variables either) | yes |

A pre-send hook runs after `{{variables}}` are filled in, exactly once per
request sent: a followed redirect hop is built from the request before its
hooks and hooked again by its own send, and the scope check of a hop you
follow by hand sees the hop with its hooks applied. Recast keeps showing the
request as you wrote it (the request border says `hook <id> applied on
cast`, or `hook <id> + {{variables}} applied on cast` when both changed it);
the attempt and the Logger row hold the bytes sent.

A token for one API, from a variable, only ever sent to that API:

```toml
# variables.toml (see Variables) holds:  [vars]  api_token = "eyJ..."
[[hook]]
id = "api-token"
on = "pre-send"
host = "api.example.com"       # required for a {{variable}} in a value
tools = ["recast", "scanner"]
set_header = { name = "Authorization", value = "Bearer {{api_token}}" }
```

**Flags.** A post-receive hook never writes a finding by itself: a flag is
not a finding until you promote it. Each match appears in the Extensions
tab's activity log as `<hook> · <severity> · <title> · #<row>` (and as a short
toast when no other toast is showing). Flags you have not seen yet are counted
as a muted `flags N` on the Extensions tab (the navigation menu's Extensions
row in the lens shell) and in the Hooks menu's title, until you open
Extensions. Under a flood (a big scan, a Ritual attack) flags that find no
room on their way to the screen are counted, never dropped silently: the log
heading then says `N flags not shown`. Today `Go to id…` with the row number
is the only way from a flag to its exchange. Only the first 1 MiB of each
message is searched, one flag per hook per exchange, at its first match.

**Header safety.** A `set_header` name or value with a line break is refused
when the file loads. A `{{name}}` user variable (see Variables) in a value is
filled in **only for a hook with a `host` filter**, so a token is never added
to a request to a host you did not name; a hook without `host` that uses one
is refused at load (`{{target.host}}` and the like are fine anywhere). For a
hook with `host`, the value is filled from every variables table, `[vars]`
included, on every request the hook matches, in scope or not: the `host`
filter is your permission for that host (see Variables, "Hooks are the
exception"). A
value that a variable would give a line break skips that hook for that
request (a warning says so); it is never sent. A redirect followed by hand
to another host never carries the headers a `host`-filtered hook set for
the first host. `replace` is not checked this way: its `with`
(and a `$1` copied from the request) may hold line breaks, so it can add
headers, split a request or break its framing; that is up to you.

**Loading.** Unknown keys are refused; a file is at most 256 KiB and 256
hooks. A file with one bad hook loads **none** of its hooks (a half-loaded
file would run another chain than the one you wrote) and the warning names
every bad hook with its line. HEXE then never rewrites that file: fix it and
choose `Reload hooks`.

**Toggling.** `Hooks…` (palette, Space ▸ App) lists every hook in run order
with a check mark; Enter or a click turns one on or off and the menu stays
open on that row. The change applies at once and is written back to its file
by changing only that hook's `enabled` value (comments, order and everything
else are kept). `Reload hooks` re-reads both files after you edit them.

### Match and replace (proxy rules)

A pre-send hook whose `tools` names `proxy` is a **proxy rule**: the proxy
runs it on each request it forwards, so a browser's traffic can be rewritten
on the way (a header added or dropped, a token swapped, a path changed). A
hook without `tools`, or with a `tools` list that does not name `proxy`,
never touches proxied traffic (so a Recast header does not leak into the
browser's requests). There is no second rule format: Settings › Proxy ›
`Match and replace` writes `[[hook]]` tables into `hooks.toml`.

```toml
[[hook]]
id = "swap-role"
name = "Swap role"
on = "pre-send"
tools = ["proxy"]
in_scope = true
replace = { in = "body", pattern = "\"role\":\"user\"", with = "\"role\":\"admin\"", literal = true }
```

- **When.** Rules run on the buffered request **before** the scope check and
  before the intercept hold, so a held request already shows what the rules
  made (its title says `rule <id> applied`), and what you edit and forward
  is what is sent. A rule that moves a path out of scope is judged on the
  rewritten request.
- **What history keeps.** The row's request is the request **as sent**;
  the bytes the client sent are kept beside it. A rewritten row shows `⇄` in
  the list, and above its request `⇄ rewritten by <ids> · [ show original ]`;
  `traffic.show_original` (palette: Show original) switches between the two.
- **Length.** A proxy rule that changes the body updates `Content-Length`
  (`fix_length` defaults to true for every proxy rule, and for `in = "body"`
  hooks of other tools), with the same code as an edited intercept; a rule
  that changes only the head leaves the client's length as it came.
- **Bodies a rule never touches.** A chunked (`Transfer-Encoding`),
  compressed (`Content-Encoding`) or streamed (past the in-memory limit)
  body is not searched: an `in = "body"` rule is skipped, an
  `in = "request"` rule searches the head only (skipped, named, when only
  the body matched). On a streamed request a rule that would change
  `Content-Length` or `Transfer-Encoding` is skipped (the body goes on with
  the client's framing). The rules together may scan and copy at most
  512 MiB per request; past it the rest are skipped, named.
- **A project's rules wait for your consent.** Rules in a project's
  `hooks.toml` (any `[[hook]]` naming `proxy`) rewrite nothing until you
  allow them **on this machine**: when the project opens, a dialog lists
  the ones that are on (`Allow` / `Not now`, Not now the default); until
  then Settings › Proxy marks them `waiting for consent` and the chip reads
  `M&R n · k waiting`. `proxy.rules.allow_project` asks again. The answer is
  kept outside the project in `<data dir>/trust/consent.toml` (0600), bound
  to the project's id, its folder (path and identity) and each rule's
  content: a copied, received or re-created project, or a rule whose
  content changed, asks again (turning a rule on or off does not). Rules
  you write in Settings on this machine are allowed as written; your own
  global `hooks.toml` never asks.
- **Requests only.** Response rules are a later phase.
- **Shipped rule.** `no-gzip` (remove `Accept-Encoding`, so responses come
  back readable and body rules can match) ships **off**. Turning it on in
  Settings writes it, enabled, into the project's `hooks.toml` (the global one
  when no project is open); turning it off again keeps it there, off.
- **On screen.** While any proxy rule is on, the top bar shows `M&R n` in
  the warning colour; a click opens the rules. `proxy.rules.pause_all`
  stops every rule for this session without writing a file.
- **Where new rules go.** Settings writes new rules into the project file by
  default (its File choice offers global); an edit stays in the rule's file.
  Comments and the order of other hooks are kept.

### Script hooks

A post-receive hook can run a small [Rhai](https://rhai.rs) script instead
of a `match`: the script looks at the exchange and returns its own findings.
(The engine is Rhai, the same sandboxed engine plugin scripts use; Lua and
WASM were weighed and not chosen, see `docs/EXTENSIONS.md`.)

```toml
[[hook]]
id = "debug-page"
on = "post-receive"
script = "flag-debug.rhai"     # scripts/flag-debug.rhai, next to this file
# host = "app.example.com"     # optional, as for any hook
# tools = ["proxy"]            # optional, as for any hook
```

`scripts/flag-debug.rhai`, complete:

```rust
// Flags a page that says debug mode is on, at the exact bytes.
fn post_receive(ex) {
    if ex.response == () { return []; }          // no response recorded
    if ex.response.status != 200 { return []; }
    // A byte offset in the raw response (spans count bytes, not characters).
    let at = find_bytes(ex.response.raw, "DEBUG=true");
    if at < 0 { return []; }
    [finding("Debug mode on at " + ex.url, "medium", "response", at, at + 10)]
}
```

Each finding becomes a flag of the recorded row, exactly like a `match`
hook's (a flag is a lead, not a finding until you promote it): the Extensions activity log (`debug-page · Medium · Debug mode on … ·
#<row>`), the `flags N` chip, the toast. Toggling, order, `host` and `tools`
work as for any hook; the Hooks menu row reads `debug-page · post-receive ·
script flag-debug.rhai`.

**Where scripts come from.** Only from a `scripts/` folder next to the
`hooks.toml` that names them: for the global file,
`~/.config/hexe/hooks.toml`, that is `~/.config/hexe/scripts/` (on Linux;
the config directory of [Location](#location) elsewhere); for a project's,
`<project>/scripts/`. The name is relative and ends in
`.rhai` (`checks/x.rhai` is fine); an absolute path, `..`, a symlink that
leads out of the folder, a symlinked `scripts/` folder, a file over 64 KiB,
a missing file, a script that does not compile, or one without
`fn post_receive(ex)` is a load error of that hook, named with its line (a
compile error also names the script's own line). As for any bad hook, the
whole file then loads none of its hooks and is never rewritten. Scripts are
compiled when the file loads: after editing one, choose `Reload hooks`. Only
the function runs; top-level statements in the file do not.

**When it runs.** On every recorded exchange its filters pass, **if** the
host is in the project scope (read strictly: an empty scope has nothing in
it), or the hook names that host with `host`. So a script without `host`
cannot read traffic of a site you did not put in scope, and one with `host`
reads only the site you named. Scripts run one after another in a
background thread of their own, never on the path that records traffic:
up to 64 exchanges (16 MiB) wait their turn; when a burst brings more, the
exchanges that do not fit are not scripted, counted, and the Hooks menu
says `N exchanges skipped this session · script hooks were busy` and `no
script saw them, so flags may be missing` (a warning says so too). Pre-send scripts are not
built yet (a `script` on a `pre-send` hook is refused at load).

**The API (version 1).** `post_receive(ex)` gets one map:

| key | type | what |
|---|---|---|
| `ex.api` | int | the API version, `1` |
| `ex.row` | int | the history row id |
| `ex.tool` | string | who sent it: `proxy`, `recast`, `ritual`, `scanner`, `apprentice`, `extension` |
| `ex.scheme`, `ex.host`, `ex.port` | string, string, int | where it went (the connection, not the `Host` header) |
| `ex.url` | string | `scheme://host:port` + the request-target |
| `ex.request` | message | the request |
| `ex.response` | message or `()` | the response; `()` when none was recorded |
| `ex.vars` | map string → string | your variables for this host, **only** when the hook has a `host` filter (else empty), so a token is never handed to a script looking at the wrong site; never `target.*`, `payload.*` or `oast.*`; at most 256 KiB |

A message map has:

| key | type | what |
|---|---|---|
| `method`, `path`, `target` | string | request only: the method, the path without its query, the request-target as written |
| `status` | int | response only: the status code |
| `headers` | map string → string | lowercase name → the first value of that name |
| `body` | string | the body as text (bytes that are not UTF-8 become `�`) |
| `raw` | blob | the message's raw bytes (byte offsets for a span count in these) |
| `len` | int | the whole message's length in bytes |
| `truncated` | bool | `raw` and `body` hold only the first 256 KiB |

Helper functions (plugin scripts have them too):

| function | returns |
|---|---|
| `header(msg, name)` or `msg.header(name)` | the first value of header `name` (any case), or `()` |
| `finding(title, severity)` | a finding: `#{ title, severity }` |
| `finding(title, severity, side, start, end)` | a finding with a byte range of `"request"` or `"response"` (`raw` offsets, end exclusive) |
| `find_bytes(blob, text)` | the byte offset of `text` in a blob (a message's `raw`), or `-1` |

(Rhai's own string functions count characters, not bytes: take a span's
offsets from `raw`, e.g. with `find_bytes`.)

`post_receive` returns `()` (Rhai's "nothing": no finding), one finding,
or an array of them. A
finding map may also be written by hand: `#{ title: "…", severity: "low",
side: "response", start: 10, end: 20 }`. `severity` is `none`, `info`,
`low`, `medium`, `high` or `critical` (anything else is `info`); a title is
1 to 200 characters (control characters become spaces); a span that does
not fit the message is dropped, the finding kept; without `side` it is the
response (the request when there is none).

**Limits and what scripts cannot do.** Each call gets 500,000 operations
and 250 ms of processor time (waiting for a busy machine does not count),
strings up to 2 MiB, arrays and blobs up to 540,672 items,
maps up to 10,000 entries, 32 levels of calls; at most 32 findings are kept
per call (the rest are dropped and said once per hook per session, `script
returned N findings · first 32 kept`; `Reload hooks` says it again). A script has **no** file, network, process or environment access,
cannot `import` modules or `eval` code, cannot wait (`sleep` is an error),
and `print`/`debug` do nothing. It sees only the exchange it was given:
no other row, no other host's traffic, and no graph yet (the entity graph's
reads are asynchronous; a bounded read for scripts is the next step).

**When a script fails.** An error, a budget overrun or a panic skips that
hook for that exchange and is reported, never silent: `script failed ·
<reason>` goes to the Extensions activity log under the hook and to a
warning toast (`Hook <hook> · script failed · <reason>`, when no other toast
is showing), and the Hooks menu shows `! 1 fault · <reason>` under the row.
After 3 faults in a session the hook stops (`script stopped after 3 faults ·
<reason>`, always announced; `stopped` on its row, which keeps its check
mark, and under it `! stopped · choose "Reload hooks" below to retry`).
The count is per session and nothing is saved: `Reload hooks` compiles the
script again and starts the count at 0.

## Hot reload

hexe watches the config directory while it runs. Saving any of the three
files re-loads all of them about 200 ms after the last write. Editors that
save by writing a temp file and renaming it over the original (vim, many
IDEs) work. So does creating the directory after hexe started, deleting and
recreating it, or a config directory that is a symlink. One exception: if
`config.toml` itself is a symlink to a file in another directory (a dotfiles
checkout, say), edits made through the target path are not seen. Save through
the link, or symlink the whole directory instead.

If the new files don't load, the error is reported and **the last good config
stays active**. Nothing is applied partially. Fix the file and save again.

Settings that only matter at startup (`[proxy] listen`,
`intercept_on_start`, `[startup] mode`, `[logging] level`) take effect on
the next start.

## The Settings tool

The last tab, Settings (palette: *Go to Settings*, *Open settings for this
tool*), edits `config.toml` in place, one key at a time
(`docs/ux/settings.md`). Each committed change (a toggle, a chip, `Enter` in
a field, a reset, a run of `→` steps 300 ms after the last one) is one
write, and the file stays the source of truth:

- **Only the edited key's bytes change.** A replaced value keeps the
  `# comment` after it and the comment lines above it; a removed key takes
  only its own line; a new key goes at the end of its table, or under a new
  `[table]` header at the end of the file. Keys in inline tables and dotted
  keys are edited where they are. Reset to default *removes* the key:
  Settings never writes a default value.
- **Same validation as load.** The changed file is run through the loader
  first, and written only if it loads with no error and no warning it did
  not have before. The message under a refused value is the loader's own.
- **An edit made outside hexe is never overwritten.** Each write checks
  that the key still holds what Settings showed; if vim changed it
  meanwhile, nothing is written (`Not saved · config.toml changed
  meanwhile`). Changes to other keys are kept.
- Writes run off the UI thread on one queue shared with the Render view's
  *Save … as default*, replace the file atomically (permissions kept; a
  `config.toml` symlink stays a link; a file without write permission,
  such as `chmod 444`, also behind a symlink, is never rewritten:
  `Not saved · config.toml is read-only`) and are followed by an explicit
  reload, so they apply even when the watcher cannot see the file. A file
  that does not parse is never rewritten: Settings then shows the last good
  values read-only with the error. One residual race remains: an outside
  write in the few milliseconds between Settings' read and its rename is
  lost, as with any two editors.
- Values that weaken a security property ask first, with Cancel as the
  default: a non-loopback `[proxy] listen`, turning `upstream_tls_verify`
  off after it was set to `true` (off is the default; turning it on never
  asks),
  `[oracle] accept_invalid_certs = true`, a plain `http://`
  `server_url` to another machine, `[render] allow_tmux_passthrough = true`.
- Settings › Keymap edits `keymap.toml` the same way (J2,
  [`KEYBINDINGS.md`](KEYBINDINGS.md#rebinding-in-settings--keymap)): one
  entry per write, the loader's dry run (a key conflict in one context is a
  new warning, so it is refused unless the other action is unbound in the
  same write), atomic, undoable, and reloaded at once.
- `[oracle] token` is masked; `v` shows it for 30 s. `Ctrl+Z` undoes
  the last Settings change of the session (50 kept, memory only); an undo
  whose guard is cancelled stays on the stack, and one that can no longer
  apply (re-adding an unknown key) says why and is dropped.
- `[wordlists]` is edited as a map (L3): one row per entry with its path
  status (`✓`, `! not found`, `! not a file`), `Enter` edits the path,
  `Del` removes the entry, `+ add wordlist` asks for a name (`a-z 0-9 _
  -`, not one that exists) and then a path; the footer names the actions
  that use the selected list (`used by http.ffuf.common`). Each change is
  one write, like any other key.
- In this release `[editors]`, `[tools.*]`, `[[actions]]`, the project
  layer and `keymap.toml` are listed read-only; edit them in the file
  (`Ctrl+E` copies its path).

## `config.toml` reference

### `[ui]`

| Key | Default | Meaning |
|---|---|---|
| `key_labels` | `"physical"` | How chords are labelled in the palette, help and menus. `"physical"` shows shifted punctuation as the US key you press (`Ctrl+Shift+.`); `"full"` is an alias. `"produced"` shows the character the chord produces (`Ctrl+>`), which suits non-US layouts. `keymap.toml` always uses its own canonical spelling. |
| `theme` | `"auto"` | `"auto"` picks `graphite` or `graphite-light` from the terminal's background colour (asked with an OSC 11 query after the first frame; without an answer `$COLORFGBG`, then dark). `"graphite"`, `"graphite-light"`, `"nightshade"` (violet-cast graphite, same ember accent), `"high-contrast"` and `"high-contrast-light"` force a built-in palette; `"dark"` and `"light"` are aliases of `"graphite"` and `"graphite-light"`. `"ansi"` uses the terminal's own 16 colours (the dark or light column by background), for `TERM=linux`, serial consoles and custom terminal schemes. `inherits` in `theme.toml` takes precedence. Any other value is a warning and means `"auto"`. |
| `color` | `"auto"` | Colour depth. `"auto"`: `NO_COLOR` set to a non-empty value gives `"none"` (`NO_COLOR=` is ignored, per no-color.org), `COLORTERM=truecolor` or `24bit` gives `"truecolor"`, a `TERM` containing `256color` gives `"256"`, anything else `"16"`. `"truecolor"`, `"256"` and `"16"` force a depth; `"16"` uses the classic SGR codes (30–37, 90–97) that every 16-colour terminal and the Linux console understand (`256` and `16` may be written as numbers). `"none"` draws no colour at all: focus, selection, the active tab, search hits and toasts are told apart by bold, underline, reverse video, the `▸` marker and glyphs. An explicit value wins over `NO_COLOR`. |
| `accent` | `"default"` | The accent ("primary colour": focus, the active tool, palette matches; `docs/ux/theme.md` §6.7). `"default"` is the palette's own: ember orange on the dark palettes, plum on the light ones. `"ember"`, `"plum"`, `"berry"`, `"indigo"`, `"teal"` and `"moss"` are presets with a value for dark and one for light palettes, each readable in every built-in palette. A `"#rrggbb"` colour keeps its hue; HEXE adjusts its lightness per palette until it reads (≥ 4.5:1 on the background and surfaces, ≥ 3:1 on the selection) and the colours card shows the adjusted value. In 256 colours the nearest index that still reads is used; in 16 colours and `"none"` the terminal's own colours are used (the palette's mapping is kept). A colour close to a status colour (danger, warn, ok, info) is used with a warning. An explicit `accent` / `border_focus` in `theme.toml` (or its `[palette] orange`) wins over this key. Any other value is a warning and means `"default"`. Applies at once on reload and from Settings › Display, the first start's *Your colours* card and the palette's *Choose your colours* (`theme.choose`). |
| `shell` | `"lens"` | Which shell (screen chrome) hexe draws (`docs/ux/shell.md`). `"lens"` (the default): no tool tab bar or sub-tab strips; a context line per column (lens, views, filter, chips, count), frameless panes (each pane is a header rule plus its content, the focused pane's rule is `━` with `▸ Title`), side-by-side panes split by one `│` that is also the drag handle for resizing (a stacked split is resized by dragging the lower pane's rule), a rail of lenses and a bench from 150 columns, the peek, the Space menu, and the focused editor's line, column and caveat in the status line (an unfocused pane with a caveat shows `!` after its title). `"classic"`: framed panes, the tool tab bar and sub-tab strips (the earlier default); still fully supported, with the same tools, keys and menus. Any other value is a warning and means `"lens"`. Applies at once on reload and from Settings › Display › Shell. **Upgrading:** a config without this key now gets the lens shell; on the first start under the new default hexe says so once (a dialog with `[ Keep lens ]` and `[ Use classic ]`, which writes `shell = "classic"` here). That it was shown is remembered in the machine-local `<state dir>/tutorial.toml` (`shell_default_noted`), not here; a new user, a config that sets the key, `--temp` and the example project never see it. |
| `glyphs` | `"auto"` | Which glyphs the lens shell draws (`docs/ux/shell.md` L15). `"unicode"`: the Traffic list's size bars in eighths (`▏▎▍▌▋▊▉█`, 4 cells = 32 steps) and the minimap's `▀` cells. `"plain"`: ASCII fallbacks — a bar is one `#` per started cell, the dashed rule `┄` is `-`, and the minimap is not drawn (its path cells go back to the Path column). `"auto"`: plain on the Linux console (`TERM=linux`) or when the locale (`LC_ALL`, then `LC_CTYPE`, then `LANG`, the first one set) is not UTF-8; Unicode otherwise (also when no locale is set). Any other value is a warning and means `"auto"`. Applies at once on reload and from Settings › Display. The classic shell draws none of these glyphs. |
| `dim_unfocused` | `true` | Lens shell: draws the panes that do not have focus **one step muted** (playtest K5, `docs/ux/shell.md` L6): their body text is drawn in `text_muted` instead of `text`, and the text of their selected row in `text_muted` where that keeps 4.5:1 on the band, else in `selection_fg` (batch 3 fix round); the selected row keeps its band and its `▸`, and status, severity, syntax and scope colours are left as they are. The focused pane keeps full contrast, its `━` rule and its accent title. Only in truecolor and 256 colours: in 16 colours and with `color = "none"` nothing is dimmed and the cue is the rule's weight, the `▸` and the bold title, as before. `false` draws every pane at full contrast. Applies at once on reload and from Settings › Display ("Dim unfocused panes"). |
| `menu_icons` | `true` | Draws a small icon before the common rows of context menus (playtest K6, `docs/ux/interaction.md` §8.1): copy `□`, paste `▣`, send to another tool `↦`, save or export `↓`, delete or clear `−`, filter or search `≡`, open `↗`, add to scope `●`, exclude from scope `×`, run or scan `↻`. One cell each, in one column, so labels stay aligned; rows without an icon leave the column blank, and a menu with no icon at all has no column. With `[ui] glyphs = "plain"` the icons are ASCII (`=` `"` `>` `v` `-` `%` `^` `*` `x` `~`). `false` draws menus without the column (two cells narrower). Applies at once on reload and from Settings › Display. |
| `tree_watch` | `false` | The **live tree watch** (`docs/arch/semantic-tree.md` §11 "Local watch"): HEXE listens on a local Unix socket, `$XDG_RUNTIME_DIR/hexe/tree-<pid>.sock` (without `XDG_RUNTIME_DIR`: `~/.local/state/hexe/`), and `hexe ui snapshot`, `hexe ui watch` and `hexe ui focus` (`--pid N`, `--redact`, `watch --since <seconds>`) print the window's semantic tree in the tree snapshot format, its focus path, the view and size, and a stream of what happens: focus changes, each action run (its id, key / mouse / palette, the node it ran on), view switches, overlays opening and closing, toasts. **Read-only**: no request acts, sends traffic or changes scope. **It shows whatever is on screen**, captured traffic too (a target's text, marked `«…»`); `--redact` replaces a target's text (and an entity's host or path) with its length in bytes, `‹12 bytes›`. Local only (no TCP): the directory is 0700, the socket 0600, and a peer of another uid is refused (`SO_PEERCRED`). The status bar says `Tree watch on` (narrow: `Watched`) while it listens. The socket is removed on exit and by the panic hook. Linux only. Applies at once on reload and from Settings › Display ("Tree watch (local)"). |
| `shell` | `"lens"` | Which shell (screen chrome) hexe draws (`docs/ux/shell.md`). `"lens"` (the only shell): no tool tab bar or sub-tab strips; a context line per column (lens, views, filter, chips, count), frameless panes (each pane is a header rule plus its content, the focused pane's rule is `━` with `▸ Title`), side-by-side panes split by one `│` that is also the drag handle for resizing (a stacked split is resized by dragging the lower pane's rule), a rail of lenses and a bench from 150 columns, the peek, the Space menu, and the focused editor's line, column and caveat in the status line (an unfocused pane with a caveat shows `!` after its title). `"classic"` names the classic shell, removed in ST0: an old config with it still loads, without a warning, hexe draws lens and says `classic shell removed · using lens` once at start (a toast, never an error). Any other value is a warning and means `"lens"`. The key is not in `config.default.toml` or Settings any more. |
| `shell` | `"lens"` | Which shell (screen chrome) hexe draws (`docs/ux/shell.md`). `"lens"` (the only shell): no tool tab bar or sub-tab strips; a context line per column (lens, views, filter, chips, count), frameless panes (each pane is a header rule plus its content, the focused pane's rule is `━` with `▸ Title`), side-by-side panes split by one `│` that is also the drag handle for resizing (a stacked split is resized by dragging the lower pane's rule), a rail of lenses and a bench from 150 columns, the peek, the Space menu, and the focused editor's line, column and caveat in the status line (an unfocused pane with a caveat shows `!` after its title). `"classic"` names the classic shell, removed in ST0: an old config with it still loads, without a warning, hexe draws lens and says `classic shell removed · using lens` once at start (a toast, never an error). Any other value is a warning and means `"lens"`. The key is not in `config.default.toml` or Settings any more; Settings › Display never lists it as an unknown key (either value; QA-2770). |
| `glyphs` | `"auto"` | Which glyphs the lens shell draws (`docs/ux/shell.md` L15). `"unicode"`: the Traffic list's size bars in eighths (`▏▎▍▌▋▊▉█`, 4 cells = 32 steps) and the minimap's `▀` cells. `"plain"`: ASCII fallbacks — a bar is one `#` per started cell, the dashed rule `┄` is `-`, and the minimap is not drawn (its path cells go back to the Path column). `"auto"`: plain on the Linux console (`TERM=linux`) or when the locale (`LC_ALL`, then `LC_CTYPE`, then `LANG`, the first one set) is not UTF-8; Unicode otherwise (also when no locale is set). Any other value is a warning and means `"auto"`. Applies at once on reload and from Settings › Display. |
| `terminal` | `"auto"` | The terminal hexe runs in (Q9, `docs/ux/onboarding.md` §6): `"auto"`, `"kitty"`, `"wezterm"`, `"ghostty"`, `"alacritty"`, `"foot"`, `"iterm2"`, `"terminal-app"`, `"windows-terminal"`, `"gnome"`, `"konsole"`, `"xterm"`, `"linux-console"` or `"other"`. `"auto"` detects it from plain environment reads only (`TERM`, `TERM_PROGRAM`, `LC_TERMINAL`, `KITTY_WINDOW_ID`, `WT_SESSION`, `VTE_VERSION`, `KONSOLE_VERSION`, `XTERM_VERSION`; no terminal query). The terminal's profile sets **defaults and hints only**: which of an action's keys is shown first (help, palette, hints), and what `"auto"` means for `color`, `glyphs` and `[render] protocol` (a chosen terminal's colour depth and glyphs replace detection; a detected one's depth only fills in where `COLORTERM`/`TERM` say nothing, and never inside a multiplexer; WezTerm and iTerm2 suggest iTerm2 pictures). It never changes the keymap, what hexe sends or scope. Precedence: an explicit `color`/`glyphs`/`protocol` (or a keymap chord) beats the profile, a chosen terminal beats detection, and the kitty keyboard protocol and kitty/Sixel pictures are still only used when the terminal confirms them at startup (choosing kitty on a terminal that did not answer keeps the alternate keys first, and says so once). Set by the first start's *Your terminal* step or the palette's *Choose your terminal* (`terminal.choose`). Any other value is a warning and means `"auto"`. Applies at once on reload and from Settings › Display. |
| `multiplexer` | `"auto"` | The multiplexer hexe runs under: `"auto"` (detected from `TMUX`, `ZELLIJ`, `STY` and a `TERM` starting with `tmux` or `screen`), `"none"`, `"tmux"`, `"zellij"` or `"screen"`. The keys it takes before hexe sees them are shown after an action's other keys and marked with its name: zellij's default `Ctrl+G P T N H S O Q` (also `Ctrl+Shift+` those letters without the kitty protocol), tmux's `Ctrl+B` and screen's `Ctrl+A` prefix. Help notes it. Any other value is a warning and means `"auto"`. Applies at once. |
| `brief_fold_headers` | `"User-Agent, Accept*, Connection, Proxy-Connection, Content-Length, Date, Server, Sec-*"` | The headers the lens shell's **brief view** (`docs/ux/shell.md` L8: the Traffic peek, and `brief` in an opened exchange or Recast's request) folds into its one `+N name · name · …` line. A comma-separated string or an array of strings; header names are matched without regard to case and a `*` at the end matches by prefix (`Accept*` folds `Accept`, `Accept-Encoding`, `Accept-Language`). An empty string folds nothing. An entry that is not a header name (a space, a colon, a `*` that is not at the end), more than 256 entries or one over 128 characters is a warning and the whole default is used. The brief view is read-only and never changes a byte: `raw` shows every header, and a copy of the brief takes the raw bytes it shows. Applies at once on reload and from Settings › Display (written as a comma-separated string). |
| `traffic_layout` | `"auto"` | Where Traffic (Traffic › proxy and Traffic › all) shows the selected exchange beside its list (playtest E3, `docs/ux/proxy-history.md` §14). `"auto"`: list │ exchange from 100 columns, except that from 100 to 149 columns the pair goes under the list while Traffic's page (its filters, §19) is on the left bar; under 100 the list alone, and the peek (`v`) opens under it (the behaviour before this key). `"side"`: list │ exchange at every width (under 100 the two get about half each). `"bottom"`: the list on top and the request │ response pair under it (stacked under 80 columns), focusable like the exchange column. An opened exchange (`Enter`) is the same in every layout. In every layout, where the request would stand above the response and the two have fewer than 24 rows together, one of them is shown at a time with a `Request  Response` switch in its header (`message.switch`). Drag the divider between list and exchange (the `│`, or the pair's or the peek's top rule) or use Resize panes to size it; the size is kept in `[layout.proxy]` / `[layout.logger]` `ratio` (third number: the side-by-side list share, fourth: the stacked list share). Set from the palette (*Traffic layout: …*, no default key), which writes this key, or Settings › Display. Any other value is a warning and means `"auto"`. Applies at once. |
| `recast_layout` | `"auto"` | How Recast shows the request and the response (playtest E3, `docs/ux/recast.md` §2.1). `"auto"`: request │ response from 80 columns of Recast area, the request above the response under 80; where they stack and the area has fewer than 24 rows, one of them at a time, with a `Request  Response` switch in the pane's header (*Switch between request and response*, `message.switch`, no default key); a cast shows the response. `"side"`: request │ response at every width. `"stacked"`: the request above the response at every width. `"single"`: one at a time at every size. Drag the divider (the `│` side by side, the response's rule stacked) or use Resize panes to size it; the share is the first number of `[layout.recast] ratio` in every layout. Set from the palette (*Recast layout: …*, no default key), by turning Recast's split (*Toggle split orientation*, or *Resize: turn the split* in Resize panes: the other fixed layout), or Settings › Display; each writes this key. Replaces `[layout.recast] orientation`, which is no longer read. Any other value is a warning and means `"auto"`. Applies at once. |
| `set_title` | `true` | Shows the open project in the terminal's window title (OSC 2): `acme · hexe`, or `hexe` without a project, hidden characters drawn as `·`. The previous title is saved on start (`CSI 22;2t`) and restored on exit, before a restart into another project, while the external editor runs, and after a crash (`CSI 23;2t`). Terminals without a title stack ignore both. `false` leaves the title alone. |
| `eyecandy` | `true` | **Eye candy** (`docs/ux/theme.md` §11): short visual effects drawn over the finished frame, visual only (no byte, row or tree node changes): a new Traffic row fades from the accent; a new Oracle hit pulses its row and the rail's Signals badge; a held request pulses the Held badges; a new finding sends one short light along the top bar's lower edge to its count (at most one every 2 seconds); a toast sweeps in and fades out; the newly focused pane's rule sweeps in; a lens switch sweeps the view in; the row Recast's tab list moved to fades from the accent; a tag just added is stamped on its row and on the exchange's line while its entry in the left panel pulses, and the rows of a tag picked there glow once (300 ms); the left panel slides and the Go to, Mode and Space menus and the small windows to type in (tags, note, rename a tag) roll when they open and close (320 and 220 ms, at 60 fps where the terminal keeps up; they take input at once, and with 16 colours or none they do not move). Each lasts at most 400 ms; a flood of traffic fades at most one row per 120 ms. The event loop draws frames (30 fps) only while an effect runs. Truecolor and 256 colours get the effects (256: their colours mapped to the nearest index); 16 colours get one step (bold for the first half), `color = "none"` none; under 60×16 none. On by default (since 0.4.1); `eyecandy = false` turns it off, and nobody's file is rewritten. Off also keeps the start sign still (since 0.4.2): the startup prompt then shows the sign at rest, as with reduced motion. A flood of traffic fades nothing (after 4 new rows without a 1 s pause, until traffic pauses), and a terminal slow to take frames (two effect frames in a row over 45 ms) gets no effects for 20 s. Applies at once on reload and from Settings › Display ("Eye candy"); the palette's *Toggle eye candy* (`ui.eyecandy.toggle`, no default key) turns it on or off for the session. |
| `reduced_motion` | `false` | Keeps eye candy off whatever `eyecandy` says. So does any of the environment variables `NO_MOTION`, `HEXE_NO_MOTION` or `REDUCED_MOTION` set to a non-empty value (read at start). Settings › Display ("Reduced motion"). |

### `[ui.bars]` (F13)

Where the entries of the shell's two bars sit (`docs/arch/semantic-tree.md` §8.2). Each
bar has three slots: the top bar `left`, `mid`, `right`; the left bar (the rail) `top`,
`mid`, `bottom`. Every entry has a default slot and order; the bar packs each slot
(left-aligned, centred, right-aligned; top, centred, bottom), so moving, hiding or adding an
entry snaps without any other setting. One table per bar, keyed by entry id; a bare string
is the slot.

```toml
[ui.bars.top]
findings = "left"                      # slot only
clock    = { hide = true }
traffic  = { slot = "right", order = 5 }

[ui.bars.left]
apprentice = { slot = "top", order = 99 }
```

| Field | Meaning |
|---|---|
| `slot` | The bar's slot names (above). |
| `order` | Integer (−32768…32767), ascending within the slot; an entry moved to another slot without an `order` packs last there (`findings = "left"` lands after held); ties keep the default order, then the id. |
| `hide` | `true` draws nothing; the entry stays in the semantic tree (`HIDDEN`) and every action it offers stays reachable from the palette and keys. |

Entries and their defaults. Top bar: `left` intercept 10, held 20, rules 30 (`M&R n`, only
while rules are on), ext 40 (only while browser extensions are loaded); `mid` traffic 10,
ram 20; `right` findings 10, project 20, clock 30. Left bar: `top` project 10, lenses 20,
bench 30; `bottom` apprentice 10. A view with its own page on the left bar (Recast's tab
list, F9) names its entries the same way (`recast-tabs = "mid"`); on that page the places
entries are left out except those placed at the bottom.

**Narrow terminals.** While a bar does not fit, entries step to shorter forms or go by
their yield rank: top bar — the RAM sparkline, the traffic sparkline, the clock, RAM, the
project, then the findings' `· N new` shortens to `+N`; intercept, held, the traffic number
and findings never go. Left bar — the blank rows, the Apprentice block folds to one row,
the Bench label, the Bench rows, the Apprentice block. On equal ranks the middle slot
yields first, then the right (bottom), then the left (top); with nothing left to yield the
middle slot collapses.

An unknown bar, entry id, slot name or field, or a value of the wrong type, is a warning in
the config-load report (`[ui.bars.top] unknown entry `x` ignored`) and that entry keeps its
default. Read at start and on reload. An entry's id in the semantic tree does not include
its slot (`#stats/findings` in any slot).

### `[editor]`

| Key | Default | Meaning |
|---|---|---|
| `mode` | `"hexe"` | How the message editor reads its keys: `"hexe"` types what you press, `"vim"` is modal (Normal, Insert, Visual). One switch for every editable message: the Recast request, a held message in Proxy, Ritual's template. `F7` in an editor flips it and writes it here. Also in Settings › Message editor. Any other value is a warning in the config-load report and means `"hexe"`. Applies on reload. |

### `[mouse]`

| Key | Default | Meaning |
|---|---|---|
| `double_click_ms` | `400` | Two clicks on the same cell within this many milliseconds are a double-click. 50 to 2000. |
| `scroll_lines` | `3` | Lines scrolled per wheel notch. 1 to 100. |
| `hover` | `true` | Slightly highlights the control under the pointer: buttons, tabs, list and table rows, palette and menu rows (theme token `hover`; underlined in 16 colours and without colour). In a context menu the hovered row is also the selected one. Needs the terminal's any-motion mouse reporting; `false` asks for none (drags still work) and ignores motion. Applies on reload. |

<a id="layout"></a>
### `[layout.<tool>]`, `[layout.<tool>.<view>]`, `[layout.shell]`

Per-tool split pane layout (resizable split panes). You do not normally write
this by hand: hexe fills it in when you resize a split with the mouse (drag the
divider) or the keyboard (`Shift+F11` / `Ctrl+F11` grow / shrink the focused
pane, `Ctrl+Shift+F11` swaps rows ⇄ columns — see
[KEYBINDINGS.md](KEYBINDINGS.md)). It is written through the same comment- and
layout-preserving editor as the rest of `config.toml`, off the UI thread.

`<tool>` is the tool's stable id: `recast`, `extensions`, `target`, `oast`,
`proxy`, `logger`, `scanner`, `findings`, `canary`, `scry`, `ritual`,
`tools` (independent of the display name).

**Per view (PL2).** Every view of a tool is saved in one write and restored at
startup, whichever view is shown. A view laid out by the shared layout tree
saves its whole tree in its own table, `[layout.<tool>.<view>]`, as
`version = 1` and `tree = "…"` (the grammar of
[`docs/ux/panels.md`](ux/panels.md) 11.1: `rows(70:cols(tasks, issues),
30:detail)`; shares left out mean the default). The old `[layout.<tool>]`
`orientation`/`ratio` pair is still read as the tool's default view and is
removed once that view's own table is written. A view with a hand-rolled layout
keeps the pair, in `[layout.<tool>]` for the default view and in
`[layout.<tool>.<view>]` otherwise. A view back at its default (Resize panes
`0` on every split) has its keys and table **removed**, never set to the
defaults. A wrong type, an unknown key, a tree naming an unknown pane, or a
table with a newer `version` is ignored (a warning or a log line; the default
stays), never a load error.

| Tool | Views (first = default) | Saved as |
|---|---|---|
| `scanner` | `main` | `tree` (`tasks`, `issues`, `detail`) |
| `canary` | `main` | `tree` (`canaries`, `forms`, `hits`, `detail`) |
| `extensions`, `tools` (an old `[layout.dashboard]` is ignored) | `main` | `tree` (pane ids from the titles) |
| `target` | `map` | `map` (the Map's tree │ card): `ratio = [tree %, card %]`. The classic Services split is gone (ST0.c): an old `[layout.target.services]` tree or a Services pair in `[layout.target]` loads without an error, is ignored (a log line) and is cleared by the next save; a `[layout.target]` ratio ending in `0` (an earlier Map save) is still read as the Map's |
| `oast` | `interactions` | `tree` |
| `ritual` | `positions`, `results` | `positions`: `tree`; `results`: `ratio = [table %, request %]` (an old four-number `[layout.ritual]` loads into both) |
| `recast`, `proxy`, `logger`, `findings`, `scry` | `main` | the pair in `[layout.<tool>]`, as before |
| `plugin-<plugin>-<view>` (a plugin's tab) | `main`, `stacked` | `tree` (`pane0` … `pane3`, the view's panes in the order it declares them) |

A **plugin's tab** saves its layout under its own key,
`[layout.plugin-<plugin>-<view>]`: the name of its keymap table (every `.` of
the plugin id written `-`; the demo plugin's view is
`[layout.plugin-hexe-demo-hosts]`). `main` is the split the view declares,
`stacked` the stack the lens shell shows it in below 100 columns; each is
written when you resize it and removed when it is back at the split the plugin
declares. The layout is read when the tab appears (when the plugin is loaded,
at any time in the session). A table whose tree does not fit the view any more
(the plugin now declares another number of panes) or that a newer hexe wrote
is ignored and the declared split is used. A table of a plugin that is not
loaded is left exactly as it is, raises no warning, and is never written to
by another tab.

`[layout.shell]` holds the left panel (the rail). `rail_hidden = true` keeps it
collapsed (`shell.rail_toggle`) across restarts; showing it again removes the
key. `rail_width` is its width in cells, one for every view, once you drag its
edge or run *Widen* / *Narrow the left panel*; *Reset the left panel's width*
removes the key. Without it the panel takes a quarter of the terminal, up to 36
cells. What is drawn stays between 22 and 60 cells and at most a third of the
terminal; the saved number is kept as it is.

The resize and turn keys act only on a split the view on screen draws a
divider for; elsewhere (Settings, Transmuter, Ritual's Payloads/Options,
Target's Site map/Scope/Credentials, Oracle's Payloads or Off pane) they show
why and write nothing. A multi-view tool's entry belongs to the one view
whose split it is (Target: Services; Oracle: Interactions; Ritual: Positions
for every tab, plus Results), whichever view is shown at startup.

| Key | Meaning |
|---|---|
| `columns` | Column widths of the Traffic lists (`[layout.proxy]`, `[layout.logger]`): `"host 40, title 30"`, the column's name and its cells (3 to 200). Written when you drag a heading's edge or size it in Resize panes; a column at its default width is left out, and a part that names no such column is ignored. |
| `orientation` | `"cols"` (side by side) or `"rows"` (stacked). Columns still auto-stack below 80 columns. An unknown value is ignored (the tool's default is kept). Used where a single-axis flip is meaningful (the flat tools, and Proxy/Logger request↔response). Not Recast: its arrangement is `[ui] recast_layout` (playtest E3), and an `orientation` in `[layout.recast]` is ignored. |
| `ratio` | The split percentage(s) for the tool. For a flat tool it is one entry per pane (e.g. `[70, 30]`). For a tool with its own layout it is the boundary percentage(s): Proxy and Logger `[history/log %, request %, list column %, list rows %]` (the last two are the lens Traffic list's share beside the exchange column and over the pair or peek, `[ui] traffic_layout`; `0` = the default; a shorter list leaves the rest at their defaults); Canary/Scry a single `[top-or-list %]`; Scanner `[top %, scan tasks %]` and Findings `[list %, detail %]` (a single number, as older files have, still loads); Ritual `[template %, positions %, results table %, request %]` (an older two-number ratio is the Positions split's). Clamped so no pane drops below ~6 columns / ~3 rows; a wrong-length ratio (an old file, a changed tool) is ignored, never an error. |

```toml
[layout.recast]          # request %, response % (then Cast Settings' share)
ratio = [70, 30]

[layout.proxy]           # history-list height %, then request-pane %
ratio = [45, 60]

[layout.scanner.main]    # a tree-backed view (PL2)
version = 1
tree = "rows(70:rows(tasks, issues), 30:detail)"

[layout.shell]
rail_hidden = true
rail_width = 30
```

Every multi-pane tool is resizable. The resized boundary per tool:

- **Recast** — request │ response (side by side or stacked by `[ui]
  recast_layout`; a turn picks the other layout) and response │ Cast Settings.
- **Extensions / Target › Services / Oracle** — the whole flat pane set.
- **Proxy history / Logger** — the history(log)/detail divider *and* the
  request↔response divider (plus `orientation` to force the detail side by side
  or stacked).
- **Scanner** — the tasks/issues row vs the detail viewer, and Scan tasks │
  Issues; both turn (PL1).
- **Canary** — the list/forms/hits row vs the detail viewer; it turns (PL1).
- **Findings** — the list vs the detail/viewer deck, and Detail over Viewer
  (side by side only; below 80 columns they are one deck).
- **Scry** — the item-lists row vs the diff panes.
- **Ritual** — Positions' template │ positions (and its turn), Results' table
  vs request/response and request │ response.
- **Tools** — the jobs table vs the output (and its turn).

Recast, Extensions, Target, Oracle, Tools, Scanner and Canary are
laid out by the shared layout tree (PL1, [`docs/ux/panels.md`](ux/panels.md)):
every split of it records its divider, resizes, turns and resets alike.

Some splits stay static (Scry's left/right halves, Canary's list and
forms strip, Target's Site map and URL table, Recast's three Cast Settings
columns from 182 cells); Proxy's Intercept and WebSockets sub-views keep a
fixed layout. See [`docs/qa/ISSUES.md`](qa/ISSUES.md) QA-1521..1528 and the
Phase PL roadmap.

### `[editors]`

Chooses the editor for *Open in external editor* (`Ctrl+E`).

| Key | Default | Meaning |
|---|---|---|
| `default` | `"builtin"` | Used wherever no per-context entry is set. |
| `recast` | unset | Recast request editor (`repeater`, its name before the rename, is still read with a deprecation warning). |
| `ritual` | unset | Ritual base request (`intruder`, its name before the rename, is still read with a deprecation warning). |
| `body` | unset | Message bodies opened on their own. |
| *any other key* | | A named command template, e.g. `nvim = "nvim {file}"`. |

Each value is one of:

- `"builtin"`: hexe's request-aware editor;
- `"$EDITOR"`: the command in the `EDITOR` environment variable;
- the name of a template from this table;
- a command line, e.g. `"hx"` or `"code --wait {file}"`.

`{file}` is replaced by the path of a temporary file holding the message. If a
command has no `{file}`, the path is appended as the last argument.

Commands are **not** run through a shell. The command line is split into
arguments with POSIX shell quoting (`'…'`, `"…"`, `\`), and then `{file}` is
substituted inside each argument, so the path is always exactly one argument
(or part of one, as in `--file={file}`), whatever characters it contains.
There is no variable expansion, globbing, piping or redirection. A command
with an unbalanced quote is reported as a warning. `{file}` cannot be the
program itself.

**Resolution order.** The context's own entry, else `default`. If the chosen
external editor can't be started (not installed, for example), hexe falls back
to `$EDITOR`, then to the built-in editor:

```
context entry (or default) → $EDITOR → builtin
```

With the defaults (`default = "builtin"`), `Ctrl+E` only says that no
external editor is configured, even when `EDITOR` is set. Set
`default = "$EDITOR"` to use it everywhere.

**What `Ctrl+E` does.** It works in any focused, editable message editor
(the Recast request, an intercepted message). Read-only viewers (Proxy
history, Recast responses, messages too large to edit) and bodies shown in
the hex view refuse with the same message as typing would.

1. The message's raw bytes, CRLFs included, are written to
   `<pane>.http` (for example `recast-request.http`) in a new private
   temporary directory (mode `0700`, file `0600`; `TMPDIR` is honoured).
2. hexe hands the terminal over: it stops reading input and leaves raw
   mode, the alternate screen, mouse capture, bracketed paste and the kitty
   keyboard mode. The proxy and the rest of the engine keep running.
3. The editor runs on the file. hexe waits for it to exit, then takes the
   terminal back and redraws.
4. On exit status 0 the file is read back. If it changed, the new bytes
   replace the message as **one undoable edit** (`Ctrl+Z` restores the
   previous bytes exactly). Otherwise the status bar says *No changes*.
5. The file and its directory are deleted, whatever happened.

A non-zero exit, an editor killed by a signal, a deleted file or a file over
32 MiB discard the edit and keep the message as it was. A Ctrl+C typed while
the editor runs goes to the editor, not to hexe.

**Line endings.** The bytes are kept exactly as the editor saved them, with
one exception. Most editors (vim, nano) add a newline at the end of the file
on save. If the message did not end with one, that final newline is
dropped, because it would add to the body and break `Content-Length`. If
your editor turns the head's CRLFs into LF, the edit is applied as saved and
the toast warns you (the editor's status row also shows `LF` or `mixed`).
vim and nano keep CRLF files in DOS format by themselves.

**Trade-off.** An external editor edits plain text. The built-in editor shows
start-line, header and body regions in distinct styles, overlays payload
positions and search matches, escapes invisible and control characters
(`\xNN`, `\u{…}`) and shows binary bodies as hex. None of that is shown in
vim or nano, which may also display or mangle control bytes their own way.
Overlays on lines you did not change survive the round trip, but the ones on
changed lines can shift. Use an external editor for heavy text surgery, and
the built-in one when you care about structure or exact bytes.

An empty entry (`recast = ""`) is reported as a warning and treated as
unset. A misspelled context key (`repaeter = "nvim"`) becomes a template that
nothing uses, so check spelling if a setting seems ignored.

### `[proxy]`

| Key | Default | Meaning |
|---|---|---|
| `listen` | `"127.0.0.1:8080"` | Address and port of the intercepting proxy. Must be `ip:port`; host names are rejected. Only use `0.0.0.0` on networks you trust. |
| `intercept_on_start` | `false` | Start with interception on. |
| `upstream_tls_verify` | `false` | Verify upstream server certificates. Off by default, so hosts with self-signed or private-CA certificates work out of the box; while it is off HEXE accepts any certificate from the servers you test, which hides attacks on your own connection (HEXE's browser strip and launch dialog say so). Set it to `true` to verify against the public roots. Applies at the next start. |
| `intercept_update_content_length` | `true` | When you forward a held request or response you edited, HEXE rewrites its `Content-Length` to the edited body's length in bytes (the same rewrite as Recast's per-tab *Auto length*). It only acts on an edited message that already has a `Content-Length` header: none is added (a GET stays without one), repeated headers become one correct header, a message with `Transfer-Encoding` (chunked) is sent as written, and a response to HEAD or with status 1xx, 204 or 304 keeps its header. HTTP/2 messages with the header are updated the same way. An unedited forward is never changed. While it is on, the Held pane's rule shows `Content-Length 12 → 16 on forward` instead of the framing warning, and the toast says `Forwarded edited · Content-Length 12 → 16`. Set it to `false` to send edits exactly as typed (for request-smuggling tests). Settings › Proxy › Update length on forward; the palette row **Toggle updating Content-Length on forward** (`proxy.intercept_update_content_length`, unbound) flips and saves it. Applies at once. |
| `history_hide` | `["image", "media", "css", "font", "sourcemap"]` | What **Proxy history** (Traffic › `proxy`) hides when it opens — a default filter, not a rule: the `assets` chip in the filter line turns the list off and on for the session by click, the palette row **Toggle history filter: hide page assets (the hide list)** does it by key (`history.filter.hide_list`, unbound by default), and **Clear history filters** turns it off with the rest. While rows are hidden the count reads `N of M`. Hidden rows are only filtered from the view: they stay in the project, the Logger shows them, and text search and every other filter compose with the list. Classes: `image` (images, SVG included: any `image/*` type), `media` (audio and video), `css`, `font`, `sourcemap` (a request path ending in `.map`, such as `app.js.map`; the query string is ignored), `script` (JavaScript — not in the default, so scripts stay visible; add it to hide them too). A class is read from the stored response kind, its media type and the request path, never from a body, and a request without a response is never hidden. `[]` hides nothing and removes the chip. An unknown name is an error. This is separate from the `static` chip, which is unchanged and hides images, fonts, CSS, **scripts** and media while it is on. Settings › Proxy › History hides (comma-separated; empty writes `[]`). Applies at once: a changed list starts applied. |

The proxy starts in the background when hexe starts. If it cannot listen
(the port is in use, say), hexe still runs: the status bar reads
`Proxy stopped (port in use)` and **Restart proxy** in the command palette
tries again on the address configured at that moment (a `listen` changed in
Settings applies without restarting hexe). While it is stopped the Traffic
empty state says so and names
no address to point a browser at: hexe does not own that port. Port `0`
(`listen = "127.0.0.1:0"`) lets the system pick a free port; the status bar
and the empty states then show the port that was bound.

**When the port is taken (playtest C1).** If the reason is that other
software holds the port, hexe also asks at once, in a dialog named
`Port <n> is in use by other software`: a port field prefilled with the
next free port on the same address, `[ Use this port ]` (the default) and
`[ Keep stopped ]`. Using a port starts the proxy there; with the dialog's
checkbox ticked (the default) the address is also written to `listen`
here, comments kept. The dialog waits behind the first-start steps and any
other dialog, is never shown for the example project, and is reopened from
the palette with **Choose another proxy port…** (`proxy.choose_port`, no
default key) while the port is still taken. See `docs/ux/proxy-port.md`.

**Data directory.** The local CA and the projects live under the
same platform directory as the logs (on Linux `$XDG_STATE_HOME/hexe`,
usually `~/.local/state/hexe`), or under `--data-dir <PATH>`:

```
<data>/ca/hexe-ca-cert.pem            import this into your browser
<data>/ca/hexe-ca-key.pem             private key (owner-only); never share it
<data>/recent-projects.toml            projects opened lately (0600)
<data>/projects/<name>/                one directory per named project (0700)
<data>/tutorial.toml                   what the tutorial remembers (tours seen, tips)
<data>/plugins/grants.toml             plugin access and autoload, pinned to a hash (0600)
<data>/trust/actions.toml              tool actions confirmed with "don't ask again", per project id, path and folder (0600)
```

`plugins/grants.toml` (PC6) is written only by Extensions when you answer a
plugin's consent dialog, revoke a capability or turn autoload on or off;
never by hand, never by a plugin. Per directory plugin id it keeps the
SHA-256 of the plugin's files, the capabilities you granted and `autoload`:

```toml
format = "hexe.plugin-grants/v1"

[plugins."acme.oast"]
hash = "9f3c1a2b…"                     # 64 hex digits
granted = ["history.read", "net:oast.acme.example"]
autoload = true
```

It is written atomically with mode 0600, holds at most 256 entries and
1 MiB, and is **never** part of `config.toml` or `project.toml`: a shared
dotfile must not be able to load code. A changed file in a plugin's folder
makes its entry stop counting (the plugin asks again; autoload is off for it).
A file HEXE cannot read (another format tag, bad TOML, too big) means
nothing is granted and nothing autoloads; it is left untouched and every
enable that would write it is refused until you fix or remove it. Entries
for folders HEXE cannot see are kept.

`--config-dir`, `--data-dir` and `--log-dir` together isolate a run: with all
three set, hexe reads and writes nothing under your own config, state or log
directories. `tutorial.toml` follows `--data-dir` (it used to stay in the
platform state directory whatever the flag said, so a scripted run could
change your tutorial progress).

While the proxy runs, the certificate is also served at
`http://<listen>/cert`, and at `http://hexe/cert` to a browser that
already uses the proxy (`http://hexe/` says the proxy is reached). Under
any other name the listener answers `403`: use its IP address. If the history database cannot be opened
(unreadable), history is kept in memory for the session and a warning says
so. A history file from an older hexe is upgraded once when the project
opens (to the piece store, schema v9, usually several times smaller); a
toast shows progress, and the original is kept beside it in the project
folder as `history.sqlite.pre-pieces`. It is safe to delete once you are
happy with the upgraded project; hexe never deletes it. If the upgrade fails,
the file is left as it was and history is kept in memory for that session
(the warning names the cause when it is known: disk full, rows that did not
match their checksum, no permission to write); the next start tries again
with a fresh copy.

Directories hexe creates there are owner-only (`0700`); an existing
`--data-dir` keeps its permissions.

**Projects.** Everything you capture belongs to a project: a directory
holding a manifest and one file per tool. The CA is shared by all projects.

```
<project>/project.toml     manifest: id, name, schema version, created (0600)
<project>/project.lock     held while a hexe has the project open
<project>/history.sqlite   history, findings and assets (one SQLite file)
<project>/history.sqlite.pre-pieces  copy kept by the one-time upgrade (0600; safe to delete once you are happy)
<project>/scope.toml       target scope (0600)
<project>/oast/            Oracle client and hits (0700)
<project>/recast.json    Recast tabs (0600)
```

`hexe --project acme` opens (or creates) `<data>/projects/acme/`; a value
with a `/`, or starting with `.` or `~`, is a directory anywhere
(`--project ./engagement`). Names are letters, digits, `-`, `_` and `.`. With
no `--project`, hexe asks first (the startup prompt, see
[`[startup]`](#startup)): a recent or known project, a typed path (open
or create), a new name, or a **temporary project**. `--temp` starts
straight in a temporary project. `--example` starts in a fresh **example
project** (Q7, DEMO2): a temporary project filled with a made-up engagement
(hosts, shares, traffic, scans, findings). Only the loopback demo shop can be
reached; the other names in scope are reserved ones that never resolve.
`[oracle]` is not read (Oracle runs inside HEXE, with no server), and plugins,
the config directory's checks and recipes, the Apprentice and external tools
are off, intercept is off, the proxy on
`127.0.0.1:8080` (any free loopback port when taken). It reads no other
key and writes nothing to `config.toml`; there is no key for it.
`hexe --list-projects` lists them (the last one marked `*`, open ones with
their pid). In the app, the command palette has **New project…**, **Open
project…** and **Recent projects** (also a click on the project name: the rail's
`◆ project` row). Switching restarts hexe in the other project
after a confirmation: the history is flushed, Recast tabs are saved,
running attacks stop and intercepted requests are dropped, as on quit.

**Temporary projects** are ordinary project directories under
`<data>/temporary/<YYYYMMDD-HHMMSS>-<8 hex>/`, named `temporary`, so every
tool works as usual. They are never added to the recent projects.
Quitting (or switching to another project) deletes the open one; the quit
and switch dialogs say so. **Save project as…** (palette, or a right
click on the project name) keeps it: pick a name (under `projects/`) or
a path that does not exist yet, confirm, and hexe shuts down as for a
switch (history flushed, Recast tabs saved), moves the directory there
(a rename; across file systems a copy, then the original is deleted;
a failed copy is removed again), names it, and restarts in it. If the
move fails hexe restarts in the temporary project, unchanged, and says
so.

Clean-up policy: a temporary project left behind by a crash (or a kill)
is kept for a day, so `hexe --project <data>/temporary/<dir>` can still
reopen and save it. At every start, hexe deletes, in the background,
entries of `<data>/temporary/` that have not changed for 24 hours,
except one another hexe has open (its lock is tried first), the one being
opened, and any directory holding files that are not hexe's (no
`project.toml` and something hexe did not write). Stray files and
symlinks there are removed without being followed. Nothing outside
`<data>/temporary/` is ever deleted.

A project is open in one hexe at a time: a second hexe on the same
project refuses to start and names the first one's pid. The lock is an
`flock` on `project.lock`, released by the operating system when hexe
exits or crashes, so it never goes stale (it does not work across machines
sharing a network drive).

`project.toml` looks like this; hexe writes it, and the `id` must not
change:

```toml
format = "hexe.project"
schema = 1
id = "0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42"
name = "acme"
created = "2026-10-31T09:12:44Z"

[settings]   # per-project overrides (reserved; empty today)

[coven]      # reserved for Coven; leave empty
```

Manifests written before Co-op was renamed Coven have `[coop]` instead;
hexe reads it as `[coven]` and writes `[coven]` from then on (if both are
present `[coven]` wins and a non-empty `[coop]` is kept as it is).

The `projects/default/` of earlier versions gets a manifest (and its id) the
first time it is opened. hexe only turns a directory without a manifest into
a project when it is empty or holds nothing but hexe's own files; it refuses
any other directory. A manifest that is not readable is moved aside to
`project.toml.bad` and replaced (the project gets a new id); a `project.toml`
of another tool, or one written by a newer hexe, is refused and left alone.

**Recast tabs** are saved to `recast.json` about a second after a change
and on exit, and come back the next time the project is opened (in-flight
sends and closed tabs are not kept). A file larger than 64 MiB, or written
by a newer hexe, is not loaded and not overwritten for that session (a
warning says so); a file that does not parse is moved aside to
`recast.json.bad` and Recast starts empty. Responses are kept whole in the file only up to 64 KiB each and
4 MiB per file (newest attempts first); any other response keeps its head
(status line and headers) and a reference to the history row that holds it
whole, and Recast reads the body back from that row when the attempt is
shown (`⋯ reading Traffic #N…`; `⋯ body not kept` when no row was recorded).
One 20 MB response now costs a few KB in `recast.json` instead of megabytes
(QA-2324). A file written before this (whole bodies inline) loads as it is
and is written compact on its next save.

**Scope.** Until scope rules are set, everything counts as in scope (the
default) for the proxy: every request can be intercepted and every exchange is
recorded. Exclude rules apply even before there is an include rule. This does not extend to external tools: with an empty scope,
launching nmap, ffuf or another tool at a host still asks for confirmation.

Scope rules are not part of `config.toml`: they belong to the project and
are edited in **Target › Scope** (or with Add to scope in the site map).
hexe saves them to `<project>/scope.toml` on every change
(owner-only, written to a temporary file and renamed) and loads them at
start; they apply at once to intercept's "in target scope" rule, the HTTP
history's `scope` filter and tools. The file is a list of `[[include]]` and
`[[exclude]]` tables; every key is optional and defaults to "any":

```toml
[[include]]
host = "*.shop.test"      # name, *.domain, IP, CIDR (10.0.0.0/8) or re:<regex>
port = "443,8443"         # 443, 80,443 or 8000-8100
path = "/api"             # /prefix or re:<regex>
protocol = "https"        # any, http or https
comment = "main app"

[[exclude]]
path = "/logout"
enabled = false           # kept, but ignored
```

An exclude always wins over an include, with or without include rules.
While there is no enabled include rule, everything that no enabled exclude
rule matches counts as in scope for intercept, the history's scope filter
and the site map (excluding `/logout` with no include takes `/logout` out
of scope and nothing else). Tools are stricter: an excluded host is never
targeted, and with no include rule a tool launch still asks. Tools are
vetted per host: an include rule puts a host in tool scope when it names
that host (any port, path or protocol limit on it aside), and a rule for
*any* host counts only when it has no path, port or protocol limit (a
bare `*`). An include like `/app` or `:8443` with no host names no host:
it still matches URLs for intercept, the history and the site map, but
a tool target such as `8.8.8.8`, `evil.example` or `0.0.0.0/0` stays out
of scope and asks (QA-310). The rule form in
Target › Scope asks for a host on every include rule (type `*` for every
host; it warns that tools then run anywhere without asking). hexe rewrites the file, so edit it while hexe
is not running (two hexe instances on one data directory overwrite each
other's scope: the last save wins); a file it cannot read is moved aside to
`scope.toml.bad` (or `.bad.1`, … if that exists) with a warning, and hexe
starts with no rules. A scope has at most 10 000 rules, at most 128 of them
with a regex. Target › Scope also imports and exports this format and
scope-export JSON (a `.json` file name), at most 1 MiB; an export
never replaces an existing file.

### `[upstream_proxy]`

Sends HEXE's own requests to targets through another proxy. Off by default;
`HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` in the environment are ignored. It is
global: a project cannot set it. Spec: `docs/ux/upstream-proxy.md`.

| Key | Default | Meaning |
|---|---|---|
| `http` | unset (direct) | The proxy for `http` targets: `http://[user@]host[:port]` (port 8080 if left out) or `socks5://[user@]host[:port]` (1080). |
| `https` | unset (direct) | The same for `https` targets. |
| `rules` | `[]` | `"<host>[:<ports>] [http\|https] <proxy, or direct>"`. The first rule that matches comes before the two settings above. The host is what a scope rule takes: a name, `*.name`, an address, a network, `re:<regex>`, or `*`. A rule for an address or a network matches only targets written as an address, see below. |
| `allow_unchecked_names` | `false` | HEXE's browser, a confirmed redirect and a replay of found URLs check the address a name leads to. The proxy resolves names, so HEXE never sees that address and refuses such names; `true` lets them through unchecked. Settings asks first. |

- **It fails closed.** When the proxy is down or refuses, the request fails with
  an error that names the proxy; HEXE never connects directly instead, and never
  looks the target's name up itself. A value HEXE cannot read refuses the
  requests it would decide.
- **Names and rules for a network.** HEXE does not look a name up to see
  whether a rule such as `10.0.0.0/8 socks5://jump.test:1080` is meant for it. If
  no rule matches the name and it would go direct, the request is refused, and
  the error names the rule. Add a rule for the name, or `* direct` as the last
  rule to connect to all other names directly, wherever they lead.
- **`Host`.** An HTTP proxy replaces the `Host` of a plain `http` request, so
  one whose `Host` is not exactly the target's goes through `CONNECT` instead,
  and the target gets what HEXE shows. A proxy that does not allow `CONNECT` to
  that port makes the request fail.
- **HTTPS can be read by the proxy** while `[proxy] upstream_tls_verify` is
  `false` (the default): HEXE then accepts any certificate, also the proxy's.
- **Passwords** are kept in the system keychain (Settings › Upstream proxy),
  never in this file. An address with a password in it is refused.
- **A refused login** is not sent again by any part of HEXE, since each wrong one
  can lock your account: requests fail at once, a Ritual attack or a scan
  pauses. Change the password or user name, or press Test in Settings › Upstream
  proxy (or resume the attack) to try the same one once more.
- **Loopback targets** go direct unless a rule matches them.
- **Always direct:** Oracle, the Apprentice's model, plugins, the example
  project, and tools such as nmap and ffuf (the dialog or the toast of a run
  says so).
- Changes apply to new connections at once. If `config.toml` disappears or is emptied
  while a proxy is in use, everything but loopback is refused until it is back.

### `[startup]`

| Key | Default | Meaning |
|---|---|---|
| `mode` | `"prompt"` | What hexe opens without `--project` or `--temp`: `prompt` asks (recent and known projects, a typed path, a new name, or a temporary project); `temporary` starts in a new temporary project (like `--temp`); `last` opens the project opened last, else `default` (the behaviour before the prompt). Read at startup. |
| `walkthrough_seen` | `false` | The first-run walkthrough's authorized-use statement was acknowledged. While `false`, the walkthrough opens at start, after the project is chosen (not for `--temp` runs, nor without a config directory). hexe sets it to `true` itself, through the same writer as the Settings tool (comments kept); set it back to `false` to see the walkthrough at the next start. The palette's *First-run walkthrough* (and the help's *Getting started* row) open it any time. Read at startup. |
| `terminal_seen` | `false` | The first start's *Your terminal* step (after the authorized-use statement) was answered or skipped. Skipping, or accepting the detected terminal as it stands, writes only this key, so `[ui] terminal` stays `"auto"` and follows detection; picking another writes `[ui] terminal` and `[ui] multiplexer` too. Not asked when `[ui] terminal` is already set or the walkthrough was seen before. The palette's *Choose your terminal* reopens the step. Read at startup. |
| `setup_seen` | `false` | The first start's *Your setup* card (after the authorized-use statement: terminal, colours, eye candy, and the scanner's passive, active and intrusive checks; `docs/ux/first-run.md`) was answered or closed. `Enter` there writes this key, `terminal_seen` and only the keys whose value changes; `Esc` keeps the safe defaults (`[scanner] active_checks = false`) and writes the same flags, so the card does not return. Not shown for `--temp`, in the example project or without a config directory. A user who had hexe before the card existed (`walkthrough_seen = true`, this key absent) is never shown it: one toast says where it is. Set it to `false` together with `walkthrough_seen` to see it at the next start; the palette's *Your setup: look and scanner*, Settings › Startup's `[ Your setup… ]` and the help's *Getting started* row open it any time. Read at startup. |

The prompt is the project picker over an empty screen: type to filter,
`↑`/`↓` or the wheel to move, `Enter` or a click to open, `Esc` to clear
the text, then to quit without opening anything. A refusal (open in
another hexe, not a project) shows in the list and keeps the text.
Without a data directory there is nothing to choose: hexe keeps history in
memory and asks nothing.

**First-run walkthrough** (`docs/ux/onboarding.md`): four steps in one
overlay: the authorized-use statement (acknowledged with `Enter` or
`[ I understand ]`), trusting the CA (its file, then per browser and OS
the exact commands, copyable with `c` or `[ Copy commands ]`), the proxy
settings (the listener address, `http://hexe/cert` to download the CA
through the proxy) and a passive Check (whether a request, and an HTTPS
request, came through the proxy this session). hexe never runs those
commands, never changes a trust store or proxy setting, and the Check
sends nothing.

### `[logging]`

| Key | Default | Meaning |
|---|---|---|
| `level` | `"info"` | Level for hexe's own modules: `error`, `warn`, `info`, `debug`, `trace`. Libraries are capped at `info`. Precedence: `HEXE_LOG` > `--debug` > this key. |

Logs go to a file, never to the terminal. See `hexe --help` for the location.

### `[oracle]`

Oracle (OAST): payloads whose out-of-band DNS, HTTP and SMTP callbacks
are collected from a server and shown in hexe. Off by default. Older versions
called the table `[collaborator]`; that name is still read (see *Renamed names / aliases* above).

| Key | Default | Meaning |
|---|---|---|
| `backend` | `"none"` | `"none"` (off), `"interactsh"` (a public or self-hosted [interactsh](https://github.com/projectdiscovery/interactsh) server) or `"hexe-oracle"` (your own `hexe-oracle` server, see [ORACLE.md](ORACLE.md)). |
| `server_url` | none | The server, e.g. `https://oast.example` (a bare host means https; `http://host:port` for a local server). Required for interactsh and hexe-oracle; there is no default server. For hexe-oracle it is usually the server's own domain (`https://<domain>`): payloads are made under that host unless `payload_domain` is set; `http://` is refused unless the host is this machine (`localhost`, `127.0.0.1`, `[::1]`), because every call carries the secret key. A URL the client would refuse (another scheme, credentials, a query) is a load warning, so Settings refuses it inline. |
| `token` | none | interactsh: the `Authorization` value for a token-protected server. hexe-oracle: the server's access token (its `api_token_file`), sent only when registering. Kept out of logs. |
| `payload_domain` | none | hexe-oracle only: the server's `domain`, for when its API is reached under another name or port than that domain (a reverse proxy, another host name, an IP). Payloads are minted under it while registering and polling go to `server_url`. A DNS name alone (`"oast.example.com"`): no scheme, path or port, no IP address; it is lower-cased and a trailing dot dropped. An invalid value is a load warning and is ignored (payloads then use `server_url`'s host); with another backend it is ignored with a warning. See [ORACLE.md](ORACLE.md#api-behind-another-name-or-port). |
| `poll_interval_secs` | `5` | Seconds between polls, `1`..=`3600`. While the server is unreachable polls back off, doubling up to 60 s, and return to the interval on the first success. |
| `accept_invalid_certs` | `false` | Skip TLS certificate checks. Only for a self-hosted server with a self-signed certificate: anyone on the path to the server can then read and change interactions and see your token. |

Read at startup; restart hexe after changing it. With a backend
configured, the status bar shows `OAST ✓` or `OAST ✗ unreachable` (plus
the number of hits you have not looked at yet), and the Oracle tab
lists payloads and their interactions.

**First start.** Before the first registration with a server (no saved
client for it), hexe asks once: `Turn on Oracle?` names the server
and who sees your hits. `Turn on` is remembered for the project; `Keep it
off` keeps Oracle off for this session and asks again next start.

**Insecure settings.** A `server_url` with `http://` whose host is not this
machine (`localhost`, `127.0.0.0/8`, `::1`) and `accept_invalid_certs =
true` each put a marker in the Oracle header (`! plain http`, `! no
cert check`), a warning toast at startup and a line in the log, for as long
as the config holds.

**Privacy.** The server operator sees every interaction with your
payloads: the IP addresses and DNS resolvers of the systems you test, the
requests they send (which may carry tokens or internal host names) and the
times. On a public interactsh server that operator is a third party. Use a
self-hosted server for sensitive engagements, and test only systems you
are authorised to test.

**Storage.** The client (its secret key and, for interactsh, its RSA
private key) is a credential. A hexe-oracle server authenticates polls with
the secret key itself, so whoever holds `client.json` reads that client's
interactions. It is kept per project, owner-only, outside
the history database:

```
<project>/oast/              0700
<project>/oast/client.json   0600  the client; never share it
<project>/oast/oast.sqlite   0600  payloads and interactions
```

Interactions keep both the server's timestamp and the local time hexe
received them, so a server with a wrong clock does not reorder them.
Quitting hexe does not unregister the client: hits that arrive while hexe
is closed are collected on the next start. If the saved client does not
match the configured server (you switched servers), hexe keeps the file,
warns, and the palette action **Start a new Oracle client** sets it
aside as `client-<time>.json.bak` and registers a new one.

### `[apprentice]`

The Apprentice (M10/M11): hexe as a local MCP server a separate **local**
LLM connects to. The server is off by default, opt-in and binds loopback
only; Tier 2 (scope-caged send) is a further, deliberate opt-in. These keys
tune how the agent's sends are confirmed and timed. The **scope cage is
independent of them**: an out-of-scope agent send is always dropped before
it leaves the box, whatever `confirm` says.

| Key | Default | Meaning |
|---|---|---|
| `confirm` | `"mutations"` | Which agent sends the operator must approve. `"mutations"`: only state-changing (non-safe) methods confirm (the M11 default). `"all"`: every agent send confirms, safe methods (`GET`/`HEAD`/…) too. `"none"`: no send confirms — the cage still drops out-of-scope sends, this only drops the human approval step. |
| `confirm_checks` | `true` | Hold every agent `run_check` for the operator's `[ Run ]`, whatever the method of the request it tests: a check sends many probes. `false` lets a check on a safe-method request run unasked under `confirm = "mutations"` (it is then logged `ran · no confirm needed at Tier 2`); `confirm = "all"` still holds it, `"none"` never does. Stricter is safer, hence the default (playtest QA-2354). |
| `timeout_secs` | `30` | Per-request agent send timeout, `1`..=`600`. A slow in-scope target holds an agent tool call at most this long (off the UI thread; the drawer stays responsive). |

`confirm`, `confirm_checks` and `timeout_secs` are read at startup; restart hexe after
changing them. `confirm` gates operator approval only, never scope; the
cage, loopback-only binding, quarantined agent notes and the per-send
attribution (`source = apprentice`, `listener_port = 8081`) are not
configurable.

For MCP client authors: keep the connection open until a held send is
answered. Closing it, or only its sending side (a half-close, as `printf … |
socat` does), while a send waits for the operator denies that send (`denied
· client disconnected`). Do not queue more than 64 requests (or 1 MiB)
behind a held send: past that HEXE cannot tell whether the client is still
there, and denies the held sends of that connection (`denied · client
backlog`).

#### The built-in model (AP6)

HEXE can also talk to a model itself (the Apprentice prompt line): one
OpenAI-compatible `POST <endpoint>/chat/completions` server with tool calls
and streaming. It is a second client of the same tools as an MCP client, at
the tier the Apprentice runs at (Tier 2's cage, confirm queue and
attribution unchanged). It is **off** until both `endpoint` and `model` are
set; there are no defaults. These keys apply **at the next prompt** (a
reload is enough), and a running answer keeps the values it started with.

**There is no demo or mock model.** Unlike the plugins (`HEXE_DEMO_PLUGINS`)
and the tutorial's demo shop, nothing built in answers a prompt or drives a
Tier 3 run: to try the prompt line, the handoff cards from the built-in
model and the Tier 3 approvals you need a real OpenAI-compatible server. A
local one is enough and keeps everything on this box, for example Ollama:

```toml
[apprentice]
endpoint = "http://127.0.0.1:11434/v1"
model = "your-model-id"   # a tool-calling model id your server lists
```

or set both in Settings › Apprentice (`[ Test connection ]` lists the
server's models). Without them the Tier 3 panel reads `model endpoint not
configured · Settings › Apprentice sets it`. The MCP server side (Tier 1 and
Tier 2 with an external client) needs no model in HEXE.

| Key | Default | Meaning |
|---|---|---|
| `endpoint` | unset | Base URL, `http` or `https`, host, optional port and path prefix (`http://127.0.0.1:11434/v1` for Ollama). No user name, password, query or fragment; at most 2 KiB. Loopback is decided from the literal host: `127.0.0.0/8`, `[::1]` and `localhost` (re-checked on every connect: every address it resolves to must be loopback). Never HEXE's own proxy listener or MCP address (llama.cpp also defaults to port 8080: start it on another port). |
| `model` | unset | The server's model id, 1 to 128 bytes, no control characters. Required with `endpoint`: either one alone leaves the built-in model off, with a quiet `needs a model` / `needs an endpoint` note in Settings › Apprentice (not a load problem, so they can be set in either order, QA-2323). Settings' `[ Test connection ]` lists the server's models (`GET <endpoint>/models`, same endpoint rules as the model, off the UI thread) and `[ Use <id> ]` sets one. |
| `allow_remote` | `false` | Allow an endpoint that is not loopback. Prompts and tool results (target data) then go to that machine; HEXE asks once per session and again after the endpoint changes. Settings asks first (Cancel default). |
| `allow_remote_plaintext` | `false` | With `allow_remote`, also allow plain `http` to that machine (a LAN server); the window says `unencrypted`. The API key is never sent over plain http to another machine. Settings asks first. |
| `ca_file` | unset | One PEM file (at most 1 MiB) of extra trust roots for an `https` endpoint with a private CA. HEXE's MITM CA and `[proxy] upstream_tls_verify` never apply to the model connection. |
| `use_api_key` | `false` | Send `Authorization: Bearer <key>`, only to the configured endpoint. The key is never in `config.toml` (an `api_key` or `token` key under `[apprentice]` is a load problem and the built-in model stays off; its value is not echoed). |
| `answer_timeout_secs` | `120` | Model time per answer, tool calls and confirm waits excluded; `10`..=`1800`. |
| `idle_timeout_secs` | `30` | Silence allowed between stream bytes; `5`..=`600` (big local models can pause long on prompt processing). |
| `max_rounds` | `8` | Model requests per answer; `1`..=`32`. |
| `answer_bytes` | `16384` | Prose per answer before it is cut; `4096`..=`262144`. A round may stream max(1 MiB, 4 × this), at most 8 MiB. |
| `tool_result_bytes` | `8192` | Largest tool result given to the model (larger ones become their summary); `2048`..=`262144`. |
| `context_exchanges` | `6` | Earlier exchanges sent as context; `0`..=`64`. |
| `context_bytes` | `32768` | Context per request; `8192`..=`2097152` (2 MiB, about 500k tokens at 4 bytes per token). The request body may be this plus 128 KiB, at most 4 MiB. |
| `memory` | `"on"` | Project memory in `<project>/apprentice/memory/` (`MEMORY.md` plus topic files, 0600 in 0700). `"on"`: the main thread writes it on its own judgement, every write is an activity line and a Memory card, you review afterwards in the lens `memory` view (10 versions kept, revert, delete). `"review"`: each write is a card applied only on Accept. `"off"`: no memory tools and nothing sent. External MCP clients may only read it (`memory_list`, `memory_read`). **Not scrubbed**: the files hold what the agent wrote, tokens and cookie values included; with a remote endpoint `MEMORY.md` is uploaded with every prompt. |
| `memory_context_bytes` | `8192` | `MEMORY.md` bytes sent with each prompt, as a tool result (data, never the system message); `0`..=`262144`. |
| `observe` | `true` | The **observer** (§15 of the design note): a background turn of the built-in model that reads a digest of the traffic recorded since its last turn and may keep a `## Current state` section in `MEMORY.md`. The digest is metadata only: per row the id, source, method, `host[:port]`, the path with its query reduced to parameter **names**, status, request/response sizes, total time and content class; never a body, a header value or a parameter value; in-scope rows (or every row with an empty scope); at most the newest 50 rows and 4 KiB a turn, with the count of the rest. It always runs at **Tier 1** with `query_history`, `get_entity`, `list_insertion_points` and memory read/write only: no send, check, note, recipe or task tool at any tier. It runs only while the Apprentice runs, a model is configured and `memory` is not `"off"` (`"review"` turns its writes into cards); never in the example project. No new traffic, no model call; a busy model (an answer running or waiting) skips the turn, never queues it, and an answer you start cancels a running one (its cursor does not move). Its cursor is kept in `threads/main.jsonl`, so a restart does not read everything again. Failed turns back off (the interval doubled per failure, at most an hour). Pause and resume it with `apprentice.observe_toggle` (palette, the lens badge); halt stops it. |
| `observe_interval_secs` | `300` | The longest wait between observer turns; 50 new requests make a turn due sooner, and two turns are never closer than 60 s. `60`..=`3600`; out of range is clamped with a warning. |
| `observe_remote` | `false` | With a non-loopback endpoint the observer runs only with this **and** a separate consent you give once per session (it uploads traffic digests and `MEMORY.md` in the background, without a prompt). Settings asks first. Off: the observer does not run with a remote endpoint and says why. |
| `name_recast_tabs` | `false` | Opt-in: the Apprentice titles Recast tabs on its own. After a cast (10 s debounce) the **namer** gets that tab's method, host, path and parameter names (no values, headers or bodies) and no tool at all; HEXE keeps the first line of its answer as a plain title (control, bidi, zero-width, ANSI and markup removed, at most 32 characters) and applies it only to a tab whose title you never set; your rename always wins and locks the tab. Shown with a leading `~`; `Restore automatic title` (`recast.title_restore`, tab menu) undoes it. Once per tab a minute, 20 an hour, only when the request changed; skipped while the model is busy; never with a remote endpoint or in the example project. The origin is kept in `recast.json` (`title_by`). |
| `max_tasks` | `2` | Task threads open at once, started by you or by the main agent (`task_start`); a task runs at the server's tier (at Tier 2 its sends pass the same cage and confirm queue); `0`..=`8`, 0 turns tasks off. Threads persist in `<project>/apprentice/threads/` (prompts and model prose, not scrubbed). |

Budgets are bytes, not tokens (HEXE has no tokenizer). A value out of range
is clamped with a warning. The tools' own retrieval bounds (50 history rows,
40 graph rows, 200 points) are not budgets and do not grow.

**The API key.** Keychain first: the OS keychain entry under service `hexe`,
account `apprentice/<scheme>://<host>:<port>` of the endpoint (so a changed
endpoint finds no key and never receives one saved for another host); set
it from Settings. Else the `HEXE_APPRENTICE_API_KEY` environment variable,
read once at start and removed from HEXE's environment before any thread or
child starts. That costs more than the keychain: the value stays readable by
your other processes in `/proc/<pid>/environ` for HEXE's whole life, every
program the parent shell starts inherits it, and typed inline it lands in
shell history; it is also sent to whichever endpoint is configured. With
`use_api_key = true` and neither a keychain entry nor the variable, the
prompt is disabled with the keychain's reason. No plaintext or file
fallback exists. The key never reaches a log line, the model's messages, a
card or a file; endpoint error text is scrubbed of it before it is shown.

The driver uses its own HTTP client: it connects only to the checked
endpoint address, follows no redirect, reads no proxy variable
(`HTTP_PROXY` and friends change nothing) and never writes model traffic
to history.

### `[browser]`

HEXE's browser (`browser.launch`, Q10): a Chromium **already installed on
this machine** (HEXE neither bundles nor downloads one), opened with a
profile of its own that goes through its own HEXE listener
(`127.0.0.1:<ephemeral>`, bound only while it runs). It trusts **this
project's own certificate authority** by key pin, in that profile only:
nothing is written to the system trust store, to `~/.pki/nssdb`, or to your
own browser. The project CA lives in `<project>/browser/ca/` (directory 0700,
key and certificate 0600), is never exported and goes with the project (a
temporary project's CA is deleted with it); HEXE's main listener keeps the
user-level CA. Background services are switched off by flags and a seeded
profile; whatever is left is refused at the listener, which never tunnels
blind. Every launch shows the exact command in a confirm dialog first.

| Key | Default | Meaning |
|---|---|---|
| `binary` | unset | A name on `PATH` or an absolute path. Unset searches `PATH` for `chromium`, `chromium-browser`, `ungoogled-chromium`, `brave-browser`, `google-chrome`, `google-chrome-stable`, `chrome`, `microsoft-edge`, open-source builds first. Branded builds are supported with a warning (more background services; HEXE refuses their traffic; a vendor's separate updater is not covered). Snap and Flatpak builds are refused: their confinement cannot use HEXE's profile. A distribution launcher script with a known real binary (Debian's `/usr/bin/chromium` → `/usr/lib/chromium/chromium`) is bypassed so its own flags do not apply. |
| `profile` | `"project"` | `"project"`: `<project>/browser/profile` (0700), kept with the project; its cookies and saved logins (plain SQLite) are **engagement data** — protected like the rest of the project, never committed. `browser.reset_profile` deletes it. `"throwaway"`: a fresh profile per launch, removed when the browser closes. |
| `block_out_of_scope` | `false` | **Off (the default): sites outside the project scope load** and are recorded, not held; the launch dialog and the landing page say so. **A host that a scope exclude rule names is refused whatever this key says** (`X-Hexe-Refused: excluded`; the block page names the rule and where to change it, Map › Scope). `true` (Settings › Browser › Refuse out of scope, an opt-in since 2026-12-12) refuses sites outside the project scope (navigations get HEXE's block page, sub-resources a plain `403`; nothing is dialled). That takes effect once the scope has an include rule; until then (no scope) everything the browser asks for loads and is recorded, this machine and the local network included — exclude rules still refuse their hosts. Add a scope rule to narrow it. Refused whatever the scope and this key say: the browser's own background traffic (update, sign-in, Safe Browsing, … — a host list shipped with HEXE; a listed host is refused even in scope, since the browser's own requests to it cannot be told from yours), HEXE's own listeners, and link-local / cloud-metadata addresses (also when a name resolves to one). |
| `extension` | `true` | **Hexglass**, HEXE's own extension (`docs/design/hexglass.md`). On: every launch writes it into `<profile>/hexglass/` (0700, files 0600) with `bridge.json` (the control channel's port and a fresh per-launch secret), loads exactly that one directory (`--disable-extensions-except` + `--load-extension`, nothing else) and opens a control channel on `127.0.0.1:<ephemeral port>` that only this extension can use (Origin check plus a mutual HMAC handshake). That one port bypasses the proxy; the browser's listener still refuses it like HEXE's other ports. The channel never makes HEXE send a request to a target. The launch dialog shows an `Extension` line (`Hexglass 0.1 · channel 127.0.0.1:<port>`). The channel closes when the browser does. `false`: no extension and no channel; the command line has the same flags as before Hexglass (`--disable-extensions`, bypass `<-loopback>`), in a slightly different order. With `true`, `--disable-extensions` in `extra_flags` is refused and the error names `extension = false`. On Google Chrome the browser starts without it (Chrome ignores `--load-extension`) and the dialog says so; use Chromium. **Watch canaries** (BX7, the menu's `w` row) is off by default: turned on for a site, it puts two scripts into that site's pages for this browser session, one in the page's own JavaScript world that wraps markup and code sinks (`innerHTML`, `document.write`, `Function`, …); a page **can detect** those wrappers and learn that HEXE's browser watches it (never which canaries: the list stays in the extension's worker). Config file only (no Settings row yet). |
| `extra_flags` | `[]` | Flags appended to the command line (`--flag` or `--flag=value`). Refused, blocking the launch with the flag named: sandbox switches (`--no-sandbox` is never used), debugging ports and pipes, `--ignore-certificate-errors`, extensions (also Hexglass's own path: only `extension` loads it), host rules, every way around the proxy, `--headless`, `--test-type`, and every flag HEXE sets itself (`--user-data-dir`, `--proxy-*`, the pin, `--disable-features`, `--enable-features`). |
| `extra_disable_features` | `[]` | Feature names merged into the one `--disable-features`. |
| `[browser.extensions]` | empty | **Your extensions** (BX-E): unpacked extension folders HEXE's browser may load, `name = "/abs/folder"` (or `"~/folder"`); a name is 1–32 of letters, digits, `-`, `_`; at most 64. Listing one loads nothing: each project turns its own on (Settings › Browser › Extensions, stored in `project.toml` `[settings.browser] extensions = ["name", …]`), and turning one on allows its files as they are now on this machine. At each launch HEXE reads the folder (untrusted): `manifest.json` ≤ 1 MiB with `manifest_version = 3`; ≤ 2,000 files, ≤ 64 MiB, no symlinks; no comma in the path. A folder asking for `proxy`, `privacy`, `nativeMessaging`, `debugger`, `management`, `certificateProvider` or `enterprise.*` (also as optional permissions), or whose `key` is Hexglass's, is **refused**. The files are hashed; when the hash (with the folder path) is not the one allowed on this machine (files changed, or a received or copied project) the launch asks first (`Not now` the default). Allowed folders are copied into `<profile>/extensions/<name>` while hashed (what loads is what was checked) and join Hexglass in the one `--disable-extensions-except` / `--load-extension` pair. Consent lives in `<data dir>/trust/consent.toml` (item `browser-ext:<name>`). The top bar shows `ext n` while some are loaded. Google Chrome ignores `--load-extension`: there they show as unavailable. |

Read at each launch; `block_out_of_scope` also changes a running browser at
once. Global only: no key above is read from `project.toml`, so a shared
project cannot change the command line — except which of **your**
`[browser.extensions]` it turns on, and those load only once allowed on this
machine. Rows are ordinary proxy rows with the
listener's port in `listener_port`. Linux first; HEXE runs the browser as
the current user (running HEXE as root makes it unavailable: Chromium
refuses its sandbox as root and HEXE never disables it), and it needs a
display (`DISPLAY` or `WAYLAND_DISPLAY`).

### `[scanner]`

| Key | Default | Meaning |
|---|---|---|
| `active_checks` | `true` | Offer and run **active** checks: checks that send requests to the target when you start one. While `false`, hexe offers none and starts none: the insertion dropdown and Quick Cast show one greyed row (`Active checks are off · Your setup turns them on`), a rerun and a remembered check are refused, and the Apprentice's `run_check` and `scan` are refused before anything is asked or sent. It is one gate in the engine (every scan runner carries it), not a menu filter. A missing key is read as on **only for a setup that had no such key**: a config that loads and has `[startup] walkthrough_seen` or `setup_seen` set, so a config from before 0.4.2 behaves as before. Where hexe does not know what was chosen, active checks are **off**: for a new user until the *Your setup* card is answered (the card always writes the key, on or off), for the rest of a session in which `config.toml` did not load (the notice says so; they come back when the file names the key, or when the card is answered), and after the card's answer could not be saved (the answer holds until you quit, and a toast says it was not saved). The switch is asked before every request, so turning it off also stops a check that is running. Passive checks are not affected. The example project always has active checks on (the tutorial scans the demo shop on this machine). Settings › Scanner ("Active checks"). |
| `intrusive_checks` | `false` | Offer and run scanner checks whose `class` is `"intrusive"`: checks that change state on the target (a poisoned cache entry, a spent one-time action) or can lock an account. While off they are left out of the insertion dropdown and refused if started another way. Needs `active_checks`: with active checks off no intrusive check runs either. The Apprentice agent can never run one. |
| `passive` | `true` | Run the passive checks (security headers, cookie flags, CORS, JWTs, secrets, disclosure, …) over every recorded row that is **in scope** (an empty scope reads nothing). One exception: `referer-leakage` also reads a recorded request to a host out of scope when its `Referer` is a page in scope, and files the leak under that page. Passive checks send nothing: they read the traffic already in the history, on a worker of their own (a full queue skips rows rather than slowing the proxy), up to 1 MiB of each body. Their issues join the scan issues (`issues.jsonl`). Rows the Scanner and Ritual recorded are not read. |
| `trusted_origins` | `[]` | Origins the project trusts, e.g. `["https://partner.test"]`: `cors-reflected-origin` stays quiet when the origin a response allows with credentials is one of them. |

All four apply at once on a reload of `config.toml` and from Settings ›
Scanner. Where check files are loaded from (that part is read at startup) is
described under [Scanner checks](#scanner-checks).

### `[transmutations]`

| Key | Default | Meaning |
|---|---|---|
| `plugin_ops_outside_workbench` | `false` | Plugin operations (TX-T10, [EXTENSIONS.md](EXTENSIONS.md#transmutation-operations)) always run in the Transmuter's recipe view. Where a recipe runs unattended — per payload (scanner checks, Ritual, Casts) or as the Apprentice's sample run — they are refused unless this is `true`; then each such run may spend 250 ms in plugin operations (a time budget: the bytes may then depend on timing). Only this file sets it: a recipe, a check or a share string never can, and it is not in the Settings tool. |
| `favourites` | 12 decoders and encoders, `url-decode` first | The operations the Transmuter's recipe view lists first, by id, in this order. The star on an operation's row (or `transmuter.recipe.favourite`) adds or removes one and writes this key. An id no operation has is skipped; `[]` lists none. Applied on reload. |
| `process_steps` | `true` | Process steps (`shell`, `python`; playtest PT-L3.3, PT-L2.2) may run. They run only in the Transmuter's recipe view, only on Bake, and only once you confirmed the exact command or code (`Run once` / `Run and remember`); they are refused at build anywhere a recipe runs unattended (scanner checks, Ritual, Casts, the Apprentice), whatever this key says. `false` switches them off everywhere. Only this file sets it, never a project or a recipe. |
| `python.interpreter` | `""` | The python 3 a `python` step runs (`[transmutations.python] interpreter`): a path, or a name on `PATH`; name a virtual environment's interpreter to use its packages. Empty: the first `python3` on `PATH`, else a `python` that reports version 3 (Windows: `py -3`). Started as `<interpreter> -I -B`. |

Applied when the engine starts and on every reload of `config.toml`. A recipe
keeps the setting it was built under: a scanner check built before a change
keeps it until checks are loaded again.

Process steps run in a new empty folder with HEXE's own environment variables
removed, in their own process group (killed on timeout, cancel, a new bake
and quit), and without network where `bwrap` or `unshare` can isolate it
(otherwise the step says `network: not isolated on this machine` and still
runs). A python step's `script = "name.py"` is read from `scripts/python/`
next to `config.toml`. Approvals are machine-local, in
`<data dir>/trust/projects.toml` (see the project trust store,
`docs/design/proposals/playtest-L3-shell-step.md` §4.2): a changed byte of a
command or a script, or a changed `network`, asks again. A share string, an
export or an imported file carries a process step switched off.

### `[tutorial]`

| Key | Default | Meaning |
|---|---|---|
| `mode` | unset (read as `"tips"`) | How much help appears by itself: `"full"` (the tutorial is offered at first start, then live tips and first-visit tours), `"tips"` (live tips and first-visit tours only) or `"off"` (nothing appears by itself). Any other value warns and is read as `"tips"`. |

Hot-reloaded: switching to `"off"` while the tutorial runs pauses it.
`tutorial.start` (palette, menus) starts the tutorial in every mode.

**First start.** After the authorized-use statement and "Your terminal",
HEXE asks once: *Full tutorial* (`"full"`: restarts into the example
project and starts the tutorial; the certificate and proxy steps wait for
its last card, which offers HEXE's own browser first and
`[ Set up my own browser ]` second), *Live tips only* (`"tips"`: the
walkthrough's certificate steps follow) or *No tutorial* (`"off"`). The
answer is written here through the same writer as Settings (comments kept,
off the UI thread); a failed write toasts and the question returns at the
next start. `Esc` decides later: nothing is written and the question
returns at the next start. A config that already has `walkthrough_seen =
true` and no `mode` (an existing user) is never asked and reads as
`"tips"`. Settings › Tutorial edits `mode` too, lists every live tip with a
box (untick to hide one, `All tips` for all), and has *Start the
tutorial*, *Open example project*, *Practice tasks* and *Reset tutorial
progress* (asks first).

**Live tips and first-visit tours** appear by themselves in `"full"` and
`"tips"`: a tip is a one-line strip above the status line (any key carries
on and still does its job; at most three showings; never after *Don't show
again*, `tip.dismiss_forever`, which has no default key); a tour is two to
four Look steps the first time a lens or tool has something in it
(`tutorial.next` goes on, `Esc` skips it for this session, its *Don't show
again* ends that tour; `mode = "off"` ends them all). Neither shows over a
dialog or during the tutorial.

**The tutorial never writes your settings.** Its Settings chapter applies
the theme you pick in memory only and puts the stored config back when the
chapter ends, the tutorial is left or stops; `config.toml` is not touched.

What the tutorial remembers (whether the question was answered or put off,
chapters done, the chapter left, leads found, the lenses toured, each tip's
count and dismissal, the practice tasks done) is **not** here: it lives in
the machine-local state directory's `tutorial.toml` (beside the logs),
written atomically off the UI thread and flushed on quit; an unreadable file
is set aside as `tutorial.toml.bad` and the tutorial starts afresh.
`tutorial.reset` (palette and Settings: *Reset tutorial progress*) forgets
it, after asking. (A `shell_default_noted` key left by an older hexe is
ignored.)

### `[launch]`

| Key | Default | Meaning |
|---|---|---|
| `terminal` | unset (read as `"auto"`) | The terminal `hexe launch` opens: `"auto"` (the first of kitty, ghostty, wezterm, konsole found on `PATH`; Ghostty and Konsole not on macOS), `"kitty"`, `"wezterm"`, `"ghostty"` or `"konsole"`. `hexe launch --term` wins over it. An unknown value warns and is read as `"auto"`; a terminal named here that is not installed (or Ghostty or Konsole on macOS) is an error, not a fallback. |

Read by `hexe launch` only, before HEXE starts. On every launch HEXE writes
its terminal config to `term/` in the cache directory (`~/.cache/hexe/term/`
on Linux; directory 0700, file 0600, written atomically, never through a
symlink): the terminal's shortcuts and mouse actions cleared except
`Ctrl+Shift+V` paste, no bell, no close confirmation. Your own terminal
config (kitty's `kitty.conf`, your `wezterm.lua`, Ghostty's default files)
is loaded first for colours and fonts unless `--no-user-style`; HEXE's
override file next to this `config.toml` is loaded last:
`kitty.local.conf`, `wezterm.local.lua` (return a table of settings, or a
function given the config), `ghostty.local.conf` or
`konsole.local.profile`. A path HEXE cannot
write safely into that format (a newline anywhere; `$` for kitty; `"` for
Ghostty; `:` for Konsole) stops the launch with an error.

Konsole needs several files (`term/konsole/`): the profile, its key table,
colours, a shortcut scheme, a small system-level `konsolerc` that selects
the scheme and the window's state. Konsole is started with
`XDG_CONFIG_DIRS`, `XDG_DATA_DIRS` and `XDG_STATE_HOME` pointing at them, and
the profile gives HEXE the original values back. Your `konsolerc` is still
read and is never written by HEXE. `konsole.local.profile` is appended to
the profile, so its keys win (`[Appearance]` `Font=Hack,12`). Your own
Konsole profiles are not read, so `--no-user-style` changes nothing there.

`hexe konsole install` puts the profile into your own Konsole directory
(`~/.local/share/konsole`) and `hexe konsole remove` deletes it again.
Neither reads this file or changes `konsolerc` or your default profile.

### `[a11y]`

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `false` | Publish HEXE's window to local assistive technology (screen readers) through AT-SPI (Linux). Needs a build with the `a11y` cargo feature (`cargo build --features a11y`; off by default); a build without it shows one toast saying so. |

While it is off (the default) or the build has no `a11y` feature, nothing
contacts D-Bus and no tree is built for it. While it is on, HEXE publishes
its window's semantic tree from a dedicated thread whenever it changes:
roles, names, values, state, the visible window of a long list with its
total and each row's position. Text a target or a plugin wrote is escaped
(no control, bidi or zero-width characters) and marked (AT-SPI class
`hexe-untrusted`); it never becomes a node's name. Only navigation can be
run from outside (open a lens, a place, a tab, a menu or a view: the same
allowlist as the Apprentice's `ui_act`); nothing that sends traffic,
changes scope, forwards or drops an intercepted message or writes a file.
Requests are refused while a dialog, a menu or a mode is open. If the
platform's accessibility layer fails (an unrecoverable D-Bus error), the
export turns itself off with a toast and stays off until HEXE restarts; the
session and the terminal are not affected. Hot-reloaded.

### `[clipboard]`

Where Copy (`Ctrl+C`), Cut (`Ctrl+X`), Copy URL, Copy as curl command and
Copy as HTTP request put text, and what Paste (`Ctrl+V`) reads.

| Key | Default | Meaning |
|---|---|---|
| `backend` | `"auto"` | `"auto"`: OSC 52 plus the native clipboard on a local desktop session (not over SSH). `"osc52"`: OSC 52 only. `"native"`: the native clipboard only. `"internal"`: hexe's own clipboard only. |
| `osc52_max_bytes` | `100000` | Largest OSC 52 sequence sent (the base64 text is about 4/3 of the copy). Bigger copies stay in hexe and the toast warns `Copied to hexe only · too big for OSC 52`. `1024`..=`10485760`. |

**OSC 52** asks the terminal to set the clipboard with an escape sequence,
so it works over SSH and in most modern terminals (kitty, WezTerm,
Alacritty, foot, iTerm2, Windows Terminal, recent xterm and GNOME
Terminal). hexe writes it on the UI thread between frames. A terminal
without OSC 52 ignores it silently, so hexe cannot tell; use `"native"` or
`"internal"` there. In tmux, `set -g set-clipboard on` lets it through.
Many terminals drop sequences over about 100 KB, hence the cap.

**Native** uses X11 (Wayland sessions through XWayland's `DISPLAY`),
macOS or Windows, from a worker thread so a slow clipboard owner never
stalls the UI. It is the `native-clipboard` cargo feature (on by default;
`--no-default-features` leaves it out). If it fails, a toast says so once
and hexe carries on with OSC 52 and its own copy.

**Paste.** hexe always keeps its own copy of the last copy. `Ctrl+V`
pastes from the native clipboard when that backend is in use, else that
copy. hexe never reads the terminal's clipboard (an OSC 52 read would let
anything in the terminal read yours): paste text from other programs with
the terminal's own paste (`Ctrl+Shift+V`, `Cmd+V`, middle click), which
arrives as a bracketed paste.

Copies are text: bytes that are not valid UTF-8 become U+FFFD, and the
toast says so. Cut refuses such a selection (it would delete bytes the
clipboard cannot hold); use Convert selection → Base64-encode first, or
Delete. Applied on reload.

### `[render]`

The Render view of responses (`docs/ux/render.md`): the **Raw | Render**
chips on Proxy › HTTP history's Response pane, Recast's Response pane and
Oracle's HTTP response. Every response body is treated as hostile.
The kind of content is decided by the **decoded body's bytes** (PNG/JPEG/…
magic, `%PDF-`, an `<svg>` or HTML root), never by `Content-Type`, which is
only shown as a hint when it disagrees.

**Not configurable, on purpose:** the render sandbox, JavaScript (always
off) and network access (always isolated). There is no key for them. A key
that tries (`no_sandbox`, `javascript`, `network`, `extra_args`, …) is
reported as `` `render.chromium.no_sandbox` ignored: the render sandbox,
JavaScript and network isolation are always on and cannot be configured ``
and changes nothing.

**Validation.** Unlike most sections, a value of the right type that is not
allowed falls back to its default with a warning, and a number past a hard
maximum is clamped to it with a warning (`[render] pdf.max_pages = 500 is
over the hard maximum 20; using 20`). A value of the wrong type is still an
error with file, line and column. The engine clamps again whatever it is
given, so no setting can raise a cap.

**Hot reload.** Saving a change to `[render]` empties the render cache and
re-renders what is shown.

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | `false` hides the Raw \| Render chips (responses show raw). |
| `image_backend` | `"builtin"` | Who draws pictures (images, SVG). `"builtin"`: hexe's own encoders for kitty graphics, iTerm2 inline images, Sixel and Unicode half blocks; no side effects on your terminal or tmux. `"ratatui-image"`: the `ratatui-image` crate, only in builds with the cargo feature `render-ratatui-image` (needs **Rust ≥ 1.90**; see the README). In a build without it the value is kept, a warning says `ratatui-image isn't in this build · using builtin`, and builtin draws. Anything else is a warning and means `"builtin"`. |
| `protocol` | `"auto"` | How pictures reach the terminal. `"auto"`: asked at startup together with the other terminal probes (kitty graphics query, Sixel in the device attributes, cell size with `CSI 16 t` / `CSI 14 t`; iTerm2 from `TERM_PROGRAM` / `LC_TERMINAL`), in the order kitty → iTerm2 → Sixel → half blocks. **Inside tmux** (`$TMUX` set, or `TERM` / `TERM_PROGRAM` naming tmux) tmux answers those queries itself and knows no kitty graphics, so the terminal around it is asked too, through tmux passthrough, and tmux is asked which terminal that is (`tmux display-message -p '#{client_termname}|#{client_termtype}'`, read once at startup, off the UI thread, at most 250 ms). A kitty picture can only be placed through tmux as placeholder cells (see `kitty_placeholders`), and not every terminal that answers the kitty query draws those, so the answer alone is not enough: **kitty ≥ 0.28 and Ghostty** get kitty (placeholders); **WezTerm and iTerm2** get iTerm2 pictures through passthrough (WezTerm 20240203 answers the kitty query but draws a placeholder picture at the window's top-left, over the UI); for **any other terminal, or when tmux cannot say** (no `tmux` to run on this host, no client attached, a kitty older than 0.28), `auto` sends no kitty picture: Sixel if there is, else half blocks, and the Render footer reads `halfblocks · kitty placeholders unconfirmed`. If your terminal does draw kitty placeholders, set `kitty_placeholders = true` or `protocol = "kitty"`: both are taken at your word. The terminal is read once: after re-attaching the tmux session from another terminal, restart hexe. **Sixel inside tmux** is tmux's own business (tmux ≥ 3.4 built with Sixel parses the picture and draws it again for the terminal; no passthrough needed), and `auto` picks it when both ends can: tmux's own device attributes list Sixel (`ESC[?1;2;4c`; tmux says that in every terminal, so it is not enough) **and** tmux's terminal features for its client list `sixel` (the third field of the same `tmux display-message`, `#{client_termfeatures}`; tmux sets it when the terminal's own device attributes list Sixel: foot, WezTerm, mlterm, contour, Konsole, xterm started as a VT340 (`xterm -ti vt340`), …; a plain xterm does not, and gets half blocks). If tmux has the feature wrong, fix it there (`set -as terminal-features ',xterm*:sixel'`) or set `protocol = "sixel"`. With tmux's `allow-passthrough` **off** nothing can get through: hexe reads the option once at startup (`tmux show-options -Apv allow-passthrough`, off the UI thread, at most 250 ms; it never changes tmux) and, when it is off or nothing answers through tmux, draws half blocks instead, also under `protocol = "kitty"` or `"iterm2"`, and says once `Pictures need tmux: set -g allow-passthrough on` (turn it on in tmux, then restart hexe); the Render footer reads `halfblocks · tmux passthrough off` for as long as that holds. `"kitty"`, `"iterm2"`, `"sixel"` force a protocol (tmux, SSH); `"halfblocks"` uses Unicode half blocks only, which work everywhere (colours follow `[ui] color`: truecolor, 256, 16; without colour each cell is a shade). Anything else is a warning and means `"auto"`. `graphics` is the old name of this key and is still read: it applies while `protocol` is `"auto"`; when both choose a protocol, `protocol` wins with a warning. |
| `chromium_on_halfblocks` | `true` | Render HTML with Chromium (builds with `render-chromium`) also when pictures can only be drawn as Unicode half blocks: terminals without kitty graphics, iTerm2 images or Sixel, `protocol = "halfblocks"`, and tmux when no protocol was detected through it. The page is then a low-resolution half-block picture (one half block is about 8 × 8 CSS px) that still shows the layout and colours; its width is the pane's columns × the measured cell width, or 8 px a column when nothing was measured. `false`: Chromium is unavailable there (`no terminal graphics`), `auto` shows HTML text, and a pinned `html = "html.chromium"` says so in a muted row. Not in Settings; edit `config.toml`. |
| `cell_px` | unset (`"auto"`) | One terminal cell in pixels, `[width, height]`, each 1..=64, e.g. `cell_px = [20, 40]`. It is the **fallback when the terminal measures nothing**. The cell is measured at startup with the other probes and again after every resize (`CSI 16 t`, else window pixels from `CSI 14 t` ÷ columns and rows, else the tty's own pixel size from `TIOCGWINSZ` ÷ columns and rows). **A measured cell wins over `cell_px`**: a picture sized from a wrong cell is squeezed or, with Sixel, overflows its pane. When both exist and differ by more than 15 %, the log has a warning and one toast names the measured cell (`cell_px 64×64 ignored · terminal says 8×16`). With nothing measured and `cell_px` unset, 10 × 20 is assumed. Exception: inside tmux with kitty or iTerm2 pictures the answer is tmux's own guess, not the outer terminal that draws the picture, so a set `cell_px` still wins there (`cell_px 8×16 kept · tmux says 16×32`); Sixel inside tmux always uses tmux's answer, because tmux lays the Sixel out itself. Use `cell_px` when tmux or SSH gives no or a wrong answer and pictures or Chromium screenshots look blurry (they are encoded for 10 × 20 cells and stretched over bigger real cells). To measure it, run `printf '\033[16t'` in the terminal **outside tmux** (inside tmux, tmux answers with its own idea of the size): the reply `ESC[6;<h>;<w>t` lands on the prompt as typed text (`^[[6;40;20t` = height 40, width 20); or divide the window's size in pixels by its columns and rows. To check what hexe used, look for the `render graphics` line in the log file: `cell_source="[render] cell_px"` means this value took effect (`reported`, `window`, `tty`, `default` otherwise; `measured=` is what the terminal said). After a resize the line is `render graphics measured again`. Any other value (wrong type or length, 0, over 64, negative) is a warning naming the value and means `"auto"`. Not in Settings; edit `config.toml`. |
| `allow_tmux_passthrough` | `false` | Inside tmux, `ratatui-image` is only used when this is `true`, because it runs **`tmux set -p allow-passthrough on`**, which changes the current pane's tmux option (hexe runs it off the UI thread, once per protocol). Otherwise builtin draws, with the notice `ratatui-image needs allow_tmux_passthrough = true under tmux · using builtin`. Builtin never changes tmux: its kitty and iTerm2 pictures are wrapped for passthrough and only show if you enabled `allow-passthrough` yourself (Sixel goes to tmux ≥ 3.4 directly, see `protocol`); the half blocks under them show otherwise. **Global config only**: a project's `[settings.render] allow_tmux_passthrough` is ignored with a warning (QA-2962). |
| `kitty_placeholders` | `false` | Draw kitty pictures through **Unicode placeholders** outside tmux too. **Inside tmux they always are**, whatever this says: a kitty picture placed "at the cursor" lands at the outer terminal's cursor there (top-left, over the UI), so hexe sends the image with a virtual placement (`a=T,U=1`, wrapped for passthrough) and writes the picture's cells as text (U+10EEEE with row and column marks; the image id is the cell's foreground colour, a 256-colour index, so tmux need not know true colour). tmux then moves, clips and clears the picture like any other text. Needs kitty ≥ 0.28 (or another terminal with kitty placeholders, e.g. Ghostty) and, inside tmux, `allow-passthrough on`. `true` is for other multiplexers or wrappers that only pass text through, **and it is your word that the terminal draws placeholders**: inside tmux, `protocol = "auto"` then picks kitty for any terminal that answers the kitty query through passthrough, not only for the ones hexe knows (kitty ≥ 0.28, Ghostty; see `protocol`). Do not set it for WezTerm (20240203 draws the picture over the UI instead). A picture is at most 297 × 297 cells this way (the rest shows half blocks). Not in Settings; edit `config.toml`. |
| `cache_mb` | `128` | Memory for rendered results, MiB, least recently used dropped first. 1..=1024 (clamped). |

**Pictures.** Images (PNG, JPEG, GIF first frame, WebP, BMP, ICO; pure-Rust
decoders) and SVG (`resvg`) are decoded off the UI thread with hard caps:
input ≤ 32 MiB (and the `max_body_mb` cap), at most 16 384 px a side and
16 Mpx, ≤ 192 MiB decoder memory; SVG ≤ 8 MiB, ≤ 50 000 nodes counting
`<use>` expansion, nesting ≤ 128, no XML entities, rasterised to fit 1024 px.
SVG never loads anything: `<image href>` other than a `data:` PNG/JPEG/GIF/
WebP within the caps is refused, there is no font database (so `<text>` is
not drawn and no system font is read). A picture is fitted to the pane
(natural size, scaled down, aspect kept) and centred, with a footer
`PNG · 640 × 480 px · builtin · kitty`; scaling and protocol encoding run
off the UI thread, cached per size, and redo on resize.

**Building with `ratatui-image`.** The second backend is the off-by-default
cargo feature `render-ratatui-image` on `hexe-tui`:
`cargo build -p hexe-tui --features render-ratatui-image`. It needs **Rust
1.90 or newer** (its Sixel encoder pulls `icy_sixel` → `quantette`, which
need 1.90); the default build keeps hexe's MSRV of 1.88. hexe builds its
picker from the cell size the startup probe measured and the protocol
chosen above; it never lets `ratatui-image` query the terminal itself (that
would steal typed keys from hexe's one stdin reader).

**This session.** The palette's "Next render image backend (this
session)" and "Next render image protocol (this session)" switch without
editing the file; "Save render image backend and protocol as default"
writes `image_backend` and `protocol` here (comments kept, a symlinked
`config.toml` stays a link). Editing either key in the file replaces the
session's pick.

#### `[render.renderer]`

One key per kind of content: `html`, `pdf`, `image`, `svg`. Each is
`"auto"` (the best renderer available here), `"off"` (do not render this
kind; the Render chip says so) or a renderer id for that kind:

| Kind | Renderer ids, in `auto` order |
|---|---|
| `image` | `image`, `body` |
| `svg` | `svg`, `svg.source`, `body` |
| `html` | `html.chromium`, `html.text`, `html.source`, `body` |
| `pdf` | `pdf.hayro`, `pdf.pdfium`, `pdf.mupdf`, `pdf.text`, `body` |

`body` ("Decoded body") shows the body after de-chunking and
`Content-Encoding` (gzip, deflate, br, zstd) as text, or as a hex dump when
it is binary; control bytes, invalid UTF-8 and invisible or bidi characters
are shown as escapes. It renders anything. `image` and `svg` draw pictures
(see **Pictures** above) and `svg.source` shows the SVG's text.
`html.text` lays the page out as text for the pane's width (headings,
lists, tables, links in the accent colour with their targets as numbered
footnotes; links are never followed, nothing is fetched, no script runs);
forms are shown as a `form POST /path` row and `[input: name]`,
`[hidden: name=value]`, `[button: label]` labels;
`html.source` shows the markup highlighted like the editor. Both pick the
charset like a browser: byte-order mark, then the `Content-Type` charset,
then a `<meta>` in the first 1024 bytes, else UTF-8 when the bytes are
valid UTF-8 and windows-1252 otherwise. `html.text` lays out at most 4 MiB,
200 levels of nesting and 200,000 elements, saying so when it stops
earlier. The other ids arrive with later releases or cargo features. Under `auto`, a renderer
that fails on a response (a corrupt image, an SVG over its caps) hands over
to the next one with a warning row (`SVG failed: SVG has over 50000 nodes
… · showing SVG source`); a renderer you picked fails with its reason. Choosing one that
is not available here is not an error: the Render view falls back along the
`auto` order and says so in one line (`Chromium unavailable (not compiled
in) · showing Decoded body`). A fallback never runs a renderer with less
isolation. An id that is not a renderer for that kind is a warning and
means `"auto"`.

`auto` resolution (as renderers arrive): HTML uses `html.chromium` when it
is compiled in, its binary is found, its sandbox starts and the terminal
has a graphics protocol, else `html.text`. PDF uses the first available of
`pdf.hayro`, `pdf.pdfium`, `pdf.mupdf` with a graphics protocol, else
`pdf.text`. With half blocks (`[render] protocol = "halfblocks"`, or no
pixel protocol detected) only `auto` passes over `html.chromium` and
`pdf.hayro`: naming one here, or picking it with `Alt+N` / `F6`, draws it
in half blocks. Images and SVG draw with the protocol in use, else half
blocks; SVG falls back to `svg.source` only if rasterising fails.

"Save renderer as default for HTML" (and for images, SVG, PDF) in the palette writes
the renderer shown for the current response here; your comments and layout
are kept.

#### `[render.chromium]`

**This section has no effect unless hexe was built with the cargo feature
`render-chromium` (off by default):**
`cargo build -p hexe-tui --features render-chromium`. It is off by default
because it launches a real browser engine on attacker-controlled HTML; even
with the isolation below, the safe choice for most users is the pure-Rust
`html.text` renderer. What `html.chromium` produces is a **screenshot** of
the page with JavaScript off and no images loaded (R5) — a quick preview to
recognise a login or error page, not a faithful browser view, and not proof
that a page is safe.

Used by `html.chromium`: HTML drawn by a headless Chromium, as a picture of
the whole page at the pane's width (scroll it like text; it is drawn again
for the new width 300 ms after a resize). It drives a **system** Chromium or
Chrome (nothing is downloaded) through `chromiumoxide` and needs **Linux**
with **`bwrap`** (bubblewrap) or util-linux **`unshare`** that may create
user and network namespaces.

Under `[render.renderer] html = "auto"`, Chromium is used whenever it is
available. With a pixel graphics protocol (kitty, iTerm2, Sixel) the page
is drawn in real pixels; without one (a terminal with no graphics,
`[render] protocol = "halfblocks"`, tmux when no protocol was detected
through it) it is drawn as a **half-block picture**: low resolution, but
the layout and colours read. Set `[render] chromium_on_halfblocks = false`
to keep HTML text there instead: under `html = "auto"` the Render view
then shows `html.text` and **no extra row** (no pixel protocol is an
expected fact about the terminal, not a fault, so `auto` picks the next
renderer without a word). Only a pinned `html = "html.chromium"` adds
the muted row `Chromium unavailable (no terminal graphics) · showing HTML
text`. For a sharp
page set `[render] protocol` to `"kitty"`, `"iterm2"` or `"sixel"` (for
tmux/SSH), or run a graphics-capable terminal.

Isolation, none of it configurable: Chromium's own sandbox is always on
(if it cannot start, Chromium is unavailable and the view says why, e.g.
`Chromium unavailable (sandbox could not start: No usable sandbox!) ·
showing HTML text`); the browser runs in a new network namespace with no
network at all (without `bwrap`/`unshare`, or off Linux, it is unavailable:
`neither bwrap nor unshare found for network isolation`); a proxy that
leads nowhere (`127.0.0.1:9`) and flags that turn off background
networking, updates, sync, crash reports, DNS prefetch and WebRTC UDP; a
fresh private (0700) profile per launch under a short base directory
(`$XDG_RUNTIME_DIR`, `/tmp` or the temp dir — the shortest, so a long
`$TMPDIR` does not overflow the sandbox's socket path), deleted afterwards
(profiles left by a crash are removed at the next start; Chromium's own
scratch dirs are kept inside the profile, so nothing is left in the temp
dir). Each page: JavaScript off (`Emulation.setScriptExecutionDisabled`),
service workers bypassed, downloads denied, content given to a fresh `about:blank` page
only after request interception is on. When the response's URL is known (Proxy
history rows, Recast sends) the page is loaded **as that URL's document**: HEXE
answers the one document request itself with the stored body, so relative
URLs (`src="/logo.png"`) resolve as they did on the wire and are looked up in
history; the URL is never fetched. Every request is refused except
images, which follow `images` below: under `history-only` (the default) an
image is served from **this project's history** — the newest 2xx response
for the image's exact URL, decoded and confirmed to really be an image by
its magic bytes, fulfilled to the browser with no network at all; an image
not in history is refused. Non-image requests are always refused and never
reach the network. The footer counts both (`12 requests blocked · 3 images
from history`). A page that tries to navigate (meta refresh, a
link target) or open a window is abandoned (`the page tried to navigate to
… · blocked`; under `auto` HTML text shows instead). One browser
at most, one page at a time; a render over `timeout_secs` closes its page;
a crashed browser is restarted on the next render (three crashes in a row
make it unavailable until the settings change); an idle browser exits after
two minutes; leaving the tab mid-render cancels it. Pages are cut at
16 000 px (or 16 Mpx) tall, with a notice.

While a render is pending the view names the renderer and the elapsed time
against the timeout (`Rendering with Chromium… 4s / 10s`). Whenever
Chromium is unavailable for a fault, or a render fails or times out, the
reason stays on screen as a visible warning row
(`Chromium unavailable (<reason>) · showing HTML text`) — under `auto` as
well, not only when `html.chromium` is pinned.

| Key | Default | Meaning |
|---|---|---|
| `binary` | `""` | The browser; empty searches `PATH` for `chromium`, `chromium-browser`, `google-chrome`, `google-chrome-stable`, `chrome`. A name is searched on `PATH`; a path must be absolute. Not found: `Chromium unavailable (chromium not found)`. Changing it restarts the browser and retries an unavailable one. **Global config only**: a project's `[settings.render.chromium] binary` is ignored with a warning (see below). |
| `timeout_secs` | `10` | Seconds before a render is abandoned. Also bounds every other renderer. 1..=30. |
| `viewport` | `"auto"` | Layout width of the page: `"auto"` (the pane: its width in cells × the cell width the terminal reported, or `[render] cell_px`, divided by `scale`, kept within 320..=2560 CSS px; 1024 before the pane was drawn) or CSS pixels, 320..=2560 (then a resize does not render again). Under `"auto"` the picture is exactly the pane's pixels wide, so it is shown without being resized. |
| `scale` | `"auto"` | Device pixels per CSS pixel of the screenshot (the browser's device scale factor): `"auto"`, `1`, `2` or `3`. `"auto"` is `clamp(round(cell height in px / 20), 1, 3)`: a page's default 16 px text sits on a line about 20 CSS px tall, so page text comes out about as tall as the terminal's own and is drawn at the screen's resolution instead of being scaled up (1 on 10×20 px cells, 2 on 20×40, 3 from 50 px cells; 1 when the cell size is unknown). `"auto"` goes above 1 only where the picture is shown pixel for pixel, that is under `viewport = "auto"`: with a fixed `viewport` (a picture that wide is shown as it is or shrunk to the pane, never enlarged) and before the pane was drawn, `"auto"` is 1; in a pane narrower than `320 × scale` px it is the highest scale at which the picture is still the pane's pixels (`pane px / 320`, rounded down, at least 1). A number is used as you set it, also with a fixed `viewport`. The picture caps are in device pixels (16 Mpx, 16 384 px a side, and 16 000 CSS px), so a higher scale captures less of a very long page (`Page cut at …` is shown): at scale 2 at most 8192 CSS px, at scale 3 at most 5461, less on a wide pane. Set `scale = 1` to capture the most. Out of range is clamped with a warning. Hot-reloaded; not in the Settings tool yet. |
| `images` | `"history-only"` | Images in rendered HTML: `"none"` (every image refused), or `"history-only"` (served from this project's history by exact URL, magic-checked; a miss is refused; **nothing is ever fetched**). `"history+live-in-scope"` (hexe's own client, never the proxy, GET only, no cookies, scope-checked per hop) is a **per-project opt-in** that is OFF by default: setting it in the **global** config is a warning and means `"history-only"` — it is honoured only in a project's own `[settings.render.chromium] images` (see [Per-project render overrides](#per-project-render-overrides-r10)). |

#### `[render.pdf]`

**The `pdf.hayro` renderer is off by default, and when on it spawns a
subprocess to parse an untrusted PDF.** It has no effect unless hexe was
built with the cargo feature `render-pdf-hayro`
(`cargo build -p hexe-tui --features render-pdf-hayro`). Because a PDF
response is attacker-controlled, hexe never parses it in the main process:
it re-invokes **itself** as a hidden `hexe --render-worker pdf` subprocess
running the pure-Rust [`hayro`](https://docs.rs/hayro) rasteriser. Without
the feature, a PDF response resolves (under `pdf = "auto"`) to `body`, which
shows the raw bytes.

The renderer draws the first pages of a PDF as pictures, stacked top to
bottom and scrolled like a long HTML page. `auto` picks it with a pixel
graphics protocol (kitty, iTerm2, Sixel) and `pdf.text` otherwise; with
half blocks `pdf = "pdf.hayro"` or `Alt+N` / `F6` draws the pages in half
blocks.

The worker's isolation is **not configurable** (matching the Chromium
renderer's model). Where Linux `bwrap`/`unshare` is present it runs in a new
network namespace — then it is **sandboxed**; where neither is found (or off
Linux) it runs directly and is **resource-limited** only, and the Render
view shows `⚠ no network sandbox (bwrap/unshare not found)`. Either way it
drops its own address-space, CPU-time and open-file limits, inherits no file
descriptors beyond its pipe, is killed if it overruns the render timeout,
and **never causes an outbound connection** — hayro opens no sockets, so
egress is zero with or without a namespace. hayro has no JavaScript engine
and never acts on a PDF's actions, forms or embedded files. The caps below
may only be **lowered**; a larger value is clamped to the hard maximum with
a warning, the input is capped at 32 MiB (`max_body_mb.pdf`) and the total
output at 16 Mpx. When a document has more pages than `max_pages`, the view
says `showing pages 1–N of M` rather than dropping the rest silently.

| Key | Default | Meaning |
|---|---|---|
| `max_pages` | `5` | Pages rendered (and extracted by `pdf.text`). 1..=20. |
| `dpi` | `110` | Resolution. 36..=200. |

##### `pdf.text` (text extraction)

With the same `render-pdf-hayro` feature, `pdf = "pdf.text"` (or `auto` on a
terminal **without** a graphics protocol) extracts a PDF's page text in the
**same** `hexe --render-worker pdf` subprocess — the same process, rlimit,
kill-timeout and (where `bwrap`/`unshare` is present) network-namespace
isolation as the rasteriser, so egress stays zero. The text is shown in a
read-only view with the decoded-body glyph rules: control bytes and bidi or
zero-width characters appear as visible escapes, and the output is capped
(1 MiB, with a truncation note). It needs no graphics protocol, so it is the
PDF view a tester can always reach.

Extraction is **minimal and font-naive**: hayro 0.4 has no text API and its
drawing callbacks expose only glyph outlines, so hexe walks the page content
stream and collects the show-text operands, decoding them best-effort as
Latin-1 (dropping NUL bytes so simple two-byte CID text still reads). Plain
PDFs in standard fonts come out cleanly; CID/Type0 fonts with a custom
encoding, or text that needs a `ToUnicode` map, can be garbled — the view
says so, and `pdf.text` is a convenience, not a forensic tool.

##### Further PDF engines (reserved seams)

Two more engine ids exist in the `pdf` setting but are **not implemented** in
this release; they are feature seams only. Selecting one shows one honest
line and falls through `auto` to `pdf.hayro` / `pdf.text` / `body`:

| Id | Cargo feature | Status |
|---|---|---|
| `pdf.pdfium` | `render-pdf-pdfium` | Reserved. Would need the system `libpdfium` shared library. Not built; pulls no dependency. |
| `pdf.mupdf` | `render-pdf-mupdf` | Reserved. Not built; pulls no dependency. |

**MuPDF licence warning.** MuPDF is **AGPL-3.0**. A hexe build that enables
`render-pdf-mupdf` would be a combined work that must be distributed under
AGPL terms, including offering source to users who interact with it over a
network. For this reason `render-pdf-mupdf` is **never** in the default
features, in any release binary, or in `cargo install` defaults, and must not
be enabled for published artifacts. The feature exists today only so the id
and this note have a home.

#### `[render.limits]`

| Key | Default | Meaning |
|---|---|---|
| `max_body_mb` | `{ html = 5, svg = 2, pdf = 32, image = 16 }` | Largest decoded body rendered per kind, MiB; a bigger one is shown with `body` instead, with a notice. Hard maxima: html 16, svg 8, pdf 32, image 32. Keys you leave out keep their default. |
| `max_images` | `50` | Images one HTML render may load. 0..=200. |

#### Per-project render overrides (R10)

A project may carry its own `[render]` settings in its manifest
(`<project>/project.toml`), under the `[settings.render]` table. They are
**layered over** the global `[render]`: the resolution is **global → project
→ per-response quick switch** (`Alt+N` / `F6` picks a renderer for the one
response on screen, the top layer). The project layer wins key by key; a key
the project does not set keeps the global value. The keys and their types are
exactly the global `[render]` ones, just nested under `[settings.render]`:

```toml
# <project>/project.toml
[settings.render.renderer]
html = "html.chromium"        # this project prefers the real browser

[settings.render.chromium]
images = "history+live-in-scope"   # per-project opt-in; see below
```

Edits made in-app go through the same atomic, comment-preserving writer the
Settings tool uses (J5).

**A project never names a program.** `[settings.render.chromium] binary` is
not taken from a project: a project folder may come from someone else, and
this key decides which program the Render view starts. The key is dropped,
whatever its value, the browser stays the one from `config.toml` (or the
`PATH` search), and hexe warns once at start: `Project:
[settings.render.chromium] binary ignored; set [render.chromium] binary in
config.toml`. The project's other render keys apply as before. `binary` is
the only `[render]` key that names a program, a path to execute or
command-line arguments (the section has no key for arguments at all); the
same rule keeps `[browser]`, `[tools.*]`, `[[actions]]` and `[editors]` out
of `project.toml` altogether.

`[settings.render] allow_tmux_passthrough` is refused the same way
(QA-2962): it makes hexe run `tmux set -p allow-passthrough on` on your
pane, a change outside hexe that a received project must not switch on.
Set it in `config.toml`'s `[render]`; a project value, `true` or `false`,
is ignored with `Project: [settings.render] allow_tmux_passthrough
ignored; set [render] allow_tmux_passthrough in config.toml`.

The warning comes at every start while the key is in the file; the next
time hexe saves the project's manifest (a rename, a settings change) it
drops the refused keys, and the warning stops.

**Live in-scope image loading is a per-project opt-in (OFF by default).**
Only a project's own `[settings.render.chromium] images =
"history+live-in-scope"` turns it on; the same value in the global config is
refused with a warning and means `"history-only"`, and a project that does
not set `images` never inherits a global opt-in. When a project opts in,
Chromium renders for that project serve an image not in history with a live
fetch using hexe's **own** client (never the proxy listener, so it never
enters history or hits intercept/match-replace): GET only, no cookies or
`Authorization`, a timeout, a size cap, and at most 3 redirects, **every hop
re-checked against the project scope** and refused if it leaves scope. Any
project without the opt-in stays history-only — **zero egress**. Because the
opt-in changes that zero-egress guarantee, hexe shows a notice at start for a
project that has it on.

### OAST: interactsh servers

The interactsh backend (K2) has **no default server**: you pick one
explicitly (a public ProjectDiscovery server such as `oast.fun` or
`oast.pro`, or a self-hosted `interactsh-server`). Whoever runs the server
sees every interaction with your payloads, including the target's (or its
resolver's) IP address and full HTTP requests.

The offline test suite uses a mock server. A live test against a real
server is opt-in: it is `#[ignore]`d and also skips unless
`HEXE_LIVE_INTERACTSH` names the server.

```sh
HEXE_LIVE_INTERACTSH=https://oast.fun \
  cargo test -p hexe-core --test oast_interactsh_live -- --ignored --nocapture
```

It registers one client, sends a DNS lookup and an HTTP GET to its own payload
hostnames from your machine, checks that both come back, checks that a
persisted and restored client still decrypts, and deregisters. The server
operator sees those requests and your public IP address. The transcript on
stderr leaves out the poll secret and keys.

### `[jobs]`

External tools started from the Tools tab (nmap, ffuf, subfinder; later
the Target tab's service actions) run as background **jobs**
(`docs/ux/jobs.md`). Read at startup.

| Key | Default | Meaning |
|---|---|---|
| `max_concurrent` | `4` | Jobs running at once, over all hosts, `1`..=`64`. The rest wait in the queue. |
| `per_host_concurrent` | `1` | Jobs running at once against the same host, `1`..=`16`. A job whose host is busy waits; jobs for other hosts start past it. A batch (L10, `Run action on matching services…`) queues one job per service, so this paces it. |
| `per_host_min_interval_ms` | `0` | Least time between two job starts against the same host, `0`..=`3600000`. |
| `timeout_secs` | `3600` | A job running longer is stopped and marked failed (`timed out`), `0`..=`604800`; `0` never stops a job. |
| `kill_grace_ms` | `3000` | Cancel (and the timeout) sends `SIGTERM` to the job's whole process group, then `SIGKILL` after this many milliseconds, `100`..=`60000`. |
| `scrollback_lines` | `5000` | Output lines kept per job for the live output pane, `100`..=`100000`. The full output is stored with the job. |
| `temp_dir` | `jobs` in the data directory | Where each job's private working directory is made (`~` is your home). The default is `<data dir>/jobs` (Linux: `~/.local/state/hexe/jobs`, or below `--data-dir`), not the system temp dir: `/tmp` is often RAM, and a download is written here before it is kept. The credential file of a login is written here too (0600, overwritten and deleted when the tool ends). |

**How a job runs.** No shell is involved: the command is the argv shown in
the confirmation. stdin is closed. Each job runs in its own process group,
so cancelling also stops the processes it started. Its working directory
is a private directory (mode `0700`) where tools that write a file (ffuf
`-o`) write it; hexe reads the result, stores it and deletes the
directory. The environment is hexe's, except that `HTTP_PROXY`,
`HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY` and `FTP_PROXY` (either case) are
removed, so a proxy meant for your browser never silently routes a scan.
Quitting, `SIGTERM`, `SIGINT` and closing the terminal (`SIGHUP`) stop
every job first. If hexe itself is killed outright (`kill -9`, a crash),
running jobs survive it. Stdout and stderr lines each keep their
order; between the two streams they are shown in the order hexe reads
them, which for lines printed at the same instant (or a tool that buffers
its stdout) is not always the order they were printed in.

**Storage.** Every job is stored in the project's `assets.sqlite` (0600):
the command (secrets replaced by `«cred:<label>»`; a value hexe recognises
as a credential in the arguments, such as the value of an `Authorization:`,
`Cookie:` or API-key header, a URL password or `password=…`, as
`«redacted»`, the header name kept; the same holds for the log, the output
lines, the raw output and the results), start and end time,
exit code or signal, whether it was cancelled or timed out, the scope
decision and any override you confirmed (who, when), the raw output the
tool's parser read (at most 64 MiB) and its output lines (at most 8 MiB),
both zstd-compressed with the pure-Rust `ruzstd` encoder (stored
uncompressed if that fails), and the parsed results. Jobs still queued or
running when hexe stops are shown as `interrupted` next time.

### `[findings]`

The Findings tool (`docs/ux/findings.md`, `docs/FINDINGS.md`). Applied on
reload.

| Key | Default | Meaning |
|---|---|---|
| `duplicate_title_similarity` | `0.75` | Possible-duplicate hints (V4): two findings on a shared host count as possible duplicates when they share a CWE, or when their normalised titles (lowercase words) are at least this similar, `0.0`..=`1.0` (Dice coefficient over letter pairs; `1.0` only equal titles). Without hosts the title alone decides. A hint never merges anything; Dismiss is remembered per pair. |

### `[target]`

Target and the URLs it found (L7). Applied on reload.

| Key | Default | Meaning |
|---|---|---|
| `url_template` | `"session"` | What a discovered URL (an ffuf hit, Send example request to Recast) opens with in Recast. `"session"`: the newest same-origin (scheme, host, port), in-scope Proxy or Recast request is the template, preferring one with `Cookie` or `Authorization` and a 2xx answer; its headers are carried (Cookie, Authorization, User-Agent, Accept-*, custom `X-*`), the request line becomes `GET <path?query> HTTP/1.1` with `Host` set, and the body, `Content-*`, `If-*`, `Range` and hop-by-hop headers are dropped. Without such a request, the ffuf run's own `-H`/`-b`/`-X`, else a bare `GET`. `"plain"`: always a bare `GET`. Either way Recast shows `Template: … M-T change`, and `M-T` (Alt+T) picks another (or `Plain GET`). It also decides whether "Send my session (Cookie/Authorization) with each request" is ticked by default in the ffuf replay confirm. Nothing is ever sent by itself. |

**Scan with nmap… (L9).** Target › Services offers four built-in nmap
profiles on the scope's include hosts and CIDR blocks (or typed
targets, or one host's addresses): `Quick (top 1000)` = `-sV -T4
--top-ports 1000`, `All TCP ports` = `-p- -sV -T4`, `Scripts +
versions` = `-sC -sV`, `UDP top 100 (root)` = `-sU --top-ports 100`,
each run as `nmap <args> -v --stats-every 2s -oX <file> <targets>` (no `-v`
for a range; the file is in the job's private directory). The confirm warns above 4 096
addresses (`10.0.0.0/8 · 16 777 216 addresses`) and when an include
limits a target to some ports or one protocol (the profile scans more). They are not
configurable (an `[[actions]]` entry is the way to a scan of your own),
and they run the binary `[tools.nmap] binary` names, else `nmap` on
PATH, like the nmap service actions. `-sC` (nmap's `default` scripts)
is allowed in the built-in profile only: an edited action command
("Edit command…") still may not add it unless the action's own
`args` has it. Each run shows the exact command and passes the scope
gate (`docs/ux/target.md` §15.25); the job's report is imported into
Services as `job #N nmap`.

### `[scope]`

How the sends you fire by hand treat the project scope (SCOPE-MAN, user
decision 2026-12-06). Applied on reload; Settings › Scope ("Manual request
scope enforcement").

| Key | Default | Meaning |
|---|---|---|
| `manual_enforcement` | `true` | On: a single Recast `[ Cast ]` (or its key) and a quick scan you fire (the insertion-mode dropdown, a Quick Cast check row, the Scanner's Rerun and Rerun with changes…) to a target out of scope ask `<host> is out of scope` first, with `[ Cancel ]` the default (Enter and Esc), `[ Send once ]` (sends that one; the next asks again) and `[ Turn enforcement off ]` (writes `false` here, then sends; with no config folder or a failed write it holds for this session only and says so); the cast key does not answer the question. Off: nothing asks, and a muted `scope not enforced` shows on the Recast action bar and the status line (a click opens Settings › Scope). Recast reads the scope as the app does (no include rule means everything not excluded); a quick scan reads it as the scanner does (nothing without an include rule), an exclude rule always refuses a scan, and while this is on it refuses a single cast too (no question, the toast names the rule). What you accepted travels with the send: the engine refuses an out-of-scope cast without it, and a quick scan sent once runs through the same scope-gated runner with the scope widened by exactly that target (scheme, host, port) for that run only. A group cast (`Cast group?`), Ritual's out-of-scope confirm and the Apprentice's cage never read this key. |

### `[tools.<id>]`

Adds an external tool without code. `<id>` uses `A-Z a-z 0-9 _ -` and must not
be a built-in tool (`nmap`, `ffuf`, `subfinder`).

| Key | Default | Meaning |
|---|---|---|
| `name` | the id | Display name. |
| `binary` | required | Executable name or path. |
| `args` | `[]` | Argument list; must mention `{target}` or `{host}`. Each element is one argument, so substitution can never inject shell syntax. |
| `output` | `"lines"` | `"lines"`, `"jsonl"` or `"none"`. |
| `field` | auto | For `jsonl`: the field holding each entry. |
| `finding` | `"note"` | What entries become: `"host"`, `"url"` or `"note"`. |
| `install_hint` | none | Shown when the binary is missing. |
| `version_args` | `["--version"]` | Arguments that print the version. |

Unlike the rest of `config.toml`, unknown keys inside a `[tools.<id>]` table
are errors, because a misspelled argument template could aim a tool at the
wrong target. A tool that fails validation (no `{target}`, an id clash) is
skipped with a warning.

`[tools.<id>]` entries are **not** offered as service actions by themselves
(their `{target}` is whatever you type in the Tools tab, not a scanned
service). To run one against services, write an `[[actions]]` entry whose
`tool` is the `<id>`: the action then uses the entry's `binary`,
`version_args` and `install_hint`.

### `[plugins.<key>]`

The settings of plugins (PC2), one table per plugin **config key**: the
plugin's id with `.` written `-` (`acme.oast` is `[plugins.acme-oast]`).
A plugin declares its fields; hexe draws them in **Settings** under
`── Plugins ──`, checks every value and writes it here through the same
write as any other setting (comments kept, one key per change, undo).

```toml
[plugins.acme-oast]
timeout = 30
mode = "slow"
hosts = ["a.example.test", "b.example.test"]   # a list field: an array
labels = { env = "prod", team = "red" }        # a map field: an inline table
```

- The tables are opaque to the loader: nothing under `[plugins.<key>]` is
  ever an "unknown key", and the table of a plugin that is not loaded is
  kept byte for byte and shown nowhere.
- A value is checked against the plugin's field only while that plugin is
  loaded. One that does not fit reads as the field's default and adds a
  row to Settings > Problems: `◇ <plugin>: <field> · <reason>`.
- Anything directly under `[plugins]` that is not a table is **reserved
  for hexe**: ignored, with a warning.
- A field the plugin marks `secret` is never stored here. It lives in the
  OS keychain (service `hexe`, account `plugin/<plugin id>/<field>`, the id
  and not the folded key, so `a.b` and `a-b` never share one); with no
  keychain the row says why and cannot be edited. A secret's key found in
  this table is ignored, never shown, and `Del` on its row removes it.
- A field the plugin marks `project` may also be set by the open project,
  in `project.toml` under `[settings.plugins.<key>]`; the project's value
  wins while that project is open. Settings shows it with `◆` and edits
  your own value here; nothing in hexe writes the project's.
- What a plugin stores (not settings) is under `<project>/plugins/<key>/`
  and `<data dir>/plugins/<key>/`; Extensions shows it and can delete it.

### `[wordlists]`

Named wordlists for service actions (`{wordlist}`): `name = "path"`. `~` is
expanded; the path must then be absolute. The built-in actions use
`common`, `raft-small-directories` (ffuf) and `smtp-users`
(smtp-user-enum). hexe ships no wordlists, but it finds the usual ones
(L3):

- **Not configured.** The action's `Run ▸` row is disabled (`no
  wordlist`). Activating it looks (off the UI thread, only asking whether
  each file exists) for the list in SecLists (`/usr/share/seclists`,
  `/usr/share/wordlists/seclists`, `/usr/share/SecLists`,
  `/opt/homebrew/share/seclists`, `/usr/local/share/seclists`,
  `/opt/SecLists`; `Discovery/Web-Content/common.txt`,
  `…/raft-small-directories.txt`, `Usernames/top-usernames-shortlist.txt`
  for `smtp-users`) and, for `common`, dirb
  (`/usr/share/wordlists/dirb/common.txt`,
  `/usr/share/dirb/wordlists/common.txt`). The dialog offers `[ Use this
  list ]` with the first file found, which writes `common = "<path>"`
  under `[wordlists]` through the Settings writer (same checks, comments
  kept, then a reload), and `[ Choose file… ]` (`c`), a path prompt.
  Nothing found: `[ Choose file… ]` is the default.
- **Unusable.** Every time the rows are asked for (opening the menu,
  another service, a config or scope change) each configured path is
  checked off the UI thread: a missing file, a directory, a relative or
  non-UTF-8 path disables the row with the reason (``wordlist `common`:
  it is a directory, not a file``), and the same dialog offers to replace
  the entry.
- **Choose file…** expands `~` and accepts only an absolute path to an
  existing regular file (checked off the UI thread); the reason is shown
  under the field otherwise.
- **Several lists.** When two or more configured lists are usable, the
  confirm of an action that uses `{wordlist}` names the one it runs with
  (`Wordlist: common · W picks another`) and offers `[ Wordlist… ]`
  (`w`): a menu of the configured lists (unusable ones disabled). Picking
  one prepares the run again with it, through every check; the command
  shown is the new one. The choice is for that run only. Another list is
  another command, so "don't ask again" given for one list asks again
  for another.
- Settings › Wordlists lists, adds, edits and removes them (see *The
  Settings tool*).

```toml
[wordlists]
common = "~/wordlists/seclists/Discovery/Web-Content/common.txt"
raft-small-directories = "~/wordlists/seclists/Discovery/Web-Content/raft-small-directories.txt"
smtp-users = "~/wordlists/smtp-users-small.txt"
```

### `[[actions]]`

Service actions (Target › Services, "Run ▸"; palette "Run action on
service…"): a tool to run against one scanned service. hexe ships
built-ins (`crates/hexe-core/assets/actions.default.toml`: ffuf and sslscan
for HTTP(S), sslscan with STARTTLS, NetExec for SMB, swaks and
smtp-user-enum for SMTP, nmap NSE for SSH, FTP, LDAP, RDP, MS SQL, MySQL);
each `[[actions]]` table in `config.toml` adds one. Rows keep the order
you write them, grouped by class (passive, active, intrusive): the
built-ins first in their file's order, then yours.

```toml
[[actions]]
id = "web.whatweb"                 # a-z 0-9 . _ -; not a built-in id
label = "whatweb: fingerprint"     # menu text
tool = "whatweb"                   # binary name or a [tools.<id>]; never a path
class = "passive"                  # passive | active | intrusive
match = { service = ["http*", "ssl/http*"], port = [8080, "8000-8100"], tls = "any" }
args = ["--color=never", "--log-json={output_file}", "{origin}/"]
output = "lines"                   # ffuf-json | sslscan-xml | nmap-xml | nxc-text | lines | none
timeout_secs = 600                 # default 900, at most 86400

[[actions]]
id = "smb.nxc.spray"
label = "nxc: spray one password"
tool = "nxc"
class = "intrusive"                # asks before every run
match = { port = [445] }
args = ["smb", "{ip}", "-u", "{wordlist}", "-p", "Winter2026"]
wordlist = "smb-users"             # a [wordlists] name
```

| Key | Default | Meaning |
|---|---|---|
| `id` | required | Stable id; also the palette id and the "don't ask again" key. |
| `label` | required | Menu text (at most 80 characters). |
| `tool` | required | A built-in tool, a `[tools.<id>]`, or a binary on `PATH`. |
| `class` | required | `passive`, `active` or `intrusive` (brute force, spraying, anything that writes or can lock accounts). |
| `match` | required | Which services (below). |
| `args` | required | Argument template, 1-64 elements. |
| `output` | `"none"` | Parser for the result (below). |
| `wordlist` | none | `[wordlists]` name behind `{wordlist}`; required exactly when `args` use it. |
| `note` | none | One line (≤ 120 characters, no control characters) the run confirm shows under the command: what the flags do. Display only; dropped first on a small terminal. |
| `timeout_secs` | `900` | Run time limit. |
| `secret_env` | none | S6: an environment variable the picked credential's secret is passed in (upper-case `A-Z 0-9 _`; not `PATH`, `HOME`, shell start-up, locale, `TMPDIR`, TLS-trust or resolver variables, nor any `LD_*`, `DYLD_*`, `GCONV*`, `GLIBC_*`, `MALLOC_*`, `LC_*`, `XDG_*`, `PYTHON*`, `PERL*`, `RUBY*`, `NODE_*`, `JAVA_*`/`_JAVA_*`/`JDK_*`, proxy or `HEXE_*` name). The variable is in the child's `/proc/<pid>/environ`, which processes of the same user (and root) can read while it runs; prefer `{creds.file}` where the tool can read a file. Makes the action need a credential. |
| `secret_in_argv` | `false` | S6: allows `{creds.password}` (the secret itself as an argument) for tools with no other way. Other local users can read it in the process list: every run asks, warns, and never offers "don't ask again". A secret starting with `-` is refused at run time when `{creds.password}` is a whole argument (the tool could read it as an option); write `--password={creds.password}` as one element where the tool takes that form. |
| `cred_kinds` | any | S7: the credential kinds the action takes (`password`, `ntlm-hash`, `token`, `key-file`): only those are offered in its `Run ▸` row, and another kind is refused. The built-in nxc share enumeration has one action per kind, so a hash goes to `-H` and a password to `-p`. Needs a credential placeholder or `secret_env`. |

**Built-in ffuf defaults** (L5): `ffuf -u {origin}{path}FUZZ -w {wordlist} -ac
-t 40 -rate 100 -of json -o {output_file} -noninteractive`: `-ac`
calibrates ffuf's filter against the site's catch-all answer, `-t 40` is
ffuf's own thread count (written out so it can be edited), `-rate 100`
caps the run at 100 requests a second. Change them for a run, or for the
project, with *Edit command…*; for every project, add your own
`[[actions]]` entry. `{path}` is `/` (the URL is `{origin}/FUZZ`) unless
the run is started from a folder (playtest F3, below). The built-in ffuf
command changed from `{origin}/FUZZ` to `{origin}{path}FUZZ` (PT-G2.3), so
a project's saved edit of it is dropped once, as for any changed built-in.

**ffuf with your session** (L11): when the Proxy or Recast history has a
same-origin, in-scope request carrying a `Cookie` or `Authorization` for
the service's `{origin}` (the L7 template precedence, `recast.md` §10a),
ffuf's run confirm shows `[ ] Send my session (Cookie/Authorization) with
each request · S` (off by default, hidden without such a request) and
names it (`Session in history: #1234 GET /account · not sent`; ticked,
`Cookie, Authorization sent to www.example with every request` in the
warning colour). Ticked (`S` or a click), the
run's `-u {origin}/…FUZZ` becomes `-request «session template #1234»`
and `-request-proto https|http` is appended: hexe writes the request
(`GET /…FUZZ HTTP/1.1`, `Host` the origin's authority, the history
request's headers as L7 carries them, no body) to a 0600 file in the
job's private directory when the job starts, and wipes it when the job
ends (and on quit or a panic). The cookie and token never appear in
argv, the stored command or Jobs: their values (and encodings) are
scrubbed from the output, ffuf's JSON report (which echoes them in
`config.headers`) and the results before anything is stored. The scope
is the service's as for `-u`, and the history row is checked again (same
origin, in scope now) when the job is queued. A session run always shows
its command, never offers "don't ask again", is never kept for re-runs,
and batch runs refuse it. It needs exactly one `-u {origin}/…` in the
command (an edited command without one hides the option); an edit that
adds `-request` itself stays refused. Nothing to configure.

**Run a tool's typed fields** (PT-G2.3, `docs/ux/jobs.md` §4.1): the Run
a tool form's `Edit command…` (Jobs) and Target's `Scan with nmap…`
confirm use the same dialog with built-in field sets for nmap, ffuf,
subfinder and sslscan (`crates/hexe-core/assets/forms.default.toml`, the
`[[actions.options]]` format below with the tool's own arguments as
`args`). They are not configurable yet; `[tools.<name>] args` still
replaces a tool's default arguments as before. subfinder's raw arguments
refuse `-dL`, `-o`, `-oD`, `-config`, `-pc`, `-rL` and `-up` (files and
self-update: the job reads subfinder's output from stdout).

**`[[actions.options]]`** (playtest G2, `docs/ux/map.md` §26): the fields
of the typed *Edit command…* dialog. An action with options gets fields;
one without keeps the list editor. Options sit inside their action, in the
order the dialog shows them; the group of the first option of a group
fixes where that group appears.

```toml
[[actions.options]]
id = "threads"            # a-z 0-9 . _ -, unique in the action
label = "Threads"         # ≤ 32 characters
kind = "int"              # bool | int | enum | list | path | text
flag = "-t"               # the value follows it: -t 40
min = 1
max = 200
default = 40              # must be what `args` already says
group = "Speed"           # ≤ 24 characters; "Options" when left out
width = 5                 # input cells, 2-60
help = "ffuf's worker count." # ≤ 120 characters, shown with the focus
```

| Key | Kinds | Meaning |
|---|---|---|
| `flag` | all | `bool`: present when ticked (`off_flag` instead: present when *not* ticked). Others: the flag, then the value as its own argument. |
| `args` | int, list, text | Instead of `flag`: the words, one of them containing `{value}` (`["--min-rate={value}"]`). Exactly one of `flag`, `off_flag`, `args` (none for `enum` and `path`). |
| `default` | all | `bool`: `true`/`false`; `int`: a number; `enum`: a value's label; `list`/`text`: a string. Left out: off or empty, and the option is not in `args`. |
| `min`, `max` | int | Bounds checked as typed. |
| `values` | enum | `[{ label = "T4 aggressive", args = ["-T4"] }, …]`, 1-24 values; `args = []` is "leave it out". |
| `sep`, `item` | list | Separator (`,` by default) and what each item is: `int`, `range` (`100-200`), `status` (100-599, `all`), `ext` (`.php`), `word`, `seconds` (`0.1`, `0.1-2`), `time` (`30s`, `5m`, `1h`). |
| `item` | text | Same item kinds, for a single value. |
| `source` | path | `"wordlists"`: a choice of the `[wordlists]` lists for `{wordlist}`, with their sizes. The only source so far; it picks the run's list and is not written into `args`. |
| `placeholder` | int, list, text | Grey text in an empty field. |

**`options_before`** (action key, PT-G2.2): the one element of `args` that
the options and the raw arguments go before, for a tool that reads its target
only as its last argument (sslscan). Without it they go where the options'
defaults stand, or at the end when every default is off or empty. With it the
defaults must stand right before that element. It must name exactly one
element and needs `[[actions.options]]`. The built-in sslscan actions set
`options_before = "{host}:{port}"`, so an edit reads `sslscan --no-colour
--xml=- --tlsall --sni-name=vhost.example {host}:{port}`.

Built-in options (`assets/actions.default.toml`): ffuf (both lists), the
per-service nmap NSE actions, every sslscan action (protocols, certificate,
skipped checks, SNI name, IP version, timeouts, pause) and every nxc action
(timeouts, jitter, no SMBv1). subfinder is not a service action: its `-all`
is the Run a tool form's `All sources (slower)` checkbox.

The loader checks each option against its action and refuses the file with
the line on any problem: the defaults must be exactly what `args` says,
those options' words must stand together in `args` in the options' order,
an option's flag must not also be in the fixed part of `args`, and every
value an option can produce must pass the tool's edit rules (`-config`,
`-input-cmd` and the like are refused here, not at run time). At most 32
options an action. Typed values are literal: a `{` typed in a field is
doubled in the stored template, so it never becomes a placeholder.

The dialog's *Raw arguments* field holds the words no option claims,
split as a shell would split them but with no shell run (quotes and `\`
only; `$`, `;`, `*` are plain characters). *Save* stores the resulting
argument list exactly as *Edit command…* always has (`[settings.actions.
edited."<id>"]`); reopening reads it back into the fields, and words an
option does not know stay in Raw arguments verbatim.

**`output`** parsers (the raw output and the exact command are always kept
in the job record, parsed or not):

- `ffuf-json` (S5): ffuf's `-of json` report from `{output_file}`. (A
  report from a run outside hexe imports through Target › Services ›
  `Import scan…` instead (L8): hits are filed by origin under the
  services they match, origins with no service are asked about (`Add as
  service` creates a host and service, source `ffuf import`, or `Skip`),
  ffuf's command line is kept masked like a job's and the same file twice
  is a no-op. The prompt also takes a glob in the file name, at most 64
  files, or an nmap `-oA` basename (`.xml` + `.gnmap`; `.nmap` skipped
  with a note), and Tab completes paths. Nothing here is configurable.) Read
  strictly as untrusted tool output: a hit is kept only if its URL is an
  absolute `http(s)` URL of visible ASCII (≤ 2048 bytes, no user info, a
  strict IP or LDH host, a canonical port); at most 10 000 hits;
  `Content-Type` and the redirect are kept only as short visible ASCII.
  Hits on the service's own address or validated name **and** port are
  filed under the service as its URLs (Target › Services, the `URLs` row;
  upserted by URL, at most 10 000 per service) and survive a project
  reload. "Replay ffuf hits through hexe…" (asks first) requests each one
  again with hexe's own client into Logger (`tool:ffuf`): in-scope hosts
  only (out of scope and excluded hosts are skipped, never asked about),
  scope checked again before each request, one `GET` every 250 ms, 10 s
  timeout, at most 500 per replay, stopped after 5 failures in a row and
  when hexe quits or switches projects. A host name connects to the asset
  host's scanned addresses (or, for a host without one, to what the name
  resolves to right then), and an address the scope excludes is never
  contacted; `Host` and SNI keep the name. Redirects are not followed.
  The report is read one entry at a time (entries past the cap, unknown
  fields and nested values are skipped unbuilt). ffuf's own
  `-replay-proxy` is never used.
- `sslscan-xml` (S5): sslscan's `--xml=-` on stdout (a banner before the
  XML is skipped). Any `<!DOCTYPE>` is refused (so no entity can be
  declared), undeclared entities fail, and nesting (16), elements
  (100 000), endpoints (16), suites (512) and strings (1 KiB) are capped.
  Each endpoint becomes a TLS result under the service (protocols, accepted
  suites, the leaf certificate) with hexe's own reading of its weaknesses:
  SSLv2/3 and TLS 1.0/1.1, null/anonymous/weak/medium or sub-128-bit
  suites, RSA keys under 2048 bits (EC under 224), MD5/SHA-1 signatures,
  self-signed or expired certificates, Heartbleed, insecure renegotiation,
  compression. Only an endpoint on the service's own host and port is
  filed under it (others stay in the job's results). "Create finding from
  TLS result" (`Alt+F` in Services, no confirm, as V3) files a draft
  finding prefilled with the title, the worst issue's severity, the CWEs
  (326/327 first), the service as asset and the job as evidence.
- `nmap-xml`: read with the nmap import's parser; the results show in the
  job (Tools tab) and, when the job ends `done`, its XML goes through the
  nmap import into Target › Services (L1) as an import named `job #N nmap`
  with the job's (redacted) command line. This covers the NSE service
  actions (`ssh.nmap.enum`, …), nmap runs from the Tools form and
  Target › Services' "Scan with nmap…" (L9; no service: hosts are keyed
  by address, as for a file). Scripts merge into
  the service's by id (a newer run replaces the scripts it reports again),
  a name nmap only guessed from the port number (`method="table"`) never
  replaces a known one, and `tunnel="ssl"` is kept. The same output twice
  is a no-op; a run cut at the output cap, failed or cancelled imports
  nothing. The job's end toast says what it added (`nmap done · 2 new
  hosts · 9 services`).
- `nxc-text` (S7): NetExec's human-readable `nxc smb` output on stdout,
  best effort (its format is not a stable interface). ANSI colour codes are
  removed; only lines `SMB <address or name> <port> <name> <message>` are
  read; the host banner (`[*] <OS> (name:…) (domain:…) (signing:True|False)
  (SMBv1:True|False)`), login lines (`[+]`/`[-] DOMAIN\user:…`, the part
  after the colon is never kept, `(Guest)`, `(Pwn3d!)`, `STATUS_…`) and
  the `--shares` table (by the header's columns; `READ`/`WRITE`) become an
  SMB result per endpoint. Input is capped (8 MiB, 200 000 lines, 64
  endpoints, 64 logins, 1024 shares, 512-byte strings with control
  characters removed). Only an endpoint on the service's own host and port
  is filed under it. The Services detail folds every nxc run of the service
  (each field from the newest run that reported it): OS, name, domain,
  signing, SMBv1, null and guest session, and one share list per identity
  (null session, guest, each `DOMAIN\user`; the newest run of each,
  anonymous ones first), so a newer credentialed list never hides an
  older anonymous one's writable shares. A run whose output hit a cap
  shows `Output  (cut)` (even when the cap came before anything useful),
  with the raw output in Jobs. "Create finding from SMB
  result" (`Alt+F` on an SMB service, no confirm) drafts one finding with
  every risky result: signing not required (Medium, CWE-924), SMBv1
  (Medium, CWE-327), null or guest session (Medium, CWE-287), writable
  shares (High when listed by a null or guest session, else Low;
  CWE-732), the worst issue's run as evidence. Output with no SMB line is
  a parse error (the raw output stays). nxc always runs with `HOME` and
  `NXC_PATH` inside the job's private directory (`home/`, `home/.nxc`),
  so its workspace, logs and credential database never land in your
  `~/.nxc` and are removed with the job; `PYTHONUSERBASE` is set to your
  real `~/.local` (unless already set) so a `pip --user` install still
  imports. This applies to any job whose program is named `nxc`,
  `netexec` or `nxcdb` and to every `nxc-text` action.
- `lines`, `none`: raw output only for now (S8).

**`match`**: `service` (nmap service names; a service with `tunnel=ssl`
also answers to `ssl/<name>`; a trailing `*` matches any suffix), `port`
(numbers and `"a-b"` ranges), `proto` (`"tcp"` by default, `"udp"`,
`"sctp"` or `"any"`), `tls` (`"yes"`, `"no"`, `"any"`), `any = true` for
every service. A service matches when it is open, its protocol and TLS fit,
and its name **or** its port is listed. An empty `match` is an error.

**Placeholders**: `{host}` (the host's best-ranked name: user-given, then
scan, certificate, PTR; the IP when it has none), `{ip}` (the address
connected to), `{port}`, `{scheme}` (`https` on TLS services),
`{origin}` (L5: `{scheme}://{host}` plus `:{port}` unless it is the
scheme's default, 80 for http and 443 for https, so a URL and the `Host`
header a tool derives from it never carry `:443`; an IPv6 address is
bracketed; validated like `{host}`, and it names the target as `{host}`
and `{ip}` do), `{path}` (playtest F3: the folder the run starts in,
`/` unless `Run again from here…` on a found URL in Jobs › Results set
one; it starts and ends with `/`, holds only URL path characters with no
empty, `.` or `..` folder and no `?`, `#` or braces, at most 512
characters, so `{origin}{path}` stays on the service's origin and the scope
check is the service's; a run from a folder always shows its confirm),
`{wordlist}`, `{output_file}` (a file in the job's
private 0700 directory; the confirm shows it as
`<[jobs] temp_dir or <data dir>/jobs>/hexe-job-XXXXXX/output`, the real path but
for the directory's random part, which is only made when the job starts;
the job record keeps the placeholder). Stored credentials
(S6, Target › Credentials; secrets in the OS keychain): `{creds.user}`
and `{creds.domain}` (the picked credential's user name and domain, plain
arguments), `{creds.file}` (the path of a 0600 file in the job's private
directory holding the secret, deleted when the tool exits; shown and
stored as `«cred-file:<label>»`), `{creds.password}` (the secret itself;
refused unless `secret_in_argv = true`, shown and stored as
`«cred:<label>»`). An action using any of them (or `secret_env`) lists the
project's credentials in its `Run ▸` row (those whose host hints name the
host first) and runs with the one picked; the "don't ask again" key
includes the credential. Output lines, the raw output, results and errors
are scrubbed of the secret and its base64, hex, percent-encoded (`%XX`
either case, `+` for a space, and every byte as `%XX`), JSON-string and XML-escaped forms (and
`user:secret` in base64), and for an NTLM hash each half of `LM:NT` (nxc
prints only the NT half) in either letter case; results are scrubbed string by string, and raw
output cut at its cap never keeps the start of a secret. Secrets may not
contain line breaks (output is scrubbed per line; the credential form
refuses a paste with one, and a stored one is refused for `{creds.file}`
delivery, since tools read the file line by line). Secrets of fewer than
4 bytes are still replaced wherever they appear. Once credentials are in
use hexe makes itself non-dumpable (Linux: no core dumps, no same-user
ptrace or `/proc/<pid>/mem`); the tools it runs are not. Without a keychain (headless, no Secret
Service) such actions are disabled with the reason; there is no plaintext
fallback. `HEXE_KEYCHAIN=memory` (debug builds only, for testing; a
release build refuses it) keeps secrets in memory for the session;
`HEXE_KEYCHAIN=none` turns the keychain off. nxc reads
`-p <path>` and `-H <path>` as a password / hash list when the path
exists, so `-p {creds.file}` (or `-H`) passes the single secret without
putting it in argv: the built-in share enumeration with a credential uses
that, never `secret_in_argv`. nxc's `-u` also reads an existing file as
a user list (relative to the job's directory, which holds only hexe's own
files). `{{` and `}}` are literal braces. An IPv6 address sharing its
element with other text is bracketed (`[2001:db8::1]:443`).

**Safety rules** (design `target-overhaul.md` §7):

- No shell, ever. Each `args` element becomes exactly one argument; values
  never split or add arguments. Two placeholders need literal text between
  them (`{host}{port}` is an error), but for `{origin}{path}` (`{path}`
  starts with `/`).
- An invalid entry (unknown placeholder or key, bad class, port 0, an id
  that clashes) **rejects the file** with file, line and column, e.g.
  `config.toml:12:26: [[actions]] args element "{scheme}://{hostname}/": unknown placeholder {hostname} …`.
- Every value from a scan is validated **before** substitution: IPs parse
  strictly, hostnames must be strict LDH names, ports 1-65535; anything with
  a leading `-`, whitespace, control characters or shell metacharacters
  **blocks the action with a reason** (shown on the disabled row) and nothing
  is run. A hostile PTR name blocks the actions using `{host}`; hexe never
  quietly swaps in another name or the IP.
- Scope is checked on the IP connected to and on the hostname passed as an
  argument. Excluded: blocked. Not in scope (including an empty scope):
  a destructive-style dialog (Cancel is the default, no letter shortcut)
  must be confirmed for that run; the override is logged with your user
  name and the time. A host with no address is checked by name, then the
  name is resolved (system resolver, 3 s) and every address it resolves to
  is checked too: an excluded address blocks, an out-of-scope one asks.
  The scope is checked once more when the confirmed run is queued, so a
  scope change while the dialog was open refuses it (`Not queued`).
- The first run of each action in a project shows the exact command. "Don't
  ask again for this action in this project" is stored **on this machine,
  outside the project folder** (`<data>/trust/actions.toml`, 0600), for
  this project (its id, the folder's real path **and the folder itself**:
  device and inode, and its creation time where the system gives it) and
  for that exact command shape: editing the action, or pointing its
  `[tools.<id>]` binary (or `PATH`) or its `[wordlists]` entry elsewhere,
  asks again. So does a project folder that was copied, received from
  someone else, moved or renamed: it starts with no remembered answer. A
  project deleted and put back at the same path, even with the same id
  (a re-sent copy unpacked where the old one was), is another folder and
  asks again; when hexe deletes a project itself (a temporary one) its
  answers are removed from the store at once. It never applies to
  `intrusive` actions, to scope overrides or to the scope check itself.
  - Earlier versions kept the answers in `project.toml`
    (`[settings.actions.trusted]`), where a shared project could carry
    them. That table is **no longer read and is not taken over**: the first
    time such a project is opened hexe says once `"Don't ask again" answers
    in project.toml are no longer used · tool actions ask again`, and the
    table is removed the next time hexe saves the manifest.
  - A store file hexe cannot read (damaged, another format, over 8 MiB)
    counts as empty: every action asks, a warning says so, and the next
    answer you give replaces the file. Deleting the file makes every
    project ask again. It keeps at most 256 projects (the one changed
    longest ago goes first) and 1024 actions per project.
  - Without a data directory (`--project <path>` only) the answers last for
    the session.
- A missing tool shows the row disabled (`not installed`); activating it
  opens a dialog with the install command and Copy. Missing tools are
  looked for again whenever the rows are asked for (opening the menu,
  another service, a scope or config change; QA-145), at most once every
  2 s, so installing one needs no restart: open the menu again. A letter
  typed in `Run ▸` only moves the highlight; Enter or a click runs.
- **One spelling of the target** (L5, QA-192): the name tools are pointed
  at is the host's best-ranked name when it validates (what `{host}` and
  `{origin}` substitute), else its first address. The command, the
  confirm's lead (`Active action on www.example:443/tcp.`), the Jobs
  Target column (the detail adds the address: `www.example:443/tcp
  (192.0.2.10)`), the service detail's `URL` and `Copy name` use it. An
  action that only uses `{ip}` is labelled by the address. PTR and
  certificate names count too (user decision): a tool aims where the
  name points. "Send example request to Recast" is the exception: it
  connects to the scanned, scope-checked address and puts the name only
  in `Host` and the SNI, so Recast never resolves it.
- **Scope of a named host** (QA-142): the tools' reading of a host's scope
  (the detail's `Scope`, the `scope` chip) covers its addresses and the
  name tools target. *Add host to scope* (`a`) adds the addresses and that
  name when the tester gave it (nmap `user`) or the scan reported it. A
  PTR or certificate name is the target's to choose, so `a` asks first:
  `Also put <name> in scope? From a PTR record · unverified · tools target
  it` (`[ Add both ]`, `[ Address only ]` with `o`, `[ Cancel ]`). While
  only the name is out, the detail reads `<name> not in scope · tools
  target it, so runs ask · a adds it`, and with the `scope` chip on the
  list says how many hosts it hides for that reason. *Exclude host* adds
  the addresses and a user or scan name, never asks.
- **Edit command…** (L5): every run confirm has `[ Edit command… ]` (`e`):
  the argument template as a list, one field per argv element, the
  program shown but not editable. No shell: a field is one argument;
  placeholders are filled in with the checked values. The list must still
  name the target (`{host}`, `{ip}` or `{origin}`), keep `{wordlist}` when
  the action has a list and `{output_file}` when it reads its results from
  it, and pass the element rules (known placeholders, no control
  characters, 1-64 arguments, `{creds.password}` only with
  `secret_in_argv`). The run is then prepared again through every check:
  values, retargeting arguments (`-x`, `-H Host:` … need the scope
  override, QA-153), and the scope of every host typed into an argument
  (the host of any `scheme://host…`, a bare address, CIDR or `host:port`
  added by the edit), checked like the target: excluded blocks, out of
  scope asks. An edited command always shows its confirm (`Edited command
  (kept for this project) · E edits or resets it`) and never offers
  "don't ask again". It is remembered for the project in `project.toml`
  (`[settings.actions.edited."<action id>"]`, `base` = the definition's
  fingerprint, `args` = the template) and used for the next run of that
  action on any service until `↺ Reset to the action's command`; an
  upgraded or edited definition drops it.

## `keymap.toml`

One table per context: `global`, `proxy`, `recast`, `ritual`, `editor`,
`text_input`, `list`, `palette`, `history`, `menu`, `oracle`,
`interactions`, `payloads`, `target`, `sitemap`, `scope`, `transmuter`
(formerly `decoder`, still read with a warning), … (see
[KEYBINDINGS.md](KEYBINDINGS.md#contexts)). Values are a chord or a list of
chords:

```toml
[global]
"app.quit" = "ctrl+alt+q"

[recast]
"recast.cast" = ["ctrl+enter", "f5"]
"recast.tab_next" = []          # unbind
```

A plugin's tab has a table of its own, named after the plugin and the view:
`[plugin-<plugin>-<view>]`, with every `.` of the plugin id written `-`
(the demo plugin's view is `[plugin-hexe-demo-hosts]`; the Extensions tab
shows the keys of each view). In it an id without a `.` is one of the
plugin's own actions and an id with a `.` one of hexe's:

```toml
[plugin-hexe-demo-hosts]
"note" = "f7"                   # the plugin's action `note`
"to_recast" = []                # unbind the key the plugin suggested
"plugin_view.actions" = "a"     # hexe's action, in this tab only
```

The table is kept as written while the plugin is not loaded (no warning),
and a binding for an action the plugin does not have is listed as
unresolved in Extensions rather than refused. A plugin may suggest keys for
its actions; a suggestion never takes a key that `[global]`, the list
context or your own table uses, and Extensions lists each one that lost
with what has the key.

A binding **you** write in this table is innermost on that tab, like a binding
in any tool's table: it wins over `[global]` there. `"to_recast" = "ctrl+q"`
makes `Ctrl+Q` run the plugin's action on that tab instead of quitting, and
nothing warns you. Only a plugin's own suggestions always lose to `[global]`.
The Extensions tab marks your bindings `yours`; check there (or in the help
overlay on the tab) when a global key stops working on a plugin tab.

The full default keymap, with chord syntax and the alternates for chords that
legacy terminals can't send, is in `crates/hexe-tui/assets/keymap.default.toml`.
See `docs/ux/interaction.md` for how contexts nest.

## `theme.toml`

Colours. The file is layered over a built-in theme; keep only what you
change. Unknown sections, tokens and keys are warnings (shown as a toast and
in the log, with their line) and ignored. A value that is not a colour is an
error with file, line and column, like any other config error: at startup
hexe starts on the built-in theme and says so (above), on reload the previous
theme stays. Edits apply on save.

```toml
inherits = "graphite"        # auto | graphite | graphite-light | nightshade | high-contrast
                             # | high-contrast-light | ansi; dark/light = graphite/graphite-light
                             # (default: [ui] theme)

[palette]                    # named colours: new names, or built-in ones
orange = "#ff8c42"           # "#rrggbb" (or "#rgb")
ink    = { hex = "#16181d", c256 = 234 }

[ui]                         # UI tokens
accent       = "orange"      # a palette name,
danger       = "#f47067"     # a hex value,
warn         = "accent"      # or another colour token
bg           = { hex = "#101216", c256 = 233, c16 = "reset" }

[syntax]                     # message editor tokens, and the four roles
"json.key"    = "#79c0ff"
"http.method" = { hex = "#dcbdfb", bold = true }
"role.string" = "mint"

[severity]                   # critical high medium low info certain firm tentative
high = "danger"

[highlight]                  # Proxy history row markers
pink = "#ff9ecb"

[diff]                       # diff backgrounds: add remove change
add = "#1f3a28"
```

**Values.** A string is `#rrggbb`, a palette name (your `[palette]` first,
then the built-in one) or a colour token name (`accent`, `role.name`,
`highlight.red`; the token's value after your direct overrides). An inline
table may set `hex` (any of those strings), `c256` (xterm index 0–255),
`c16` (`reset`, `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`,
`white`, `bright black` … `bright white`), and, in `[syntax]` and
`[severity]`, `bold`, `italic`, `underline` (true/false; unset keeps the
default). A hex value without `c256` gets the nearest xterm-256 colour; an
unset `c16` keeps the inherited one.

**Depths.** Each token has a truecolor, a 256-colour and a 16-colour value;
`[ui] color` decides which is used. In 16 colours and without colour,
selection, the active tab and selected buttons are reverse video.

**Palette names** (the same in every built-in palette, with different values):
`background`, `surface`, `border`, `orange` (accent and focus border),
`foreground` (text, key labels, text on selection/match/insertion), `muted`,
`disabled`, `decoration` (control), `on_accent`, `red`, `amber` (warn,
escape), `green`, `blue` (info), `selection`, `match`, `insertion`, `azure`
(role.name), `purple` (role.keyword), `mint` (role.string), `cyan`
(role.literal), `tangerine`, `yellow`, `pink`, `magenta` (highlights),
`hover` (the control under the pointer), `raised` (surface_raised),
`crimson` (critical), `diff_add`, `diff_remove`, `diff_change`.

**`[ui]` tokens:** `bg`, `surface`, `border`, `border_focus`, `text`,
`text_muted`, `text_disabled`, `accent`, `accent_fg`, `key`, `danger`,
`warn`, `ok`, `info`, `selection`, `selection_fg`, `hover`, `match`, `match_fg`,
`insertion`, `insertion_fg`, `control`, `escape`, `surface_raised` (a lifted
card or review block), `critical` (the `CRIT` badge colour). The diff
backgrounds are `[diff] add`, `remove`, `change` (also spelled `"diff.add"`).
`bg = "terminal"` (keep the
terminal's own background) is accepted only with `inherits = "ansi"`, where
the background is never painted anyway.

**`[syntax]` tokens:** `role.name`, `role.keyword`, `role.string`,
`role.literal` (changing a role recolours every token that uses it), and
the editor tokens `plain`, `control`, `escape`, `http.*`, `json.*`,
`markup.*`, `form.*`, `multipart.boundary`, `part.*`. The full list and the
role of each is in `docs/ux/theme.md` §3.2.

**`[highlight]` tokens:** `red`, `orange`, `yellow`, `green`, `cyan`, `blue`,
`pink`, `magenta`, `gray`.

**Contrast check.** When a `theme.toml` is loaded, hexe checks the
truecolor values against the contrast targets of `docs/ux/theme.md` §4
(for example `text` on `bg` at least 7.0) and shows the first problem as a
warning toast; the rest go to the log. The theme is applied anyway.

**Startup probe.** With `theme = "auto"` or `"ansi"` hexe asks the terminal
for its background colour (and, unless `TERM` is empty or `dumb`, for kitty
keyboard support) *after* drawing the first frame, so startup never waits.
A light terminal is re-themed when the answer arrives (usually within a few
milliseconds). Keys are read once the terminal has answered, or after 1 s
if it never does; keys typed before that are kept and
handled once input starts.
