# Open decisions for the user (2026-12-19, main 765aac482)

Status: documentation only, uncommitted. Items the user **already decided** on
2026-12-19 (decisions.md Phase SR line) are listed as resolved and are not re-opened
here: scan-all opt-in after SR2; authenticated scanning yes with masked secrets;
smuggling only behind pinned-connection mode, intrusive, off by default; SR6
session/token family NOT scheduled (needs explicit go-ahead); DOM/client-side checks
out of scope until a JS engine exists; TLS checks stay with the external-tools
launcher; citations OWASP/CWE/CAPEC/cheat sheets/published research only.

## Genuinely open

- **OD-1 — Offline kind frontmatter/schema. DECIDED (user 2026-12-19): approve.** Add `kind = "offline"` to the loader with its own runner/verdict plumbing per `scanner-offline-execution.md`; do not label offline work `active` or `passive`. `jwt-weak-hmac-secret` carries `kind: offline`, proposed.
- **OD-2 — Offline consent, arming, candidate sources, budgets. DECIDED (user 2026-12-19): approve, opt-in.** Explicit per-run arming, never automatic, never profile-bound, never triggered by a passive hit; candidate sources = user `@file` / project list / keychain via the S6 gate; HEXE watches available resources and enforces candidate-count, operation, CPU-time, memory and wall-clock caps (numeric values set at implementation with QA); zero target egress; recovered secret redacted everywhere, manual promotion only.
- **OD-3 — Origin semantics for offline (and passive) results.** Current:
  `OriginKind::ScanIssue` only; passive issues carry the reserved `passive` point
  (`dedup.rs:133`). The proposal's `OriginKind::PassiveScan` is **not assumed**.
  *Recommendation:* keep `OriginKind::ScanIssue` for all scanner kinds and distinguish
  by check kind + point label; add a new origin variant only if reporting needs it.
- **OD-4 — Output location of this documentation set.** Verified established:
  check records in `docs/design/scanner/checks/<check-id>.md` (22 merged records,
  Phase SR header names the directory); reports follow the flat
  `docs/design/scanner-*.md` convention. This set was written uncommitted in
  worktree `~/.vibe/worktrees/scanner-reconciliation` (branch
  `docs/scanner-reconciliation`) because the task forbids commits.
  *Recommendation:* confirm the tree; coordinator merges when ready.
- **OD-5 — Body caps and queue overload behaviour.** *Resolved by evidence, not
  open:* actual caps are head 64 KiB / body 1 MiB (`passive/mod.rs:62-64`); a full
  256-job/32 MiB queue drops and counts the incoming row (`:16-18`, `:351`,
  `:386-388`); one worker thread. Recorded in `scanner-reconciliation.md` §2.
  Any change to these is a new decision, not assumed.
- **OD-6 — Automatic arming of offline jobs.** *Proposal:* offline jobs may be
  queued automatically only after explicit arming; a passive/offline result never
  arms anything (`scanner-automatic-scan.md` §12). *Recommendation:* approve.
- **OD-7 — `known-cve` curation policy.** Deferred: records only from primary public
  advisories, no working exploit strings; needs a curation/refresh policy before any
  record. *Recommendation:* defer until SR1-SR5 land; define the policy then.
- **OD-8 — Capability verification for `client-side-desync` and `hidden-http2`.**
  Deferred: client-side desync needs a browser-driven scan surface (Chromium render
  is display-only, decisions R5/R6); hidden-http2 needs verification that the send
  path can originate h2 probes (ALPN configured in `net/tls.rs`, `net/h2conv.rs`
  exists, origination unverified). *Recommendation:* verify capabilities before any
  record.
- **OD-9 — `path-relative-stylesheet` (both kinds).** Deferred: the primary source
  (OWASP WSTG latest "Test for Path Confusion") was identified but not accessible
  from this environment (see `scanner-research-log.md`); no citation fabricated.
  *Recommendation:* re-research from an environment that can read it, then write the
  records; the cache-deception consequence is already covered by approved SR4
  `web-cache-deception`.
- **OD-10 — SR6 session/token family.** *Decided 2026-12-19: NOT scheduled — do not
  build* (automated-safety-check halt; owed SC7 JWT pair and SC8.b included).
  Re-opening requires the user's explicit go-ahead. Recorded here so it is not
  silently re-proposed.
- **OD-11 — Candidate id `content-type-nosniff-missing` vs approved SR5
  `content-sniffing-allowed`.** Same class; the approved record exists.
  *Recommendation:* keep the approved SR5 id (renaming would break Phase SR
  references); map the candidate to it (done in `scanner-coverage.md`).

## Output-location note

Per the task gate, the established output directory and naming convention were
verified before file creation: `docs/design/scanner/checks/<check-id>.md` exists on
main (22 records, merge `744aaceed`) and `docs/design/scanner-*.md` is the established
report convention. Files were therefore created (uncommitted) rather than only
proposed; the delivery vehicle (branch/worktree, no commit) is OD-4 above.
