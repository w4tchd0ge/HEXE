# Client-side and browser hunting (DAST)

Ported from `security-audit-skill/CLIENT-SIDE.md`. Read `_core-discipline.md` first.
Use this cell when trust decisions or untrusted rendering happen in the browser: SPAs,
served JS that writes the DOM, cross-window messaging, CORS, WebSockets, service
workers, and browser storage.

**DAST vantage, stated honestly.** HEXE observes and replays HTTP through the proxy; it
captures **served HTML, JS bundles, and response headers**, but it does not execute the
DOM, run a service worker, or drive `postMessage` at runtime. So this cell has two
modes: (a) **statically** read the served client source and headers for the source→sink
pattern and the origin/policy controls, which HEXE sees directly; (b) mark the
**runtime-confirmation** step `needs_validation` with the exact browser check, or fork it
to an operator-driven browser session, when execution is the only proof. Do not claim a
DOM-executed result you did not observe.

## Core discipline for this cell

```
- A client-side candidate needs a controllable source and an executing or disclosing
  sink. Name both and show attacker-influenced data reaching the sink IN THE SERVED
  CODE; mark runtime execution needs_validation unless a browser confirms it.
- Impact must reach a victim's session, another origin, or shared persistence.
  Self-injection and disclosure of the attacker's own data are not findings.
- Framework auto-escaping, same-origin policy, CSP, COOP/CORP, service-worker scope,
  and modern noopener defaults are real controls. Read them out of the served headers
  and code before assigning impact.
- Browser storage and caches are shared by origin and may outlive login. Identify who
  writes, who reads, and which account/tenant/worker lifecycle clears each record.
- confirmed only for a complete served-code path plus observed evidence (reflected
  marker in a sink context, a reflected credentialed CORS origin, a missing
  frame-ancestors on a state-changing page). needs_validation for anything whose proof
  requires DOM/worker execution you cannot observe.
```

## HEXE checks to lean on

`origin-not-validated` (CORS reflects/over-allows `Origin` with credentials),
`reflected-input` / `reflection-context` (a marker reflected into an HTML/JS/URL sink
context in the served response), `header-reflection` (untrusted value into a response
header). The rest is reading served JS and headers via `query_history` / `send_request`
and reasoning about the client path.

## DOM and object-state attack classes

**DOM-based XSS.** In the served JS, trace browser-controlled sources — `location.*`,
`document.referrer`, `window.name`, `postMessage` data, storage reads — into executing
sinks: `innerHTML`, `outerHTML`, `document.write`, `eval`/`Function`,
`setTimeout(string)`, `javascript:`/`data:` URLs, jQuery HTML APIs, framework escape
hatches (`dangerouslySetInnerHTML`, `v-html`, `[innerHTML]`). The pattern in the served
code is the static finding; **because HEXE does not run the DOM, the execution proof is
`needs_validation`** — give the exact URL/fragment that would trigger it and the browser
observation that confirms it, or fork to an operator browser session. Framework-escaped
interpolation is not a finding.

**DOM clobbering.** Served markup that preserves attacker `id`/`name` attributes which
shadow a global, config object, or init flag the code later trusts. Require both the
markup-survival path and a security-relevant use of the clobbered value in the served
code.

**Prototype pollution.** An attacker-controllable key (`__proto__`, `constructor.
prototype`) reaching a recursive merge / path-assign in the served JS, **plus** a
reachable gadget that consumes the polluted property for authorization, navigation, or
rendering. `JSON.parse`, a shallow copy, or pollution with no gadget is not enough.
Runtime confirmation → `needs_validation`/browser fork.

## Cross-origin messaging and network attack classes

**`postMessage` origin/source trust.** A handler in served JS that acts on `event.data`
without an exact `event.origin` allowlist (and, for same-origin frames, the expected
`event.source`); or a sender posting sensitive data to `*`. Weak substring/prefix/
unanchored-regex origin matching is not an origin check. The static pattern is directly
readable; the runtime exploit is a browser step.

**Credentialed CORS** (`origin-not-validated`). The server reflects or weakly matches
`Origin` while allowing credentials and returns sensitive data. This one HEXE **can**
confirm directly: send a foreign `Origin`, read back `Access-Control-Allow-Origin`
(reflected) + `Access-Control-Allow-Credentials: true` + a sensitive body. A bare `*`
with credentials is browser-rejected — report only the reflected/allowed-origin path
with real cross-origin data or mutation.

**Cross-site WebSocket hijacking.** A WS upgrade that accepts ambient cookies from an
untrusted origin with no `Origin` check or channel token, plus a message handler that
reads or mutates. Confirm the upgrade behavior from the handshake (observable); the
message-handler exploit may be `needs_validation`.

## Service-worker and browser-storage attack classes

**Service-worker registration / scope takeover.** Can attacker-influenceable content
become the registered worker script, or claim an over-broad `Service-Worker-Allowed`
scope, or alter imported scripts without integrity? Read the registration call and the
worker's served `Content-Type`/scope headers. A normal same-origin worker with intended
scope is not a defect.

**Service-worker cache / identity confusion.** The worker caches personalized responses
without account/tenant/authorization state or request mode in its policy, then serves
them after account switch or logout. Read the fetch-event routing and cache keys in the
served worker; the cross-account serve is a runtime/browser confirmation step.

**Browser-storage disclosure and stale authorization.** Tokens, private responses, or
authorization decisions left in `localStorage`/`sessionStorage`/IndexedDB/Cache Storage
that a less-trusted same-origin component reads, or that keep authorizing after
revocation/logout. Storing a token alone is not a finding — require a realistic
lower-authority reader or continued use after logout.

**Cross-context confusion.** `storage` events, `BroadcastChannel`, shared workers, or
origin-wide caches carrying identity/commands between tabs without binding to the current
session. Reason from the served code; runtime proof is a browser step.

## Cross-site information leak and UI-redress classes

**XS-Leaks / cross-origin state oracles.** An attacker page distinguishing protected
cross-origin state via load/error events, frame counting, redirect behavior, timing,
cache, or response size while the browser attaches victim credentials. Require one
concrete secret-bearing predicate (does this private object/role/account exist). These
are almost entirely runtime → list the predicate proved by served behavior and mark the
browser confirmation `needs_validation`.

**Clickjacking.** A framed state-changing action lacking effective `frame-ancestors`
(CSP) or `X-Frame-Options`. HEXE reads these headers directly: confirm the sensitive
action's page is framable AND the action can complete framed. Missing headers on
read-only content are hardening notes.

**Client-side navigation confusion / reverse tabnabbing.** Served code that redirects or
`window.open`s to a client-controlled destination without scheme/destination policy
(including `javascript:`/`data:`), or keeps `window.opener` without `noopener`. Read the
sink in served JS.

## Universal moves

- Start from served sinks (DOM writes, navigation, worker, message, storage), trace back
  to browser-controlled and server-controlled sources, and record the browser policy
  (CSP, COOP/CORP, SameSite, `noopener`) that should stop the path — read those policies
  out of the actual response headers, not assumed.
- Separate what HEXE observes (served code, headers, reflected markers, CORS behavior)
  from what needs a browser (DOM execution, worker lifecycle, cross-tab state). Confirm
  the first; `needs_validation`/fork the second with an exact browser check.
- For storage and workers, reason about account-switch / logout / update lifecycle from
  the served code; the cross-account serve is the runtime confirmation.

## Validation rules (before writing ANY finding here)

1. Cite the source, the sink (with the served transaction id), the browser policy that
   should stop it, the affected origin/session, and the observable mutation or
   disclosure.
2. For CORS, prove the reflected/allowed origin + credentials + sensitive body on a
   reproduced transaction — this is confirmable without a browser. For DOM XSS,
   prototype pollution, postMessage, workers, and XS-Leaks, confirm the served-code
   pattern and mark the execution step `needs_validation` with the exact browser check
   (or fork to an operator browser session) unless a browser observation is in hand.
3. Confirm CSP/COOP/CORP/SameSite in the real headers do not already block the path
   before assigning impact.
4. Return `confirmed` only with a complete served-code path and observed evidence (or a
   browser observation). Return `needs_validation` for the precise deployed header,
   extension permission, browser version, or renderer behavior an owner/browser must
   verify.
