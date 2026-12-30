---
title: Passive checks
description: The built-in passive checks that read recorded traffic without sending anything, and how to read and filter what they find.
sidebar:
  order: 20
---

You will see what HEXE finds in your traffic without sending a single request, and how to read, filter and clear those passive issues.

![Jobs › scans with the issues filtered to source: passive: Referrer-Policy missing or weak is expanded and lists the requests it was seen in, #20, #19, #17, #14, #13, #6 and #1, each marked passive.](../../assets/shots/an-passive.svg)

## How passive checks are triggered

Passive checks run on their own. Every request the proxy records, if its host is in scope, is read by every passive check as it arrives. They send nothing, so they are on by default. One check looks at one more kind of request: the `Referer` check also reads a recorded request to a host out of scope when the page that caused it is in scope. They judge only proxied rows: requests sent by Recast, Ritual, the scanner or the Apprentice are never judged passively. With an empty scope the Issues pane says `Nothing seen yet.` and `Add a target in Map › scope.`

In the [example project](/docs/guides/workspace/example-project) the twenty recorded requests already produce four passive issues.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> to go to the Scanner. Passive issues carry `P` (or `pas`, `passive`) in the source column.
2. Click an issue, or move to it and press <kbd>Enter</kbd>. `Issue detail` shows the response with the matched bytes highlighted and the check's `verify · …` hint on its last line.
3. Run `Show the issue's occurrences` from the command palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), or click the `▸` in front of the row. The row opens and lists each request it was seen in (`#txn · passive · confidence`). One row is open at a time; `Hide the issue's occurrences` closes it.
4. Run `Issues: passive only` from the command palette, or click the `source: all` word at the top right until it reads `source: passive`. `Issues: all sources` and `Issues: active only` are the other two filters. A filter only hides rows.
5. To start over, run `Clear passive issues`. HEXE asks `Clear N passive issues?`; they come back when matching traffic is seen again.

A passive issue cannot be rerun: no request was sent, so the rerun is refused with `passive · seen, not sent`. Turn it into a finding with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> like any other issue.

## Settings

Settings › Scanner holds the passive switches. `Passive checks` and `Trusted origins` apply at once; `Intrusive checks` (active checks only) needs a restart.

![Settings, Scanner section: Intrusive checks off, Passive checks on, Trusted origins unset.](../../assets/shots/an-scanner-settings.svg)

| Setting | Default | Meaning |
|---|---|---|
| `[scanner] passive` (`Passive checks`) | on | Run passive checks on recorded traffic. While off, the Issues pane says `Passive checks are off (Settings › Passive checks).` and its title carries `! passive off`. |
| `[scanner] trusted_origins` (`Trusted origins`) | empty | Comma-separated origins the CORS reflected-origin check stays quiet for. |

When you switch passive checks back on, or when a new or changed passive check file of your own loads, HEXE sweeps the stored history once, with a progress line `Checking existing traffic with <check> · N %`. `Stop the passive sweep` (command palette, or the `[ Stop ]` button) ends it; what it found stays. A built-in check that is new or changed in an update reads only what is recorded from then on. To have it read the older traffic too, switch passive checks off and on again.

:::caution[Experimental]
You cannot start a sweep yourself. What works today: the sweep runs automatically in the two cases above, and you can stop it.
:::

## Built-in passive checks

| Check (issue title, or what it is about) | What it reports | Severity |
|---|---|---|
| Strict-Transport-Security missing | An HTTPS response without `Strict-Transport-Security`, or with `max-age=0`. | low |
| Content-Security-Policy missing | An HTML page without an enforcing `Content-Security-Policy`. | low |
| CSP weak | A policy whose script sources allow `'unsafe-inline'` without a nonce or hash, `*`, `data:` or `http:`. | low |
| Framing protection missing | No `X-Frame-Options` `DENY` / `SAMEORIGIN` and no `frame-ancestors`. | info |
| Referrer-Policy missing or weak | No `Referrer-Policy`, or `unsafe-url`. | info |
| No HTTPS redirect | A plain-HTTP request to a host also seen over HTTPS is not redirected to HTTPS. | low |
| Cookie flags | A cookie without `Secure` (on HTTPS), `HttpOnly` or `SameSite`, or `SameSite=None` without `Secure`. | low |
| Cookie domain too broad | A cookie's `Domain` is a parent of the host that set it. | info |
| Cookie prefix violation | A `__Host-` or `__Secure-` cookie that breaks its prefix rules. | low |
| CORS reflects the origin | The request `Origin` is echoed with credentials allowed (quiet for trusted origins). | medium |
| CORS allows `null` | The `null` origin is allowed with credentials. | medium |
| CORS wildcard with credentials | `Access-Control-Allow-Origin: *` together with credentials: browsers refuse it, so it is a misconfiguration. | info |
| Cacheable personal response | A response that sets a cookie or answers an authenticated request, which a shared cache may store. | low |
| Software version disclosed | A response header names the server software and its exact version. | info |
| Error text in a response | Database, XML parser or template error text, or a stack trace; one issue per host, path template and family. | low |
| Internal address disclosed | A private, loopback or link-local address or an internal host name in a response. | info |
| Source map referenced | A script or stylesheet points at its source map. | info |
| Directory listing | An automatic index page lists a folder. | low |
| Secret in a response | A key-shaped token or a private key (PEM, in JSON, base64) in a response body. The value is masked in the issue. | high |
| Credentials in a URL | `user:pass@` or a credential-named query parameter in a request URL or `Referer`. | medium |
| Secret leaked in a Referer | A page's URL held a password, key, token or JWT, and the browser sent that URL to another host in the `Referer`. The page has to be in scope; the receiving host may be a third party out of scope. That issue is listed under the page and names the receiver first (`Referer leaked to cdn.other.test: api_key`), and its request cannot be sent to Recast or Ritual from the issue. A page is listed with up to 32 of these; one more issue counts the rest. | medium |
| JWT in a query string | A JWT in a request query or a redirect `Location`. | low |
| Weak JWT claims | An observed JWT with `alg: none` (medium), no `exp`, or a lifetime over 30 days (low). | low or medium |
| Basic auth over HTTP | `Authorization: Basic` sent over plain HTTP. | medium |
| Password in a GET request | A password in a GET query. | medium |
| Form without an anti-CSRF token | A POST form with no token-like hidden field (tentative, confidence 40). | info |
| Reflection inventory | A request parameter value of six or more characters shows up in the response body (in the example project: `Input reflected: q`). | info |
| GraphQL surface | A GraphQL introspection result or field suggestions in a response. | info |
| API description exposed | An OpenAPI / Swagger or WSDL description is served. Its menu can [import](/docs/guides/tools/tool-results#import-an-api-description) an OpenAPI or Swagger one. | info |
| Unexpected methods allowed | The server says it accepts `PUT`, `DELETE` or `TRACE` on a resource that is not an API. | info |

## Result

The Issues pane shows only passive issues, and the open row lists every recorded request where the check saw the problem.

## Next

- [Active checks](/docs/guides/analysis/active-checks): test a point on purpose.
- [Findings](/docs/guides/analysis/findings): keep what matters for the report.

<!-- covers: passive.*, scanner.passive.*, scanner.issues.expand, scanner.issues.source_filter, scanner.issues.clear_passive, scanner.issue.seen_card -->
