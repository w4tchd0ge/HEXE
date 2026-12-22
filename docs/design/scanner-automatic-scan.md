# Automatic active-scan policy (proposal, with decided parts marked)

Status: **proposal, documentation only, uncommitted** (2026-12-19, main `765aac482`).
Parts already decided by the user on 2026-12-19 (decisions.md Phase SR line) are
marked **[decided]**; the rest is proposal for user approval.

## Policy statements

1. **Scan flow remains prepare → confirm → run.** Nothing is sent before the
   explicit confirm (rule 9; `docs/design/scanner.md` §7.1 lifecycle).
2. **An explicitly armed profile may automate checks within the confirmed target
   and budget.** **[decided in principle]** scan-all over host history URLs: yes,
   opt-in, after SR2 (user 2026-12-19); UI waits for ST5.
3. **Passive and offline hits may create proposed scan tasks only** — a draft the
   user reviews. **[proposed]**
4. **No passive or offline hit may directly enqueue a network probe.** **[proposed]**
   Any active follow-up re-enters through prepare → confirm → run.
5. **Every active probe rechecks scope immediately before sending.** **[built]**
   `runner.rs:444-445`; a runner without scope does not gate (`:285-289`).
6. **Request count, rate, concurrency, time and response-size budgets remain
   enforced.** **[built, time partial]** see `scanner-dependencies.md` E-10.
7. **Cancellation and per-check fault containment remain effective.** **[built]**
   cancellation token per scan; contained check panics (rule 6 untouched).
8. **Intrusive checks require separate explicit opt-in and are never
   default-enabled.** **[built + decided]** `[scanner] intrusive_checks`;
   `profile.rs:468-470`; smuggling only behind a pinned-connection send mode,
   intrusive profile, off by default **[decided 2026-12-19]** (SR7).
9. **Send-to-tool and finding-review actions never auto-send.** **[built]** rule 9.
10. **Authenticated scanning with project credentials: yes, secrets masked.**
    **[decided 2026-12-19]** (G7); implementation pending (E-5 missing).
11. **Active crawl integration stays outside the passive workstream.** Any ffuf or
    crawl-engine relationship is an interface proposal only, not implemented here.
    **[proposed]** external tools keep their own confirm path (S3/L5 decisions).
12. **Offline jobs may be automatically queued only after explicit arming.**
    **[proposed]** see `scanner-offline-execution.md` §4; a passive/offline result
    never arms anything by itself.

## Non-negotiables carried over

Scope gate on every probe; hard request budgets with `Inconclusive` on exhaustion;
four-state verdicts; Issue-first booking with human promotion; intrusive checks
never in profiles; nothing in any design record auto-sends traffic.
