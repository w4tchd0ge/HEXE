# Findings tab — design (Phase V)

Status: **planned, not implemented.** Roadmap items: `PROJECT_CHECKLIST.md` → Phase V.
Related: Coven (`docs/design/coven.md`, Phase CO) syncs findings; the Target
overhaul (`docs/design/target-overhaul.md`, Phase S) creates them from
services and job results.

## 1. Summary and motivation

Testers record vulnerabilities while they test, not afterwards. Today hexe
can annotate history rows (`comment`, `highlight` columns in
`history::schema`), but nothing holds a *finding*: a curated, reportable
statement ("Stored XSS in /profile `bio`, High, CVSS 4.0 …") with its
evidence. Existing tools keep scanner **Issues** (automated) and a saved-items
organizer (saved items + notes); a tester's report is assembled by hand elsewhere.
The Findings tab closes that gap: one place to record, classify, prove and
export vulnerabilities, with evidence that survives history pruning.

Scope of this phase: data model, storage in the project, the tab, "Create
finding from this" everywhere, duplicate hints, Markdown + JSON export.
hexe has **no report generator** (V7 dropped, user decision 2026-11-08):
findings are a simple Markdown stash, and reports are written in SysReptor.

## 2. Where this fits in the current codebase

| Concern | Today | Consequence |
|---|---|---|
| Project | **No project model.** `hexe-tui/src/engine/mod.rs` `DataPaths::under` hard-codes `<data>/projects/default/` holding `history.sqlite`, `oast/` (`oast::store::OastStore`, 0700/0600) and `scope.toml`. No manifest, no id, no `--project` flag. Recast tabs are serde-ready (`recast/persist.rs`, `RecastSet`) but not written to disk. | **Conflict / prerequisite V0:** a project model (manifest with stable id, schema version, per-project settings, open/switch) before findings can be "stored in the project file". Phase R's R10 needs the same thing. Findings live in `<project>/findings.sqlite`, following the `OastStore` pattern (one SQLite file per subsystem, owner-only modes, `PRAGMA application_id`, migrations as in `history::schema::MIGRATIONS`). |
| Name clash | `hexe_core::tools::Finding` already exists: a *discovery* (`Host`, `Subdomain`, `OpenPort`, `Url`, `Note`) produced by `Tool::into_findings`. | **Conflict:** rename it to `tools::Discovery` (+ `Tool::into_discoveries`) in V1 so "Finding" means one thing. Mechanical; touches `tools/{mod,finding,nmap,ffuf,subfinder,generic}.rs` and G1 consumers. |
| Scanner issues | H1 (not started) plans `Issue`s (severity `HIGH/MEDIUM/LOW/INFO`, confidence, evidence pairs). | Issues stay automated scanner output; a Finding is curated. "Create finding from issue" maps one to the other. H1 should reuse V1's `Evidence` type for its evidence pairs. |
| History ids | `history::HistoryId` (SQLite rowid, `AUTOINCREMENT`, so never reused); `HistoryStore::delete`/`clear` remove rows and `messages` (`ON DELETE CASCADE`). | A plain id reference would dangle after pruning. Evidence **copies** the bytes into the findings store (content-addressed, deduplicated) and keeps the `HistoryId` only as provenance. |
| Raw bytes | Rule 2: `HttpMessage` raw bytes authoritative; spans are byte offsets. | Highlights in evidence are byte ranges into the copied raw bytes (same model as `insertion` points), validated in-bounds and non-overlapping. |
| Tabs / input | `ToolId` enum + `ToolView` trait (`tools/mod.rs`); `Action` is the single choke point; `ToolView::context_menu(&MenuTarget) -> Option<Menu>` (E3); every menu item is a palette `Action`; mouse via hit-test. | New `ToolId::Findings`, `tools/findings/` ToolView. "Create finding from this" is one `Action` (`findings.create_from`) offered by each tool's `context_menu`, plus palette and a keymap binding. |
| Background work | W1: `EngineHandle` request-id calls → `EngineNotice` replies; all SQLite on `spawn_blocking` (`HistoryStore` pattern). | `FindingsStore` follows the same pattern; the TUI never touches SQLite. |
| Config | A5 typed `config::settings::Settings`, hot reload. | `[findings]` section: default author, export options, duplicate-hint sensitivity. Per-project overrides need V0. |

## 3. Data model (`hexe_core::findings`)

```text
Finding {
  id: FindingId              // UUIDv7 (time-ordered; stable across Coven sync)
  seq: u32                   // per-project display number, "F-12"
  title: String
  status: Draft | Confirmed | FalsePositive | Fixed | Retest
  severity: Severity         // None|Low|Medium|High|Critical (+ Info);
                             // derived from cvss.score when a vector is set,
                             // chosen by hand only when there is no vector
  cvss: Option<Cvss4 { vector: String, score: f32 /* computed */, nomenclature: Base|BT|BE|BTE }>
  assets: Vec<Asset { host, port?, scheme?, url?, parameter?, service_ref?: ServiceId }>
  description: Text          // Markdown source
  note: Text                 // the user's own, private (store v4)
  risk: Text
  remediation: Text
  references: Vec<Reference { kind: Cwe(u32)|Cve(String)|Owasp(String)|Url(String) }>
  tags: BTreeSet<String>
  evidence: Vec<EvidenceId>  // ordered
  author: String; created_at, updated_at: Timestamp
  version: u64               // local edit counter; Coven maps it to server versions
  origin: Option<Origin { kind: History|Recast|Ritual|Oracle|ScanIssue|Service|Job, ref: String }>
}

Evidence {
  id: EvidenceId
  kind: Exchange { request: BlobRef, response: Option<BlobRef>,
                   target: net::Target, source_history: Option<HistoryId>,
                   request_truncated, response_truncated: bool /* pinned from a
                     history row recorded cut short: the bytes are a prefix */,
                   highlights: Vec<Highlight { side: Req|Resp, range: Range<u32>, note: Option<String> }> }
      | Note { text }
      | Attachment { name, media_type /* sniffed by magic */, blob: BlobRef, caption }
      | JobRun { job_id }    // Phase S job record (argv, output) by reference + pinned copy
  caption: Option<String>
}

BlobRef = sha256 of the bytes; blobs table deduplicates and is ref-counted.
```

Rules:

- **CVSS is computed, never typed.** The editor edits metrics (picker per
  metric group); the vector string and score are derived. A pasted vector is
  parsed and validated (unknown/duplicate metrics rejected). Score per the
  CVSS v4.0 specification (MacroVector lookup + interpolation), verified
  against FIRST's published examples. Crate: evaluate RustSec's `cvss` crate
  for v4.0 support (MSRV 1.88, no extra deps); if it lacks v4.0 or lifts MSRV,
  implement `findings::cvss` from the specification (the lookup table is
  specification data) with the published test vectors.
- **Evidence is pinned.** Creating evidence from a history row copies the full
  request/response from `HistoryStore::get` (not the 256 KiB view cut) into
  `blobs`. Deleting or clearing history never touches findings.
- **Caps** (consts, clamped settings): blob ≤ 32 MiB, attachments ≤ 20 MiB each,
  ≤ 200 evidence items per finding, text fields ≤ 1 MiB. Over-cap input is
  refused with a toast, never truncated silently.
- Text is Markdown *source*; the TUI shows it as text (no HTML rendering).
  Export escapes nothing it does not need to and never executes anything.

Storage: `<project>/findings.sqlite` (0600, WAL, `application_id` `"trfd"`),
tables `findings`, `evidence`, `blobs (hash PK, bytes, refcount)`,
`findings_fts` (FTS5 trigram over title/description/tags, as history) and
`findings_note_fts` (the note; v4, 2026-12-22).
Every write in one transaction; `FindingsEvent` broadcast like `HistoryEvent`.

## 4. Components and data flow

```text
any ToolView ──Action::CreateFinding(Source)──▶ App ──▶ EngineHandle::findings().create_from(Source)
   (history row / Recast tab / Ritual row / Oracle interaction / scan issue / service / job)
                                   │ spawn_blocking: load full bytes, copy blobs, insert draft
                                   ▼
                        EngineNotice::FindingCreated{id} ──▶ Findings tab opens the draft in the editor
```

- **Findings tab** (`tools/findings/`): left list (columns `#`, severity,
  status, title, host, CVSS, updated), filter bar (severity, status, host,
  tag, text), sort by any column; right detail with sections Summary
  (title/status/severity/CVSS), Assets, Description, Risk, Remediation,
  References, Evidence (each exchange opens in the read-only C3 editor with
  highlights drawn as overlays; attachments show metadata and, once Phase R
  exists, render through R3), Tags. Text fields edit in the hand-rolled editor
  or `$EDITOR` (external-editor round trip exists).
- **Create from selection:** when the source has an editor selection, it
  becomes the first highlight. Status starts as Draft; title is prefilled
  (`<method> <path>` / service label / issue name).
- **Add to existing finding:** the same menu offers "Add as evidence to…" with
  a finding picker (recent first).
- **Duplicate hints:** on create and on title/asset/CWE edit, query
  same host ∧ (same CWE ∨ normalised-title similarity ≥ threshold). Shown as
  a non-blocking hint row "Possible duplicate of F-7 (same host, CWE-79)" with
  *Open* / *Merge evidence into F-7* / *Dismiss*. Never auto-merges.
- **Export** (`findings::export`): Markdown (one file or one per finding) and
  JSON (`hexe.findings/v1` schema, documented in `docs/FINDINGS.md`, with
  evidence bytes base64 and highlights as ranges). Export options: include
  evidence bytes y/n, redact secrets (shared redaction engine from Coven CO5,
  default headers `Authorization`, `Cookie`, `Set-Cookie`, `Proxy-Authorization`),
  status filter (default excludes FalsePositive). Written atomically via
  temp file + rename, 0600.
- **No report generator (V7 dropped):** no DOCX/PDF or templating in hexe;
  reports are written in SysReptor from the Markdown/JSON export.

## 5. Keyboard and mouse

All through `Action`s (rule 3), listed in the palette:

| Action id | Default | Where |
|---|---|---|
| `findings.create_from` | `alt+f` (never `ctrl+shift+f`; see `docs/ux/findings.md` §8) | any tool with a selectable item; context menu "Create finding from this" |
| `findings.add_evidence` | menu / palette | same sources |
| `findings.new` | `n` in Findings list | Findings |
| `findings.set_status` | `s` (submenu) | Findings |
| `findings.export` | palette / menu | Findings |

`ctrl+f` is taken (forward in Intercept), and `ctrl+shift+f` collapses to
it on legacy terminals, so the UX review settled on `alt+f` alone
(`docs/ux/findings.md` §8).
Mouse: click selects, double click opens, header click sorts, right click menu,
wheel scrolls, chips toggle filters.

## 6. Acceptance criteria

- [ ] V0: opening the same project twice (second process) is refused with a clear message (lock file); a project created by an older schema migrates; a foreign SQLite file is refused (as history does).
- [ ] `tools::Finding` renamed to `Discovery`; no behaviour change (existing tests green).
- [ ] CVSS 4.0: all FIRST example vectors score exactly; malformed / duplicate / missing-mandatory metrics are rejected; the severity follows the score; the score cannot be edited directly.
- [ ] Evidence from a history row survives `HistoryStore::clear()` and a project reload, byte-identical (test compares hashes).
- [ ] Highlights outside the message or overlapping are rejected; highlights render as overlays without mutating bytes (snapshot).
- [ ] "Create finding from this" works by keyboard **and** mouse from Proxy history, Recast, Ritual results, Oracle interactions (and later scan issues, services, jobs).
- [ ] Filter/sort by severity, status, host, tag; 10 000 findings list without UI stall (render < 16 ms).
- [ ] Duplicate hint appears for same host + CWE and never merges without a click.
- [ ] Markdown + JSON export round-trip: JSON re-imports to an equal model; redaction removes the configured header values; files are 0600.
- [ ] Caps: 33 MiB attachment refused with a toast; no panic on malformed import JSON (proptest).
- [ ] UX spec `docs/ux/findings.md`; snapshots at 80×24 and 200×60; empty state teaches the right-click path and `alt+f` (`docs/ux/findings.md` §10).

## 7. Milestones

V0 project model → V1 core model + store + CVSS + rename → V2 tab (list/detail/editor) → V3 create-from actions → V4 duplicate hints → V5 export → V6 Findings in Coven (lives in Phase CO) (V7 report generator dropped: reports live in SysReptor).

## 8. Open questions

1. Project file format: a **directory** with `project.toml` + per-subsystem SQLite files (recommended; matches `history.sqlite`/`oast/` today) vs a single-file archive. A single `.hexe` file could be a later export/import format.
2. ~~CVSS 4.0 crate vs own implementation~~ Decided in V1: RustSec `cvss` 3.x (Apache-2.0 OR MIT, `v4` only) scores; hexe validates first (`findings::cvss`). The lookup data ships inside that crate.
3. Should Draft findings be excluded from Coven sync by default?
4. Keep CVSS 3.1 alongside 4.0 for clients that still require it?
5. ~~Final default chord for "Create finding"~~ Decided in the V2/V3 UX review: `alt+f` only.
