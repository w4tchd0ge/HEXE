# Scanner check ideas — what the check framework could ship next

Status: **ideas, not a plan.** Nothing here is built and nothing here is a decision.

Sources: `docs/hexe-spec.md` §5–§6 (and §9–§10), `docs/design/scanner.md`,
`docs/audit/reference/{scanner,checks,matchers}.md`, `docs/roadmap.md`, and the code at
`0452f52` (`crates/hexe-core/src/{scanner,matcher,insertion,send}/`,
`crates/hexe-tui/src/tools/insertion/`).

Rule kept: like `docs/design/scanner.md`, this document ships **no working exploit
strings**. In-box checks carry benign `hexe…` markers and non-destructive probe *shapes*
(minimal syntax-breakers included); strings that execute, write, exfiltrate or damage stay
user-supplied `@file`s.

Today the scanner ships three checks (`reflected-input`, `time-blind`, `host-injection`)
and one profile (`quick-web`). The ideas below are grouped by how much engine work each
needs, because most of them are blocked by a small missing piece rather than by a new
detection idea.

## Shortlist

If only a handful get built, these give the most for the effort, in this order:

1. `open-redirect`, `error-dialect`, `reflection-context` and `cache-key-candidate` —
   loadable today as TOML, no engine change (§3).
2. The passive baseline set: security headers, cookie flags, secrets and error text in
   observed traffic — zero requests sent (§6).
3. `forbidden-bypass` — the spec's own 403-bypass example, which needs an "append a
   header" point to work on requests that lack the header (§4.3).
4. `session-not-enforced` and `csrf-token-not-validated` — the "tamper and nothing
   changed" family, which needs negation in the detect expression (§4.2).
5. `external-interaction` — the first `callback` check once OAST minting is wired (§5).
6. `limit-overrun` — the only check family that would use the single-packet race engine
   that already exists (§4.5).
7. The stored-input tracer — the scanner plants canaries and the one transaction store
   finds them later, on any surface (§8.1).

## 1. What a check can say today

A check is three independent pieces on the shared send engine: dumb payloads, an optional
recipe that shapes them, and a detect expression that judges the response
(`scanner/mod.rs`). These are the decision rules as implemented, which is what every idea
below has to be written against.

| Matcher | Matches when | Arguments in TOML |
|---|---|---|
| `reflect` | the sent payload (and, with `decoded`, its pre-recipe form) occurs in the response | `where` = body / headers / any, `decoded`, `case_insensitive` |
| `signature` | any pattern matches the response body, or the whole response with `body_only = false` | `patterns`, `case_insensitive`, `body_only` |
| `diff` | the status is one calibration never saw, or the length leaves the noise margin, or body similarity falls under the control floor | `dimensions` = status / length / body_similarity |
| `time` | fastest test sample minus fastest baseline sample is at least the threshold | `threshold_ms`, `samples` |
| `callback` | a correlated out-of-band signal is present | `channels` = dns / http |
| `anomaly` | status, length or media type falls outside the control distribution | none |

The expression is `mode = "any" | "all"` over weighted members. A run stops at the first
payload that matches and reports one issue (`scanner/runner.rs`, the payload loop).
Calibration sends the original request once (the baseline) and then `control_samples`
requests with a benign alphanumeric canary at the point; with `calibrate = false` the
first test response stands in as the baseline.

## 2. Limits that shape the ideas

Each row was checked against the code. The right-hand column is why it matters here.

| # | Limit | Where | What it blocks |
|---|---|---|---|
| L1 | The reveal offers value points only: path segments, query, form, multipart and JSON values, cookie values and header values. `Host` is skipped; names, keys, the method, the whole path, XML, JWT and GraphQL points are never emitted. | `tools/insertion/mod.rs:61`, `insertion/discover.rs:15` | Every check whose `contexts` name one of those, including the shipped `host-injection` (finding F2) |
| L2 | Plugin insertion detectors are not consulted by the reveal. | `plugin/registry.rs:400` has no caller outside `hexe-core` | Community detectors (finding F3) |
| L3 | The dropdown join matches on the context only, never on the point's name. | `scanner/registry.rs:68` | Checks meant for one header or one cookie |
| L4 | Only the three compiled-in checks reach the dropdown; a project `checks/` directory is not loaded (QA-1136). `Profile::run` has no UI caller. | `scanner/check.rs:794` | Shipping anything as a file |
| L5 | `rewrite.point` resolves header-value labels only. | `send/step.rs:255` | The spec's CSRF-refetch example for a form field |
| L6 | The runner never mints an OAST payload: `callback_token` is `None` and `oast` is empty. | `scanner/runner.rs:319` | Every `callback` check (M8 / H4) |
| L7 | A matcher cannot be negated, and a response set matches as soon as one member does. | `matcher/expr.rs`, `matched_tests > 0` in the built-ins | "Nothing changed" checks, race quorum, missing rate limit |
| L8 | Controls are always canaries at the point. | `scanner/runner.rs:246` | Checks where replacing the value *is* the test |
| L9 | No precondition on the baseline. | `scanner/spec.rs` | Checks that only make sense on a 403, on JSON, on a cacheable response |
| L10 | Payloads are static bytes: no access to the point's current value, no per-probe nonce. Template steps see `target.*` and captures but not `payload.*`. | `scanner/runner.rs:398`, `send/vars.rs` | Derived payloads, unique markers, stored checks |
| L11 | `signature` does not subtract what the baseline already contains. | `matcher/builtins/signature.rs` | Signature-only checks on pages that quote error text |
| L12 | A check has no description, remediation, references or class. | `scanner/spec.rs` `CheckSpec` | The issue shape H1 asks for |

## 3. Tier A — loadable today, no engine change

These use only the contexts the reveal emits and the six matchers as they are. They could
be added next to the three built-ins.

| Check | Reports | Contexts | Payload shape | Detect |
|---|---|---|---|---|
| `reflection-context` | which syntax-significant character class comes back unencoded | all value contexts, `path.segment`, `header.value` | the marker followed by one character class per payload, most serious class first | `reflect`, `where = "body"` |
| `header-reflection` | input echoed into a response header | all value contexts | plain marker | `reflect`, `where = "headers"` |
| `open-redirect` | a redirect to a host the tester chose | `param.value`, `body.form.value`, `path.segment` | absolute and scheme-relative URL shapes naming a reserved marker host | `all` of: `signature` on a 3xx status line, `signature` on a `Location` header naming the marker host (both `body_only = false`) |
| `error-dialect` (one per family) | input reaches a parser or interpreter and its error text leaks | all value contexts | one unbalanced-delimiter shape per family | `all` of: `signature` (the family's error texts), `diff` on length and body similarity |
| `time-delay` (one per backend family) | an injected server-side delay | value contexts | delay shapes from a user-supplied `@file` | `time`, optionally `signature` |
| `path-traversal` | the spec §6 example, shipped as a template | `param.value`, `path.segment`, `header.value:custom` | user-supplied `@file` | `all` of: `signature` (file-content markers), `diff` |
| `json-type-confusion` | a typed JSON field crashes on another type | `body.json.value` | JSON literals of other types | `all` of: `signature` on a 5xx status line, `diff` on status |
| `cache-key-candidate` | a header value reflected in a cacheable response | `header.value` | plain marker | `all` of: `reflect`, `signature` on cache indicators |
| `boundary-input` | unhandled input | all value contexts | empty, very long, out-of-range number, non-ASCII | `all` of: `signature` on a 5xx status line, `diff` on status |

Notes on the table:

- **`reflection-context`** refines the shipped `reflected-input`. Because a run stops at the
  first match, payload order decides which class is reported; reporting every surviving
  class needs E12 below.
- **`error-dialect`** is mostly a library of response-side patterns: SQL engines, template
  engines, XML parsers, stack traces, file-path disclosure. The `diff` member is there
  because of L11: without it, a help page that quotes an error message matches for any
  payload. The spec's per-pattern weight cannot be written in one member (finding F4), so
  strong and generic patterns go in separate `signature` members with different weights.
- **`time-delay`** must be a one-step `sequence` with `repeat = 2` or more; see finding F1
  for why the shipped `time-blind` does not behave as designed.
- **`json-type-confusion`** works on number and literal points only. A string point keeps
  the payload inside its quotes (`Encoding::JsonString`). The canary control at a number
  point is already invalid JSON, so "invalid input" is part of the control distribution
  and the check only fires when the wrong type is handled differently from ordinary bad
  input.
- **`cache-key-candidate`** only says the two conditions coincide. Confirming it needs the
  poison-then-refetch step in §4.4.

Two sketches. Both use only fields the loader accepts today, and both load with
`Check::from_toml` as written.

```toml
[check]
id = "cache-key-candidate"
name = "Header reflected in a cacheable response"
kind = "single"
severity = "low"
tags = ["cache", "reflection"]
contexts = ["header.value"]
payloads = ["hexeC4cheK3yProbe7"]

[check.detect]
mode = "all"
  [[check.detect.of]]
  type = "reflect"
  where = "any"
  [[check.detect.of]]
  type = "signature"
  body_only = false
  case_insensitive = true
  patterns = [
    "(?m)^cache-control:[^\\r\\n]*(public|max-age=[1-9])",
    "(?m)^(age|x-cache|cf-cache-status):",
  ]

[check.run]
calibrate = false
max_requests = 4
```

```toml
[check]
id = "time-delay"
name = "Time-based blind injection (two samples)"
kind = "sequence"
severity = "high"
tags = ["injection", "blind", "time"]
contexts = ["param.value", "body.form.value", "body.json.value", "header.value:custom"]
payloads = ["hexeTIMING_DELAY_SHAPE_A"]

[[check.step]]
id = "probe"
source = "insertion"
repeat = 2            # two samples per payload; `time` judges the faster one

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "time"
  threshold_ms = 5000
  samples = 2

[check.run]
calibrate = true
control_samples = 1
max_requests = 30
```

## 4. Tier B — one small enabler each

### 4.1 The enablers

| # | Enabler | What already exists | Unlocks |
|---|---|---|---|
| E1 | Load check files from the project and user config directories | `CheckRegistry::push`, `profile::CheckSource` | everything not compiled in (L4) |
| E2 | A point-aware join: match a check's `contexts` against the point's name as well | `ContextQuery::matches_point` already resolves `header.Origin`, `cookie.session`, `param.next` (`insertion/mod.rs:544`); the registry just does not call it | checks for one header, cookie or parameter; name hints for ranking |
| E3 | Structural points in the reveal: `header:Host`, an empty "append a header" point, the method, the whole path and a path-suffix point, names and keys, a JSON value including its quotes, "append a member / parameter" points | the taxonomy has most labels; `Context::Plugin` carries the rest; rule 7 allows empty spans | §4.3 |
| E4 | Negation and a set quantifier in the detect expression: `negate = true` on a member, `min_matched = n` for a response set | `SetSummary { total, matched }` is already computed | §4.2, §4.5 |
| E5 | Control kinds: `canary` (today), `repeat` (re-send the original), `typed` (a benign value of the point's own type) | the calibration model is independent of how controls are produced | §4.2, cleaner typed-point checks |
| E6 | Preconditions: a `[check.when]` table on the baseline (status, media type, header present, value shape) and a `not applicable` verdict | the baseline is already sent first | fewer wasted requests; honest "did not apply" |
| E7 | Payload sources and variables: `payloads = "@base"` (the point's current value, shaped by the recipe), `{{nonce}}`, `{{target.*}}` resolved before point encoding, parameters asked at scan time | `send::Vars`; the recipe engine | §4.4, §4.6 |
| E8 | A `source = "original"` step (the request under test, unmodified) and `payload.*` in template steps | `StepSource` has two variants today | §4.4 |
| E9 | Paired payloads: two shapes judged against each other instead of against the baseline | `MatchCtx` already carries response sets | true/false differentials, delay scaling |
| E10 | `signature` with `new_only = true`: ignore a pattern the baseline already matches | the baseline is in `MatchCtx` | signature-only checks without the `diff` crutch |
| E11 | Check metadata: `description`, `remediation`, `references`, `class` | `plugin::scanner::{ScanClass, CheckMeta}` are reserved | H1's issue shape; intrusive checks off by default |
| E12 | `stop_on_first = false`: report every matching payload | — | `reflection-context`, enumeration-style checks |

E4 needs a spec decision. The matcher model is `[locked]` at six flat matchers; negation
and a quantifier change the *expression*, not the matchers, but that is still a change to
a locked section.

### 4.2 "Tamper and nothing changed" — access control and validation (E4, E5)

The common shape is: replace a credential or token with a marker, keep everything else,
and ask whether the response stayed the same. "The same" is the signal, which is why this
family needs negation. It also needs `control = "repeat"`: with canary controls, the
controls *are* tampered requests, so a correctly rejected token becomes part of the
control distribution and the check reports the opposite of the truth.

| Check | Point | Probe | Detect |
|---|---|---|---|
| `session-not-enforced` | the session cookie's value | a marker in place of the value | negated `diff` on status and body similarity |
| `auth-header-not-enforced` | `header.Authorization` (E2) | a marker credential | the same |
| `csrf-token-not-validated` | the token's value | a marker, then an empty value | the same, with a precondition on a state-changing method |
| `origin-not-validated` | `header.Origin`, `header.Referer` (E2) | a marker origin | the same |
| `identifier-enumeration` | a value holding a username, email or id | a random marker | `any` of `diff` and `time` with a small threshold and three samples |
| `object-reference-neighbour` | an id-like value | a neighbour of the original (E7) | `all` of: `signature` on a 2xx status line, `diff` on body |

`identifier-enumeration` is the odd one out: it wants a positive `diff`. It still needs
`control = "repeat"`, because canary controls are themselves invalid identifiers and
would put the "invalid" response into the control distribution.

All of these are leads for a person, not verdicts. A public page also "does not enforce"
its session cookie, so they belong at info severity with a one-line note on what to
verify (E11).

Proposed syntax for the first one. This does **not** load today.

```toml
[check]
id = "session-not-enforced"
kind = "single"
severity = "info"
contexts = ["cookie.value"]
payloads = ["hexeINVALIDSESSION0"]

[check.when]                 # proposed (E6)
status = [200]

[check.detect]
mode = "all"
  [[check.detect.of]]
  type = "diff"
  negate = true              # proposed (E4): the response did NOT diverge
  dimensions = ["status", "body_similarity"]

[check.run]
calibrate = true
control = "repeat"           # proposed (E5): controls re-send the original
control_samples = 2
```

### 4.3 Structural points (E3, E6)

| Check | Point | Probe shape | Detect |
|---|---|---|---|
| `host-override-headers` | append-header | a forwarded-host header carrying the marker host | `reflect` (the shipped `host-injection` logic) |
| `forbidden-bypass` (three checks) | append-header, path, method | a request-attribution header with an internal address; an equivalent spelling of the same path; a different method | `all` of: `diff` on status, `signature` on a 2xx status line; only when the baseline is 401 or 403 |
| `method-override` | append-header, append-parameter | an override header or parameter naming another method | `diff` plus `signature` |
| `parameter-pollution` | append-parameter | a second copy of an existing parameter with a marker | `reflect` or `diff`; info: which copy wins |
| `mass-assignment` | append-member in JSON, append-field in a form | a marker-named member, then names from a user list | `reflect` on the marker key, or `diff` |
| `prototype-pollution-server` | `body.json.key` | the spec §6 sequence example | `signature` on the observe step |
| `operator-shape` | a JSON value including its quotes | a scalar swapped for an object | `diff` plus `signature` |

The spec presents 403 bypass as `contexts = ["header.value:custom"]`. That only appears
when the request already carries such a header, which is the case where the check is
least needed. An empty append-header point makes the example work on any request.

### 4.4 Poison, then fetch again (E7, E8)

| Check | Steps | Detect | Class |
|---|---|---|---|
| `cache-poisoning-confirm` | step 1: marker in a header, with a per-probe cache-buster parameter; step 2: the original request with the same cache-buster | `reflect` on step 2 | intrusive — it must refuse to run without the cache-buster |
| `stored-reflection` | step 1: nonce marker at the point; step 2: the original, or a URL the user gives as a check parameter | `reflect` on step 2 | active |
| `persistent-mass-assignment` | step 1: append a member; step 2: a read request given as a check parameter | `reflect` on step 2 | active, state-changing |

### 4.5 Race and rate (E4, E7; all intrusive)

| Check | Send plan | Detect | Note |
|---|---|---|---|
| `limit-overrun` | N parallel copies of the unmodified request, `sync = "single_packet"` | `signature` on a success marker (a check parameter) with `min_matched = 2` | `calibrate = false`: calibration would spend the one-time action |
| `parallel-divergence` | N parallel copies with a benign marker at the point | `anomaly` | expressible today as a one-step sequence; a weak lead to follow up in Recast |
| `rate-limit-missing` | `repeat = N` at `rate = R` | negated `signature` on throttling responses, over the whole set | can lock an account: small N, off by default |

### 4.6 Derived payloads (E7)

`payloads = "@base"` plus a recipe turns "mutate the original value" into a check with no
new matcher: case change, trailing whitespace, a Unicode-normalised form, a numeric
neighbour, an array wrap. With a negated `diff`, a `normalisation-collision` check reports
that two spellings of an identifier are treated as one.

## 5. Tier C — out-of-band checks (M8, H4)

These wait for the runner to mint a payload per probe and fill `callback_token` and
`oast` (L6). `ritual::oracle::PayloadMinter` already does the minting for Ritual. The
checks need one variable, `{{oast.host}}`, resolved per probe (E7).

| Check | Point | Probe shape | Detect |
|---|---|---|---|
| `external-interaction` | URL-like values (a precondition on the value's shape), `header.Referer`, forwarding headers, `header:Host` | a URL or hostname naming the minted label | `callback` |
| Blind variants of the injection families | value points | a family shape that makes the backend look the label up | `any` of `signature`, `time`, `callback` — the spec's blind-injection example |
| `xml-external-resolution` | a body-level point on an XML body (E3) | a document shape that makes the parser resolve the label | `callback` |
| `rendered-fetch` | values stored and rendered later (PDF, image, link preview) | a label URL | `callback`, including hits after the collection window |
| `mail-interaction` | email-like values | an address at the label domain | `callback` with an `smtp` channel (`OobChannel` is dns / http today) |
| Canary plus Oracle | any value point | one token that is both an in-band canary and an OAST label (spec §9, §10) | `any` of `reflect`, `callback` |

A missing interaction stays inconclusive, never clean, as `matchers.md` §5 already says.

## 6. Tier D — passive checks (H1)

Passive checks send nothing and need no scope consent beyond the in-scope filter. Four
hygiene samples exist on the plugin boundary — two passive checks (`nosniff` missing,
`Server` disclosure) and two HTTP-handler notes (`Set-Cookie` without `Secure`, no CSP) —
but their output goes to the Extensions activity log, not to the Scanner's Issues. The
ideas below assume H1 routes passive output into the same issue stream, with H2's dedup
so a missing header is one issue per host and not one per response.

| Group | Checks |
|---|---|
| Transport and headers | no HSTS on an HTTPS response; no CSP, or a CSP with inline scripts or wildcard sources, on HTML; no framing control on HTML; no `Referrer-Policy`; HTTP that does not redirect to HTTPS |
| Cookies | session-like cookie without `Secure`, `HttpOnly` or `SameSite`; over-broad `Domain`; `__Host-` / `__Secure-` prefix rules broken |
| Cross-origin | `Access-Control-Allow-Origin` equal to the request's `Origin` together with credentials allowed; `null` origin allowed; wildcard with credentials |
| Caching | a response that sets a cookie or answers an authenticated request, with public cache headers |
| Disclosure | version banners; stack traces and the §3 `error-dialect` patterns in ordinary traffic; internal addresses and hostnames; source-map references; directory listings |
| Secrets | key-shaped tokens and private-key blocks in responses; credentials or session tokens in a URL; a JWT in a query string |
| Session and auth | JWT observations (unsigned algorithm, no expiry, very long expiry); Basic auth over HTTP; a password in a GET; a state-changing form with no token-like field |
| Reflection inventory | a request value of useful length that appears in the response — feeds the active reflection checks first |
| API surface | GraphQL introspection or field suggestions seen in a response; an exposed API description document; a broad `Allow` list |

Passive checks could be TOML too (`kind = "passive"`), and the same two enablers decide
whether that is possible: "header missing" is a negated `signature` (E4), and "only on
HTML over HTTPS" is a precondition (E6). `signature` would also need to say which message
and which header it reads.

## 7. Tier E — new insertion detectors

Each is an `InsertionDetector` on the plugin boundary. They need L2 fixed to be visible.

- **Nested encodings.** A value that is base64 or URL-encoded JSON gets inner points whose
  encoding is a Transmuter chain. Every existing value check then works inside the blob.
  This is the largest multiplier in this document, and it reuses Transmuter (no second
  codec). It needs a chain-valued `Encoding` variant.
- **JWT claims** (`jwt.claim`, reserved). Points on the header and claims of a token in a
  cookie or `Authorization`. With §4.2's negation this gives `jwt-signature-not-verified`
  (change a claim, keep the signature, nothing changed) and `jwt-expired-accepted`.
- **GraphQL** (`graphql.field`, reserved). Argument literals inside the query document;
  variables are already `body.json.value` points. Checks: introspection enabled, field
  suggestions in errors, alias batching against a rate limit.
- **XML** (`body.xml.text`, `body.xml.attr`). The labels exist; discovery emits none.
  `quick-xml` is already a dependency.
- **Multipart metadata.** The part's filename and content type, for upload-handling
  checks.

## 8. Ideas only HEXE's architecture makes cheap

### 8.1 Stored-input tracer (scanner × Canary)

Second-order checks normally need the author to know where the input comes back. HEXE
does not: every transaction from every surface passes one insert-time matcher (M7). A
check could plant a per-probe canary, register it as a scan-owned canary (kept out of
`canary.toml` so the Canary tab is not flooded), and raise an issue whenever that token
surfaces later — in a scanner response, or in a page the operator opens through the proxy
twenty minutes afterwards. The evidence is a `HitRecord` with two transactions, the
planting probe and the surfacing response, plus the matched form. The form carries the
verdict: a marker planted with syntax-significant characters that comes back raw is a
stored-reflection candidate; one that comes back entity-encoded is handled correctly.

### 8.2 Authorization differential over history

Replay stored requests under a second identity (a project credential from S6, or none)
and compare with the original response, using the §4.2 logic. It is a batch over history
rows rather than a check at one point; lineage is free through `parent_id`, and the graph
can show "also answers for identity B" as reverse enrichment on the request node.

### 8.3 Retroactive passive sweep

When a passive check is added or edited, run it over stored history, the way Canary's
tier 2 re-feeds blobs through `HistoryStore::for_each_message`. "Add a check
mid-engagement and HEXE re-reads everything it has already seen" is the passive analogue
of the Canary promise.

### 8.4 Scan suggestions on graph nodes

Let a check carry hints: a name pattern and a value shape. A parameter called `next`
whose value looks like a URL ranks `open-redirect` and `external-interaction` first in
the dropdown, and the same hints fill the pivot popup's Scan section, which is still
deferred from M9.

### 8.5 Backend profile

Passive fingerprints (banners, cookie names, error dialects) populate a per-host profile.
A check can then declare which backend family it applies to, so a scan sends one family's
delay shapes and not all of them. This is `docs/design/scanner.md` §6, open question 6.

## 9. Profiles

| Profile | Members | Default |
|---|---|---|
| `passive-baseline` | all of §6 | on |
| `quick-web` (exists) | add `open-redirect`, `header-reflection` | on |
| `reflection` | `reflection-context`, `header-reflection`, `cache-key-candidate` | on |
| `injection-signals` | `error-dialect` family, `time-delay` family, `path-traversal` | on, with a request budget |
| `access-control` | §4.2 | on |
| `api-json` | `json-type-confusion`, `mass-assignment`, `operator-shape`, `prototype-pollution-server` | on |
| `oast` | §5 | when an Oracle backend is configured |
| `state-changing` | §4.4 and §4.5 | off; never part of another profile |

## 10. Suggested order

1. E1, the fixes for F1 and F2, then the Tier A checks.
2. E2 and E3 (Host and append-header first): the spec's two headline examples then work as
   the spec writes them.
3. E4, E5 and E6: the access-control family, and TOML passive checks become possible.
4. The passive issue stream with dedup (H1, H2), then Tier D.
5. OAST variables and callback wiring (M8, H4), then Tier C.
6. E7 and E8: poison-then-refetch, derived payloads, the stored-input tracer.
7. The detectors in §7, nested encodings first.

## 11. Found while reading

These are defects or gaps in what is shipped, noticed on the way. None was changed.

- **F1 — `time-blind` can match on one slow response.** It declares `samples = 2`, but a
  `single` check sends each payload once (`scanner/check.rs`, the synthetic step has
  `repeat: 1`). The `time` matcher takes the fastest of the test set, so with a set of one
  a single stalled response is enough, and the sample factor caps its confidence at 0.5
  (`matcher/builtins/time.rs`). `docs/design/scanner.md` §4.3 rules this out ("one slow
  response never confirms"). Fix: make it a one-step sequence with `repeat = 2`, or have
  the loader raise `repeat` to `samples` for any check with a `time` member.
- **F2 — `host-injection` cannot be offered.** The reveal builds its points with
  `discover_with` (`tools/insertion/mod.rs:61`), which skips `Host`
  (`insertion/discover.rs:15`). The only code that produces `header:Host` is
  `classify_selection`, and that path feeds Ritual. I found no UI path that puts a
  `header:Host` point in front of the dropdown; the registry test builds the point by
  hand.
- **F3 — plugin insertion detectors do not reach the reveal or Ritual.**
  `PluginRegistry::discover_insertion_points` has no caller outside `hexe-core`, while
  `docs/EXTENSIONS.md` says detector points are merged with the built-ins.
- **F4 — per-pattern weights are not expressible.** Spec §5 lists them; the loader gives
  every pattern in a `signature` member that member's `weight`
  (`scanner/check.rs`, `build_matcher`).

## 12. A bar for every new check

- Three fixture handlers on 127.0.0.1, following `crates/hexe-core/tests/scanner_check.rs`:
  one where the check must fire, one where it must stay quiet, and one that stays quiet on
  a page with per-request junk.
- A declared `max_requests` and a class. Anything that changes state is intrusive and off
  by default.
- Benign markers in the repository; real payload lists are user-supplied.
- For a tentative check, one line saying what a person should verify before promoting the
  issue to a finding.
