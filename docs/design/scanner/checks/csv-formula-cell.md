---
id: csv-formula-cell
title: Formula in a CSV Export
status: built
kind: passive
vulnerability_class: formula-injection
taxonomy:
  cwe: [CWE-1236]
  capec: []
  wstg: []
  owasp: []
contexts: [response]
detection: [body-analysis]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/passive/builtins/csv_formula_cell.rs
---

## Summary

Report a CSV download with a cell that a spreadsheet would evaluate. If text another
user entered can reach such a cell, opening the export runs it. Low and tentative: the
check sees the formula, not where it came from.

## Preconditions

- An in-scope response with a CSV or TSV media type, or a download of a
  generic type whose file name ends in `.csv` (not `orders.csv.zip`).

## Detection strategy

Read the cells by the quoting rules of RFC 4180, with the delimiter of the first line.

### Matched

A cell starts with `=` followed by a cell reference, a call or an operator, or with
`+`, `-` or `@` followed by a call of a known spreadsheet function; after `+` or `-`
also a calculation with a cell reference or a reference to another program.

### Not matched

Negative numbers, phone numbers, handles, dashes, bullets,
remarks in brackets (`-EBITDA(adj.)`), `="00123"` (keeps leading
zeros), a cell neutralised with a leading `'`, a formula inside a longer cell.

### Inconclusive

An HTML page or binary content behind a CSV type or name: quiet (UTF-16 files too).

## Safety and limitations

- One issue per host and path template. The cell is not quoted in the issue.
- False positives: exports that contain formulas on purpose, hence tentative.
- False negatives: unlisted or localised function names after `+`, `-`, `@`.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Validation

`crates/hexe-core/tests/scanner_gt/checks/passive/sr8.rs`: matched, not matched and
quiet cases from ordinary traffic, masking, one issue for 50 repeats, no connection
made; the check is also run over the fixtures of every other passive check, and its
cost is checked to grow linearly with the body. Parsers have proptests.

## References

1. CWE-1236: Improper Neutralization of Formula Elements in a CSV File — https://cwe.mitre.org/data/definitions/1236.html — not opened while writing this record (work without network); verify before the next revision
2. OWASP: CSV Injection — https://owasp.org/www-community/attacks/CSV_Injection — not opened while writing this record (work without network); verify before the next revision
3. RFC 4180: Common Format and MIME Type for CSV Files — https://www.rfc-editor.org/rfc/rfc4180.txt — not opened while writing this record (work without network); verify before the next revision
