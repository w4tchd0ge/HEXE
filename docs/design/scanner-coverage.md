# Scanner coverage and duplication matrix

> **Approved opt-in (user 2026-12-19):** offline cracking (e.g. `jwt-weak-hmac-secret`) is allowed as an **opt-in, per-run armed** feature, never automatic; HEXE must watch available resources (CPU, memory, candidate count, wall-clock) and stay within budget, with zero target egress. This is separate from the SR6 active session/token family, which stays unscheduled.


Status: **documentation only, uncommitted** (2026-12-19). Reviewed commit: main
`765aac482`. Classifications: `existing` (built check covers the class),
`duplicate` (an approved Phase SR record already covers it), `extends-existing`
(same class, variant worth an update to the existing record — no new record),
`net-new` (record written in `docs/design/scanner/checks/`), `deferred` (blocked,
reason given). Evidence cites current source at main `765aac482`; scanner code is
unchanged since `91d6daea`. "SRn" = approved checklist item (Phase SR,
`PROJECT_CHECKLIST.md`); proposal-local labels (E1-E8, A-D, P1-P3) are not used as IDs.

## Passive candidates (26)

| Candidate | Class | Existing coverage (evidence) | Owner record | Reason |
|---|---|---|---|---|
| `hsts-missing` | existing | TOML `checks/passive/hsts-missing.toml` | — | built (SC2) |
| `csp-missing` | existing | TOML `checks/passive/csp-missing.toml` (+ native `csp_weak`) | — | built |
| `content-type-nosniff-missing` | duplicate | approved SR5 record `checks/content-sniffing-allowed.md` | keep SR5 id | same class; do not rename an approved id (OD-11) |
| `referrer-policy-missing` | existing | TOML `checks/passive/referrer-policy-missing.toml` | — | built |
| `permissions-policy-missing` | existing | approved SR5 record `checks/permissions-policy-missing.md` (same id) | SR5 | approved, record exists |
| `clickjacking-frameable` | extends-existing | native `framing-missing` (info) | propose update | stricter variant (state-changing forms → medium); refine existing, no new record |
| `cookie-secure-flag-missing` | existing | native `cookie_flags` (`passive/builtins/cookie_flags.rs`) | — | built; covers Secure/HttpOnly/SameSite together |
| `cookie-httponly-missing` | existing | native `cookie_flags` | — | built |
| `cookie-samesite-missing` | existing | native `cookie_flags` | — | built |
| `sensitive-response-cached` | existing | native `cacheable_sensitive.rs` | — | built |
| `version-banner` | existing | TOML `checks/passive/version-banner.toml` | — | built |
| `stack-trace-leak` | existing | TOML `error-text-in-traffic` + active `error-dialect-stacktrace` | — | built |
| `debug-page` | **net-new** | none (grep: no debug-page check) | `checks/debug-page.md` | new record written |
| `password-over-http` | extends-existing | native `password_in_get.rs` (GET only) | propose update | POST/cleartext variant of the same class |
| `basic-auth-over-http` | existing | native `basic_auth_over_http.rs` | — | built |
| `cors-wildcard-with-credentials` | existing | native `cors.rs` (`cors-wildcard-credentials`) | — | built |
| `cors-reflected-origin` | existing | native `cors.rs` (`cors-reflected-origin`) | — | built |
| `mime-sniff-risk` | extends-existing | approved SR5 `content-sniffing-allowed` + native `reflection_inventory` | propose update to SR5 record | "user input embedded" variant of the nosniff class |
| `viewstate-without-mac` | **net-new** | none | `checks/viewstate-without-mac.md` | new record written |
| `token-in-url` | existing | native `credentials_in_url.rs` + `jwt.rs` (`jwt-in-query`) | — | built |
| `referer-leakage` | **net-new** | none | `checks/referer-leakage.md` | new record written (needs G8 pair context) |
| `backup-link-referenced` | extends-existing | approved SR2 `backup-file-probe` (active twin) | propose update to SR2 record | same class, passive kind variant |
| `directory-listing` | existing | TOML `checks/passive/directory-listing.toml` | — | built |
| `graphql-introspection-observed` | existing | native `graphql_surface.rs` + active `graphql-introspection-enabled` | — | built |
| `jwt-none-alg-observed` | existing | native `jwt.rs` (`jwt-weak-claims` covers observed `alg:none`) | — | built |
| `path-relative-stylesheet-observed` | **deferred** | none; primary source (WSTG latest "Test for Path Confusion") inaccessible from this environment | — | OD-9: re-research before a record |

Passive totals: existing 17 · duplicate 1 · extends-existing 4 · net-new 3 · deferred 1.

## Active candidates (51)

### Milestone A — injection and insertion-point classes (17)

| Candidate | Class | Existing coverage (evidence) | Owner record | Reason |
|---|---|---|---|---|
| `sqli-error` | existing | `error-dialect-sql.toml` | — | built (SC1) |
| `sqli-boolean` | existing | `boolean-differential.toml` (SC5 pair) | — | built |
| `sqli-time` | existing | `time-blind.toml`, `time-delay.toml` | — | built |
| `cmd-injection` | duplicate | approved SR3 `checks/command-injection-signal.md` | SR3 | same class, approved record exists |
| `path-traversal` | existing | `path-traversal.toml` | — | built |
| `xss-reflected` | existing | `reflected-input.toml`, `reflection-context.toml` | — | built |
| `ssti-server` | duplicate | approved SR3 `checks/ssti-expression-eval.md` | SR3 | same class |
| `ldap-injection` | duplicate | approved SR3 `checks/ldap-injection-signal.md` | SR3 | same class |
| `xml-injection` | existing | `error-dialect-xml.toml` | — | built |
| `header-injection` | existing | `header-reflection.toml` + approved SR3 `crlf-response-splitting` (structural) | SR3 | built + approved |
| `open-redirect` | existing | `open-redirect.toml` | — | built |
| `code-injection` | **net-new** | none (WSTG-INPV-11 class uncovered) | `checks/code-injection.md` | new record written |
| `ssi-injection` | **net-new** | none (WSTG-INPV-08 class uncovered) | `checks/ssi-injection.md` | new record written |
| `input-transformation` | extends-existing | `boundary-input.toml` + `anomaly` matcher | propose update | transformation/WAF behaviour is a variant of boundary input |
| `jwt-weak-alg` | **deferred** | owed SC7 `jwt-signature-not-verified`/`jwt-expired-accepted` (tests `#[ignore]`d); SR6 **not scheduled** (user 2026-12-19) | — | needs explicit user go-ahead; do not build |
| `file-upload-active-content` | extends-existing | `upload-type-trust.toml`, `upload-filename-reflection.toml` | propose update | canary-upload verification variant |
| `cache-entanglement-point` | extends-existing | `cache-key-candidate.toml` | propose update | per-point variant sharing cache machinery |

### Milestone B — request-level protocol checks (16)

| Candidate | Class | Existing coverage (evidence) | Owner record | Reason |
|---|---|---|---|---|
| `cors-origin-reflection` (active) | extends-existing | active `origin-not-validated.toml` + passive `cors-reflected-origin` | propose update | active twin of an existing class |
| `cors-wildcard-credentials` (active) | extends-existing | passive `cors-wildcard-credentials` + `origin-not-validated` | propose update | active twin |
| `csrf-token-absence` | existing | `csrf-token-not-validated.toml` + passive `form_without_csrf_token.rs` | — | built |
| `cache-poisoning` | existing | `cache-poisoning-confirm.toml` (SC5) | — | built |
| `cache-deception` | duplicate | approved SR4 `checks/web-cache-deception.md` | SR4 | same class |
| `request-smuggling` | duplicate | approved SR7 `checks/http-request-smuggling.md` | SR7 | same class; intrusive, pinned-connection only |
| `client-side-desync` | **deferred** | none; needs a browser-driven scan surface (Chromium render is display-only, decisions R5/R6) | — | OD-8: capability does not exist as a scan surface |
| `graphql-introspection` | existing | `graphql-introspection-enabled.toml` + passive `graphql_surface` | — | built (SC7) |
| `graphql-suggestions` | existing | `graphql-field-suggestions.toml` | — | built |
| `graphql-content-type` | extends-existing | approved SR4 `graphql-get-mutation` | propose update to SR4 record | content-type confusion variant of the GET-mutation class |
| `broken-access-control` | existing (+deferred part) | `forbidden-bypass-{header,path,method}`, `auth-header-not-enforced`, `session-not-enforced`, `object-reference-neighbour`; owed SC8.b authz differential | — | family built; SC8.b deferred (safety-check halt) |
| dependent-response `Referer` | existing | `origin-not-validated.toml` (Origin/Referer) | — | built |
| dependent-response `User-Agent` | extends-existing | `origin-not-validated.toml` mechanism | propose update | extend contexts to `header:User-Agent`; no new record |
| dependent-response `X-Forwarded-For` | existing | `forbidden-bypass-header.toml`, `host-override-headers.toml` | — | built |
| `xml-entity-expansion` | **net-new** | none (distinct from `xml-external-resolution` OOB and SR4 `xxe-file-read`) | `checks/xml-entity-expansion.md` | new record written; intrusive, resource-bounded |
| `path-relative-stylesheet` (active) | **deferred** | none; primary source inaccessible (see research log) | — | OD-9: re-research before a record |

### Milestone C — host and URL surface checks (11)

| Candidate | Class | Existing coverage (evidence) | Owner record | Reason |
|---|---|---|---|---|
| `trace-method-echo` | duplicate | approved SR2 `http-methods-probe` (TRACE honoured) | SR2 | same class |
| `crossdomain-policy` | duplicate | approved SR2 `crossdomain-policy-probe` | SR2 | same class |
| `robots-txt` | **net-new** | none (WSTG-INFO-03 class uncovered) | `checks/robots-txt.md` | new record written |
| `http-put-enabled` | duplicate | approved SR2 `http-methods-probe` (PUT/DELETE) | SR2 | same class; mandatory-cleanup note → propose update to SR2 record |
| `debug-endpoints` | **net-new** | none (active twin of net-new passive `debug-page`) | `checks/debug-endpoints.md` | new record written, cross-linked |
| `jwk-disclosure` | **net-new** | none | `checks/jwk-disclosure.md` | new record written; public keys only, privacy review |
| `openapi-discovery` (active) | extends-existing | passive `api-description-exposed.toml` | propose update | active twin of an existing passive class |
| `graphql-endpoint-discovery` (active) | extends-existing | passive `graphql_surface.rs` | propose update | active twin |
| backup-files family (4 naming classes) | duplicate | approved SR2 `backup-file-probe` (templated name shapes) | SR2 | same class; propose update enumerating the four naming classes explicitly |
| `hidden-http2` | **deferred/unclear** | ALPN configured (`net/tls.rs`) and `net/h2conv.rs` exists, but originating h2 probes is unverified | — | OD-8: verify transport capability first |
| `known-cve` | **deferred** | none; needs a curation policy (primary advisories only, no exploit strings) | — | OD-7: policy decision required |

### Milestone D — out-of-band checks (7)

| Candidate | Class | Existing coverage (evidence) | Owner record | Reason |
|---|---|---|---|---|
| `oob-resource-load` | existing | `external-interaction.toml`, `rendered-fetch.toml` | — | built (SC3) |
| `sqli-oob` | existing | `blind-injection-oast.toml` | — | built |
| `cmd-injection-oob` | extends-existing | `blind-injection-oast.toml` (generic blind OOB) | propose update | command-specific OOB shapes |
| `xxe-oob` | existing | `xml-external-resolution.toml` | — | built (SC7) |
| `xxe-classic` | duplicate | approved SR4 `xxe-file-read` (in-band file disclosure) | SR4 | same class |
| `per-host-header-injection-oob` | extends-existing | `host-injection.toml` (reflected) + `external-interaction.toml` (host-shaped OOB) | propose update | OOB variant of the host-header class |
| `email-sending-capability` | existing | `mail-interaction.toml` (`smtp` channel) | — | built (SC3) |

Active totals: existing 19 · duplicate 10 · extends-existing 11 · net-new 6 · deferred 5.

## Offline candidate (1)

| Candidate | Class | Existing coverage | Owner record | Reason |
|---|---|---|---|---|
| `jwt-weak-hmac-secret` | **net-new** | none — existing JWT checks only *observe* (`jwt-in-query`, `jwt-weak-claims`) or are owed/deferred (SC7 active pair); no offline analysis kind exists (`spec.rs:24` has only single/sequence/passive) | `checks/jwt-weak-hmac-secret.md` | new record written; `kind: offline` schema extension **proposed**, open decision OD-1/OD-2 |

## Grand totals (78 candidates)

existing **36** · duplicate (of approved SR records) **11** · extends-existing **15** ·
net-new **10** (records written) · deferred **6**.

Net-new records written (10): `debug-page`, `viewstate-without-mac`, `referer-leakage`
(passive); `code-injection`, `ssi-injection`, `xml-entity-expansion`, `robots-txt`,
`debug-endpoints`, `jwk-disclosure` (active); `jwt-weak-hmac-secret` (offline,
proposed kind).
