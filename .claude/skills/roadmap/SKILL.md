---
name: roadmap
description: Generate a grounded, evidence-cited roadmap for this repo by running the five read-only roadmap subagents in order (surveyor → gap-analyst → risk-reviewer → synthesizer → verifier), each writing one file under docs/roadmap/. Use when the user asks to (re)generate the roadmap, refresh docs/roadmap/, or produce a phased plan grounded in the code. Touches no product code.
---

# /roadmap — grounded roadmap generation

Run the roadmap pipeline: five subagents, each with fresh context and read-only
access to product code, each writing exactly one structured file under
`docs/roadmap/` that the next role consumes. **No product code is modified** — this
pass only reads the codebase and writes under `docs/roadmap/`.

Project: **hexe**. Spec/vision: **docs/hexe-spec.md** (if absent, the agents fall
back to README + crate `//!` docs).

## How to run it

Invoke the five agents **in strict order**, each via the Agent/Task tool with the
matching `subagent_type`. Each agent ends its reply with a single line
`OUTPUT: <path>`. Wait for one to finish and confirm its output file exists before
starting the next — later roles read the earlier files. Do not run them in
parallel; the pipeline is a chain.

1. **roadmap-surveyor** → writes `docs/roadmap/00-current-state.json`
   (inventory of what exists: done / partial / stub / missing, with file:line).
2. **roadmap-gap-analyst** → reads `00-current-state.json` + `docs/hexe-spec.md`,
   writes `docs/roadmap/01-gaps.json` (planned feature → where it stands → what's
   missing, grounded; invents nothing).
3. **roadmap-risk-reviewer** → reads `00-current-state.json` + `01-gaps.json`,
   writes `docs/roadmap/02-risks.json` (debt, architectural risk, and
   `needs`/`before` dependency ordering).
4. **roadmap-synthesizer** → reads all three, writes
   `docs/roadmap/ROADMAP.md` (deliverable) + `docs/roadmap/03-roadmap.json`
   (phases of items, each tied to a gap + evidence, ordered to respect
   dependencies).
5. **roadmap-verifier** → fresh skeptical check of `ROADMAP.md` + `03-roadmap.json`
   against the codebase, writes `docs/roadmap/04-verification.md`.

Each agent's brief already contains its full instructions and output contract —
pass it only a short pointer like: "Run your roadmap role. Project: hexe. Spec:
docs/hexe-spec.md. Read your input files under docs/roadmap/ and write your one
output file per your definition. End with your `OUTPUT:` line." Do not re-specify
the file shapes here; they live in the agent definitions.

## The revision loop (step 5 ↔ step 4)

Read `docs/roadmap/04-verification.md` after the verifier finishes:

- If its top line is `VERDICT: PASS`, the roadmap is final.
- If `VERDICT: REVISE`, re-run **roadmap-synthesizer** telling it to read
  `04-verification.md` and fix every flagged item (drop unsupported items, correct
  wrong references, reorder to satisfy violated dependencies), then re-run
  **roadmap-verifier**. Repeat until `VERDICT: PASS` or until two revision rounds
  have passed — if it still won't pass after two rounds, stop and surface the
  remaining `04-verification.md` defects to the user rather than looping further.

## Finish

When the roadmap is final, print the path to the deliverable and a one-line
summary of the phases, e.g.:

```
Roadmap ready: docs/roadmap/ROADMAP.md  (Now: N items · Next: M · Later: K; verifier: PASS)
```

Do not paste the whole roadmap into the reply — point the user at the file.
