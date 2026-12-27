---
id: password-over-http
title: Password Sent over Cleartext HTTP
status: built
kind: passive
vulnerability_class: cleartext-credential-transmission
taxonomy:
  cwe: [CWE-319]
  capec: []
  wstg: []
  owasp: []
contexts: [request]
detection: [body-analysis, scheme]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/passive/builtins/password_over_http.rs
---

## Summary

Report a request body with a password that travels over plain HTTP. `password-in-get`
covers a password in a URL, `basic-auth-over-http` the `Authorization` header and
`cookie-sent-over-http` cookies; the ordinary login form had no check.

## Preconditions

- An in-scope `http://` request with a form, multipart or JSON body, to a host that is
  not loopback.

## Detection strategy

Compare field names with the password names `password-in-get` uses.

### Matched

Such a field holds text of four or more characters that is not a mask or a flag. A name
that asks for an action (`reset_password`) with a value of letters only is a button.

### Not matched

HTTPS, empty fields, `********`, `true`, names like `password_policy`, JSON values that
are not strings, a loopback target (no network path).

### Inconclusive

A JSON body that does not parse or exceeds 64 KiB: quiet.

## Safety and limitations

- One issue per host and field name. Only the name is evidence, never the value.
- False negatives: unusual field names, passwords hashed or wrapped by a script.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Validation

`crates/hexe-core/tests/scanner_gt/checks/passive/sr8.rs`: matched, not matched and
quiet cases from ordinary traffic, masking, one issue for 50 repeats, no connection
made; the check is also run over the fixtures of every other passive check, and its
cost is checked to grow linearly with the body. Parsers have proptests.

## References

1. CWE-319: Cleartext Transmission of Sensitive Information — https://cwe.mitre.org/data/definitions/319.html — accessed 2026-12-19
2. OWASP Authentication Cheat Sheet (transmit passwords only over TLS) — https://cheatsheetseries.owasp.org/cheatsheets/Authentication_Cheat_Sheet.html — not opened while writing this record (work without network); verify before the next revision
