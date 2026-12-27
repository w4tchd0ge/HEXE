---
id: command-injection-signal
title: OS Command Interpreted from Input
status: implemented
kind: active
vulnerability_class: os-command-injection
taxonomy:
  cwe: [CWE-78]
  capec: []
  wstg: [WSTG-INPV-12]
  owasp: []
contexts: [insertion-point]
detection: [timing, callback-oob, error-signature]
intrusiveness: standard
engine_requirements: [oast]
implementation: crates/hexe-core/src/scanner/checks/command-injection-signal.toml
---

> Spec reflects the **2026-12-26 payload-policy decision** (`decisions.md`): the
> injection family ships *working*, non-destructive time/OAST probe shapes in-box.
> **Reworked and landed under SR3 (2026-12-26):** the `command-injection-signal.toml`
> built-in now carries the time + OAST + error-lead design this record describes (it
> supersedes the 2026-12-22 benign-shapes build — see the History note), with the
> `command-injection-intrusive` sibling and the ground-truth tests. It is **not** wired
> into any default-on profile (a time/OAST check is started deliberately). One engine
> limitation surfaced and is documented below (the time leg is firm-only here).

## Summary

Detect that a value at an insertion point reaches an operating-system command
interpreter on the target. The check escalates through the canonical public techniques:
a server-side **delay** (`sleep`), an **out-of-band** request to the operator's own
Oracle/OAST server (`curl`/`wget`/`dig`/`nslookup`), and shell/parser **error text** as a
tentative lead — the same escalation ladder HEXE already uses for the SQL family, and the
set every mainstream scanner ships out of the box.

## Preconditions

- An insertion point whose value is plausibly passed to a system command (name or
  value hints rank it first; they never hide the check).
- In scope; standard (`active`) class; hard `max_requests` budget.
- For the out-of-band leg, an `[oracle]` backend (and it running); without one that leg
  sends nothing and the run is inconclusive, never "safe".

## Detection strategy

Send templated probe shapes at the point and judge the responses.

### Matched

Any of (`mode = "any"`): (a) a **delay** shape (`sleep N` behind a shell separator)
delays the response beyond the timing threshold across samples (`time`), graded **firm** —
see the **Engine limitation** note: the x2 scale corroboration does not run in a check that
also uses OAST, so the time leg does not reach *certain* on its own here; (b) a
**callback** arrives on the operator's own Oracle server — a DNS lookup or HTTP fetch of the
planted `{{oast.host}}`/`{{oast.url}}` from the target's own resolver/address — from a
`curl`/`wget`/`dig`/`nslookup` OOB shape (`callback`, channels `dns`+`http`), graded **certain**;
(c) shell/parser **error text** appears that the baseline and controls do not contain
(`new_only` signature, confidence-capped — a tentative lead, not a finding on its own).

### Not matched

All shapes answer like the controls: no delay past the threshold, no callback, no new error text.

### Inconclusive

Required captures missing, responses truncated, timing noise above the threshold
margin, the budget exhausted mid-run, or — for the OOB channel — no Oracle backend
configured or no callback observed (egress may be filtered: a miss is never "safe").

## Probe contract

- **Delay shapes (`time` matcher).** Working, non-destructive `sleep` one-liners wrapped in
  the common shell separators/metacharacter contexts — `;`, `|`, `` ` `` (backtick) and `$()` —
  each asking for a bounded delay past the timing threshold, judged over repeated samples
  against the baseline/controls. Graded **firm**: the x2 scale corroboration does not run in a
  check that also uses OAST (see the Engine limitation note). `sleep` only; no
  resource-exhaustion.
- **OOB shapes (`callback` matcher).** Working `curl`/`wget`/`dig`/`nslookup` one-liners
  against the operator's **own** configured Oracle host, templated with `{{oast.host}}` /
  `{{oast.url}}` — one minted label per line via `scanner::OastProbe`, judged by the deferred
  `callback` matcher (channels `dns`+`http`) after `oast_wait_secs`. A lookup/fetch from the
  target's own resolver/address is the confirmation. No data leaves beyond the hostname
  lookup/fetch. Needs an Oracle backend (`[oracle]` in `config.toml`); without one the OOB
  channel sends nothing and the run is inconclusive.
- **Error-text lead (`signature` matcher).** Shell/parser error strings as a `new_only`,
  confidence-capped tentative lead — a corroborator, never a finding on its own.
- **Payload strings** are written clean-room (trivial, universally-known one-liners); any
  externally-sourced list needs a named Apache-2.0-compatible source in
  `THIRD_PARTY_NOTICES.md`. Users may still point `payloads` at an `@file` for more shapes.
- **Class.** The safe `sleep`/OOB set is `class = active`; the aggressive/metacharacter-heavy
  variants are `class = intrusive` (a separate intrusive sibling), gated by
  `[scanner] intrusive_checks` (default off) and always refused to the Apprentice.
- Required insertion-point capabilities: value points (param/body/cookie/header; custom
  header values).
- Expected response transformations: timing comparison against baseline/controls, OAST
  correlation, error-text normalization, encoding-aware reflection judging.

## Safety and limitations

- Active class: probe shapes are **non-destructive by construction** — `sleep` makes the
  target wait, and the OOB shapes do nothing but a DNS lookup/HTTP fetch of a host under the
  operator's own Oracle server. Never resource-exhaustion, file-destruction or reverse shells.
- Every other rail is unchanged by the 2026-12-26 policy: strict per-step scope gate before
  each send, confirm-before-fire for active/intrusive runs, intrusive gating and the Apprentice
  refusal, and OOB going only to the operator's own `[oracle]` server.
- False positives: error pages that quote shell text — mitigated by `new_only` and the
  control distribution; a one-off slow response (a slow endpoint, a rate limit, a cold cache) is
  mitigated by sampling and the per-sample threshold/noise margin, and the time leg stays
  **firm** rather than certain on its own here (the x2 scale corroboration is unavailable in an
  OAST-using check — see the Engine limitation note), so the out-of-band callback carries
  certainty.
- False negatives: a blind, egress-filtered target with no delay — reported inconclusive on
  the OOB channel, never "safe"; the broader OOB family (`blind-injection-oast`) also covers
  non-command blind channels.

## Engine changes

None — the existing `time`, `callback` and `signature` matchers, OAST payload minting
(`scanner::OastProbe`, `{{oast.host}}`/`{{oast.url}}`), calibration and budgets suffice. The
check is modelled on `time-delay.toml` (time channel) and `blind-injection-oast.toml` /
`oob-interaction-probe.toml` (callback channel).

### Engine limitation — the time leg is firm-only in this check (not changed)

The x2 time-scale corroboration (`scale_probe`, which lifts a lone delay from *firm* to
*certain* on `time-delay`) runs **only on the runner's inline judging path**. A check that
uses OAST mints a payload for **every** payload line and defers them all for out-of-band
collection (`runner.rs`: `minted` is `Some` whenever `uses_oast`, so `item.payload.is_some()`
and the payload is pushed to `pending`), so the inline path — and with it `scale_probe` — is
never reached. The time leg therefore grades **firm**; the out-of-band callback is the path to
*certain*. `[check.scale]` is omitted (it would be inert). This was found during the SR3
implementation and left as-is per the task's "report, don't change the engine" rule; options
if a scale-corroborated command-injection *time* grade is wanted later are (1) run `time-delay`
alongside (its shapes are generic but the mechanism is identical), (2) have the runner run
`scale_probe` for a deferred time-matching payload (an engine change), or (3) split the time
and OAST legs into separate checks. Flagged to the user in the SR3 report.

## Validation

Shipped as ground-truth fixtures (`crates/hexe-core/tests/scanner_gt/checks/sr3.rs`,
`command_injection_signal_tests` + `command_injection_intrusive_tests`), in-process on
127.0.0.1 (no external network; OAST driven by the mock Oracle as in `scanner_oast.rs`):
(1) matched via `time` — a handler that passes the value to a shell and sleeps (graded
**firm**, `tp`); (2) matched via `callback` — a handler that fetches/resolves the planted
Oracle host (graded **certain**, `tp_callback`, also via a JSON body and a custom header for
context coverage); (3) the error-text lead alone (`new_only` signature → **tentative**); (4)
the safe **twin** — the value is argv data, so with an Oracle attached and no interaction the
run is **inconclusive** ("a miss is never safe"), never `NotMatched`; (5) inconclusive —
a truncated response, **no Oracle backend** (the whole run short-circuits), and the budget
exhausted mid-run. **FP traps** (scored TN, asserted `NoIssue` — must never report): a docs
page quoting the shell error on every request (`new_only` subtracts the baseline), a page that
echoes the planted host without fetching it (reflection is not a callback), another family's
error text, a uniformly-slow endpoint, and jitter under the threshold. The intrusive sibling
carries the shared detection set (`tp`/`tp_callback`/`twin`/`inconclusive_no_oracle`/
`budget_cut`). Because the check is OAST-gated, a clean target is **inconclusive**, never
`NotMatched` — so the FP traps assert `NoIssue` (any non-report), the shared rail with
`blind-injection-oast`. The TP/FP/TN/FN scorecard is rendered by the `scanner_scorecard` test.

## References

1. OWASP WSTG-INPV-12 Testing for Command Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/12-Testing_for_Command_Injection — accessed 2026-12-19
2. OWASP OS Command Injection Defense Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/OS_Command_Injection_Defense_Cheat_Sheet.html — accessed 2026-12-19
3. CWE-78: Improper Neutralization of Special Elements used in an OS Command — https://cwe.mitre.org/data/definitions/78.html — accessed 2026-12-19

## History

### First build (2026-12-22, superseded by the SR3 rework)

- Implementation: `crates/hexe-core/src/scanner/checks/command-injection-signal.toml`
  (BUILTIN_CHECKS entry in `check.rs`; **not** a member of any default-on profile —
  not in `injection-signals.profile.toml`), fixtures
  `crates/hexe-core/tests/scanner_gt/checks/sr3.rs`.
- In-box payloads were benign SHAPES only, under the loosened payload rule
  (decisions.md 2026-12-22): `hexeCMD|` (a dangling pipe), `hexeCMD"` (an
  unbalanced double quote) and `hexeTIMING_DELAY_MARKER` (the benign delay
  marker `time-delay` ships). No working command or delay string shipped; real
  ones stayed user-supplied (`payloads = "@cmdi.txt"`).
- Timing: the `time` matcher sampled 3 and judged the fastest against the
  calibrated baseline; `[check.scale]` (factor 2.0, `calibrate = true`) asked for
  twice the delay, so a constant-slow endpoint stayed firm.
- Detect mode was `any` over the `signature` (new_only) and `time` (+`[check.scale]`)
  members only. Technique (b) response-diff was **not** shipped as a lone `diff` member: in
  an any-of expression a lone `diff` reads WAF block pages, sporadic 500s and another
  family's error page as injection (the reason `ldap-injection-signal` requires signature
  AND diff under mode `all`). The boolean/response-diff channel stays with
  `boolean-differential`'s user-pointed true/false pair.

### SR3 rework (2026-12-26)

The 2026-12-26 payload policy supersedes the benign-shapes-only rule for the injection
family. The SR3 implementation item reworked this check to the time + OAST + error-lead
design described above (working `sleep` and `curl`/`wget`/`dig`/`nslookup` probes), split
the aggressive/metacharacter-heavy variants into the `command-injection-intrusive` sibling
(`class = intrusive`, gated by `[scanner] intrusive_checks`, refused to the Apprentice), and
shipped the ground-truth fixtures in `sr3.rs`. One finding during the rework: the x2 time-scale
corroboration cannot run in an OAST-using check (the runner defers every payload for
out-of-band collection, bypassing the inline `scale_probe`), so the time leg is firm-only and
`[check.scale]` is omitted — see the Engine limitation note. Left as-is per the task's
"report, don't change the engine" rule.
