# Ritual — the attack tool

> *"A ritual repeats a working until it takes."* HEXE's attack tool:
> payloads fired at marked insertion points, with processing, grep-match and Oracle
> payloads. Part of the wiki; see [Architecture](../01-Architecture.md) and the
> [Tutorials](../10-Tutorials.md).

## Purpose

Each Ritual tab holds one **attack configuration**: a request template with
insertion points (¤), a target, payload sets with processing rules, engine options
and grep rules, plus the results of its latest attack. Nothing is sent until you
start the attack (rule 9); *Send to Ritual* only opens a preloaded tab. Ritual is
HEXE's tool for volume — spraying many payloads across one or more positions and
reading the results table top-down.

## How it works

### Positions — the shared insertion-point model

An **`InsertionPoint`** (`crates/hexe-core/src/insertion/mod.rs:302`) is *a byte
range in a request template plus the encoding rules for what goes there* — "byte
range + encoding", the **one insertion-point model shared with the Scanner** (arch
rule 7). `InsertionPoint::from_selection` (`:390`) turns an editor selection into a
point; `InsertionPoints` (`:565`) holds the set with the non-overlapping-range
validation the architecture requires. Auto points discovery marks parameters (URL, body,
JSON, XML, multipart), cookies and path segments — never hop-by-hop headers, `Host`
or `Content-Length` (those only via an explicit *Auto points including headers*). Points
follow template edits: an edit before a point shifts it, typing inside grows it,
deleting all its bytes removes it.

### Payload sets & attack types

`AttackPlan` (`crates/hexe-core/src/ritual/`) implements four attack types as
an iterator over per-request payload assignments: **Single** (each position
in turn gets every payload, the others keep their value), **Mirror** (the same
payload in every position), **Paired** (one list per position, walked in step
until the shortest ends) and **Combinations** (one list per position, every
combination). The payload source is a **`PayloadSet`**
(`crates/hexe-core/src/ritual/payload.rs:220`): simple list, wordlist file (streamed,
checked on a blocking thread), numbers, case modification, character blocks, null
payloads, and **Oracle payloads** (`:258`). Single and Mirror use one set for
all positions; Paired and Combinations one set per point.

### Processing

Before a payload reaches the wire it runs through an ordered list of processing
rules (`crates/hexe-core/src/ritual/process.rs`): prefix, suffix, match/replace,
skip-if-matches, and the codec/hash transforms (URL-encode, Base64, HTML-encode,
hex, MD5/SHA — the same byte transforms as [Transmutations](transmuter.md)). This is
a distinct layer from insertion-point encoding.

### The runner

`crates/hexe-core/src/ritual/runner.rs` drives exactly
`AttackOptions::concurrency` (`:96`) workers over the shared `net::Client`, with
`Delay` (none / fixed / random), timeout, retries and keep-alive. **Scope is checked
before anything is sent**: an excluded host is refused outright
(`runner.rs:232`); an out-of-scope host (with a non-empty scope) raises the
out-of-scope confirm dialog. Grep rules (`grep.rs`: `GrepMatch` for the result
columns, `GrepExtract` for extracted values) run over each response. Results stream
back as events; the UI inserts rows sorted, caps the table at 200,000 rows (the rest
stay in proxy history), and cleans control/bidi bytes for display.

### Oracle payloads (K6)

`PayloadSet::Oracle` mints **one fresh OAST payload per request** before processing
runs, correlating each interaction back to its request number. Ids are generated
locally from the client key (`crates/hexe-core/src/ritual/oracle.rs`,
`PayloadMinter`), so the attack never waits on the [Oracle](oracle.md) server. The
results table grows an `Interactions` column and a `hits` chip; jumping from a result
opens the Oracle tab filtered to that payload. Disabled with a specific reason when
Oracle cannot mint (consent gate).

### TUI

`crates/hexe-tui/src/tools/ritual/` — tabs with Positions / Payloads / Options /
Results views, a view strip carrying progress and the always-reachable Pause
(`Alt+P`) / Cancel (`Alt+K`), `F4` to start (deliberately **not** F5, which is
Recast's cast, so a Recast habit never starts an attack). Full layout, the
double-tap-proof out-of-scope dialog, and Oracle-payload UX in
[`docs/ux/ritual.md`](../../ux/ritual.md).

## Design choices & rationale

- **One insertion-point model, shared with the Scanner** (rule 7). A position is
  "byte range + encoding" everywhere, so a point marked by hand in Ritual means the
  same thing a scanner check would mark, and the non-overlap invariant is enforced
  once.
- **Payloads stay dumb; detection lives elsewhere.** A `PayloadSet` only produces
  bytes; processing transforms them; grep *matchers* decide what is interesting. The
  three layers compose instead of tangling.
- **Scope checked in the engine, before the wire.** A double-tap on Start must not
  skip the out-of-scope question — the dialog has no trigger chord, no letter
  accelerators and a 1 s grace, proven with real-engine tests. The check is the
  engine's, not the dialog's.
- **Session-only tabs, for now.** Attacks are not persisted (the quit dialog says
  so); Ritual has no project file, unlike Recast. Oracle interactions and payload
  notes *do* persist with the project, so correlation survives a restart.
- **Local OAST id minting** means an Oracle attack never blocks waiting on the
  callback server; hits are collected and counted later.
- **A separate runner, by design (for now).** Ritual's volume parallelism keeps its
  own `concurrency` + `Delay` runner rather than the [send-plan](recast.md)
  primitive; migrating it later avoids a third send path without blocking Ritual
  today.

## Use cases

- **Parameter fuzzing:** mark one parameter (Single), feed a wordlist, sort the
  results by length or status to spot the outlier.
- **Credential spray / combo:** Paired walks a username list and a password list in step,
  one pair per request.
- **Brute matrix:** Combinations over two positions tries every combination.
- **Out-of-band discovery:** an Oracle-payloads set finds blind SSRF / injection by
  correlating DNS/HTTP callbacks back to the exact request.
- **Extraction:** grep-extract a token from each response into its own results
  column.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) (the insertion-point
  and non-overlap rules) · [Tutorials](../10-Tutorials.md)
- Siblings: [Scanner](scanner.md) (shares the insertion-point model and matchers),
  [Recast & send plans](recast.md) (the send primitive Ritual will migrate onto),
  [Oracle / OAST](oracle.md) (Oracle payloads), [Transmutations &
  Cauldron](transmuter.md) (payload processing transforms), [Scope, net &
  certificates](scope-net-cert.md), [Transaction store](store.md)
- Reference: [`docs/ux/ritual.md`](../../ux/ritual.md),
  [`docs/hexe-spec.md`](../../hexe-spec.md) §5–§6
