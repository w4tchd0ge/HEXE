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
  flag warning bar), `Outside scope`, `!` warning lines — **`upstream
  certificates are not verified — errors will not show` first and in `warn`**
  when `[proxy] upstream_tls_verify = false` (QA-1773), then branded build,
  newer than tested, launcher script bypassed, settings reset, no scope
  (`No scope · everything this browser asks for is proxied and recorded,
  this machine and the local network too · add a scope rule to narrow it ·
  browser self-traffic, HEXE's own ports and link-local or metadata
  addresses are refused`; `… except excluded hosts …` when exclude rules
  are set) —
  then the exact argv as a `$` command block (escaped, wrapped between
  tokens with a 2-cell hanging indent, a long path after its `/`s, never
  cut). Confirmable only while shown in full; `Launch` / `Cancel`, Enter
  launches, Esc cancels (the listener is closed again).
- **Tools strip** while it runs, above the jobs table:
  `● Browser · 127.0.0.1:41873 · 214 requests · 12 refused · most refused
  <host> (n)` with `[ Close ]` (mouse; `browser.close` by keyboard). Whole
  segments are shed as the width shrinks — the most-refused host first, then
  the address, then the request count — and `[ Close ]` always stays. With
  upstream verification off a `warn` segment `upstream certificates not
  verified` is kept before the count goes. `N refused` and the most-refused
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
  starting with http:// or https://.`) for typed words.
- **Block page copy** (host escaped):
  - self-traffic: `<host> is one of the browser's own background services,
    so HEXE refuses it here whatever the scope says. To test that host, send
    a request to it from Recast.`
  - out of scope: `<host> is outside this project's scope. Add it to the
    scope in HEXE to visit it with this browser.`
  - (no "local network" page since 2026-11-20: with no scope this machine
    and the local network are proxied and recorded like any site.)
  - own port / link-local: `… so HEXE refuses it here whatever the scope
    says.` A request naming the listener's own address
    (`http://127.0.0.1:<its port>/`) gets the own-port page (QA-1973); only
    `http://hexe/` is the landing page.
  - a name that only resolves to a refused address (DNS rebinding) gets
    HEXE's `403` error page `HEXE's browser refuses <host>: it resolves to
    <addr>, which …`.
- **No scope** (user decision 2026-11-20): while the project has no enabled
  include rule, nothing the browser asks for is dropped for scope reasons —
  public hosts, this machine and the local network are proxied and recorded
  as on the main proxy. Exclude rules still refuse their hosts. Always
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
  fresh each launch`), `Refuse out of scope`.

Works in both shells (the Tools tool is the Jobs lens).

## Not yet (follow-ups)

- A proxy-status chip for the second listener; a `listener:browser` Logger
  filter term (rows already carry `listener_port`).
- The browser's stderr as scrollback in the lower pane (kept by the
  engine, 20 lines per status).
- The command block breaks a long token after `/` only, not after `=`
  (`ui/overlay.rs` `command_rows`; a one-character change in the shared
  dialog renderer).

## Tutorial checklist
- Main tutorial:  none (Q6 is not built) | when Q6/Q8 add it: chapter 1, after "Set up my browser": `[ Open HEXE's browser ]` lit · "Or let HEXE open a browser that is already set up · {browser.launch}" · completes when the state check "HEXE's browser is open" holds (a `BrowserNotice::Started`, the Tools strip shown)
- First visit:    Tools (Jobs lens) with the browser running: the strip's `[ Close ]` button · the `N refused` hit target (opens the refused-hosts list) · `browser.refused_hosts` in the palette
- Live tip:       the first refusal of an out-of-scope host while the scope has a rule → "HEXE's browser refused <host> · {browser.refused_hosts} lists it with Add to scope"
- Practice:       in the example project, open HEXE's browser and add a refused host to scope · hint: the `N refused` segment on the Tools strip · done when: the host is in the project scope (`Scope::host_in_scope`)
- Last card/help: browser.launch — opens HEXE's own browser through its own listener, after the confirm dialog (never a hard-coded key; it ships unbound)
- Data and test:  **owed** (QA-1938): no "HEXE's browser is running" moment or "host in scope" practice check exists in the tutorial data yet, so the Tools tour, the refusal tip and the practice task are not built; the example project should open on the demo shop's address (`PlanInput::start_url` exists, not wired)
