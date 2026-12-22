# HEXE's browser (Q10)

Design: `docs/design/managed-browser.md` (approved, with the user's
decisions at its end). This page is what the build shows.

## Surfaces

- **Actions** `browser.launch` (*Open HEXE's browser…*), `browser.close`,
  `browser.reset_profile` (*Reset HEXE's browser profile…*, destructive
  confirm, refused while it runs), `browser.show` (*Go to HEXE's browser
  status*: goes to Tools), `browser.refused_hosts` (*Show hosts HEXE's
  browser refused…*). Category Proxy, listed in the palette and help. **No
  default chord** (keybindings §3.11); copy names actions, never keys (an
  unbound action is named by its palette title).
- **Confirm dialog, every launch** (the argv-review pattern): `Browser`
  (path · version), `Proxy` (`127.0.0.1:<port> (this browser only)`),
  `Profile` (path · kept / throwaway), `Trust` (the project's CA, key pin,
  flag warning bar), `Outside scope`, `Extension` (Hexglass, BX2,
  `docs/design/hexglass.md` §4: `Hexglass 0.1 · channel 127.0.0.1:<port>`,
  one row at 60 columns so the argv stays in view at 80×24; or why it is not
  loaded: `off ([browser] extension = false)`, `unavailable on Chrome
  (ignores --load-extension) · use Chromium`, `unavailable · control channel
  did not start · see the log`; no line when the engine sends none). The
  `Extension` line is text inside the confirm dialog's existing message node,
  not a new node or action, and HEXE wrote all of it (no target-controlled
  text), `!` warning lines — **`upstream
  certificates are not verified — errors will not show` first and in `warn`**
  when `[proxy] upstream_tls_verify = false` (QA-1773; the default since
  playtest B1, so the line and the strip's note show on every
  launch until the user sets it to `true` — kept on purpose, it is true),
  then branded build,
  newer than tested, launcher script bypassed, settings reset, no scope
  (`No scope · everything this browser asks for is proxied and recorded,
  this machine and the local network too · add a scope rule to narrow it ·
  browser self-traffic, HEXE's own ports and link-local or metadata
  addresses are refused`; `… except excluded hosts …` when exclude rules
  are set and `Refuse out of scope` is on) —
  then the exact argv as a `$` command block (escaped, wrapped between
  tokens with a 2-cell hanging indent, a long path after its `/`s, never
  cut). Confirmable only while shown in full; `Launch` / `Cancel`, Enter
  launches, Esc cancels (the listener is closed again).
- **Tools strip** while it runs, above the jobs table:
  `● Browser · 127.0.0.1:41873 · 214 requests · 12 refused · most refused
  <host> (n)` with `[ Close ]` (mouse; `browser.close` by keyboard). Whole
  segments are shed as the width shrinks — the most-refused host first, then
  the address, then the request count — and `[ Close ]` always stays. With
  upstream verification off the strip says `! upstream certificates not
  verified`, in two weights (playtest B1 review, 2026-12-12): under the
  **default** (no `upstream_tls_verify` key in `config.toml`) it is a
  standing note, `text_muted`, and gives way right after the most-refused
  host, before the address and the counts (at 80 columns the numbers stay
  and the note is gone); when the **user wrote `false`** it is a `warn`
  segment that is kept before the count goes (QA-1773). The `!` and the
  words carry it in 16 colours and without colour. `N refused` and the most-refused
  host are hit targets that open the refused-hosts list. Hosts come from the
  browser's traffic and are escaped.
- **Refused-hosts list** (`browser.refused_hosts`, or a click on `N refused`):
  a menu, at most 50 hosts, `Refused hosts · most refused first` (or `by
  name`), one row per host `<host> · <count>` with the reason on the right:
  `out of scope` rows run **Add to scope** (Target's scope
  path: the first include asks `Start the target scope?`, the change is on
  Target's undo stack, `Undo scope change`); `self-traffic`, `HEXE's own
  port` and `link-local` rows are disabled with `… · always refused` (Enter
  explains: self-traffic says to send it from Recast). `Sort by name` /
  `Sort by count` reorders and shows the list again. The user stays in
  Tools.
- **Unavailable**: no dialog; a toast `HEXE's browser cannot start · see
  Tools` and the strip `! HEXE's browser: <fix first · what to do>` wrapped
  at spaces to two rows (`No Chromium found · install your distribution's
  chromium package · then {browser.launch} · looked for …`), so the install
  step shows at 80 columns.
- **Quit dialog** lists `HEXE's browser will close`.
- In the browser: `http://hexe/` landing page (project, scope mode, trust),
  the block page for refused navigations (a sub-resource gets a plain
  `403`), `http://hexe/search` "No search engine here" (`Type a full address
  starting with http:// or https://.`) for typed words, and the proxy's
  error page when HEXE cannot reach a site.
- **One page layout** (playtest D1/D2, `hexe_core::page`; QA-2424): every
  page HEXE serves to a browser is one card in the terminal's own
  monospace look, drawn in the **active theme's colours** (background,
  surface, text, muted text, accent, `warn` for a refusal's title, `danger`
  for a failure's, border; 16-colour and `none` themes get HEXE's built-in
  dark or light look, since the terminal's real colours are not known; a
  theme reload re-colours the next page served). Top to bottom:
  1. the brand line `HEXE · …` saying whose page this is (`this page is
     from HEXE, not from the site` on a failure, `nothing was sent to the
     site` on a refusal);
  2. the **title**: what happened, in a few words;
  3. the **cause** in one plain sentence, the host in bold;
  4. **What you can do** (accent heading): one option per bullet, a setting
     always by its full Settings path, with when it applies;
  5. a muted remark where one is needed (which refusals always hold);
  6. **Technical details**, muted and set apart by a rule: the raw error
     text, never mixed into the cause.
  The page is self-contained (inline style only; no script, image, font or
  link), wraps on a narrow window, and escapes every value that comes from
  outside (host, project name, error text).
- **Who gets the page**: only a request a person is looking at. With
  `Sec-Fetch-*` headers: `Sec-Fetch-Mode: navigate` or `Sec-Fetch-Dest:
  document`. Without them (plain-HTTP sites, old clients): an `Accept` that
  lists `text/html` itself. Never a `CONNECT`. Everything else
  (sub-resources, `fetch`, curl, tools sent through the proxy) keeps a short
  `text/plain` body; status codes and the `X-Hexe-Error` / `X-Hexe-Refused`
  headers are the same either way.
- **Block page copy** (title `Refused by HEXE`; host escaped):
  - out of scope (playtest D2): `<host> is outside this project's scope.`
    What you can do, both options: `Add it to the scope: in HEXE, run Show
    hosts HEXE's browser refused… from the command palette (or click the
    refused count on the browser's strip in Jobs) and choose Add to scope
    on this host. Then reload this page.` and `Or stop refusing sites
    outside the scope in this browser: turn off Settings › Browser › Refuse
    out of scope in HEXE. It applies at once, without a restart; then
    reload this page.`
  - excluded (playtest B2, QA-2904): `<host> is excluded by this project's
    scope: an exclude rule matches it.` What you can do: `To visit it with
    this browser, remove or turn off that exclude rule in HEXE: Map ›
    Scope, the Exclude list. Then reload this page.` Remark: `This refusal
    does not depend on Settings › Browser › Refuse out of scope: an
    excluded host is refused with that setting on or off.` A sub-resource
    gets `Refused by HEXE: excluded by this project's scope`
    (`X-Hexe-Refused: excluded`). In the refused-hosts list the row reads
    `excluded by scope · remove the exclude rule` and is not an Add to
    scope row.
  - self-traffic: `<host> is one of the browser's own background services,
    so HEXE refuses it here whatever the scope says.` What you can do: `To
    test that host, send a request to it from Recast in HEXE.`
  - own port: `… is one of HEXE's own listeners (its proxy, its MCP server
    or this browser's listener), so HEXE refuses it here whatever the scope
    says.` What you can do: `HEXE's own page for this browser is
    http://hexe/.` A request naming the listener's own address
    (`http://127.0.0.1:<its port>/`) gets this page (QA-1973); only
    `http://hexe/` is the landing page.
  - link-local / metadata: `… is a link-local or cloud-metadata address, so
    HEXE refuses it here whatever the scope says.` What you can do: Recast,
    as above.
  - the three that are not about scope end with the remark `This refusal
    always holds: adding the host to the scope or turning off Settings ›
    Browser › Refuse out of scope does not lift it. HEXE's browser never
    reaches HEXE's own ports, link-local or cloud-metadata addresses, or
    the browser's own background services.`
  - (no "local network" page since 2026-11-20: with no scope this machine
    and the local network are proxied and recorded like any site.)
  - a name that only resolves to a refused address (DNS rebinding) gets
    HEXE's `403` error page in the same layout: `Refused by HEXE`, cause
    `HEXE's browser refuses <host>: it resolves to <addr>, which …`.
- **Error page copy** (the proxy's, also on the user's own browser through
  the main listener):
  - upstream TLS failure (playtest D1): title `Secure connection to <host>
    failed`; cause, one sentence from `net::tls_words` (`The server's
    certificate has expired.`); What you can do, for a certificate HEXE
    refused: `Verify upstream TLS is on in this project. To test this host
    anyway, turn it off in Settings › Proxy (HEXE ships with it off).`
    (it says the setting is on first: "turn off … (off is the default)"
    read as a contradiction) and `The setting applies
    after HEXE restarts, and to every host, not only this one.`; Technical
    details: the library's text (`invalid peer certificate: Expired`). The
    text form keeps the same parts on separate lines.
  - a server limited to old TLS (playtest D3, warning only): cause `The
    server only offers a TLS/SSL version older than TLS 1.2, which HEXE
    cannot speak.`; What you can do says the truth, `HEXE cannot connect to
    servers limited to TLS 1.0, TLS 1.1 or SSLv3 today: it speaks TLS 1.2
    and TLS 1.3 only, and has no setting that adds the old versions.` and
    `Changing Settings › Proxy › Verify upstream TLS does not help: that
    setting is about certificates, not protocol versions.` No cipher suite
    in common (`The server and HEXE have no cipher suite in common.`) and
    the unexplained `handshake_failure` alert have their own sentences and
    the same "does not help". The same words are the failed row's note and
    the toast in the TUI.
  - connect, timeout, unusable answer: `Could not connect to <host>`,
    `<host> did not answer in time`, `<host> sent an answer HEXE could not
    use`, each with a one-sentence cause, `Reload the page to try again.`
    and the raw error under Technical details.
- **No scope** (user decision 2026-11-20): while the project has no enabled
  include rule, nothing the browser asks for is dropped for scope reasons —
  public hosts, this machine and the local network are proxied and recorded
  as on the main proxy. Exclude rules still refuse their hosts when
  `Refuse out of scope` is on. Always
  refused, scope or no scope: the browser's own background services (a host
  list; a user navigating to one on purpose is refused too, because the
  browser's own requests to it cannot be told apart — send it from Recast),
  HEXE's own listeners, link-local and cloud-metadata addresses (also when a
  name resolves to one), and in the example project everything but the demo
  shop. The Apprentice's Tier-2 sends are the only traffic an empty scope
  drops. To narrow the browser, add a scope rule.
- **A browser that exits at start** says why: the toast is `HEXE's browser
  exited with <code> · <its last stderr line>` (Chromium's log prefix
  dropped, cut at 160 characters, escaped), in `warn` (QA-1971).
- **A bad `[browser] binary`** says what is wrong with the path: `[browser]
  binary <path> does not exist` / `is not an executable file` / `is not an
  absolute path` `· set it to a Chromium binary, or leave it empty to look
  for chromium on PATH` (QA-1972).
- **Settings › Browser**: `Binary` (`Empty searches PATH · extra flags:
  config.toml only`), `Profile` (`Keep the profile with the project, or
  fresh each launch`), `Refuse out of scope` (`Opt-in: refuse out of scope · excluded: always refused`).
- **Out of scope is allowed by default** (user decision 2026-12-12,
  playtest B2; `[browser] block_out_of_scope = false`). With a scope set
  and the switch off, sites outside it load and are
  recorded, not held: the launch dialog's `Outside scope` line reads
  `allowed, not held (the default; Settings › Browser › Refuse out of scope
  refuses them)` (with `· excluded hosts are refused` when the scope has an
  exclude rule) and the landing page `Sites outside the project scope are
  allowed (not held); turn on Settings › Browser › Refuse out of scope to
  refuse them · hosts an exclude rule names and browser self-traffic are
  refused`. **A host an exclude rule names is refused whatever the switch
  says** (user decision 2026-12-13, QA-2904): the switch is about hosts the
  scope does not mention, an exclude rule is the user saying "never". Switched on (key or
  click on the row; it applies to a running browser at once) the line reads
  `refused (N include rules)`, out-of-scope navigations get the block page
  and the refused-hosts list offers **Add to scope**. The refusals that are
  not about scope (browser self-traffic, HEXE's own listeners, link-local
  and metadata addresses) hold either way, so `N refused` can be non-zero
  with the switch off.

Works in both shells (the Tools tool is the Jobs lens).

## Confirm dialog: Hexglass flags as one group (BX3 follow-up, user decision 2026-12-13)

**Problem.** Since BX2 the 80×24 launch dialog (test fixture argv) scrolls its argv (`▼`): the
`Extension` message row plus the three Hexglass flags
(`--disable-extensions-except=`, `--load-extension=`, and the longer `--proxy-bypass-list=`, each
carrying the profile path or channel) cost about 6 rows, and the dialog had none spare. (The
real argv also holds the 26 fixed flags and scrolls at 80×24 anyway; the review scroll, `▼` and
"confirmable only while shown in full" stay as they are. This change only stops Hexglass from
making it worse, and keeps the fixture argv on one screen.)

**Fix: one expandable group row, nothing hidden.**
- Core's argv builder tags the three Hexglass flags (they are already pushed together,
  `args.rs`) as a **group** of HEXE's own flags: `ArgvGroup { label: "Hexglass 0.1", flags }`.
  The guard still checks the full argv; the group is presentation only, and only exact
  members of HEXE's own set group (a user's extra flag never does).
- In the `$` block the group draws as one token, `[Hexglass 0.1 · 3 flags ▸]`, in the argv's
  place. **Expanded** (`▾`) it is replaced by the three exact flags, wrapped like any others
  (hanging indent), and the dialog keeps the group row in view.
- Expand and collapse: a click on the token, or `{dialog.expand_group}` (new, context the
  dialog's own; suggested chord `x`, listed on `keybindings.md` §3.11, no default decided).
  The dialog's key line becomes `Enter launches it · Esc cancels · x flags` (44 cells, fits).
  Both open and closed state are the same dialog `Action`; Launch works in either.
- The `Extension` message row **goes while Hexglass is loaded** (the group names it). It stays
  for `off (...)`, `unavailable on Chrome ...` and `unavailable · control channel did not
  start` (no flags to group: the argv carries `--disable-extensions`), at one row each.
- Tree: the dialog's message node gains a child `Disclosure "Hexglass 0.1 · 3 flags"
  [expanded?] {dialog.expand_group}`; its label is HEXE's text, no target text.

80×24, collapsed (the argv is back to the pre-BX2 seven rows; no `▼`):

```
           ┏ Open HEXE's browser ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
           ┃  Browser /usr/lib/chromium/chromium · Chromium         ┃
           ┃  156.0.8078.79 built on Debian                         ┃
           ┃  Proxy 127.0.0.1:41873 (this browser only)             ┃
           ┃  Profile                                               ┃
           ┃  /home/u/.local/share/hexe/projects/acme/browser/prof  ┃
           ┃  ile · kept with the project                           ┃
           ┃  Trust the project's CA (HEXE CA 1a2b3c4d), in this    ┃
           ┃  profile only (key pin) · Chromium shows a flag        ┃
           ┃  warning bar                                           ┃
           ┃  Outside scope refused (3 include rules)               ┃
           ┃  ! /usr/bin/chromium is a launcher script that adds    ┃
           ┃  flags of its own; HEXE starts the browser binary      ┃
           ┃  directly                                              ┃
           ┃  $ /usr/bin/setpriv --pdeathsig KILL --                ┃
           ┃    /usr/lib/chromium/chromium --user-data-dir=/home/   ┃
           ┃    u/.local/share/hexe/projects/acme/browser/profile   ┃
           ┃    --proxy-server=http://127.0.0.1:41873               ┃
           ┃    --ignore-certificate-errors-spki-list=q83vEjRWeJA=  ┃
           ┃     --disable-quic [Hexglass 0.1 · 3 flags ▸]          ┃
           ┃    http://hexe/                                        ┃
           ┃       Enter launches it · Esc cancels · x flags        ┃
           ┃                [ Launch ]   [ Cancel ]                 ┃
           ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

Expanded: the token becomes `▾ Hexglass 0.1` and the three flags, so the body is about 7 rows
longer and scrolls (`▼`) with the group row scrolled into view; Collapse returns to the above.

60×16 (already scrolling before BX2 because of the warning and Trust rows; unchanged in kind):
the group is one row lower in the scroll, `▼` shows, and the key line still names `x flags`,
which works from any scroll position (it expands and scrolls the group into view).

```
 ┏ Open HEXE's browser ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
 ┃  Browser /usr/lib/chromium/chromium · Chromium         ┃
─┃  156.0.8078.79 built on Debian                         ┃─
 ┃  Proxy 127.0.0.1:41873 (this browser only)             ┃
 ┃  Profile                                               ┃
 ┃  /home/u/.local/share/hexe/projects/acme/browser/prof  ┃
 ┃  ile · kept with the project                           ┃
 ┃  Trust the project's CA (HEXE CA 1a2b3c4d), in this    ┃
─┃  profile only (key pin) · Chromium shows a flag        ┃─
 ┃  warning bar                                           ┃
 ┃  Outside scope refused (3 include rules)               ┃
 ┃  ! /usr/bin/chromium is a launcher script that adds    ┃
 ┃  flags of its own; HEXE starts the browser binary    ▼┃
 ┃       Enter launches it · Esc cancels · x flags        ┃
 ┃                [ Launch ]   [ Cancel ]                 ┃
 ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

Rows to change: the two `browser_confirm_*` snapshots, a new expanded-state snapshot at 80×24,
a test that the group lists exactly the argv's Hexglass flags, and the `browser.md` Surfaces
text for `Extension` above (loaded: shown as the group; not loaded: the row as before).

## Your extensions (BX-E phase 1, user decision 2026-12-15)

Spec: `docs/design/proposals/playtest-BX-browser-extensions.md` (option A). The user lists
unpacked extension folders; each project turns its own on; the files are pinned by a hash, and
HEXE's browser loads them beside Hexglass in its one `--disable-extensions-except` /
`--load-extension` pair. Nothing is installed from a store and the profile stays managed.

### Settings › Browser › Extensions

Under the Browser settings, after a heading `Extensions` and one muted line
(`Unpacked extension folders · turned on per project · their traffic goes through HEXE`):

```text
   Extensions ──────────────────────────────────────
   Unpacked extension folders · turned on per project · their traffic goes through HEXE
 ▸ [x] cookie-editor  ! changed · allow again · 1.4.2 · cookies, storage · #3f9a1c0b  /home/u/ext/cookie-editor
   [x] json-viewer    allowed · 1.4.2 · storage · #3f9a1c0b                         /home/u/ext/json-viewer
   [ ] vpn-helper     ! refused · asks for proxy                                    /home/u/ext/vpn-helper
   ! this project turns on dark-reader, which is not in your list
   [ Allow this project's extensions… ]
   + add extension
```

- **The list** is `[browser.extensions]` of `config.toml` (`name = "folder"`, sorted by name),
  edited like the wordlists (`settings.md` §4.6): `+ add extension` asks a name (1–32 of
  letters, digits, `-`, `_`), then the folder (Tab completes it, K4); `Enter` on a row edits its
  folder; `Del` (reset) removes it from the list and turns it off in the project. Every write
  goes through the J5 writer (undo works).
- **The box** turns it on or off **for the open project** (`project.toml`
  `[settings.browser] extensions = [...]`). Turning one on allows its files as they are now on
  this machine: the box is the consent. Space, `settings.toggle`, `browser.extension.toggle` and
  a click on `[ ]` do it.
- **The status**, from the engine's look at the folder (off the UI thread): for a row that is on,
  first whether this project may load it — `allowed`, `! changed · allow again` (files changed
  since) or `! not allowed on this machine` (a received or copied project) — then `version ·
  permissions · #hash8`; the folder follows when the row has room (at 80 columns it does not;
  the footer and `Enter` show it). The name column is as wide as the longest name (≤ 14 cells
  under 90 columns, else ≤ 20). A refused
  folder shows `! refused · <why>` in the warn colour: `asks for proxy` (also `privacy`,
  `nativeMessaging`, `debugger`, `management`, `certificateProvider`, `enterprise.*`, also as
  optional permissions), `manifest version 2 · HEXE loads version 3 only`, `its key is
  Hexglass's`, `folder not found`, `no manifest.json`, `manifest.json does not parse (…)`, too
  many files, too large, a symlink inside.
- **`[ Allow this project's extensions… ]`** shows while a row that is on waits; it asks first.
- A name the project turns on that is not in the list is a warn note.

### The question (changed files, a received project)

`Allow this project's browser extensions?` lists each waiting extension with its status and
folder, says they run inside HEXE's browser and can read every page it opens, and offers
`[ Allow ]  [ Not now ]`, **Not now selected**. It comes from Settings' Allow button and from
the launch: when the plan has waiting extensions this question comes first, with a 600 ms input
grace; Allow plans the launch again with them, Not now goes on to the normal launch dialog
without them. Allow records the files' fingerprint (folder path and content hash) in this
machine's consent store (`<data dir>/trust/consent.toml`, item `browser-ext:<name>`, keyed by
the project's folder), so a copied or received project asks again here.

### The launch dialog

One row per user extension under the plan rows: `Extension cookie-editor 1.4.2 · cookies,
storage · allowed on this machine`, or `Extension vpn-helper · not loaded · asks for proxy`, or
`… · not loaded · changed since you allowed it`. The `[Hexglass … · 3 flags ▸]` token keeps
folding Hexglass's own flags (the shared pair, whose list now also names the user extensions'
copies); the user extensions are read from their own rows.

### The `ext n` chip

While HEXE's browser runs with user extensions loaded, the top bar shows `ext n` in the warn
colour; a click (or the tree's `browser.extensions.open` on its Button node) opens the list.

### Actions (all unbound; suggestions in `keybindings.md` §3.11)

| id | what |
|---|---|
| `browser.extensions.open` | Settings › Browser, on the list |
| `browser.extension.add` | `+ add extension` |
| `browser.extension.toggle` | on/off for this project (the selected row) |
| `browser.extension.approve` | the question for waiting extensions |
| `browser.extension.remove` | remove the selected row |
| `mouse.browser_extension_toggle` | the box (mouse only) |

None is on the agent surface (`AgentExposure::Never`): each changes what code the browser loads.

### Tree schema (rule 10)

Settings is still an Opaque view; once it is ported the list is:

```text
Section "Extensions"                                             #settings/browser/extensions
├─ Paragraph about                                               …/about
├─ Row "<name>" state(on, allowed|changed|new|refused) ×n        …/ext/<name>
│    text: name, version, permissions, refusal — Origin::Untrusted
│          (the folder's manifest.json and the project's list are someone else's)
│    actions: browser.extension.toggle (primary), settings.edit (folder),
│             browser.extension.remove — all AgentExposure::Never
│  └─ Toggle "[x]" {mouse.browser_extension_toggle}              …/ext/<name>/box
├─ Alert "this project turns on <name>…" ×n (unlisted)           …/unlisted/<n>
├─ Button "Allow this project's extensions…" {browser.extension.approve}  …/allow
└─ Button "+ add extension" {settings.button add-extension}      …/add
Stats bar Button "ext n" {browser.extensions.open}               #shell/stats/ext
Dialog "Allow this project's browser extensions?" [modal]        (Confirm: Allow / Not now)
```

### Not yet (BX-E phases 2 and 3)

The `ext:<name>` Traffic source tag, the landing page's list of loaded extensions, `.crx`
import. Chrome (Google's build) ignores `--load-extension`: user extensions are shown there as
`unavailable on Chrome`.

## Not yet (follow-ups)

- A proxy-status chip for the second listener; a `listener:browser` Logger
  filter term (rows already carry `listener_port`).
- The browser's stderr as scrollback in the lower pane (kept by the
  engine, 20 lines per status).
- The command block breaks a long token after `/` only, not after `=`
  (`ui/overlay.rs` `command_rows`; a one-character change in the shared
  dialog renderer).

## Tutorial checklist
- Main tutorial:  **built (playtest B4):** the last card offers `[ Open HEXE's browser ]` first and `[ Set up my own browser ]` second (`tour.md` §8), and the walkthrough's certificate and proxy steps lead with the same offer (`onboarding.md` §3; `b`); with no browser to start both say so and lead with the manual setup. No step inside a chapter (the tutorial needs no browser) | earlier plan, not built: chapter 1, after "Set up my browser": `[ Open HEXE's browser ]` lit · "Or let HEXE open a browser that is already set up · {browser.launch}" · completes when the state check "HEXE's browser is open" holds (a `BrowserNotice::Started`, the Tools strip shown)
- First visit:    Tools (Jobs lens) with the browser running: the strip's `[ Close ]` button · the `N refused` hit target (opens the refused-hosts list) · `browser.refused_hosts` in the palette
- Live tip:       the first refusal of an out-of-scope host while the scope has a rule → "HEXE's browser refused <host> · {browser.refused_hosts} lists it with Add to scope"
- Practice:       in the example project, open HEXE's browser and add a refused host to scope · hint: the `N refused` segment on the Tools strip · done when: the host is in the project scope (`Scope::host_in_scope`) · since playtest B2 (refusing is off by default) the task and the live tip above only arise with `Refuse out of scope` on, so the task first has the user turn it on in Settings › Browser
- Last card/help: browser.launch — opens HEXE's own browser through its own listener, after the confirm dialog (never a hard-coded key; it has no chord of its own: the last card's button, the navigation menu row `HEXE's browser` (letter `v`, provisional, `keybindings.md` §3.11) and the palette reach it)
- Pages (D1/D2/D3): none — the block, error, landing and search pages are drawn inside the browser, not in the TUI; they carry their own instructions (`What you can do`) and no key, anchor or action of HEXE's, so no step, tour, tip or last-card row applies. The existing out-of-scope live tip and practice task above already lead to Add to scope
- Hexglass (BX2): none · the `Extension` line is a plain text row of the confirm dialog (no key, button, anchor or action of its own), and the popup inside the browser (`connecting…` until the first result, then `connected · <project>` or `not connected · <reason>` with a muted hint `Open it from HEXE: navigation menu › HEXE's browser, or Open HEXE's browser… in the command palette`, and `Ping HEXE`) is drawn by the browser, not the TUI, so it has no tutorial step, tour, tip or last-card row. The HEXE menu and its shortcuts (BX3, `docs/ux/hexglass.md`) bring their own tutorial checklist
- User extensions (BX-E): Main tutorial none · First visit none · Live tip **built**: the first launch with user extensions loaded → "Your extensions' traffic goes through HEXE too · {browser.extensions.open}" (shortened from the proposal's line to fit 80 columns; `tips.toml` `browser-extensions`, moment `browser-extensions` from `BrowserNotice::Started { extensions > 0 }`; `live_tests.rs` `a_launch_with_user_extensions_brings_the_extension_tip`) · Practice none · Last card/help: `browser.extensions.open` — lists the extensions HEXE's browser loads (palette; no chord)
- Data and test:  **owed** (QA-1938): no "HEXE's browser is running" moment or "host in scope" practice check exists in the tutorial data yet, so the Tools tour, the refusal tip and the practice task are not built; the example project should open on the demo shop's address (`PlanInput::start_url` exists, not wired)
