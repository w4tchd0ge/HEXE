# Research log (2026-12-19)

> **Approved opt-in (user 2026-12-19):** offline cracking (e.g. `jwt-weak-hmac-secret`) is allowed as an **opt-in, per-run armed** feature, never automatic; HEXE must watch available resources (CPU, memory, candidate count, wall-clock) and stay within budget, with zero target egress. This is separate from the SR6 active session/token family, which stays unscheduled.


All sources below were fetched and title/content-checked on **2026-12-19** from this
environment. Primary = specification/standard/weakness entry; secondary = explanatory
guidance. Vendor-named sites are excluded from citations because the repo gate
(`scripts/check-names.sh`, NAMES-3) forbids those names in files, including URLs —
see `scanner-reconciliation.md` C15.

## Accessed and used

| # | Title | URL | Accessed | Supports | Kind |
|---|---|---|---|---|---|
| R1 | RFC 7515 JSON Web Signature (JWS) | https://www.rfc-editor.org/rfc/rfc7515.txt | 2026-12-19 | signing input structure (offline record) | primary |
| R2 | RFC 7518 JSON Web Algorithms (JWA) §3.2 | https://www.rfc-editor.org/rfc/rfc7518.txt | 2026-12-19 | "A key of the same size as the hash output … or larger MUST be used" (verified in fetched text) — key-strength claim; budget-exhaustion ≠ strong secret | primary |
| R3 | RFC 7519 JSON Web Token (JWT) | https://www.rfc-editor.org/rfc/rfc7519.txt | 2026-12-19 | token/claims model (offline record) | primary |
| R4 | RFC 7517 JSON Web Key (JWK) | https://www.rfc-editor.org/rfc/rfc7517.txt | 2026-12-19 | JWK Set structure (`jwk-disclosure`) | primary |
| R5 | RFC 9309 Robots Exclusion Protocol | https://www.rfc-editor.org/rfc/rfc9309.html | 2026-12-19 | robots rule parsing (`robots-txt`) | primary |
| R6 | RFC 9110 HTTP Semantics | https://www.rfc-editor.org/rfc/rfc9110.txt | 2026-12-19 | Referer header semantics/privacy (`referer-leakage`) | primary |
| R7 | OWASP JSON Web Token Cheat Sheet | https://cheatsheetseries.owasp.org/cheatsheets/JSON_Web_Token_Cheat_Sheet.html | 2026-12-19 | HMAC key guidance; kid/iss key-confusion cautions (offline record) | secondary (OWASP guidance) |
| R8 | WSTG-INPV-11 Testing for Code Injection | https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/11-Testing_for_Code_Injection | 2026-12-19 | `code-injection` class | primary (taxonomy) |
| R9 | WSTG-INPV-08 Testing for SSI Injection | https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/08-Testing_for_SSI_Injection | 2026-12-19 | `ssi-injection` class | primary (taxonomy) |
| R10 | WSTG-INPV-07 Testing for XML Injection | https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/07-Testing_for_XML_Injection | 2026-12-19 | `xml-entity-expansion` corroboration | primary (taxonomy) |
| R11 | WSTG-INFO-03 Review Webserver Metafiles for Information Leakage | https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/01-Information_Gathering/03-Review_Webserver_Metafiles_for_Information_Leakage | 2026-12-19 | `robots-txt` class | primary (taxonomy) |
| R12 | WSTG-CONF-05 Enumerate Infrastructure and Application Admin Interfaces | https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/05-Enumerate_Infrastructure_and_Application_Admin_Interfaces | 2026-12-19 | `debug-page`, `debug-endpoints` | primary (taxonomy) |
| R13 | CWE-345 Insufficient Verification of Data Authenticity | https://cwe.mitre.org/data/definitions/345.html | 2026-12-19 | `viewstate-without-mac` | primary |
| R14 | CWE-776 Improper Restriction of Recursive Entity References in DTDs | https://cwe.mitre.org/data/definitions/776.html | 2026-12-19 | `xml-entity-expansion` | primary |
| R15 | CWE-215 Insertion of Sensitive Information Into Debugging Code | https://cwe.mitre.org/data/definitions/215.html | 2026-12-19 | `debug-page`, `debug-endpoints` | primary |
| R16 | CWE-200 Exposure of Sensitive Information to an Unauthorized Actor | https://cwe.mitre.org/data/definitions/200.html | 2026-12-19 | `referer-leakage`, `robots-txt`, `jwk-disclosure` | primary |
| R17 | CWE-94 Improper Control of Generation of Code | https://cwe.mitre.org/data/definitions/94.html | 2026-12-19 | `code-injection` | primary |
| R18 | CWE-97 Improper Neutralization of Server-Side Includes | https://cwe.mitre.org/data/definitions/97.html | 2026-12-19 | `ssi-injection` | primary |
| R19 | CWE-326 Inadequate Encryption Strength | https://cwe.mitre.org/data/definitions/326.html | 2026-12-19 | `jwt-weak-hmac-secret` | primary |
| R20 | Microsoft Learn: Page.EnableViewStateMac Property | https://learn.microsoft.com/en-us/dotnet/api/system.web.ui.page.enableviewstatemac?view=netframework-4.8.1 | 2026-12-19 | ViewState MAC semantics (`viewstate-without-mac`); automated title extraction was partial, content confirmed the property and MAC semantics | primary (vendor documentation) |
| R21 | OWASP API Security Project | https://owasp.org/www-project-api-security/ | 2026-12-19 | API-class context (`jwk-disclosure`) | secondary |

Sources R1-R21 supplement the 43 sources already verified and cited in
`docs/design/scanner-roadmap.md` §7 (same access date, 2026-12-19): OWASP WSTG v4.2
test pages (CONF-04/05/06/07/08, INPV-06/07/09/12/15/18/19, SESS-02/03, BUSL-01,
APIT-01), CWE entries (20, 78, 90, 91, 113, 319, 352, 384, 444, 502, 525, 530, 538,
611, 693, 749, 918, 942, 1336), and OWASP Cheat Sheets (HSTS, LDAP Injection
Prevention, Session Management, Deserialization, HTTP Security Response Headers,
HTML5 Security, OS Command Injection Defense, Web Cache Security).

## Identified but NOT accessible from this environment (not cited as accessed)

| Source | What happened | Handling |
|---|---|---|
| W3C Referrer Policy — https://www.w3.org/TR/referrer-policy/ | site refused automated reading | `referer-leakage` uses RFC 9110 + CWE-200 instead; limitation recorded |
| OWASP WSTG *latest* "Test for Path Confusion" (CONF-13) — owasp.org `/latest/…/13-Test_for_Path_Confusion` | `/latest/` returns the guide Foreword stub to the fetch tool (soft-404); the GitHub raw file URL 404s; github blob URL 404s | `path-relative-stylesheet` (both kinds) classified **deferred** (OD-9); no citation fabricated |
| Microsoft Learn previous-versions ViewState overview | 404 | `viewstate-without-mac` uses the current EnableViewStateMac page (R20) + CWE-345 |
| Microsoft Learn EnableViewStateMac without `?view=` | fetched but title extraction partial | used the `?view=netframework-4.8.1` variant (R20); limitation noted in the record |

No source was cited as accessed when it was not; no access date was copied from a
template. No proprietary, decompiled, leaked or internal product material was opened
at any point (standing clean-room rule; accidental-encounter disclosure already made
to the coordinator for two policy files read before the restriction was known).
