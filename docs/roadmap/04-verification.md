# Roadmap verification

VERDICT: PASS

*Role 5 of 5 (verifier), re-run after the synthesizer's revision round. Skeptical,
independent re-check of `docs/roadmap/ROADMAP.md` and `03-roadmap.json` against the
code and `docs/hexe-spec.md` in THIS worktree (branch `roadmap-gen`, commit
`5a5d2f82`). I re-opened the two previously-flagged `file:line` anchors myself and
re-confirmed the item set, phases, and `after:` ordering are otherwise unchanged.*

The prior pass returned REVISE with one wrong-reference defect (X6) plus one minor
imprecise-anchor observation (L6). Both have now been corrected, in **both** the
JSON and the Markdown, and the correction touched nothing else. No new defect
introduced.

---

## Defects

None.

## The two prior findings — both fixed (re-verified)

### X6 — previously wrong-reference, now correct
- **Was.** `crates/hexe-tui/src/tools/mod.rs:237` — which is actually the
  `#[allow(dead_code)]` on the `AppRequest::SendToRecast` variant (unrelated to
  panel layout).
- **Now.** `03-roadmap.json` evidence and `ROADMAP.md:149` both read
  `crates/hexe-tui/src/tools/mod.rs:1091`. I opened it: line 1091 is
  `pub struct SplitPct {` (doc-commented "One resizable boundary of a hand-rolled
  layout (Proxy/Logger/Scanner/…)"), the exact hand-rolled-`SplitPct` machinery the
  item is about. Correct. X6's other two anchors (`layout/mod.rs:131`,
  `PROJECT_CHECKLIST.md:384`) are unchanged and remain valid.

### L6 — previously imprecise anchor, now tightened
- **Was.** `crates/hexe-core/src/ops/mod.rs:36` — the `mod url_encode;` module
  declaration, not the hyphenated registry id string the claim is about.
- **Now.** `03-roadmap.json` evidence and `ROADMAP.md:200` both read
  `crates/hexe-core/src/ops/url_encode.rs:50`. I opened it: line 50 is
  `id: "url-encode",` inside the `SPEC: OpSpec` registry entry — the exact
  hyphenated id the §7-underscore-vs-registry-hyphen divergence claim rests on.
  Correct. L6's co-cited `recipe/mod.rs:13` is unchanged.

---

## Nothing else changed (re-checked)

- **Same 17 items, same phases.** Now: N1–N5. Next: X1–X6. Later: L1–L6. Identical
  to the pre-revision roadmap I verified.
- **Same `after:` ordering**, re-read in `03-roadmap.json` and matched to the
  Markdown prose:
  - N1–N5, X4, X6, L1, L6 → `after: []`
  - X1 → `[N4]`; X2 → `[N1, X1]`; X3 → `[X1, X2]`; X5 → `[N5]`
  - L2 → `[L1]`; L3 → `[L1]`; L4 → `[X5]`; L5 → `[X6]`
  No item placed before a prerequisite; every edge matches `02-risks.json` and the
  code (N4's placeholder tools gate X1; L1's CO1–CO3 gate L3's V6; X5's BK
  primitives gate L4; X6's PL4+PL3 gate L5). Unchanged from the prior pass.
- **No new anchors introduced, no scope drift.** The revision was a two-line
  anchor correction only; the product code at `5a5d2f82` has not moved, so the
  remaining anchors verified in the first pass (N1 `hexe-oracle/src/main.rs:18` +
  `matcher/builtins/callback.rs:1`, N2 `send/step.rs:71`, N3
  `apprentice/tier3/store.rs:12`, N4 `apprentice/tools.rs:1049`, X2 `cage.rs:92` +
  `hexe-spec.md:370`, X4 `ops/mod.rs:1` + `recipe/mod.rs:1`, L1 `creds/mod.rs:1`)
  all still hold.

## Why I'm confident

The two defects from the prior REVISE were the only material findings, and both
are now fixed with the exact corrected references I recommended, in both files.
The item set, phase assignment, and dependency ordering are byte-for-byte the same
work I already verified as fully grounded (every item maps to a real gap in
`01-gaps.json` with real code/spec evidence; no invented scope; the three
"foundations landed post-snapshot" items correctly listed as genuine gaps at
commit `5a5d2f82`). Nothing regressed. PASS.

OUTPUT: docs/roadmap/04-verification.md
