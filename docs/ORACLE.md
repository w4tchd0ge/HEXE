# Oracle: out-of-band testing (OAST)

Oracle collects **out-of-band interactions**: a payload is a host name under
an Oracle server's domain (`<label>.oast.example.com`), and when the system
you test looks that name up, fetches it over HTTP(S) or sends mail to it, the
server records the DNS query, the full HTTP request or the SMTP conversation.
hexe polls the server and shows each interaction in the Oracle tab, next to
the payload that caused it. Ritual's "Oracle payloads" and the scanner's
out-of-band checks use the same payloads.

> **Authorized use only.** Plant payloads only in systems you own or are
> permitted to test. An interaction can come from anything the target hands
> the payload to (a mail relay, a link preview, a log pipeline), and each one
> tells the server operator where it came from.

hexe can use two kinds of server:

| `[oracle] backend` | Server | Who sees your interactions |
|---|---|---|
| `"none"` (default) | none | nobody: Oracle is off |
| `"interactsh"` | a public or self-hosted [interactsh](https://github.com/projectdiscovery/interactsh) server | the server's operator (a third party on a public server) |
| `"hexe-oracle"` | your own `hexe-oracle` server (this guide) | you |

Configuration keys are in [CONFIG.md](CONFIG.md#oracle).

## Threat model

**The server operator sees everything.** Every interaction carries the
source address of the system that made it (often the target's own address
or its DNS resolver), the time, and for HTTP the full request: headers,
cookies, tokens, internal host names. On a public interactsh server that
operator is a third party; with `hexe-oracle` it is you. That is the main
reason to self-host for sensitive engagements.

**The secret key is a credential.** Each hexe project has one Oracle client
with a 32-byte secret key. Payloads carry a one-way hash of it (the
correlation id, `hexe-oast-correlation-v1`), never the key. A `hexe-oracle`
server authenticates every poll with the key itself (sent as a bearer token
over HTTPS) and stores only a hash of it (a verifier, compared in constant
time), so a key can read its own payloads' interactions and nothing else.
Whoever holds the key reads that client's interactions:

- hexe keeps the client in `<project>/oast/client.json`, mode `0600`, in a
  `0700` directory. Do not commit, share or back it up to places others can
  read.
- The server keeps registrations (verifiers, never keys) in
  `<state_dir>/registrations.json`, mode `0600`, in a `0700` directory.
- The polling API refuses cleartext HTTP (the key would cross the wire in
  the clear) unless `[api] allow_plain_http = true`, which is only for a
  server behind a TLS-terminating proxy on the same host. hexe itself
  refuses an `http://` server URL unless it names this machine
  (`localhost`, `127.0.0.1`, `[::1]`): the key is in every request, so the
  server's refusal would come one request too late.
- Neither side logs the key. The server logs the correlation id of a
  registering client (it is in every payload anyway) and never the access
  token.

**The access token** (`api_token_file` on the server, `[oracle] token` in
hexe) decides who may register a client on your server. Without it anyone
who finds the server can register and use it as their own OAST server. It
is sent only when registering, compared in constant time and never logged.
The server logs a warning at start when it serves the API without one.

**Payloads are public.** Anyone who sees a payload can trigger an
interaction with it (and so make it look like a hit), including large ones:
the caps below bound what that costs, and a poll answer is cut into pages
(at most 8 MiB each) so a flood of large hits can neither exhaust the
server nor stop your client from reading them. A hit proves that
*something* used the name; the interaction's source address and request say
what. The scanner's evidence keeps both, and its out-of-band check asks you
to verify the source before promoting an issue to a finding.

**A custom response is content on your domain.** With a `hexe-oracle` server
you can decide what a payload link answers (see
[Custom responses](#custom-responses)): whoever opens the link gets that
status, those headers and that body from your server. So the server is
strict about who may set one and where it is served:

- It is off unless an access token is configured or `[responses] enabled =
  true` says so. Without a token anyone who reaches the API can register, and
  could then host a phishing page or a script under your name.
- Setting one needs the client's key **and** the access token. The key alone
  is not enough: a client that registered while the server was open keeps its
  registration when you add a token later.
- A response saved without the current token is not served, so adding or
  changing the token stops everything saved before. hexe sends its own again
  once its `[oracle] token` is right. The files stay on disk until then, so a
  mistake in the token file costs nothing.
- It is served only on the payload's own host (`<payload>.oast.example.com`
  and names below it), never on the domain itself, `www` or the API's name,
  and never for a path under `/_oracle/`, however it is spelled. A payload
  that appears only in the path, the body or another header gets the default
  response.
- It cannot set the headers that frame a message, cookies for the whole
  domain (`Set-Cookie` with `Domain`) or `Clear-Site-Data`.

A response can still be a script, and a script on a payload host can set
cookies for the whole domain by itself. Give the server a domain of its own,
as this guide does, and run nothing else under it.

**A miss proves nothing.** Egress filtering, a resolver that caches, a queue
that sends mail an hour later all look like "no interaction". The scanner
reports a miss as *inconclusive*, never as "not vulnerable".

**What the server does not do.** It never relays or delivers mail, never
follows or proxies a request and never resolves names outside its own zone
(other names are `REFUSED`, with no recursion), so it is not an open
resolver or relay. Like any authoritative name server it can be aimed at a
spoofed victim; it limits that: UDP answers are at most 512 bytes (a larger
answer is truncated and flagged), `ANY` gets one minimal record (RFC 8482),
a packet that is itself a response gets no reply, and full UDP answers are
rate limited per source (`dns_per_sec_per_ip`). Over the limit a source gets
a truncated empty answer, never larger than its query, for every other
query and nothing for the rest; a real resolver then retries over TCP,
where the query is answered and recorded as usual.

**Hostile input.** Everything the server receives is untrusted: DNS packets,
HTTP requests and SMTP sessions are parsed by small hand-written, bounded
parsers that are fuzzed in the test suite (`proptest`). Requests are capped
(64 KiB head, `max_http_request_bytes` in all), SMTP lines at 4 KiB and the
transcript at `max_smtp_bytes`, connections by count, idle time and total
time, and recorded hits by a per-address rate limit. Every per-address limit
counts an IPv6 source by its `/64` (one host usually holds a whole `/64`).
Only hits whose payload belongs to a registered client are stored at all.
Questions with compression pointers are refused (`FORMERR`), so there is no
pointer to loop on, and commands an SMTP client pipelines behind `STARTTLS`
are discarded, never run inside TLS (RFC 3207 §5).

## Self-hosting `hexe-oracle`

You need: a domain (or a subdomain of one) you can delegate, a server with a
public IPv4 address (IPv6 optional) where UDP/TCP 53 and TCP 80, 443, 25 and
465 are reachable, and a certificate for the domain and its wildcard.

### 1. Delegate the domain

Pick a dedicated name, e.g. `oast.example.com`, and make the server its
authoritative name server. At the DNS provider of `example.com` add:

```text
oast.example.com.      NS   ns1.oast.example.com.
oast.example.com.      NS   ns2.oast.example.com.
ns1.oast.example.com.  A    203.0.113.10      ; glue: the server's address
ns2.oast.example.com.  A    203.0.113.10
```

(Two NS names pointing at one server satisfy registrars that require two.)
From then on every name under `oast.example.com` is answered by
`hexe-oracle`: `A` and `AAAA` point at the server, `MX` and `CNAME` at the
domain itself, `NS` / `SOA` describe the zone, `TXT` serves the static
records you configure and the ACME challenge file. Every query is logged with
its type, and queries for a payload are recorded.

### 2. Build and install

```sh
cargo build --release -p hexe-oracle
sudo install -m 0755 target/release/hexe-oracle /usr/local/bin/
sudo useradd --system --home /var/lib/hexe-oracle --shell /usr/sbin/nologin hexe-oracle
sudo install -d -m 0700 -o hexe-oracle /var/lib/hexe-oracle
sudo install -d -m 0750 -g hexe-oracle /etc/hexe-oracle
```

### 3. Configure

`/etc/hexe-oracle/config.toml` (the full example with every limit is
[`crates/hexe-oracle/deploy/config.example.toml`](../crates/hexe-oracle/deploy/config.example.toml)):

```toml
domain = "oast.example.com"
public_ipv4 = "203.0.113.10"
state_dir = "/var/lib/hexe-oracle"
api_token_file = "/etc/hexe-oracle/token"

[listen]
dns = "203.0.113.10:53"   # the public address: 0.0.0.0:53 collides with a local resolver
http = "0.0.0.0:80"
https = "0.0.0.0:443"
smtp = "0.0.0.0:25"
smtps = "0.0.0.0:465"

[tls]
cert = "/etc/letsencrypt/live/oast.example.com/fullchain.pem"
key = "/etc/letsencrypt/live/oast.example.com/privkey.pem"

[dns]
acme_txt_file = "/var/lib/hexe-oracle/acme-txt"
```

Create the access token and check the configuration:

```sh
head -c 32 /dev/urandom | base64 | sudo tee /etc/hexe-oracle/token >/dev/null
sudo chmod 0640 /etc/hexe-oracle/token && sudo chgrp hexe-oracle /etc/hexe-oracle/token
sudo -u hexe-oracle hexe-oracle --check --config /etc/hexe-oracle/config.toml
```

Unknown keys are refused with their line and column. Omit a `[listen]` key to
turn that service off.

### 4. Certificate (wildcard, DNS-01)

`hexe-oracle` has no built-in ACME client (none fits hexe's dependency rules:
pure Rust, `ring`, MSRV 1.88). It serves DNS-01 challenges instead, so
certbot (or any ACME client with a manual hook) gets a wildcard certificate
through the server's own DNS:

```sh
sudo install -m 0755 crates/hexe-oracle/deploy/acme-auth-hook.sh    /usr/local/bin/hexe-oracle-acme-auth
sudo install -m 0755 crates/hexe-oracle/deploy/acme-cleanup-hook.sh /usr/local/bin/hexe-oracle-acme-cleanup
sudo certbot certonly --manual --preferred-challenges dns \
  --manual-auth-hook /usr/local/bin/hexe-oracle-acme-auth \
  --manual-cleanup-hook /usr/local/bin/hexe-oracle-acme-cleanup \
  --deploy-hook "systemctl restart hexe-oracle" \
  -d oast.example.com -d '*.oast.example.com'
```

The auth hook appends `$CERTBOT_VALIDATION` to `acme_txt_file`; the server
answers `TXT _acme-challenge.oast.example.com` with every line of that file
(TTL 0), so both challenges (apex and wildcard) are served at once. The
server must already run (DNS only is enough: start it once without
`https`/`smtps` and `[tls]`, get the certificate, then enable them).
Renewals (`certbot renew`) reuse the hooks; the deploy hook restarts the
server so it loads the new certificate. Make the key readable by the
service user (`chgrp hexe-oracle` on the `archive/` files and `chmod 0640`,
or copy them in the deploy hook).

Any other certificate works too: `[tls]` takes a PEM chain (leaf first) and
a PEM key (PKCS#8, PKCS#1 or SEC1). Without a wildcard, HTTPS hits on
payload names fail the TLS handshake on clients that check certificates
(the interaction is then not recorded; DNS still is).

### 5. Run under systemd

[`crates/hexe-oracle/deploy/hexe-oracle.service`](../crates/hexe-oracle/deploy/hexe-oracle.service)
runs it as the unprivileged user with only `CAP_NET_BIND_SERVICE` and a
read-only system:

```sh
sudo install -m 0644 crates/hexe-oracle/deploy/hexe-oracle.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now hexe-oracle
journalctl -u hexe-oracle -f
```

Logs go to stderr (journald). `HEXE_ORACLE_LOG=debug` is more verbose;
`HEXE_ORACLE_LOG=warn` drops the per-query lines.

### 5b. Or in Docker

```sh
docker build -f crates/hexe-oracle/deploy/Dockerfile -t hexe-oracle .
docker run -d --name hexe-oracle --restart unless-stopped \
  -p 203.0.113.10:53:53/udp -p 203.0.113.10:53:53/tcp \
  -p 80:80 -p 443:443 -p 25:25 -p 465:465 \
  -v /etc/hexe-oracle:/etc/hexe-oracle:ro \
  -v /etc/letsencrypt:/etc/letsencrypt:ro \
  -v hexe-oracle-state:/var/lib/hexe-oracle \
  hexe-oracle
```

In a container the source address of each interaction is the real one only
with host networking or a port mapping that keeps it (Docker's default
userland proxy for IPv6 can replace it); use `--network host` if you see
the bridge address in interactions.

### 6. Check it

```sh
dig @203.0.113.10 test.oast.example.com A +norecurse   # answers 203.0.113.10, flag aa
dig test.oast.example.com A                            # the same through your resolver
curl https://oast.example.com/_oracle/v1/health        # {"service":"hexe-oracle",...}
```

### 7. Point hexe at it

```toml
# ~/.config/hexe/config.toml
[oracle]
backend = "hexe-oracle"
server_url = "https://oast.example.com"
token = "<the content of /etc/hexe-oracle/token>"
```

Restart hexe. The Oracle tab's header names the server; `OAST ✓` in the
status bar means the client registered. Copy a payload and look it up
(`dig <payload>`): the interaction appears within one poll interval.

### API behind another name or port

hexe makes payloads under the host of `server_url` unless told otherwise. When
the API is reached under another name or port than the server's `domain` (the
host also runs other services, a TLS reverse proxy forwards `/_oracle/` to
hexe-oracle, or you use its IP), set `payload_domain` to that `domain`.

Example: the server's config says `domain = "oast.example.com"`, and its
API is reached at `https://oracle.example.com:8443`:

```toml
# ~/.config/hexe/config.toml
[oracle]
backend = "hexe-oracle"
server_url = "https://oracle.example.com:8443"   # where hexe registers and polls
payload_domain = "oast.example.com"              # the server's `domain`
token = "<the content of /etc/hexe-oracle/token>"
```

Payloads then read `<id>.oast.example.com`. The payload domain still needs
its delegation (step 1) at the DNS provider of `example.com`; the API name
is an ordinary record of the parent zone, outside the delegated one:

```text
oast.example.com.      NS   ns1.oast.example.com.
oast.example.com.      NS   ns2.oast.example.com.
ns1.oast.example.com.  A    203.0.113.10      ; glue: the server's address
ns2.oast.example.com.  A    203.0.113.10
oracle.example.com.    A    203.0.113.10      ; the API name (not delegated)
```

- `payload_domain` must be the server's `domain` exactly; under any other
  name the hits never reach the server.
- The certificate served at `server_url` must cover the API name
  (`oracle.example.com`), not only `oast.example.com`.
- Callbacks go to `public_ipv4` on the ports of step 3 (80, 443, 25, 465):
  those must reach hexe-oracle, not another service on the host, or HTTP and
  SMTP hits are lost (DNS hits are still recorded).
- An invalid `payload_domain` (a URL, a port, an IP) is a load warning and is
  ignored; Settings > Oracle > Payload domain refuses it inline.

### Firewall

Open inbound UDP+TCP 53, TCP 80, 443, 25 and 465 (only the services you
listen on). Nothing outbound is needed: the server never connects anywhere.

## Retention and limits

Interactions live **in memory**: a restart loses those not yet polled
(registrations survive, so clients keep working). Polls acknowledge what
they received, so an answer lost in transit is delivered again. Defaults
(`[limits]`):

| Key | Default | Meaning |
|---|---|---|
| `retention_secs` | `86400` | an interaction is dropped after this long (min 60) |
| `max_interactions_per_client` | `1000` | oldest dropped first; the client is told how many |
| `max_interactions` | `100000` | across all clients |
| `max_stored_bytes` | `268435456` | across all clients |
| `max_registrations` | `10000` | further registrations get `507` |
| `registration_ttl_secs` | `2592000` | a client not polled for this long is forgotten (it re-registers on its next poll) |
| `hits_per_sec_per_ip` / `hit_burst_per_ip` | `20` / `200` | recorded hits per source address |
| `dns_per_sec_per_ip` / `dns_burst_per_ip` | `100` / `200` | full UDP DNS answers per source address (over it: truncated, then none) |
| `api_per_sec_per_ip` / `api_burst_per_ip` | `5` / `30` | API calls per source address |
| `max_connections` / `max_connections_per_ip` | `512` / `32` | open TCP connections per service |
| `max_http_request_bytes` | `1048576` | larger requests are cut (and marked so); at most 4 MiB |
| `max_smtp_bytes` | `262144` | longer transcripts are cut; at most 4 MiB |
| `idle_timeout_secs` / `session_timeout_secs` | `30` / `120` | per TCP connection |

Custom responses have limits of their own (`[responses]`):

| Key | Default | Meaning |
|---|---|---|
| `enabled` | unset | unset: only with `api_token_file`; `true`: also without; `false`: never |
| `max_per_client` | `64` | links with a custom response per client (one hexe project is one client) |
| `max_total` | `10000` | across all clients |
| `max_body_bytes` | `65536` | one body; at most 1 MiB |
| `max_client_bytes` | `4194304` | all responses of one client, as JSON; at most 8 MiB |
| `max_total_bytes` | `67108864` | across all clients |

They are stored in `<state_dir>/responses/`, one file per client (mode
`0600`), survive a restart and are removed when the client deregisters or its
registration expires. `max_body_bytes` is small on purpose: every recorded
hit keeps the response that was sent, on the server and in the hexe project.

"Per source address" means per IPv4 address or per IPv6 `/64`. One poll
answer holds at most 500 interactions and about 8 MiB; `more` says another
page is waiting (hexe fetches up to ten pages per poll). The 4 MiB caps keep
any single interaction under hexe's 16 MiB limit for one answer.

## The polling API

All endpoints live under `/_oracle/v1/` on the HTTPS listener (on any host
that is not a payload host) and answer JSON. The client key travels as
`Authorization: Bearer <base64 key>`.

| Method and path | Answer |
|---|---|
| `GET health` | `{"service","version","domain","features","oracle_responses"}`; no key needed |
| `POST register` | `{"correlation_id","domain","boot"}`; needs `X-Hexe-Oracle-Token` when the server has a token |
| `GET poll?after=<n>&boot=<run>` | `{"boot","interactions":[…],"next","more","dropped"}`; `after` acknowledges everything up to it |
| `POST deregister` | `{"ok":true}`; forgets the client, its interactions and its custom responses |
| `GET responses` | the client's custom responses, version in `ETag` |
| `PUT responses` | the same after replacing them; needs `If-Match` and, when the server has a token, `X-Hexe-Oracle-Token` |

Errors are `{"error": "…"}` with 401 (no or wrong key / token), 403
(cleartext HTTP), 404 (`unknown client`: register again), 429 (rate
limited) or 507 (registration table full). Each interaction has a stable
`id` (`<run>-<seq>`), `at_ms`, `remote_ip`, `remote_port`, the `host` it was
addressed to, and `kind` = `dns` (`qtype`, base64 `raw` packet), `http`
(`tls`, base64 `request` and `response`) or `smtp` (`tls` = `none` /
`starttls` / `implicit`, `transcript`).

## Custom responses

In hexe: select the payload in Signals and press `Edit Oracle's Response`
(`docs/ux/signals.md` §12). This section is the protocol underneath, for
scripts and other clients.

**Is it there?** `health` lists the features of the server, and only that list
counts, not the name or the version:

```json
{"service":"hexe-oracle","version":"0.4.2","domain":"oast.example.com",
 "features":["oracle_responses"],"oracle_responses":{"enabled":true,"why":null}}
```

The object `oracle_responses` is an addition of hexe-oracle. When the feature
is not in the list it says why: `switched_off` or `no_access_token`. A server
that does not know the feature has neither.

**The document.** A client has one ordered list of rules. `GET` reads it, `PUT`
replaces the whole list:

```sh
KEY=...; TOKEN=...; API=https://oast.example.com/_oracle/v1
curl -s -H "Authorization: Bearer $KEY" $API/responses
curl -s -X PUT -H "Authorization: Bearer $KEY" -H "X-Hexe-Oracle-Token: $TOKEN" \
  -H 'If-Match: "3"' --data-binary @rules.json $API/responses
```

```json
{"client":"tgotmf65fp8pejga6360","version":3,
 "rules":[{"id":"abcdefghijklm",
           "match":{"payload_id":"abcdefghijklm","custom":null,"host":null,"method":null,"path":null},
           "response":{"status":302,"reason":null,"content_type":"text/plain",
                       "headers":[{"name":"Location","value":"https://example.org/landing"}],
                       "body":"bW92ZWQK"}}],
 "updated_by":null,"updated_at":"2026-12-07T10:00:00Z"}
```

- **`PUT`** takes an object with `rules`; other fields are ignored. It needs
  `If-Match: "<version>"` with the version that was read: a list that changed
  since is not overwritten (`409`). A client that never had a list is at
  version 0. Every successful `PUT` adds 1, also with an empty list, which
  removes all rules.
- **A rule** has an `id` (1 to 32 of `a-z0-9_-`, unique in the list), `match`
  and `response`. The first rule that matches a request answers it.
- **`match.payload_id`** is the payload without its first 20 characters, the
  correlation id: `tgotmf65fp8pejga6360abcdefghijklm` gives `abcdefghijklm`.
- **`response`**: `status` 200 to 599; `reason`, or `null` for the standard
  phrase; `content_type`, not empty; `headers`, a list of `name` and `value`
  that may be empty; `body` in base64, `""` for none.
- **What is sent** is the status, `Content-Type`, the headers in order,
  `Content-Length` and `Connection: close`. Nothing else is added. `HEAD` gets
  the head alone; 204, 205 and 304 never have a body. The recorded interaction
  holds the bytes that were sent.
- **Refused**: control characters; `Content-Length`, `Transfer-Encoding`,
  `Connection`, `Keep-Alive`, `Proxy-Connection`, `TE`, `Trailer`, `Upgrade`;
  `Content-Type` among the headers; `Clear-Site-Data`; `Set-Cookie` with
  `Domain`; more than 32 headers, a name over 64 or a value over 4096 bytes.
- **Not supported yet, and refused rather than ignored**: `match` on `custom`,
  `host`, `method` or `path`; patterns (`*`, `?`) or no value in `payload_id`;
  `"template": true` (placeholders).

| Status | `code` | Meaning |
|---|---|---|
| 400 | `invalid_json`, `invalid_if_match` | not JSON; `If-Match` is not one quoted version |
| 401 | `invalid_token` | the access token is missing or wrong |
| 403 | `responses_off` | switched off on this server |
| 404 | | unknown client: register first |
| 409 | `version_conflict` | the list changed; its version is in `ETag` |
| 411, 428 | `length_required`, `precondition_required` | no `Content-Length`; no `If-Match` |
| 413, 507 | `payload_too_large`, `quota_exceeded` | over a limit; `details` has `limit` (a key of `[responses]`) and `cap` |
| 422 | `invalid_request` | `details` has `rule_index`, `field` and `reason` |

## What is not there

Say it plainly, so nobody deploys expecting it:

- **No ACME client.** Certificates come from you (certbot DNS-01 through the
  server's own TXT answers, above, or any PEM you have). The server does not
  renew anything; certbot's renewal and deploy hook do.
- **Interactions are not persisted.** They live in memory until polled or
  expired; a restart loses the undelivered ones.
- **DNS is the minimum an OAST server needs:** no EDNS (UDP answers stay at
  512 bytes), no DNSSEC, no zone transfers, no `PTR`, `SRV` or `CAA` data
  (those types get an empty answer with the SOA).
- **HTTP is HTTP/1 only**, one request per connection. A link answers the
  same `200 hexe-oracle` until you set a custom response for it.
- **One custom response per link**: not by path or method, no placeholders, no
  delay, and none for DNS or SMTP, which always answer the same.
- **No other protocols** (interactsh's LDAP, FTP, SMB and responder
  listeners have no counterpart here).
- **No Settings health-check button in hexe yet** (K7 follow-up); use
  `curl https://<domain>/_oracle/v1/health`.

## Using interactsh instead

`backend = "interactsh"` with `server_url` naming a public server (`oast.pro`,
`oast.live`, `oast.site`, `oast.online`, `oast.fun`, `oast.me`) or your own
`interactsh-server`. There is no default server: you pick one, and before
the first registration hexe asks once whether to turn Oracle on, naming the
server and who sees your hits. A token-protected self-hosted server takes
its token in `[oracle] token`. A self-signed certificate needs
`accept_invalid_certs = true` (hexe marks that setting as insecure: anyone on
the path can then read and change your interactions). See
[CONFIG.md](CONFIG.md#oast-interactsh-servers) for the live test.

## Going back to an old identity

`New identity` and `Start a new Oracle client` can leave the client before it in
the project folder as `oast/client-<time>.json.bak`. To use it again: close
hexe, move `oast/client.json` aside, rename the backup to `client.json`, open
the project and choose `Old identity…`. Hits still held by the server arrive
then.

## Using a plugin's provider

A plugin can bring its own Oracle backend for a server hexe does not know
natively (plugin API 1.7, `docs/EXTENSIONS.md` "Oracle providers"; example
`docs/examples/plugins/line-oast/`). Enable the plugin in Extensions and grant
`oracle.provider` and its `net:` hosts, pick `◇ <title>` in Settings › Oracle
› Backend (`[oracle] backend = "plugin:<id>/<name>"`) and restart hexe. The
privacy notice then names the plugin and the hosts it may reach.

The provider sees what any Oracle server sees (every payload and every
interaction, see the threat model above), and a broken or malicious one can
invent or drop interactions. hexe keeps the secret key, mints the payloads
itself, drops entries that are not for this client's payloads, caps each poll
at 1000 entries and marks every interaction with the plugin's id. It sends
the provider's requests only to its granted hosts, never to a host in your
scope, at most 60 a minute, 5 s and 2 MiB each. If the provider is not
loaded, not granted or fails, Oracle is off with the reason on the Oracle
tab: hexe never sends your payloads to another backend instead.

## Out-of-band scanner checks

A check plants an Oracle payload with `{{oast.host}}`, `{{oast.url}}`,
`{{oast.payload}}` or `{{oast.id}}` in a payload line; each line gets its own
payload, waits `oast_wait_secs` for interactions after sending, and fires its
`callback` member when one arrives (see [CONFIG.md](CONFIG.md#scanner-checks)).
The issue lists each interaction (kind, source address, payload, time), and
the Oracle tab shows the payload's note (`Scan <n> · <check> · <point> ·
payload <k>`). Scope and request budgets are unchanged: minting a payload
sends nothing to the target. With Oracle off, such checks are not offered in
the insertion dropdown; started another way they are inconclusive and send
nothing.

## Troubleshooting

- **No DNS interactions:** `dig @<server ip> x.<domain> +norecurse` must
  answer with `aa`. If it does but `dig x.<domain>` through a resolver does
  not, the delegation (NS + glue at the parent) is missing or still cached.
- **`OAST ✗ unreachable`:** `curl https://<domain>/_oracle/v1/health` from
  the machine running hexe. A certificate error there is the same error
  hexe sees.
- **`server rejected the credentials`:** the `token` does not match the
  server's `api_token_file`.
- **A custom response is not live, `The server wants an access token` or
  `The server refused the access token`:** set `[oracle] token` (Settings ›
  Oracle). Registering needed the token once; saving a response needs it every
  time.
- **HTTPS hits missing:** the certificate does not cover `*.<domain>`.
- **Port 53 already in use:** a local resolver (systemd-resolved) holds
  `127.0.0.53:53`; bind `dns` to the public address instead of `0.0.0.0`.
