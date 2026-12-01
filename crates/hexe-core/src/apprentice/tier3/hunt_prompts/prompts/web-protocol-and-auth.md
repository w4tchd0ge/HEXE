# HTTP-protocol and authentication hunting (DAST)

Ported from `security-audit-skill/WEB-PROTOCOL-AND-AUTH.md`. Read
`_core-discipline.md` first. Use this cell when the target speaks HTTP at a parsing,
caching, browser-authentication, or identity boundary: web apps, APIs, reverse
proxies, CDNs, gateways, custom HTTP servers, and services doing sessions, JWT,
OAuth/OIDC, SAML, recovery, MFA, passkeys, API keys, or mTLS. Access-control review
asks whether a principal *may* perform an operation; this file asks whether the HTTP
or identity layer can be made to **confuse which principal, request, assurance level,
or token** an operation belongs to.

## Core discipline for this cell

```
- Framing and cache findings need two interpretations of the same request, response,
  or cache key. You see one side directly (your request, the stored response); the
  other side (an upstream proxy, the CDN edge, the origin behind it) is often not
  observable from your vantage. Name both and the exact divergent value, and when the
  far side is a deployed component you cannot see, record needs_validation.
- For every credential, find the observable evidence of signature/secret verification
  and of each binding its role needs: issuer, audience, origin, RP, client, session,
  principal, resource, assurance, expiry, one-time state. A missing binding is proven
  by the server ACCEPTING a request that violates it.
- Host, Forwarded, X-Forwarded-*, Origin, Referer, redirect targets, and callback
  state are trust decisions. Send a controlled value and read it back in an absolute
  URL, a reset link, a cache key, or an authorization outcome.
- A missing header, cookie attribute, MFA prompt, or rate limit is not a finding
  alone. Require an accepted invalid request, cross-principal impact, assurance
  downgrade, or credential disclosure.
- confirmed only from an accepted invalid request/token reproduced by a stored
  transaction. needs_validation when a proxy, IdP, browser, certificate, or deployed
  config is required but not observable from your position.
```

## HEXE checks to lean on

`cache-key-candidate` (unkeyed input → cached variance), `host-injection`
(`header:Host` reflected into links/routing), `origin-not-validated` and
`csrf-token-not-validated` (state-change accepts cross-site shape),
`auth-header-not-enforced` / `session-not-enforced` (endpoint serves protected content
without the credential), `header-reflection` and `reflected-input` (untrusted value
into a response header), `identifier-enumeration` (account-existence oracles on login /
reset / register). Reach them through `run_check` at the cell's insertion Context;
hand-roll a `send_request` only where no check fits.

## HTTP framing and cache attack classes

**Request framing and desynchronization.** Front end and back end disagree on request
length or header normalization. Probe multiple `Content-Length`, `Transfer-Encoding`,
HTTP/2→1 downgrade, header-name normalization, forbidden connection headers, and CR/LF
handling. Confirm which bytes one component assigns to your request and which it
assigns to the next. **DAST reality:** smuggling is observable only when a shared
proxy or second back end sits in front; against a single origin there is nothing to
desync. Where the front end is a deployed CDN/proxy you cannot inspect, this is
`needs_validation` with the exact two-component disagreement to confirm — never a blind
smuggling payload against a live shared edge.

**Web cache poisoning through unkeyed input** (`cache-key-candidate`). A request value
changes cached content or a security-relevant header but is absent from the cache key.
Send a marker in forwarded host/scheme, selected cookies, a normalized query, or a
language/device header; fetch again as a clean client and see whether your marker is
served back. Prove a *second* client receives it before confirming — poisoning your own
cached variant is not a finding.

**Cache deception and private-response caching.** A private dynamic path is routed as a
public static asset, or a personalized response is cached without its identity inputs in
policy. Compare edge cacheability against route parsing with suffix / path-parameter
tricks (`/account/profile.css`, `/api/me;x.js`). Confirm a different principal can read
the cached private body.

**Host and forwarded-header trust** (`host-injection`). Untrusted `Host` /
`X-Forwarded-*` decides absolute URLs, tenant routing, callbacks, reset links, or the
client address used for authorization. Send a controlled host and read it back in a
password-reset link, an absolute redirect, or a cache key. Confirm trusted ingress does
not strip the client-supplied copy.

**Response-header injection** (`header-reflection`). Untrusted data reaches `Location`,
`Set-Cookie`, CSP, or another response header with unsafe control characters or
normalization. Verify the framework does not reject it and require a security-relevant
response change, not just reflection.

## Browser-session attack classes

**Ordinary CSRF** (`csrf-token-not-validated`, `origin-not-validated`). A browser sends
ambient cookies to a state-changing endpoint that accepts a cross-site request with no
effective anti-CSRF token, same-site binding, or strict Origin/Referer check. Inventory
every cookie-authenticated mutation (form, JSON, multipart, method-override, legacy
routes) from history; replay one without the token / with a foreign Origin and confirm
it still mutates. `SameSite` is effective only for the cookie and contexts actually
used; login CSRF and cross-site subresource requests differ.

**Session fixation and invalidation** (`session-not-enforced`). Session ids not rotated
on login, account switch, MFA completion, or impersonation, or still valid after logout,
password change, or revocation. Capture a session id, cross a privilege change, and
confirm the old id still authorizes. Check signed cookies, refresh tokens, websocket
state, and fallback endpoints.

**Cookie scope and transport.** A sensitive cookie with an over-broad `Domain`/`Path`,
reachable over insecure transport, or colliding with a sibling another component
selects. Bare missing flags stay hardening notes unless a realistic less-trusted origin
or network position can read or replace the credential.

## Federated-identity attack classes

First establish role: authorization-server controls (redirect allowlisting, code
issuance) do not belong to a relying-party client; verification/binding defects belong
to the component consuming the artifact.

**JWT verification and claim binding** (Context `jwt.claim` where the plugin detector
is present). Probe signature verification, server-pinned algorithm and key source, then
`exp`/`nbf`/`aud`/`iss`. Treat `kid`/`jku`/`x5u` as untrusted key selectors; test
`alg:none`, algorithm confusion, and decode-without-verify. A valid token for *another*
service is invalid here even if signed by a trusted issuer — prove the server accepts it.

**OAuth/OIDC request and callback binding.** Validate exact `redirect_uri` ownership
(when the target is the authorization server), session-bound `state`, PKCE/code binding,
ID-token issuer/audience/signature/nonce, and selected-IdP binding in multi-provider
flows. Compare initial callback, retry, mobile/deep-link, and account-link routes. Much
of the IdP side is not observable from the client target — record `needs_validation`
with the exact binding to check against the real IdP.

**SAML signed-object and assertion binding.** Ensure the element whose signature is
validated is the element used as identity. Probe unsigned/fallback paths, XML parser
configuration (XXE, comment-truncation), canonicalization differences, and freshness
fields (validity window, audience/recipient, request correlation, replay state).

## MFA, passkey, and account-transition attack classes

**MFA enrollment and assurance downgrade.** Enrollment, replacement, disablement,
recovery-code generation, trusted-device creation, and fallback login must require the
intended prior assurance. Confirm a valid first factor cannot enroll or replace the
second factor without policy-required fresh auth, and that disabled/stale factors stop
authorizing sessions.

**Step-up binding and bypass.** A successful challenge upgrades the wrong session,
account, tenant, action, or request, or an alternate route omits the check. Bind the
challenge to principal, current session, assurance target, operation/resource, expiry,
and one-time completion. Compare UI, API, batch, recovery, and resumed-flow paths.

**WebAuthn and passkey verification.** At registration, bind challenge, RP ID, expected
origin, credential, user/userHandle, algorithm, and user verification to the initiating
session; at authentication, verify challenge, RP/origin, credential membership,
signature, and presence/verification. Check account-discovery and linking for
userHandle or credential-to-account confusion.

**Account linking and identity collision.** Adding an IdP, passkey, email, phone,
device, or external account to an existing account must require a current authenticated
session, verified ownership of the new identity, policy-required step-up, and callback
state bound to the initiating account. Probe unlink/relink and invite-acceptance for
verified-identifier or tenant collisions.

**Password reset and broader recovery** (`identifier-enumeration` for the oracle, not
the bypass). Recovery tokens, support/admin recovery, backup codes, device migration,
and email/phone change are often the weakest auth path. Check token randomness,
user/action binding, expiry, one-time state, rate/accounting, delivery-URL trust, and
invalidation of prior tokens and sessions. Responses that only reveal public
account-existence are not automatically findings.

## API-key and mTLS attack classes

**API-key scope and resource binding.** A key authenticates to broader tenants,
resources, actions, or environments than its record grants, or request parameters
override those bindings. Probe key lookup, prefix/full-secret verification, publishable-
vs-secret confusion, scope checks, rotation/revocation caches, and bulk endpoints.

**API-key exposure and unsafe transport.** Keys in client bundles, URLs, redirects,
logs, error paths, or responses readable by a lower-trust principal. A public
identifier called a "key" is not a secret — confirm key type and the authority
disclosure grants. (Overlaps `obvious-exposures.md` for the sweep.)

**mTLS peer and application-identity confusion.** A process trusts client-certificate
identity *headers* from any network peer, maps attacker-influenceable subject text to an
account, or accepts a certificate for the wrong trust domain/usage/audience. Where a
trusted proxy terminates mTLS, confirm only that proxy can connect, it strips incoming
identity headers, and the backend binds the sanitized identity. Most of this is
deployment-shaped → `needs_validation` with the exact header/trust check.

**Certificate lifecycle fallback.** Expired/revoked/missing certificates silently fall
back to bearer-only or anonymous operation, or pooled connections retain authorization
after revocation. Deployment revocation data is usually not observable → `needs_validation`.

## Universal moves

- Walk issue → store → transmit → consume → refresh → revoke for every credential and
  challenge. Compare normal, error, retry, migration, legacy, and account-switch paths
  using `query_history` plus minimal caged replays.
- Enumerate every door to the same identity and every route to the same sensitive
  operation. The effective policy is the weakest parallel path, not the polished UI —
  the API accepts shapes the frontend never sends.
- For framing/cache, send identical bounded request fixtures and diff how each
  observable component (your response, the cache, any visible `Via`/`Age`/`X-Cache`)
  interprets them. Do not launch smuggling payloads at a live shared edge.
- For recovery and linking, draw the account before/after graph; each edge must name
  the current principal, proof of the new identity, required assurance, callback/session
  binding, and revocation effect.

## Validation rules (before writing ANY finding here)

1. Apply the source-visibility gate. Proxy chains, edge cache keys, IdP policy,
   certificate trust, and deployed auth modes are often outside your vantage — record a
   precise `needs_validation` instead of asserting infrastructure behavior you cannot
   see.
2. For framing/cache, name both components and the divergent parse/key, and confirm
   cross-request, cross-user, or private-response impact — reproduced by a stored
   transaction, with a second clean-client fetch for poisoning.
3. For token/MFA/passkey/account-link/recovery/API-key/mTLS, cite the accepted invalid
   request and the missing binding (principal/session/resource/origin/audience/action/
   assurance). Prove the server accepts the invalid transition.
4. For CSRF, name the ambient credential, the state-changing route, the accepted
   cross-site shape, the browser cookie policy, and the missing effective check.
   Read-only actions and routes needing a non-ambient bearer token do not qualify.
5. Return `confirmed` only with a reproduced stored transaction showing unauthorized
   identity, state, or disclosure. For `needs_validation`, name the missing fact and the
   safe owner-observed or caged check that resolves it.
