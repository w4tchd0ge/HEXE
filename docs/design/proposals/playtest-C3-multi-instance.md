# Proposal C3: several HEXE instances on one project

Status: approved 2026-12-13 (user: all as recommended). Playtest item C3 (`docs/playtest-2026-12.md`). Written against
local `main` at `9c8ea63c0`.

## 1. The ask

> "allow more instances of hexe to connect to the same project, e.g. for using
> multiple tabs"

Read as: a second terminal tab or window showing the same project, so Traffic can stay on screen
beside Recast or the Map.

## 2. Today

- `crates/hexe-core/src/project/lock.rs`: `flock(LOCK_EX | LOCK_NB)` on `<project>/project.lock`. A
  second process is refused with the holder's pid.
- One engagement database (`history.sqlite`, WAL) with a connection per store (history, findings,
  assets). SQLite itself allows other processes to read it.
- State owned by the one process, outside the database: Recast tabs (`recast.json`), `scope.toml`,
  `canary.toml`, the scan tasks log and `issues.jsonl`, the OAST store, the intercept queue, the
  proxy and browser listeners, the browser profile, the entity world (rebuilt in memory), canary
  hits (in memory), the Apprentice's notes and handoffs.
- The UI learns of new rows only from its own engine (`EngineNotice`). Nothing tells a process about
  rows another process wrote.

## 3. Decisions this touches

- Architecture rule 1: "The TUI drives the engine through a cloneable `EngineHandle` … The planned
  Apprentice MCP server binds to the same `EngineHandle` through a thin request/response facade".
  Kept; option (a) adds a second thin facade of the same kind.
- `lock.rs` header: "one hexe process per project directory". **This proposal asks to change it**
  to: one *owner* process per project directory.
- F5: "one engagement DB file … each store its own connection (WAL)". Kept.
- Piece store: one background packer and one vacuum. Kept, owner only.
- Rule 9 (send-to-tool never auto-sends) and rule 10 (actions on nodes). Kept.

## 4. The three shapes

| | (a) Owner + second windows | (b) Full peers | (c) One engine, many TUIs |
|---|---|---|---|
| Processes | one owner with the engine; others read the DB and send commands to the owner over a local socket | every instance runs a full engine | one engine process; every TUI is a client |
| Who writes | the owner only | everyone; files merged | the engine only |
| New rows reach other windows | poll SQLite `PRAGMA data_version`, re-query the visible page | same poll, plus file watching and merging of `recast.json`, `scope.toml`, `canary.toml` | pushed, as today |
| Proxy, intercept, scans | owner only | who owns the listener? two scan budgets, two packers | engine, shown in every window |
| Risk | bounded: a small command set | high: every file needs merge rules; scope races are a safety problem | high: `EngineHandle` has sync accessors (scope, canary snapshots) and hundreds of typed calls that would all need a wire form |
| Size | L | XL, open-ended | XL, touches every tool |

**(b) is rejected.** Two engines mean two scope gates and two writers per file. A scope edit lost in
a merge is a request sent where it should not go.

**(c) is the cleanest end state and the most work.** It is not ruled out by (a): the socket and the
command set of (a) are a subset of what (c) needs.

## 5. Recommendation: (a), in phases

### 5.1 Process and locking model

- `project.lock` stays an exclusive flock. Its holder is the **owner**: the full engine, as today.
- The owner listens on `<project>/owner.sock` (Unix socket, 0600, in the 0700 project directory).
  Peers are checked by uid (`SO_PEERCRED`). The wire is the newline-delimited JSON-RPC framing the
  Apprentice server already uses (`hexe_core::apprentice::protocol`), with its own method table. It
  carries **operator authority**; it is not the agent surface and has no tiers.
- A HEXE that finds the lock held connects to the socket, exchanges version and history schema
  number, and starts as a **second window**. Different version or no socket (an older owner):
  refused as today, with the reason.
- A second window opens the database **read-only** with its own connections. It never migrates,
  packs, vacuums or deletes. It holds no read transaction longer than one query, so the owner's WAL
  checkpoints are not starved.
- Follow: a blocking-pool task reads `PRAGMA data_version` every 250 ms. On a change the window
  re-runs the query behind the visible page and refreshes counts, debounced. No row is pushed over
  the socket.
- Owner quits or crashes: the socket closes. The second window shows `first window closed ·
  read-only` and offers `project.take_over`, which takes the lock and restarts this instance as
  owner.
- The owner pauses second windows (they close their connections for a moment) before a full
  `VACUUM`, a schema upgrade or deleting the project.

### 5.2 What a second window can do

| Phase 1 (read, plus hand-over) | Owner only, in every phase |
|---|---|
| Traffic, Logger views, filters, search, open exchange | proxy listener, Held (intercept queue) |
| Map and entity cards (its own world, rebuilt from the DB) | scans, Ritual attacks, Jobs and tool runs |
| Findings: read | HEXE's browser, OAST polling |
| Signals: read (OAST store opened read-only) | Apprentice server and driver |
| Transmuter, Comparer, Cauldron (local, session only) | Settings writes, scope edits, canary edits |
| Send to Recast / Ritual: forwarded to the owner, opens a tab **there**, sends nothing (rule 9) | piece packer, vacuum, archive |
| Copy, export of what it can read | credentials |

Phase 2 adds writes that go through the owner as commands: Recast in the second window (its tabs in
`recast.<n>.json`, each cast executed by the owner: one scope gate, one writer, one history), row
comments and highlights, findings edits, "add host to scope" with the owner's confirm rules.

An owner-only action is still a node action in a second window, disabled with the reason `runs in
the first window` (rule 10: nothing hidden from help).

### 5.3 UI

Start on a locked project:

```
┌ Project is already open ───────────────────────────────┐
│ acme is open in another HEXE (pid 4711).                │
│ Open it here as a second window? This window follows    │
│ the project and cannot proxy, hold or scan.             │
│                                                         │
│ [ Open as second window ]   [ Cancel ]                  │
└─────────────────────────────────────────────────────────┘
```

Status line, left: `acme · second window`. Actions (no chords chosen): `project.open_second_window`,
`project.take_over`, `project.list_windows` (owner: who is attached).

## 6. Failure modes and security

- **Stale views:** a second window lags by up to the poll interval. Row edits made in the owner show
  after the next change of `data_version`.
- **Canary hits and scan issues** live in the owner's memory or its log files. Phase 1 reads
  `issues.jsonl` and `canary.toml` on change and runs its own canary sweep; cost to be measured on a
  large project.
- **Socket abuse:** another process of the same user can already read the whole project. The socket
  adds "make the owner send". Commands that send (phase 2 casts) pass the owner's scope and confirm
  rules; no command changes settings, scope without confirm, or the Apprentice tier.
- **Network file systems:** `flock` and SQLite WAL are both unsafe there. Second windows are refused
  when the project is not on a local file system (best-effort check), with the reason.
- **Temporary and example projects:** no second windows.
- **Not unix:** no second windows in phase 1 (the lock there is a plain file).
- A crash of a second window harms nothing: it owns no state.

## 7. Out of scope

Peers on different machines (that is Coven); two proxies on one project; live shared Recast tabs
between windows (that is shape (c)); a detached engine daemon.

## 8. Plan

| Phase | Content | Size |
|---|---|---|
| 0 | Measure: read-only opens beside a writing owner, checkpoint growth, world rebuild and canary sweep times in a second process | S |
| 1 | Owner socket, handshake, read-only stores, `data_version` follow, disabled-with-reason actions, forwarded Send to Recast/Ritual, take-over, UX spec + tree schema + tutorial checklist | L |
| 2 | Commands through the owner: Recast casts, comments, findings edits, scope add | L |
| 3 | Only if wanted: shape (c), growing the phase 2 command set into the full facade | XL |

## 9. Decisions for the user

1. Which shape: (a) owner + second windows, (b) full peers, (c) one engine with many TUIs?
   **Recommended: (a).**
   → decided: (a) owner + second windows (the exclusive project lock stays, but "one hexe process per project directory" becomes one *owner* process).
2. Is "read everything, hand work over to the first window" enough for the first release, with
   Recast in the second window in phase 2? **Recommended: yes.**
   → decided: yes; Recast in the second window comes in phase 2.
3. Second window on a locked project: ask (dialog above) or open silently? **Recommended: ask**,
   with a `--second-window` flag for scripts.
   → decided: ask (the dialog above), with a `--second-window` flag for scripts.
4. When the first window closes, should a second window take over by itself? **Recommended: no**; it
   offers `project.take_over`.
   → decided: no; it offers `project.take_over`.
5. May a second window edit scope (through the owner, with the owner's confirm)? **Recommended:
   phase 2, yes; phase 1, no.**
   → decided: phase 2, yes (through the owner, with the owner's confirm); phase 1, no.
