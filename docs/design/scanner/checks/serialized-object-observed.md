---
id: serialized-object-observed
title: Serialized Object Held by the Client
status: built
kind: passive
vulnerability_class: insecure-deserialization
taxonomy:
  cwe: [CWE-502]
  capec: []
  wstg: []
  owasp: []
contexts: [request, response]
detection: [value-structure]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/passive/builtins/serialized_object_observed.rs
---

## Summary

Report a cookie, request parameter or hidden form field whose value is an object in a
language's native serialization format: Java, .NET binary formatter, PHP `serialize`,
Python pickle (protocol 2 to 5) or Ruby Marshal. The server probably deserializes it
when it comes back. Informational: the format is a lead, not proof of a flaw.
`deserialization-signal` (SR3, not built) is the active counterpart.

## Preconditions

- An in-scope exchange with a cookie, query or form parameter, or an HTML hidden input.

## Detection strategy

Undo URL encoding, character references, hex (Java) or base64 (both alphabets, padded or
not), then compare with the structure the format documents.

### Matched

The stream header is present **and** the next element is valid: a Java type code, an
NRBF record type, a Ruby type with a consistent length, a pickle that ends in `STOP`
and whose frame length fits, PHP lengths that agree with the text. A trailing
`--<hex digest>` or `:<suffix>` is reported as a probable signature.

### Not matched

Random, encrypted or JSON values, JWTs, a bare base64 prefix, the same text in prose.

### Inconclusive

The value is cut, compressed first, or only a scalar (PHP `s:`, `i:`): quiet.

## Safety and limitations

- One issue per host, place, name and format. The value is never recorded.
- False negatives: JSON and XML bodies, gzip-wrapped streams, pickle protocol 0 and 1,
  PHP session files (`name|value`), values over 64 KiB for pickle and PHP.
- ASP.NET ViewState has its own format and check (`viewstate-without-mac`).

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Validation

`crates/hexe-core/tests/scanner_gt/checks/passive/sr8.rs`: matched, not matched and
quiet cases from ordinary traffic, masking, one issue for 50 repeats, no connection
made; the check is also run over the fixtures of every other passive check, and its
cost is checked to grow linearly with the body. Parsers have proptests.

## References

1. CWE-502: Deserialization of Untrusted Data — https://cwe.mitre.org/data/definitions/502.html — accessed 2026-12-19
2. OWASP Deserialization Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/Deserialization_Cheat_Sheet.html — accessed 2026-12-19
3. Python standard library, `pickletools` (opcode documentation; read from the local CPython 3.13 installation) — https://docs.python.org/3/library/pickletools.html — accessed 2026-12-22 (local copy)
4. Java Object Serialization Specification, chapter 6 (stream protocol) — https://docs.oracle.com/en/java/javase/21/docs/specs/serialization/protocol.html — not opened while writing this record (work without network); verify before the next revision
5. [MS-NRBF] .NET Remoting: Binary Format Data Structure, SerializationHeaderRecord — https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-nrbf/ — not opened while writing this record (work without network); verify before the next revision
6. PHP Manual: serialize — https://www.php.net/manual/en/function.serialize.php — not opened while writing this record (work without network); verify before the next revision
7. Ruby documentation: Marshal format — https://docs.ruby-lang.org/en/master/marshal_rdoc.html — not opened while writing this record (work without network); verify before the next revision
