# Injection hunting (DAST)

Ported from the injection and resource/file classes of
`security-audit-skill/ATTACK-CLASSES.md`. Read `_core-discipline.md` first. Use this
cell when untrusted input your cell controls can reach a dangerous interpreter or
fetch on the server and the effect is **observable over HTTP**: a reflected or stored
marker that executes, a database or template error dialect, a timing signal, a
redirect, a traversal read, or a server-side fetch.

The spine of this class is the same as the source skill — *trace untrusted input from
entry point to dangerous sink* — but in DAST you cannot read the sink in source. You
drive the entry point (your insertion Context), send a **distinguishing marker or
boundary input**, and read the sink's behavior back out of the response: reflection in
a known HTML/JS context, an error that names the interpreter, a measurable delay, a
`Location` to a host you chose, a file whose bytes you recognize.

## Core discipline for this cell

```
- A candidate needs a controllable input (your cell's insertion Context) and an
  observable dangerous interpretation. Name both: the exact bytes you sent, the Context
  they landed in, and the response evidence (reflected unescaped, dialect error,
  timing, redirect target, file content).
- Reflection is not execution and an error is not a shell. Establish the interpreter
  and the escaping context before you claim impact: a marker inside an HTML attribute,
  a JS string, a SQL error, a template-evaluated expression are different findings.
- A stored/second-order path (input saved here, interpreted elsewhere) counts when you
  can observe the interpretation on some reachable response. Use the entity graph and
  canary tracking to follow a marker across surfaces.
- Prefer the smallest distinguishing payload. A unique inert marker proves reflection;
  a boundary character proves a parser breaks; a bounded delay proves blind execution.
  Never escalate to a working exploit chain, data exfiltration, or a destructive write.
- confirmed only with a reproduced stored transaction showing the dangerous
  interpretation. needs_validation when the sink is a backend you cannot observe (a
  queued job, a log pipeline, a second service) — name it and the owner-observed check.
```

## HEXE checks to lean on

`reflected-input` and `reflection-context` (marker reflected, and in which HTML/JS/attr
context), `error-dialect-sql` / `error-dialect-template` / `error-dialect-xml` /
`error-dialect-stacktrace` (the interpreter names itself in an error), `time-blind`
(a payload that induces a bounded, measured delay — blind SQL/command/eval signal),
`boundary-input` (malformed/boundary values that trip a parser), `open-redirect`
(3xx `Location` to a tester-chosen `.example` host), `path-traversal` (dot-dot/encoded
sequences that read outside the intended path), `json-type-confusion` (a value whose
JSON type the server coerces unsafely). Drive these with `run_check` at the cell's
insertion Context; use `send_request` only for a shape no check covers.

## Injection sinks and how DAST sees them

**HTML / script context (reflected & stored XSS).** Send a unique inert marker
(`reflected-input`) into your Context; read it back with `reflection-context` to learn
whether it lands in HTML text, an attribute, a `<script>` string, a URL attribute, or
an event handler — the escaping that is missing differs per context. Confirm the marker
survives unescaped where the browser would execute it. For stored XSS, write the marker
on one request and find it reflected on another principal's reachable surface (follow it
with canary tracking / the entity graph). Do **not** weaponize — an unescaped marker in
an executing context is the finding; a cookie-stealing payload is not needed and not
wanted.

**SQL / NoSQL (`error-dialect-sql`, `time-blind`).** A boundary character
(`'`, `"`, `)`) that yields a dialect-named database error proves the value reaches the
query unparameterized; a payload that induces a bounded, repeatable delay proves blind
execution without reading any data. Stop at the error or the timing signal — never dump
rows, never `OR 1=1` your way into another principal's data on a live target.

**Template injection (`error-dialect-template`).** A template meta-expression
(`{{7*7}}`, `${7*7}`, `#{…}`) that evaluates in the response, or a template engine error,
proves server-side template evaluation. Confirm evaluation (the arithmetic result or the
named engine), not RCE.

**Command / eval.** Observable almost only as a timing signal (`time-blind`
with a sleep-shaped payload) or an out-of-band callback to an in-scope collector. Treat
the delay/callback as the proof; do not run real commands beyond the timing primitive.

**Open redirect (`open-redirect`).** A `redirect`/`return`/`next`/`url`/`goto`
parameter (or path segment) that produces a 3xx whose `Location` points at a host you
chose. The check uses a reserved `.example` host and never follows the redirect — match
it. The finding is the uncontrolled destination, not a phishing page.

**Path traversal (`path-traversal`).** Dot-dot, encoded, or null-byte sequences in a
`path.segment`, filename, or path-like parameter that read a file outside the intended
directory. Confirm with content you can recognize and attribute (a known public file),
not by reading secrets off a live host — if the only proof would be a sensitive file,
stop and record `needs_validation` with the safe check.

**SSRF (server-side request forgery).** A parameter that makes the server fetch a URL
you supply (webhook, callback, preview, import, avatar-by-URL, PDF render). Point it at
an **in-scope** collector you control and confirm the server dials it; probe redirect
following, DNS-rebinding, and URL-parser differentials. **Never** point it at cloud
metadata (`169.254.169.254`), internal ranges you are not authorized for, or an
out-of-scope host — the cage drops out-of-scope sends, and the *target's* outbound fetch
must still respect the engagement's authorization. Where the interesting internal target
is out of scope, the finding is "server fetches attacker URL"; the internal reach is
`needs_validation`.

**Indirect / metadata injection.** Do not stop at obvious value fields. Markers in
header names and values, parameter *names* (Context `param.name`, `body.form.name`,
`body.json.key`), cookie names, and multipart part names can reach logs, caches, search
indexes, or secondary parsers. Follow a marker into any surface the graph shows it
re-emerging on.

## Universal moves

- Enumerate the cell's insertion points with `list_insertion_points`, then pick the
  Context that actually reaches an interpreter — a JSON *value* is a different sink from
  a JSON *key*, and the registry offers different checks per Context.
- Send a baseline first (what does a benign value do?), then the distinguishing marker,
  then diff. The scanner's calibrate step does this for you; mirror it for hand-rolled
  probes.
- For stored/second-order paths, write on one surface and hunt the read on another;
  cite both transaction ids in the proof.
- Keep every payload inert and minimal. The job is to prove the interpreter is reachable
  and unescaped, not to demonstrate maximum damage.

## Validation rules (before writing ANY finding here)

1. Name the controllable input (bytes + insertion Context + transaction id) and the
   observed dangerous interpretation (reflected-unescaped-in-context, dialect error,
   timing, chosen redirect target, recognized file content, server-side fetch).
2. Establish the interpreter and escaping context — do not report "XSS" for a marker in
   an HTML context the framework actually escapes, or "SQLi" for an error that is a
   generic 500 with no dialect.
3. Reproduce the proof transaction within the run. For stored/second-order findings,
   cite the write transaction and the read transaction.
4. Keep impact to the minimum observable effect. If the only way to prove severity would
   be to read a real secret, exfiltrate data, or reach an out-of-scope internal host,
   stop at the reachability proof and record the rest as `needs_validation`.
5. Return `confirmed` only with the reproduced transaction and a cross-principal or
   server-side result. Return `needs_validation` when the sink is a backend you cannot
   observe, naming it and the safe owner-observed check.
