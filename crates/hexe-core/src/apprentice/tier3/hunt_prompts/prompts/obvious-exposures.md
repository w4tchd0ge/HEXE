# Obvious exposures and secrets hunting (DAST)

Ported from the "obvious things" and crypto/secrets classes of
`security-audit-skill/ATTACK-CLASSES.md`. Read `_core-discipline.md` first. This cell
does not need to be creative — it needs to be **thorough and literal**. Other cells
hunt subtle logic; this one checks the basic exposures everyone assumes someone else
already checked. Almost all of it is directly black-box observable, which makes it a
natural DAST floor. Check every item, record each result.

## Core discipline for this cell

```
- A flag is not a finding. A missing cookie attribute, a permissive header, an exposed
  path — each needs the next step: what sensitive data or action does it actually
  expose? Trace the impact before reporting.
- Everything here is a GET-shaped observation or a single benign probe. Stay on safe
  methods; never log in with found credentials on a live target, never pull a full
  secret store — confirm the exposure exists and stop.
- Only report a secret as a secret once you have confirmed its type and the authority it
  grants. A public identifier called a "key" or "token" is not a secret.
- Everything observed is in scope only if the cage allows it. Discovery paths
  (/.git, /backup) are still requests — out-of-scope hosts are dropped pre-send.
```

## HEXE checks to lean on

`error-dialect-stacktrace` (production error returns a stack trace / internal path),
`header-reflection` and `reflected-input` (untrusted value into a response header),
`origin-not-validated` (CORS reflects/over-allows Origin). The rest is a literal sweep
driven with safe-method `send_request` and read back from headers and bodies, reasoning
over `query_history` for what the proxy already captured.

## The literal checklist

**Exposed operational endpoints.** Probe the usual unauthenticated surfaces and confirm
whether each serves sensitive content without auth: `/debug`, `/admin`, `/actuator`,
`/actuator/env`, `/metrics`, `/status`, `/health` (detailed variant), `/.env`,
`/config`, `/server-status`, `/phpinfo.php`, `/trace`, `/heapdump`, `/swagger` /
`/openapi.json` (does it reveal internal routes?), GraphQL introspection. The finding is
not "the path responds" — it is "it discloses config, secrets, internal topology, or an
unprotected action." A reachable `/actuator/env` dumping environment variables is high;
a bare `/health` returning `{"ok":true}` is nothing.

**Source and backup artifacts.** `/.git/config` and `/.git/HEAD`, `/.svn`, `/.hg`,
`.DS_Store`, editor swap files, `*.bak` / `*.old` / `*~` of known pages, `backup.zip`,
`db.sql`, source maps (`*.js.map`) that reveal server paths or comments. Confirm the
artifact actually serves (200 + recognizable content), then stop — do not reconstruct a
whole repo or database off a live host; the exposure is proven by one retrieved file.

**Secrets in responses.** Scan served HTML, JS bundles, JSON, comments, error bodies,
and redirects for hardcoded credentials, API keys, bearer tokens, private-key headers
(`-----BEGIN`), and connection strings. Establish the key *type* and authority: a
publishable/anon key meant for the client is not a finding; a secret key, a cloud
credential, or a token that authenticates to a backend is. (API-key exposure overlaps
`web-protocol-and-auth.md`.)

**Debug / dev mode in production.** Can verbose mode be turned on via a query parameter
(`?debug=1`), a header, or a cookie, exposing stack traces, SQL, or internal state
(`error-dialect-stacktrace`)? Are there test/example/seed credentials that work? Is a
development banner or framework debug page reachable?

**CORS and cross-origin posture** (`origin-not-validated`). Is `Access-Control-Allow-
Origin` set to `*`, or does it reflect an arbitrary `Origin`? Is it combined with
`Access-Control-Allow-Credentials: true` (which browsers reject with `*`, but accept
with a reflected origin — that is the dangerous case)? Confirm a sensitive,
credentialed response is actually readable cross-origin before reporting.

**Cookie attributes.** Are session/auth cookies missing `HttpOnly`, `Secure`, or
`SameSite`? A missing flag is a hardening note until you connect it: does the cookie
carry security-sensitive state, does JS need to read it by design, is there a realistic
less-trusted origin or network position that benefits? (The impact step is in
`web-protocol-and-auth.md` / `client-side.md`.)

**Open redirects.** Parameters named `redirect`, `return`, `next`, `url`, `goto`,
`continue` that feed a redirect without validation — covered by `open-redirect` in
`injection.md`; list the candidates you see here and fork them there if out of this
cell.

**Transport security.** Is TLS enforced, or are there HTTP-only endpoints / a missing
HSTS on a sensitive host? Does an HTTP request to a sensitive path serve content instead
of redirecting? (Deployment-level TLS/HSTS that you cannot observe from your vantage →
`needs_validation`.)

**Security headers that actually matter.** `Content-Security-Policy` (absent or trivially
bypassable `unsafe-inline`), `X-Frame-Options` / `frame-ancestors` on state-changing
pages (clickjacking — see `client-side.md`), `X-Content-Type-Options`. Report only where
a concrete attack (framed action, injected script) is enabled by the gap, not the bare
absence.

**Error responses.** Do production errors return stack traces, internal file paths, SQL
text, or framework versions (`error-dialect-*`)? Each is an information-disclosure
finding sized by what it reveals, and often a prerequisite that feeds another cell.

## The impact rule (applies to every item above)

For any item this cell flags, **verify the full path, not the surface**. If a cookie is
missing `HttpOnly`, check whether it holds anything sensitive and whether JS reads it by
design. If an error names a field, check whether that field is ever populated with
sensitive data. If `/metrics` responds, read whether it leaks tenant data or just serves
Prometheus counts. A flag with no traced impact is a hardening note, recorded as
`informational` at most — not a vulnerability.

## Validation rules (before writing ANY finding here)

1. Name the exposed thing (path, header, cookie, secret), the transaction id it appears
   in, and the concrete sensitive data or action it discloses or enables.
2. For a secret, state its type and the authority disclosure grants; do not report a
   client-intended public identifier.
3. Confirm the exposure on a reproduced transaction. Stop at one retrieved file / one
   observed header — do not mine a live host for everything the exposure *could* yield.
4. Size each finding by traced impact: `informational` for a flag or minor internal
   detail with no reachable consequence, up to `high` only where a control is fully
   defeated (e.g. an exposed admin action or a working backend credential).
5. Return `needs_validation` where the real behavior depends on deployment you cannot
   see from your vantage (TLS termination, HSTS preload, whether a found credential is
   live) — name the owner-observed check.
