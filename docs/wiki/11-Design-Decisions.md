# Design decisions

The load-bearing choices behind HEXE and **why** each one is the way it is.
Synthesised from the full decision log in [`CLAUDE.md`](../../CLAUDE.md), the spec's
"Settled" sections ([`docs/hexe-spec.md`](../hexe-spec.md) §12) and the
[roadmap](../roadmap.md). Each entry is: the decision, its rationale, and a cite.

> These are the *why*s. For *what lives where*, see [Architecture](01-Architecture.md)
> and the [`sub/` pages](Home.md#subsystems-sub). For *how to drive it*, see the
> [Tutorials](10-Tutorials.md).

---

## The two foundations

### One canonical transaction store

**Decision.** Every HTTP message an engagement ever sees — proxy, Recast, Ritual,
scanner, Apprentice — lands in **one per-engagement SQLite file** (`entries`
table, raw bytes authoritative, content-addressed/deduped blobs, FTS5 trigram
search, lineage columns `parent_id`/`origin_ref`/`session_id`). Findings and
assets (nmap/nxc) were folded into that same file too (store convergence, roadmap
F5), so there is **one engagement DB** the graph can derive from.

**Why.** The entity graph is HEXE's identity, and a graph can only pivot across
things that share a home. Separate stores per tool would make "same host",
"resend of #198" and "findings that cite this row" cross-DB joins that nobody
keeps in sync. One store also means one place for scope, search, Canary matching
and the agent audit trail. Raw bytes stay authoritative so highlighting and
insertion points are read-time views over the real buffer, never a lossy re-parse
(architecture rule 2).

**Cite.** Spec §12 "Settled 2026-11-15 (D0.2)" and "Settled earlier rounds";
roadmap F1/F5; `history/schema.rs`, `history/store.rs`.
See [Transaction store](sub/store.md).

### One shared step/send primitive

**Decision.** Recast's binding and the scanner's sequence checks run over **one
send engine** (the `SendPlan` primitive, roadmap F2), not two. Its two orthogonal
axes — `parallel`+`sync` (single-packet / last-byte race) and `repeat`+`rate` —
express all four Recast send modes and every multi-step check.

**Why.** "A single-packet race" and "a sequence check with capture→rewrite between
steps" are the same machinery wearing different hats. Building Recast-only binding
first would bake in semantics the scanner then couldn't share, and vice versa.
Factoring the send plan out (of Ritual's old ad-hoc concurrency) means the race
sync barrier, the cookie jar and the capture→rewrite step are written once and
proven once.

**Cite.** Spec §12 "send plan factored out and shared by Recast + scanner";
roadmap F2; `net::Client`, the send engine. See [Recast & send plans](sub/recast.md).

---

## The scanner model

### The graph is a view, not a system

**Decision.** The entity graph is an **on-demand pure view**: nodes and edges are
**derived by querying the one store** (over indexed `parent_id`/`origin_ref`/
`session_id` + FTS5) at view/pivot time. There is **no materialised graph table**
to keep in sync.

**Why.** A materialised graph is a second source of truth that drifts from the
store and needs invalidation on every insert. Deriving on demand means a tool run
that writes new asset rows shows up as new neighbours on the *next* derivation,
for free — exactly what tutorial 6 relies on. Hot pivots get targeted indexes
instead of a cache.

**Cite.** Spec §12 "Settled 2026-11-15 (D0.2) — Graph = on-demand pure view
`[locked]`"; roadmap M9; `hexe_core::graph`. See [Entity graph](sub/graph.md).

### Payloads are dumb; detection lives in matchers

**Decision.** A payload is inert text. All detection logic lives in **matchers**.
A `check` is `{context, payloads, transmutation, matcher}`.

**Why.** Separating "what to send" from "how to know it worked" lets any payload
set combine with any matcher, lets community payload libraries stay simple data,
and keeps the confidence/evidence logic in one reviewable place rather than
smeared through every payload.

**Cite.** Spec §12 "payloads-dumb / detection-in-matchers" and the Lexicon;
roadmap M5. See [Scanner](sub/scanner.md).

### The flat six-matcher model (and what it replaced)

**Decision.** The detection primitive is a **`matcher`**. There are **six flat
matchers** — `reflect`, `signature`, `diff`, `time`, `callback`, `anomaly` — each
`evaluate(ctx) -> Verdict { matched, confidence: 0..1, evidence, matcher }`. A
`MatcherExpr` blends them (`any`/`all`, weighted).

**Why.** This **supersedes** the earlier `docs/design/scanner.md` design, which
had a 3-channel `Detector` architecture with a 3-state verdict. The audit found
the spec's six-matcher model and the Detector design diverged; the flat six won
because it matches what §5 already described, keeps each matcher independently
testable, and gives a plain confidence float instead of a tri-state that findings
and Canary would each have to reinterpret. The term reverts to `matcher`
(load-bearing, plain by choice).

**Cite.** Spec §12 "Settled 2026-11-14 — Matcher model: flat 6 matchers
`[locked]`"; roadmap D0/M4; `hexe_core::matcher`. See [Scanner](sub/scanner.md).

### Mandatory calibration

**Decision.** Every active scan runs **calibration first** — the original value
plus one or two benign controls — before any payload.

**Why.** A target that echoes junk, randomises tokens or 500s intermittently will
fool a naive reflect/diff/time matcher. Calibration builds a control-noise model so
the matcher suppresses dynamic-junk false positives and reports `inconclusive`
when a required capture is missing, instead of a confident wrong answer.

**Cite.** Spec §12 "Mandatory calibration"; roadmap M4/M5; `matcher::Calibration`.

### The HitRecord evidence format

**Decision.** Matcher evidence is a unified, store-backed **`HitRecord {
matcher_id, confidence, txns: [transaction_id], spans: [{txn, req|resp,
byte_range}], set_summary? }`**. Evidence references the store **by id** — no
inline blob copies. A single request/response pair is a length-1 `txns`; a
parallel step's response-set is N (mirroring "single = degenerate sequence").

**Why.** Findings, the Canary tab and the Apprentice all need to point at "this
exact byte range in this exact transaction". A shared record that references the
one store keeps evidence span-exact and copy-free, and makes a single pair and a
parallel response-set the same shape so the three consumers share one model. This
was the highest-leverage open decision in the whole plan.

**Cite.** Spec §12 "Matcher evidence / hit-record format `[locked]`"; roadmap
D0.1/F4; `hexe_core::matcher` (`HitRecord`). See [Scanner](sub/scanner.md).

### TOML recipes and checks

**Decision.** Recipes and checks are **TOML** (`[[steps]]`, `kind = single |
sequence`), with `deny_unknown_fields` + a positioned pre-walk rejecting unknown
keys at every level. The shipped JSON `operations[]` reader was migrated.

**Why.** One config language across checks/scope/keymap/recipes, matching the
`hexe:…:v1:` share strings, is less for a user (or the Apprentice) to learn.
Refusing unknown keys turns a typo or a key from a newer HEXE into a clear error
rather than silent no-op behaviour.

**Cite.** Spec §12 "Recipe file format = TOML `[[steps]]` `[locked]`"; CLAUDE.md
"Cauldron (N1/N2)"; roadmap M5. See [Transmutations & Cauldron](sub/transmuter.md).

---

## The Apprentice

### Caged by code, not by prompt

**Decision.** The Apprentice's scope cage is a **deterministic, prompt-independent
request-layer gate** (`hexe_core::apprentice::cage::ScopeCage`) over the project
scope. Every agent send passes it; out-of-scope is **dropped before it leaves the
box**, whatever the agent "decides" and whatever `[apprentice] confirm` says.

**Why.** A prompt instruction ("only test in-scope hosts") is advisory — a jailbreak
or a confused model ignores it. A code gate cannot be talked out of. The cage reads
scope strictly (nothing in scope without an include rule), so the failure mode is
closed, and it's proven against a live loopback sink. This is the difference between
"we asked the agent nicely" and "the agent physically cannot".

**Cite.** Spec §11; CLAUDE.md "Apprentice"; roadmap M11; `tests/apprentice_cage.rs`.
See [Apprentice](sub/apprentice.md).

### Operator-vs-agent CONNECT policy

**Decision.** Out-of-scope CONNECT behaves differently for the two paths
(`scope::ScopeMode`). The **operator** keeps a blind tunnel (unchanged browsing
UX). The **agent** (`ScopeMode::AgentCage`) **refuses** an out-of-scope CONNECT and
drops an out-of-scope request, deterministically, independent of the pass-through
toggle.

**Why.** A human browsing wants out-of-scope sites to still load (you click a link,
it works). An agent must not be able to open a tunnel to anywhere. Splitting the
policy by path keeps the operator experience intact while making the cage airtight
for automation.

**Cite.** CLAUDE.md "Apprentice"; roadmap M11; `scope` (`ScopeHooks::agent_cage`).

### Two tiers, read-only by default

**Decision.** Tier 1 is five **read-only** tools (`query_history`, `get_entity`,
`list_insertion_points`, `add_note`, `cook_recipe`) that touch the target **zero
times** (`exposes_no_target_tool()` asserts no send/run tool exists). Tier 2
(`send_request`, `run_check`) is a further, deliberate operator opt-in. Agent
notes are **quarantined** and attributed; agent sends are tagged
`source = apprentice`, `listener_port = 8081`.

**Why.** The useful, low-risk thing an LLM can do — read and summarise the
engagement — needs no network access at all, so it's the default and is provably
inert. Sending is a separate, visible escalation with its own confirm queue.
Quarantine + attribution mean nothing the agent produces silently becomes part of
your findings or your traffic.

**Cite.** Spec §11; roadmap M10/M11; `hexe_core::apprentice`. See [Apprentice](sub/apprentice.md).

### Local-LLM-first, hand-rolled MCP

**Decision.** The MCP server is **hand-rolled** (JSON-RPC 2.0, no crate), binds
**loopback only**, is **off by default**, and refuses any non-loopback address.
The model is expected to be a separate **local** process.

**Why.** The MCP surface is tiny, so a vendored server trivially meets the
MSRV-1.88 + permissive-licence bar with no client dependency, and hostile input
(bad JSON, oversized lines, unknown methods) returns a JSON-RPC error rather than
panicking the terminal. Loopback-only + local-model-first keeps engagement data —
which may include credentials and internal host names — on your machine by default;
a non-loopback endpoint is a loud, opt-in warning.

**Cite.** CLAUDE.md "Plugins (I1)" and "Apprentice"; roadmap M10;
`hexe_core::apprentice::protocol`.

---

## OAST, naming, format

### Clean-room OAST (Oracle)

**Decision.** Oracle is a **clean-room** OAST layer with **no third-party server
protocol**. Backends: **interactsh** first (open protocol, public or self-hosted),
the native **`hexe-oracle`** server second (planned, roadmap M8). The correlation
tag is HEXE's own frozen `hexe-oast-correlation-v1`.

**Why.** A free, self-hostable OAST is a genuine differentiator, and using an open
protocol (interactsh) means users aren't tied to a paid hosted collaborator. Clean-room
keeps HEXE's FOSS/Apache-2.0 footing clean. Self-hosting matters because the server
operator sees every interaction — IPs, DNS resolvers, request contents — so sensitive
engagements need a server you control.

**Cite.** CLAUDE.md "Oracle/OAST"; spec §12 Lexicon; roadmap M8.
See [Oracle / OAST](sub/oracle.md).

### Witch-theme naming (with legacy aliases)

**Decision.** Tools carry a consistent witch theme: **Recast** (Repeater, "Cast
request"), **Ritual** (Intruder), **Oracle** (Collaborator/OAST), **Transmuter**
(Decoder), **Canary** (token tracking), **Apprentice** (the LLM agent), **Coven**
(collaboration, planned), plus **Cauldron** (the Transmuter workbench). Every
renamed tool keeps its **old names as read-only aliases** with a deprecation
warning — keymap contexts, action-id prefixes, config tables, project files,
history `ToolSource` rows, findings origins and filter terms all still read the old
spelling; the new name is always what gets written.

**Why.** A memorable, coherent vocabulary makes the toolset distinct and teachable.
But a rename must never break a user's `keymap.toml`, a historical project file or a
saved filter — so the old names are read everywhere (new wins if both are set), and
only new names are written. Load-bearing terms that would hurt clarity (`scanner`,
`matcher`, `insertion mode`, `send plan`) are deliberately left **plain**.

**Cite.** CLAUDE.md "Witch-theme renames", "Repeater → Recast", "Intruder → Ritual",
"Collaborator → Oracle"; spec §12 Lexicon; `keymap/legacy.rs`,
[`docs/KEYBINDINGS.md`](../KEYBINDINGS.md#renamed-names--aliases).

### An engagement is one SQLite file + plaintext config

**Decision.** A project is a directory: **one SQLite engagement DB** plus
**plaintext, git-friendly config** (`project.toml`, `scope.toml`, `recast.json`,
`config.toml`/`keymap.toml`/`theme.toml`), guarded by a `flock` on `project.lock`.

**Why.** Plaintext config diffs cleanly and lives in a dotfiles repo; a single DB
file is trivial to archive, copy or hand off. The file lock (released by the kernel
on process death) keeps the "open in another HEXE" model honest without a daemon.
This is why switching projects **re-execs** the process — a process per project
keeps the lock model stale-free.

**Cite.** Spec §12 "Per-engagement SQLite traffic store; plaintext/git config";
[`docs/CONFIG.md`](../CONFIG.md); [`docs/ux/projects.md`](../ux/projects.md).

### No report generator (SysReptor)

**Decision.** HEXE has **no built-in report generator**. Findings are a **Markdown
stash** with structured export; reports are authored downstream (e.g. SysReptor).

**Why.** Report writing is a deep, opinionated domain with mature FOSS tools.
Duplicating it would be a large surface for little gain; HEXE's job is to capture
rigorous, evidence-linked findings (with redaction and stable ids for Coven) and
export them cleanly, not to typeset a PDF.

**Cite.** CLAUDE.md "Findings export (V5)"; the `MEMORY.md` "No report generator"
note; `docs/FINDINGS.md`. See [Comparer, Logger & Findings](sub/comparer-logger-findings.md).

---

## Keymap & implementation choices

### The no-ALT keymap

**Decision.** `Alt+` chords are the least reliable keys HEXE binds, so every action
whose only default was `Alt+…` took a **kitty-protocol `Ctrl+Shift+…` primary** with
the old `Alt+…` kept as a **fallback** behind it. HEXE has **no leader key** and no
key sequences — every binding is a single chord.

**Why.** `Alt+` fails in too many places: macOS without Option-as-Meta, legacy
terminals splitting `ESC x`, Caps Lock turning `Alt+letter` into `Alt+Shift+letter`,
and window managers/IMEs eating `Alt+1…9`/`Alt+F*`. A `Ctrl+Shift+…` primary is
reliable under the kitty protocol (which HEXE enables when offered); the `Alt+`
fallback keeps every action reachable without it. Letters whose legacy collapse
(`Ctrl+Shift+X` → `Ctrl+X`) would hit a consequential action — `d` (Drop), `f`
(Forward), `q` (Quit) — are banned by a guard test.

**Cite.** CLAUDE.md "No-ALT default remap", "Canonical chords"; the `MEMORY.md`
"No leader key" note; [`docs/ux/keymap-no-alt.md`](../ux/keymap-no-alt.md);
`keymap/chord.rs`. See [Config & keybindings](12-Config-and-Keybindings.md).

### Hand-rolled over crates (where span-exactness or safety demanded it)

**Decision.** Several subsystems are hand-rolled rather than taken from a crate:

- **Highlighting / tokenizers** over byte spans, not `syntect` — HEXE needs
  span-exact regions aligned with the raw buffer for token-aware selection and
  injection overlays, which `syntect`'s line-oriented model fights.
- **Own shell-word splitter** (`recast/shell.rs`) for curl import — handles `$'..'`,
  Windows `cmd ^`, byte input and non-UTF-8 that `shlex` can't.
- **Own linear-space Myers diff** for Comparer — deterministic, testable work-budget
  caps instead of `similar`'s wall-clock-only bound.
- **Own tty input decoder** path (crossterm `use-dev-tty`, a dedicated reader thread)
  — the default mio source is edge-triggered and stalled on a >1 KiB burst.
- **Hand-rolled MCP** server for the Apprentice — tiny surface, MSRV/licence clean,
  no client dependency.
- **Hand-rolled WebSocket frame codec** in the proxy — relays each frame's bytes as
  read (even malformed frames a tester sends on purpose), re-framing only your edits.

**Why.** Each of these is where a general-purpose crate's abstraction (a line model,
a wall-clock budget, an edge-triggered reader) fought HEXE's hard requirements:
byte-exact evidence, deterministic tests, non-blocking input, and relaying
adversarial traffic untouched. The editor is likewise hand-rolled over core
`http::display` for byte-exact selections and `\xNN` escapes.

**Cite.** CLAUDE.md "Decisions & substitutions" (Highlighting, shell splitter,
Comparer diff, Input QA-251, WebSockets B5, Editor). See the relevant `sub/` pages.

### MSRV 1.88 pins

**Decision.** MSRV is **Rust 1.88** (so ratatui 0.30 / crossterm 0.29), and several
dependencies are pinned to the newest version that still builds on 1.88: `rusqlite`
0.40 (not 0.41, which needs 1.89), `ruzstd` 0.9, `hayro =0.4.0` for PDF (0.5+ needs
1.89–1.92), `chromiumoxide =0.9.1`, `image` 0.25.10. Off-by-default features
(`render-ratatui-image`, `render-chromium`, `render-pdf-hayro`) may list newer crates
in `Cargo.lock` that are **never compiled** without the feature, so the 1.88 job
still passes.

**Why.** A stable, not-bleeding MSRV keeps HEXE buildable on the distributions
testers actually run, while upgrading to ratatui 0.30 early avoids a later migration.
Pinning the heavy render deps below their MSRV-raising versions keeps the core build
on 1.88; gating them behind off-by-default features means a user who wants Chromium or
PDF rendering opts into the newer toolchain, and everyone else doesn't pay for it.

**Cite.** CLAUDE.md "MSRV 1.88", the render-backend and PDF (R7) decisions;
[`docs/PACKAGING.md`](../PACKAGING.md), [`docs/SUPPLY_CHAIN.md`](../SUPPLY_CHAIN.md).
See [Render](sub/render.md).

---

## See also

- [Architecture](01-Architecture.md) — the two-crate split and the hard rules these
  decisions live under.
- [`CLAUDE.md`](../../CLAUDE.md) — the complete, append-only decision log (every entry
  here is one line of it, expanded).
- [`docs/hexe-spec.md`](../hexe-spec.md) §12 — the "Settled" sections these lock in.
- [`docs/roadmap.md`](../roadmap.md) — how the foundations (F1–F5) and milestones
  (M4–M11) sequenced these into existence.
