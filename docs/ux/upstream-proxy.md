# Upstream proxy (UPSTREAM-PROXY, part of B2+; user request 2026-12-22)

HEXE can send its own traffic to targets through another proxy: one for
`http` targets, one for `https` targets, and rules per host that come
first. Off by default. HEXE goes on ignoring `HTTP_PROXY`, `HTTPS_PROXY` and
`ALL_PROXY`.

## 1. Configuration

Global, in `config.toml`, like the rest of `[proxy]` (the listen address,
TLS verification). It is not a project setting: a project folder can come
from somebody else, and must not be able to route traffic to their proxy.

```toml
[upstream_proxy]
http = "http://127.0.0.1:3128"          # "" (default): direct
https = "socks5://user@127.0.0.1:1080"
allow_unchecked_names = false            # §5
rules = [                                # the first match wins
  "*.corp.test direct",
  "10.0.0.0/8 socks5://jump.test:1080",
  "api.shop.test:8443 https http://127.0.0.1:3128",
]
```

- **Proxy:** `http://[user@]host[:port]` (port 8080 if left out) or
  `socks5://[user@]host[:port]` (1080; `socks5h://` is the same thing). The
  name of a target is always resolved by the proxy. `https://` proxies (TLS
  to the proxy itself) are a follow-up; the loader says so.
- **Rule:** `<host>[:<ports>] [http|https] <proxy or direct>`. The host is
  what a scope rule takes: a name, `*.name`, an IP, `addr/prefix`,
  `re:<regex>` without spaces, or `*`; an IPv6 address with a port is
  bracketed. Ports are a list or ranges (`443,8000-8100`).
- **Order:** the first rule that matches, then the global setting for the
  target's scheme, then direct.
- **A rule for an address or a network** matches targets written as an
  address (and `localhost`, which is a loopback address without asking). HEXE
  does not look a name up to see whether it leads there: the lookup itself
  would tell the local resolver. A name that no rule matches and that would go
  **direct** is therefore refused while such a rule sends its port and scheme
  through a proxy; the error names the rule. The user decides it with a rule
  for the name, or with `* direct` as the last rule: names are then looked up
  and dialled directly, also when they lead into the network. A name that goes
  to a proxy anyway is not affected: that proxy resolves it. A `re:` rule is
  compared with what is written, like a name.
- A change applies to new connections at once. A kept connection is not used
  again after a change.
- **A value HEXE cannot read blocks**, it does not mean direct: requests it
  would have decided are refused, and Settings › Problems names it. If
  `config.toml` as a whole does not load at start and has an
  `[upstream_proxy]` table, everything but loopback is refused until it loads.
  The same holds if `config.toml` disappears or is emptied while a proxy is in
  use. A file with other settings and without this table means no proxy.

**Passwords** never stand in `config.toml` (an address with one is refused,
without repeating it). They are in the system keychain, one per `user@proxy`,
as the Apprentice's API key is. They are in no log, error, history row,
export, tree node or Apprentice answer. One that somebody wrote into the file
by hand is shown as `•••`, and editing the value takes it out.

**Loopback targets** follow the rules like any other host, but **the global
setting does not apply to them**: `127.0.0.0/8`, `::1`, `localhost`,
`*.localhost` and the unspecified address go direct unless a rule matches. On the
proxy's side `127.0.0.1` is another machine, so a local test server would
silently become somebody else's port. Nothing leaves this machine this way. To
send them through the proxy, add `127.0.0.0/8 <proxy>`.

**WebSocket** targets count by the scheme they use: `ws` as `http`, `wss` as
`https`. A **raw tunnel** (a `CONNECT` out of scope, or one that carries
neither TLS nor HTTP) does not say its scheme; it uses the `https` setting.

**Pinned addresses.** A Recast tab opened on an address (a scanned host) is
matched by that address and by its TLS name. Over plain `http` HEXE knows only
the address, so a rule for the name does not match it.

## 2. What goes on the wire

| Target | HTTP proxy | SOCKS5 |
|---|---|---|
| `https`, `wss`, HTTP/2, raw tunnels | `CONNECT host:port`, then TLS with the target | `CONNECT` to the name |
| `http`, one `Host` that is the target's | absolute-form request | same tunnel |
| `http`, but the proxy could not pass it on unchanged | `CONNECT` | same tunnel |

The third row: a `Host` that is not exactly the target's (`host`, or
`host:port` when the port is not 80), is missing or is there twice; an
`Upgrade`; a request line that is not `METHOD /path HTTP/1.x`; ambiguous
framing (smuggling tests); or a request with its own `Proxy-Authorization`. A
proxy replaces `Host` with the name in the absolute form (RFC 9112 §3.2.2), so
`Host` tests, tabs opened on an address and pinned replays need the tunnel:
the target gets the `Host` that HEXE shows. An HTTP proxy that refuses
`CONNECT` to such a port (many allow only 443) makes the request fail; it is
never sent another way. An HTTP proxy may still add or change other headers of
an ordinary `http` request (`Via`, `Connection`); SOCKS5 changes nothing.

History keeps the request as meant for the target: neither the absolute form
nor `Proxy-Authorization` is in it. TLS is between HEXE and the target. But
`[proxy] upstream_tls_verify` is off by default, and then whoever runs the
proxy can answer for any `https` target with a certificate of their own and
read the traffic. The section says so while it applies.

## 3. Failure

**Fail closed.** If the proxy cannot be reached, times out, refuses, wants a
login or answers with nonsense, the request fails with an error that names
the proxy (`upstream proxy http://127.0.0.1:3128: …`). There is no fallback to
a direct connection and no local lookup of the target's name. The browser
gets HEXE's `502` page (`X-Hexe-Error: upstream-proxy`). A `407` on an
absolute-form request is the proxy's, so it is an error too and is not passed
to the browser, which would ask for a password and send it to HEXE. Any other
error page an HTTP proxy makes for an `http` target cannot be told from the
target's own answer.

**A refused login is not repeated**, because each wrong one can lock the user's
proxy account. All of HEXE shares what a proxy said to a login (proxy, user
name and password):

- Until the proxy has taken a login once, only one connection sends it. The
  others wait for the answer.
- After the first `407` (or SOCKS5 refusal) nothing sends it again: the browser
  gets HEXE's `502` page at once, and every tool the same error, without a
  connection to the proxy. That ends when the user changes the password or the
  user name, presses **Test**, or resumes a Ritual attack that it paused. The
  last two allow one more try. The same password saved again, or another change
  of the setting, does not.
- If the proxy stops taking a login it took before, requests already on their
  way can each have sent it.
- The copies of a race would all carry the login before the first answer, so
  they go through `CONNECT` until the proxy has taken it.
- An HTTP proxy passes on a `407` that an `http` target made up, and HEXE cannot
  tell it from the proxy's own. Such a target can stop requests through that
  proxy until the user presses Test.

What a run does then:

- **Ritual** pauses and says why (a toast, and `Proxy login refused` in the
  outline, `ritual.md` §4). The user corrects the login and resumes; the refused payloads
  are sent then, none is lost. If the proxy refused a tunnel (`CONNECT`,
  SOCKS5), the target got nothing. Plain `http` without a tunnel is written
  before the `407` comes, and the `407` can be the target's own: that payload
  may arrive twice, and the outline says so before the user resumes. It waits
  for the user even if the setting changed while it was out; a payload that
  cannot have arrived is then sent with the new login without a pause.
- **A quick scan** shows its task as `paused` with the reason and goes on by
  itself once the login is corrected or may be tried again; cancel ends it.
- **The Apprentice's checks and scans** end with the error, as nobody watches
  that run. The rest of a profile is not sent.

A replay with several
known addresses tries the next one when the proxy cannot reach the first.

**Loop.** A proxy that is one of HEXE's own listeners is refused when it is
dialled, whatever name it has, and by the Test button. Only an address HEXE
listens on at that moment counts: a port it was configured for but did not
get, or has left, can be another proxy's. A loop through a second
proxy that sends back to HEXE cannot be seen.

## 4. Every place that opens a connection

| Place | Code | Way |
|---|---|---|
| Intercepting proxy: HTTP/1, HTTP/2, WebSocket, tunnels | `proxy/session.rs`, `proxy/h2srv.rs` | through |
| Managed browser's listener (also Hexglass's browser) | `browser/listener.rs` | through, §5 |
| Recast, groups, races, redirects | `send/engine.rs`, `send/race.rs` | through; redirects §5 |
| Ritual | `ritual/runner.rs` | through |
| Scanner, quick scan | `ScanRunner` over `SendEngine` | through |
| Apprentice's sends and scans | `engine/apprentice.rs`, same engines | through |
| Replay of found URLs | `actions/replay.rs` | through; no local lookup then |
| Live recording of ffuf hits | `recorder.rs` | through (ffuf's own requests are not) |
| Render: live images in scope | `render/image_source.rs` | through |
| Oracle polling, Interactsh, hexe-oracle | `oast/` | direct on purpose: the Oracle server is not a target |
| Plugin Oracle providers, plugin fetches | `plugin/fetch.rs` | direct on purpose: fetch refuses hosts in scope and relies on checked addresses |
| Model API of the Apprentice | `apprentice/driver/http.rs` | direct on purpose: the key goes only to a checked address |
| Example project and its shop | `demo/`, `engine/example.rs` | direct on purpose: loopback only, the setting is ignored there |
| Hexglass bridge, Chromium's bridge, DevTools, MCP | `bridge/`, `render/chromium/` | loopback only; Chromium has no network |
| nmap, ffuf, subfinder and other tools, plugin processes | `jobs/`, `process_host.rs` | not covered: they are other programs. §6 has where HEXE says so |
| Name lookup for a tool's scope check | `engine/actions.rs`, `engine/apprentice.rs` | local lookup, as the tool itself does |

## 5. Scope and address checks

Scope is checked against the target, before a proxy is chosen, never against
the proxy.

Three checks look at the **address** a name resolved to: the managed browser's
(HEXE's own listeners, link-local and cloud metadata, `browser/policy.rs`),
that of a confirmed redirect (`recast/redirect.rs`), and that of a replay of
found URLs (scope excludes against the resolved addresses,
`actions/replay.rs`). When the proxy
resolves the name, HEXE never sees the address. So:

- an IP literal is checked as before;
- what the name alone says (`localhost`, metadata names, scope, the
  self-traffic list) is checked as before;
- a replay's address that a scan already pinned is kept, and is what the proxy
  is asked for;
- any other name is **refused**, with a text that says why and where to
  change it, unless `allow_unchecked_names = true`. Settings asks before it
  turns that on: "The proxy resolves names, so HEXE cannot see when a name
  leads to an internal address".

The main listener, Recast, Ritual and the Scanner have no address check
today, so nothing changes for them. A loopback-only client (the example
project) never uses a proxy.

## 6. Settings › Upstream proxy

A section of its own after Proxy.

```text
HTTP targets          direct                       http://… or socks5://…
HTTPS targets         socks5://user@127.0.0.1:1080
Allow unchecked names [ ] off
[ Test the proxies ]
✓ socks5://127.0.0.1:1080 · answers, login accepted

Passwords
user at socks5://127.0.0.1:1080   set               keychain

Rules · the first match wins
1  *.corp.test direct
2  10.0.0.0/8 socks5://jump.test:1080
+ add rule
Always direct: Oracle, the model, plugins, nmap and other tools
! Certificate checks are off (Proxy): the proxy could read HTTPS
```

- `{settings.edit}` edits a row in place; a rule is one line, checked while it is
  typed. `{settings.reset}` clears a setting or removes a rule or password.
  `{settings.undo}` works as for every setting.
- The footer of a rule for an address says what §1 says about names.
- `{settings.move_up}` / `{settings.move_down}` move a rule: the list editor's
  actions, so there is no new action and no new key.
- A password row is there for each `user@proxy` in use: `set`, `not set` or
  why the keychain does not answer. The typed password is masked and cannot be
  shown again.
- **Test** connects to each configured proxy and nothing else. SOCKS5: the
  greeting and the login. HTTP: only that it accepts a connection, since an
  HTTP proxy checks a login with the first request; the text says so. A
  refused login may then be sent once more (§3).

**Shell sign.** While a proxy can be used, the top bar shows `via proxy` in the
warn colour, `proxy failed` in the danger colour while the last attempt to use
one failed. A proxy that reports a target it cannot reach works. A click opens the section; `Settings: Upstream proxy` in the
palette does too.

**History.** A row that went through a proxy says so after `Request` in its
detail (`Request · via socks5://127.0.0.1:1080`, never the user name). It is a
line in the side table `wire_facts`, so there is no database migration. A row
without it went direct.

**Tools.** While a proxy can be used, every dialog that starts a tool (service
actions, batches, the Tools tab, scans, shares) says `Does not use the
upstream proxy · connects directly`. An action the user trusts starts
without one; its toast says `Queued … · not proxied`, and so does a toast for
a share listing that needs no question. The answer of the Apprentice's
`run_tool` says that the tool connected directly.

## 7. Tree schema

```text
Section "Upstream proxy"                                 #settings/upstream
├─ Field(text) "HTTP targets", "HTTPS targets"           …/upstream_proxy.http, .https
├─ Toggle "Allow unchecked names"                        …/upstream_proxy.allow_unchecked_names
├─ Button "Test the proxies"
├─ Row "Proxy password" value = "<user> at <proxy> · set" (never the password)
├─ Row "Rule" = "<rule>"  {settings.edit, .reset, .move_up, .move_down}
└─ Button "+ add rule"
Bar(top) └─ Button "Upstream proxy" value = "on" | "failed"   #stats/upstream
```

Every action here is `AgentExposure::Never`: without `--fully-controlled`,
nothing on the agent surface can change where traffic goes. With
`--fully-controlled` an agent can do everything the person can, routing
included (user decision 2026-12-23). A password in an address or a rule is
`•••` here too. Addresses and rules are the user's text.

## 8. Follow-ups

- TLS to the proxy itself (`https://`).
- Handing the proxy to tools that can use one (`ffuf -x`, `nmap --proxies`).
- A per-project choice, with the same consent a project's proxy rules need.

## Tutorial checklist (upstream proxy)

- Main tutorial:  none (it is off by default, and the example project never
  uses it)
- First visit:    none (the section's own help line says what it does)
- Live tip:       none
- Practice:       none (it would need a second proxy)
- Last card/help: none (the palette lists the section)
- Data and test:  none
