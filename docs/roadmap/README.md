# docs/roadmap/ — generated roadmap pipeline output

This directory holds the output of the **roadmap pipeline**: five read-only
Claude Code subagents, run in order by the `/roadmap` skill, that read the
codebase + `docs/hexe-spec.md` and write a grounded, evidence-cited roadmap. No
product code is modified by the pipeline — it only reads code and writes here.

Run it with `/roadmap`. Roles and their outputs (each role has fresh context and
cites exact repo-relative `file:line` evidence):

| # | Role (`.claude/agents/`) | Reads | Writes |
|---|---|---|---|
| 1 | `roadmap-surveyor` | the codebase | `00-current-state.json` |
| 2 | `roadmap-gap-analyst` | `00-…` + `docs/hexe-spec.md` | `01-gaps.json` |
| 3 | `roadmap-risk-reviewer` | `00-…`, `01-…` | `02-risks.json` |
| 4 | `roadmap-synthesizer` | `00-…`, `01-…`, `02-…` | `ROADMAP.md` + `03-roadmap.json` |
| 5 | `roadmap-verifier` | `ROADMAP.md`, `03-…` + the codebase | `04-verification.md` |

If the verifier returns `VERDICT: REVISE`, the synthesizer is re-run on
`04-verification.md` and the verifier re-runs, until `VERDICT: PASS` (max two
revision rounds). **`ROADMAP.md`** is the human-readable deliverable; the `*.json`
files are the machine-readable chain each role hands to the next.

The generated files are regenerated on each `/roadmap` run.
