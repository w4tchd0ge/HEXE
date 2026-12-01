# Access control and business logic hunting (DAST)

Ported from the access-control, business-logic, feature-abuse/data-leakage, and
chained-vulnerability classes of `security-audit-skill/ATTACK-CLASSES.md`. Read
`_core-discipline.md` first. These are the **highest-value black-box classes**: a
scanner cannot find them, and they yield the cross-tenant and account-takeover
findings that matter. They need judgement and two principals, not clever payloads.

The core question is never "does a check exist" but "is it the *right* check for the
*right* resource on *every* path to the same effect." You prove it by driving the API
the way the frontend never would: as a different user, with a changed id, a skipped
step, a replayed flow, a bulk variant, an out-of-order call.

## Core discipline for this cell

```
- You need at least two principals (an attacker and a victim/second tenant) or an
  authenticated-vs-unauthenticated pair. If the engagement has only one credential,
  wishlist a second account/tenant rather than guessing cross-user impact.
- The finding is: principal A observably reads, writes, or triggers something that
  belongs to principal B, or reaches a state the workflow forbids. Reflecting or acting
  on A's own data is never a finding.
- Enumerate every door to the same operation (UI route, API route, batch/import/export,
  legacy/mobile endpoint, method override). The effective policy is the weakest path.
- Prove with stored transactions: the request as A, and the response showing B's data or
  the forbidden state. A different error code or timing alone is an oracle, not access —
  classify it accordingly.
- Keep effects minimal and reversible. Create one dummy record, read one foreign id;
  never delete real data, never escalate a real account, never move money twice for real.
```

## HEXE checks to lean on

`identifier-enumeration` (does the endpoint distinguish exists / no-access / not-found
by status, size, or timing — the oracle primitive), `auth-header-not-enforced` and
`session-not-enforced` (a protected endpoint serves content without the credential).
Most of this class is reasoning over `query_history` and the entity graph plus targeted
caged replays with `send_request` — swap one id, drop one token, reorder two calls.

## Access-control attack classes

**IDOR / object-level authorization.** Take an object reference from A's traffic
(`path.segment`, `param.value`, a `body.json.value` id, a signed link) and replay it as
B, or increment/guess it as A. Confirm B's object comes back, or A mutates B's object.
Cover direct lookup, nested relationships (`/orgs/{a}/projects/{b}`), and
reference-by-slug. The graph's seen-ids are your enumeration seed; stay within
authorized dummy accounts.

**Function-level authorization.** An endpoint gates on authentication but forgets
authorization (any logged-in user reaches an admin action), or a weaker path reaches the
same state change than the guarded one. Compare the privileged operation's routes: the
admin UI calls `POST /admin/x`; does `POST /api/x` or a legacy alias check the same
role?

**Parameter-driven privilege.** A field in the request body overrides what the
permission system intended — `role`, `tenant_id`, `is_admin`, `owner`, `price`,
`status` accepted from the client on create/update. Send the field the UI never sends
and confirm the server honors it. (Mass-assignment is observable black-box: add the
field, read the effect.)

**Inconsistent parallel paths.** The same resource has multiple access paths with
different checks — read vs. export, single vs. bulk, v1 vs. v2, GraphQL vs. REST.
Map them from history and probe the weakest.

## Business-logic attack classes

Hunt these by hand, per workflow:

- **State-machine violations.** Skip steps, go backwards, replay a completed flow,
  reach an invalid state. If step 2 of 3 fails, is step 1 rolled back? Drive the flow
  out of order through the API and read the resulting state.
- **Numeric / quantity manipulation.** Negative, zero, overflow, precision loss, string
  ↔ number coercion in quantities, prices, limits, ids. Send the value the form input
  would reject.
- **Race conditions with business impact.** Check-then-act done non-atomically
  (double-spend, double-approve, coupon reuse, lost update). **DAST caveat:** proving a
  race means a small burst of concurrent in-scope requests — keep it to the minimum that
  shows the invariant breaks (e.g. two parallel redeems of a one-time code), never a
  flood, and only when the operation is reversible. If the only proof is irreversible,
  record `needs_validation` with the safe check.
- **Time-based logic.** Expiry, scheduling, rate windows, clock skew — behavior at exact
  boundary moments and across components that may disagree on time.
- **Default and fallback posture.** What is the security posture when a feature flag is
  off, a dependency is down, config is missing, or the system is mid-migration? Probe the
  degraded path, not just the happy path.
- **Implicit trust between operations.** Can input to one operation bypass a restriction
  enforced on a different operation for the same effect?

## Feature-abuse and data-leakage attack classes

Legitimate features used for unintended ends — design bugs, not code bugs:

- **Export / backup as exfiltration.** Can a low-privilege user trigger an export,
  snapshot, or report that includes data above their access — other users' records,
  deleted/draft content, pruned history? Check per-item authorization *after* selection
  and authorization to download the final artifact. (See `data-isolation.md`.)
- **Import / restore as injection.** Can import overwrite existing data, create records
  that skip validation, or write into collections the user cannot normally write?
- **Search / filter / sort as oracle.** Do search queries reveal that content exists
  which the user cannot directly read? Do filters let them probe statuses, roles, or
  fields they should not know? Does sorting by a hidden field leak its values through
  result ordering?
- **Enumeration through side effects** (`identifier-enumeration`). Do error messages,
  response times, sizes, or status codes differ between "does not exist" and "no
  access"? Can you enumerate users through reset, invite, or registration? Require a
  concrete confidential predicate and an observable distinction, not generic variance.
- **Preview / draft / staging leakage.** Are preview tokens scoped to one item or do
  they unlock more? Can draft content surface through search, RSS, sitemaps, or listing
  APIs? Can a cache header make a CDN serve private content publicly? (See
  `web-protocol-and-auth.md` for the cache side.)
- **Notification / webhook as SSRF.** A user-set notification/webhook/callback URL the
  server fetches — validated against internal networks, after redirects? (See the SSRF
  move in `injection.md`; point only at in-scope collectors.)

## Chained vulnerabilities and trust boundaries

Individually-contained behavior becomes a vulnerability when a later step relies on a
stronger guarantee:

- **Second-order use.** Data safe when stored becomes dangerous later — a field name
  becomes a JSON path, a slug becomes a file path, a stored string becomes a URL,
  template, or policy expression.
- **Scope / capability growth.** A token, API key, or OAuth/MCP capability becomes
  broader after delegation, refresh, caching, or role change. Name the concrete
  operation the resulting principal should not have.
- **Timing and ordering windows.** Setup, soft-delete, revoke/cache-expiry, check/use,
  validate/consume. Confirm stale state is actually accepted before reporting.
- **Rollback and recovery.** Undelete, restore, revision rollback, and cancellation must
  reapply current ownership and authorization. Confirm which invalid state is restored.

For a chain, confirm **each prerequisite** with its own observation and connect only
concrete outputs to later trust decisions — do not assume a downstream effect.

## Universal moves

- Build the principal map first: what A may read, write, invoke, and retain. Then probe
  each concrete capability against B's resources.
- Replay from history with one thing changed — one id, one token dropped, one role field
  added, two calls reordered. The graph tells you which ids and routes exist.
- When you lack a second principal, **wishlist it** — cross-user findings guessed from a
  single account are not confirmable.

## Validation rules (before writing ANY finding here)

1. Name attacker A, victim/tenant B, the operation, the insertion Context of the changed
   value, and the transaction ids for the request-as-A and the response showing B's data
   or the forbidden state.
2. Confirm no other layer enforces the boundary on the path you used (the weakest path is
   the finding, but prove it is actually reachable and unchecked).
3. Reproduce the proof within the run. For logic/race findings, keep the demonstration to
   the minimum reversible effect; if irreversible, record `needs_validation`.
4. Distinguish an **oracle** (different code/size/time reveals existence) from **access**
   (you actually receive or mutate B's data). Both can be findings; label them honestly
   and give the oracle its lower severity.
5. Return `confirmed` only with the reproduced cross-principal or forbidden-state result.
   Return `needs_validation` when it needs a second credential, an irreversible step, or
   a backend effect you cannot observe — name it and the safe check.
