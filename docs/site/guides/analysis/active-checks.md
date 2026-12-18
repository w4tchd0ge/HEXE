---
title: Active checks
description: The built-in active checks, what each one reports and which insertion points offer it.
sidebar:
  order: 30
---

You will learn which active checks HEXE ships, what each one reports, and where to find them: every active check runs only when you start it on an insertion point.

![The checks menu for the sid cookie of request 6: eight checks match, from Database error text after an unbalanced delimiter, medium, down to Response does not depend on the session cookie, info.](../../assets/shots/an-active-cookie.svg)

## How active checks are triggered

An active check sends requests. HEXE never starts one by itself: you reveal the insertion points of a request with <kbd>F9</kbd>, move to a point and press <kbd>Enter</kbd>. The menu offers only the checks whose contexts match that point (a query value, a JSON leaf, a cookie, the `Origin` header, a cookie named like a session, ...), most severe first, under `Checks for <point>`. The menu title says how many match, for example `cookie.value · 8 checks match`. The full task is on [Run a scan](/docs/guides/analysis/scanner).

Each check sends a few benign test values, compares the answers with control samples of the original request, and raises an issue only when the difference is the one it looks for. A check that cannot decide marks its task `Inconclusive` and says why.

## Built-in active checks

| Check (name in the menu) | What it reports | Severity | Offered on |
|---|---|---|---|
| Reflected input | A test marker comes back unencoded in the response. | info | query and form values, path segments, custom header values |
| Reflected input: unencoded syntax characters | Which classes of syntax characters (tag, quote, backtick, backslash, brace) survive unencoded; one issue per class. | low, medium for tag and quote | parameter, form, JSON, multipart, cookie and header values, path segments |
| Input reflected in a response header | The value shows up in a response header. | low | parameter, form, JSON, multipart, cookie and header values |
| Open redirect to a tester-chosen host | A 3xx answer whose `Location` names the test host. | medium | query and form values, path segments |
| Header reflected in a cacheable response | A request header comes back in a response that caches may store. | low | header values |
| Host header injection (reflected) | The `Host` value is reflected in the response. | medium | the `Host` header only |
| Database error text after an unbalanced delimiter | A database error message appears that the baseline did not show. | medium | parameter, form, JSON, multipart, cookie and header values |
| Template-engine error text after an unbalanced delimiter | A template-engine error message appears. | medium | same as above |
| XML-parser error text after an unbalanced delimiter | An XML parser error message appears. | medium | same as above |
| Stack trace or file path disclosed after malformed input | A stack trace or server file path appears. | medium | same as above |
| JSON field fails on an unexpected type | The server errors when a JSON field gets another type; re-checked before it is raised. | low | JSON values |
| Unhandled boundary input (server error) | Empty, very long, out-of-range or non-ASCII values give a 5xx that calibration never saw. | info | parameter, form, JSON, multipart, cookie and header values |
| Response does not depend on the session cookie | The answer is the same without the session cookie: a lead to check access control. | info | cookies with a session-like name |
| Response does not depend on the Authorization header | The answer is the same without `Authorization`. | info | the `Authorization` header |
| Anti-CSRF token is not validated | A state-changing request is accepted with a changed, then an empty token. | low | token-like fields and headers of state-changing requests |
| Origin / Referer is not validated | The request is accepted with another `Origin` or `Referer`. | info | the `Origin` and `Referer` headers |
| Unknown identifier is answered differently | Known and unknown identifiers get different answers (content or timing). | info | identifier-like fields (`username`, `email`, `login`, ...) |

### Template checks

:::caution[Experimental]
These three checks ship as templates. What works today: they run and judge the answers, but their payload lists hold only placeholder shapes, so they find nothing until you give them your own list in a project copy of the check (`payloads = "@yourlist.txt"`, see below).
:::

| Check | What it reports | Severity | Offered on |
|---|---|---|---|
| Path traversal (template) | A file from outside the web root comes back. | high | query values, path segments, custom header values |
| Time-based blind injection (template) | The response is delayed by the amount the payload asks for. | high | parameter, form and JSON values, custom headers |
| Input delays the response (time-based) | A sequence check: the delay grows with the value sent. | high | same as above |

### Out-of-band check

:::caution[Experimental]
This check is built but awaiting review. What works today: with an Oracle backend configured (`[oracle] backend` is `none` by default), `External service interaction (out-of-band)` appears in the menu for parameter, form and JSON values and custom headers. Each payload line gets a fresh Oracle payload; HEXE waits `oast_wait_secs` (default 10, at most 120) for a DNS or HTTP callback. No callback makes the task inconclusive; a callback is written into the issue. Without Oracle the check is hidden. See [Oracle](/docs/guides/tools/oracle).
:::

Payloads in a check can use the variables `{{oast.host}}`, `{{oast.url}}`, `{{oast.payload}}` and `{{oast.id}}`; any check that uses them is hidden until Oracle has a client.

## Intrusive checks

A check marked `class = "intrusive"` changes state on the target. HEXE offers such checks only when `[scanner] intrusive_checks = true` (Settings › Scanner › `Intrusive checks`, off by default, needs a restart). No built-in check is intrusive.

## Write your own checks

A check is a TOML file. HEXE loads them at startup in layers: the built-ins, then `<config dir>/checks/*.toml`, then `<project>/checks/*.toml`. A file with the same `id` replaces the earlier one, so a project copy of a built-in check overrides it. A bad file is reported and skipped; the others still load. Restart HEXE after adding a file.

The `[check]` table holds `id`, `kind` (`single`, `sequence` or `passive`), `severity`, `contexts` (which points offer it), `payloads` (inline, or `@file` for a list of up to 20,000 lines), `recipe`, `description`, `remediation`, `verify`, `references` and `class`. `[check.when]` limits where it applies, `[check.run]` sets limits such as `max_requests`, `[[check.step]]` describes a sequence, and `[[check.raise]]` describes the issue.

`[check.detect]` combines matchers in `[[check.detect.of]]` with `mode = "any"` or `"all"`, a `weight` per matcher, `negate`, `min_matched` and `max_confidence`:

| Matcher | What it compares |
|---|---|
| `reflect` | Whether the payload comes back (`where`, `decoded`). |
| `signature` | Weighted text `patterns` (`new_only`, `case_insensitive`). |
| `diff` | Status, length or body similarity against the controls (`dimensions`). |
| `time` | Response time over `threshold_ms`, over several `samples`. |
| `callback` | An Oracle interaction on the given `channels`. |
| `anomaly` | Values outside what calibration saw. No built-in check uses it. |

:::caution[Experimental]
Scan profiles are not finished. What works today: scan profiles (bundles of checks: `quick-web`, `reflection`, `injection-signals`, `api-json`, `access-control`, `passive-baseline`) exist, and the Apprentice's `scan` tool runs them; you cannot pick a profile yourself, and your own `*.profile.toml` files are not loaded.
:::

## Next

- [Passive checks](/docs/guides/analysis/passive-checks): what HEXE finds without sending anything.
- [Run a scan](/docs/guides/analysis/scanner): start a check and read its result.

<!-- covers: check.*, scanner.intrusive, scanner.oast, scanner.checks.user_files, scanner.profiles -->
