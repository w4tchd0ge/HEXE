# Coven: team collaboration server and client — design (Phase CO)

Status: **planned, not implemented.** Roadmap items: `PROJECT_CHECKLIST.md` → Phase CO.
Depends on the project model (V0) and Findings (V1). **Naming:** "Coven"
(teamwork; called "Co-op" until 2026-11-08) is unrelated to **Oracle** (OAST, Phase K, `oast::`,
planned `crates/hexe-oracle/`; called "Collaborator" until 2026-11-08). Docs and UI must never
shorten Coven to "collab".

## 1. Summary and motivation

Pentests are team work, but hexe projects are local directories. Coven lets
a team:

- **send a request** (optionally with its response) to teammates, who open it
  in their own client (into Recast; never auto-sent, rule 9);
- **send a finding** (create/update) with its evidence and attachments;
- **push/pull a project** to a self-hosted Coven server, the team's shared
  source of truth;
- **auto-back-up** a project (periodic + on change, versioned, restorable).

The server will hold client data, credentials seen in traffic and
unpublished vulnerabilities. Security requirements below are hard
constraints.

## 2. Where this fits in the current codebase

| Concern | Today | Consequence |
|---|---|---|
| Project | No project model (`projects/default/` only; see `docs/design/findings.md` §2). | Needs V0: stable `ProjectId` (UUID), manifest `project.toml` with a `[coven]` link section (server URL, remote project id, pinned key). Nothing syncs without that link. |
| Storage | One SQLite file per subsystem (`history.sqlite`, `oast/oast.sqlite`, planned `findings.sqlite`, `assets.sqlite`), raw bytes as BLOBs. `HistoryId` is a local rowid. | Sync needs global ids: findings/evidence already UUIDv7 (V1); history rows get a `uuid` column (migration) for sync; local rowids stay local. |
| Engine ⟂ TUI | Rule 1; `EngineHandle` request-id calls + bounded `EngineNotice`. | Client lives in `hexe_core::coven` (no ratatui). New crates: `crates/hexe-coven-proto` (wire types, versioned, shared) and `crates/hexe-coven-server` (binary `hexe-coven`). Neither depends on `hexe-tui`; the server does **not** depend on `hexe-core` (keeps proxy/CA code out of the server). |
| TLS / crypto | `rustls` + **ring** provider everywhere, `rcgen`, `webpki-roots`; no aws-lc. | Same for server and client. AEAD/X25519/HKDF from `ring`. |
| HTTP stack | `hyper` 1.x, `hyper-util`, `tokio-tungstenite` already in the tree. | Server: `axum` 0.8 (on hyper 1.x, MSRV below 1.88). Client: `hyper-util` client or `net::Client`-style; change feed via WebSocket (`tokio-tungstenite`) with long-poll fallback. |
| Secrets | interactsh token in plain config. | Coven tokens only in the OS keychain (`keyring`, shared with `hexe_core::creds`, Phase S6). Project credentials are never synced; CO3/CO5 may only call `CredStore::coven_references(include)`, which returns nothing unless the user explicitly included credentials, and then `CovenCredentialRef`s (no secret, no local key path). |
| Send-to | Rule 9. | Received shared requests open a preloaded Recast tab on click; never sent automatically. |
| Redaction | None. | New `hexe_core::redact` (CO5), also used by findings export (V5) and job logs (S6). |

## 3. Server

**Recommendation: a separate binary in this workspace** (`hexe-coven`), not an
external service: same language, same TLS stack, versioned protocol in a
shared crate, one static binary, self-hostable by design.

- `axum` + `tokio` + `tokio-rustls` (ring): HTTPS + WebSocket change feed.
- Storage: **SQLite** (`rusqlite` bundled, WAL) for metadata, objects and audit
  log; a content-addressed blob store on disk (`blobs/<project>/<hh>/<hash>`)
  for large data. Single binary, no external DB to run. PostgreSQL behind a
  storage trait is an open question for large teams.
- Admin via CLI (`hexe-coven init | user add | user revoke | project … | backup … | audit export`), no web UI in v1.
- Deployment: single static binary (musl), systemd unit with sandboxing
  (`ProtectSystem=strict`, `NoNewPrivileges`, dedicated user), and a
  distroless container image. Docs in `docs/COVEN.md`.
- Limits: request body cap, per-user rate limits, per-project quota,
  timeouts, max WebSocket frame; structured logs never contain content.

## 4. Security model

| Requirement | Design |
|---|---|
| TLS required | Server refuses to start without a cert unless `--dev-insecure-localhost`, which binds **only** 127.0.0.1/::1 and prints a warning; the client refuses `http://` unless the host is a loopback literal and the same dev flag is set client-side. |
| Pinning / mTLS | On link, the client pins the server's SPKI SHA-256 (shown for out-of-band comparison; admin can hand it over via `hexe-coven init` output). Optional mTLS: the server issues client certs from its own CA (`rcgen`) at enrolment; `require_client_cert = true` enforces it. |
| Per-user auth | Admin creates a user → one-time enrolment code (short TTL, single use). The client exchanges it for an **API token** (256-bit random; server stores only SHA-256 hash, scoped, expiring, revocable) and registers the user's X25519 public key (for E2E). Token lives in the OS keychain; never in `project.toml` or `config.toml`. No shared team password. OIDC is a later option. |
| Per-project authorization | Membership with roles **owner** (manage members, delete project, restore), **tester** (read/write objects, push, send), **read-only** (pull/read). Enforced server-side on every endpoint by one middleware + per-handler role check; table-driven tests for every endpoint × role. |
| E2E encryption | **Recommended: yes**, see §6. |
| Encryption at rest | Regardless of E2E: blobs, objects and backups encrypted with a server data key (AES-256-GCM, key file 0600 or KMS/TPM later). |
| Audit log | Append-only table: time, user, token id, client IP, action (push/pull/change/send/restore/member change/delete), project, object ids + versions, byte counts. Hash-chained rows for tamper evidence. Exportable by owners/admin. Contains no content. |
| Redaction before sending | `[coven.redact]`: header names (default `Authorization`, `Proxy-Authorization`, `Cookie`, `Set-Cookie`, `X-Api-Key`), cookie names, regexes (JWT, bearer tokens). Applied to a **copy** of the raw bytes (rule 2; originals untouched); values replaced by `REDACTED`; `Content-Length` fixed if a body changed. Single-item sends show a preview of exactly what will be sent (redacted bytes in the C3 viewer) with Send/Cancel. |
| Backups | Encrypted, retention policy, restore tested in CI (§7). |
| Deletion | Deleting a project deletes objects, blobs (dedup is per project only, so nothing is shared), backups and member keys; the audit log keeps a metadata-only "project deleted" record (see open questions). Verified by a test that scans the data dir afterwards. |
| No implicit uploads | Nothing is sent unless the project is explicitly linked (`[coven]` in `project.toml`) and the user enabled the specific flow (send, push, auto-backup). Unlinked: all Coven actions are disabled rows with the reason "Project not linked to a Coven server". |

## 5. Sync model

**Offline-first.** The local project stays authoritative for the local client
and fully usable without the server. A persistent **outbox**
(`<project>/coven/outbox.sqlite`) queues changes; a **change feed** cursor
(`GET /v1/projects/{id}/changes?since=<seq>` + WebSocket notifications) pulls
remote changes; both resume after reconnect.

| Class | Objects | Mode |
|---|---|---|
| Live (small, per object) | findings, evidence metadata, shared requests ("shares"), notes, scope, assets/services, job record metadata | push on change (debounced), pulled live |
| Bulk (large, chunked) | history, evidence/attachment blobs, job raw output, full project snapshots | background upload, content-addressed |

**Versioning / conflicts:** every object carries `{id, kind, version, base_version, updated_by, updated_at, deleted}`.
Push is `PUT … If-Match: <base_version>`; the server assigns the next version
or answers **409** with the current version. The client then merges:
scalar fields field-by-field (auto when only one side changed a field); text
fields with a 3-way line merge (`similar`/`diffy` style); remaining
conflicts are shown in a merge view (local / remote / base) and never
silently overwritten.

**CRDTs:** evaluated (`automerge`, `yrs`) and **not recommended for v1**: the
use case is "teammates edit different findings", not simultaneous live
co-editing of one description; CRDTs add a large dependency, opaque binary
state (harder with E2E and audit), and tombstone growth. Revisit if live
co-editing becomes a requirement; the per-field model leaves room for it.

**Large data:** history is append-only; entries are packed into segments
(≈4 MiB), compressed with `zstd`, addressed by a keyed hash (HMAC-SHA-256 with
a per-project key, so equal plaintexts dedupe only within a project and the
server learns nothing from hashes), uploaded resumably (`PUT /blobs/{hash}`
with `HEAD` to skip existing). Settings: sync history yes/no/in-scope only,
max body size per entry, per-project quota (server). Pull of history is lazy
(metadata first, bodies on demand).

## 6. End-to-end encryption — recommendation

**Yes, with the protocol envelope-ready from the first server milestone and
full E2E as the last milestone (CO9).**

Why yes: the server aggregates the most sensitive data a pentest produces
(credentials in traffic, unpublished vulns of many clients). A compromise of
a self-hosted box, its backups or its admin should not expose it. Because
conflict detection is version-based and merging already happens in the
client, the server never needs to read content, so E2E costs little in
features.

Design: per-project data key (random 256-bit); per-object keys via HKDF
(project key, object id, version); AES-256-GCM (ring) with random nonces.
The project key is wrapped per member to their X25519 public key (ring
agreement + HKDF). Server sees only metadata needed for routing and
authorization (ids, kinds, versions, sizes, timestamps, authors). Member
removal → key rotation for new data (data the member already had cannot be
"un-shared"). Owner exports a recovery key at project creation.

Trade-offs (documented in `docs/COVEN.md`): no server-side search/preview, lost
keys = lost data (recovery key mitigates), new members can only be added
while an existing member's client wraps the key for them, more complex
client. Until CO9 ships, encryption at rest (§4) applies and the UI states
"server can read project data".

## 7. Auto backup and restore

Periodic (`[coven] backup_interval_min`, default 30) and on-change (debounced,
`backup_debounce_s`). A backup is a **snapshot manifest**: object versions +
blob hashes at a point in time, so it is cheap thanks to content addressing.
Retention (server policy, owner-configurable within admin limits; default
keep 24 hourly, 14 daily, 8 weekly). Restore of a chosen version into a
**new local project directory** (never in place without an explicit
destructive confirm). Backups are encrypted (E2E or at rest). CI test:
create project → backup → mutate → restore version N → byte-identical
objects and blobs.

## 8. Threat model

**Assets:** client traffic (credentials, PII), findings, attachments,
credentials references, team membership, the tester's API token.
**Adversaries:** network attacker; malicious or compromised server/admin;
a removed or read-only team member; a malicious teammate sending crafted
content; a stolen laptop.

| Threat | Mitigation |
|---|---|
| Network MITM | TLS only, SPKI pinning, optional mTLS. |
| Server compromise / backup theft | E2E (CO9); at-rest encryption before that; hashes are keyed. |
| Privilege escalation (read-only pushes, non-member reads) | Server-side role checks on every endpoint; test matrix. |
| Stolen API token | Keychain storage, expiry, revocation, audit log with token id + IP, optional mTLS binding. |
| Hostile shared content (teammate or compromised server sends a crafted request/finding) | Treated as untrusted input: size caps, parsed with the same no-panic code paths, rendered through the C3 escape model; shared requests open in Recast but are **never sent** automatically; attachments never opened externally without a click. |
| Accidental leakage of secrets to the team | Redaction rules + preview before single sends; credential store values never synced. |
| Silent data loss via concurrent edits | Optimistic concurrency, 409 + merge view, never last-writer-wins. |
| Data retention obligations | Project delete removes everything incl. backups; deletion test. |
| DoS on server | Body/frame caps, rate limits, quotas. |

## 9. Acceptance criteria

- [ ] Client refuses to connect over plain HTTP and to a server whose SPKI does not match the pin; the server refuses to start without TLS unless the loopback-only dev flag is set.
- [ ] A read-only member cannot push, send or restore (403 from every write endpoint; test matrix across all endpoints × roles); a non-member gets 404 (no project existence leak).
- [ ] A conflicting finding edit (two clients from the same base version) is detected (409) and surfaces a merge; neither edit is lost.
- [ ] Offline: all local features work with the server down; queued changes sync on reconnect in order; no UI stall (outbox off-thread).
- [ ] Nothing is sent for an unlinked project (test with a mock server asserting zero requests).
- [ ] Single-item send shows the exact redacted bytes; `Authorization`/`Cookie` values are replaced by default.
- [ ] API token is in the keychain only: `project.toml`, `config.toml`, logs and crash output contain no token (grep test).
- [ ] History of 2 GiB syncs in chunks with resume after interruption; duplicate segments are not re-uploaded.
- [ ] Backup → restore of version N reproduces objects and blobs byte-identically; retention prunes old versions.
- [ ] Project delete leaves no files for that project on the server (data dir scan) except the metadata-only audit record.
- [ ] Audit log records push/pull/change/send/restore/delete with user and token id; chain verification detects a modified row.
- [ ] E2E (CO9): the server data dir contains no plaintext of a canary finding title or request header.
- [ ] Received shared request opens in Recast only on click and is never sent automatically.

## 10. Milestones

CO1 protocol crate + envelope format → CO2 server MVP (TLS, users/enrolment/tokens, projects/members/roles, audit log, at-rest encryption, admin CLI, container/systemd) → CO3 client link + keychain + project push/pull (live objects, outbox, change feed, conflict merge) → CO4 history/blob bulk sync → CO5 redaction engine + send request/finding + Coven inbox → CO6 auto backup + restore + retention → CO7 deletion + audit export + docs `COVEN.md` → CO8 Coven tab/settings UI polish (status, members, conflicts) → CO9 E2E encryption.

## 11. Open questions

1. SQLite-only server vs optional PostgreSQL backend for larger teams?
2. Should the audit log keep a metadata record after project deletion (accountability) or be deleted too (strict retention)? Configurable per server?
3. Where does the Coven inbox live: its own `ToolId::Coven` tab (recommended, holds inbox, sync status, members, conflicts, backups) or a Dashboard panel?
4. Are Draft findings synced by default?
5. OIDC/SSO for enterprise teams: in scope after CO9?
6. Keychain unavailable (headless Linux): refuse Coven, or allow a passphrase-encrypted token file as an explicit opt-in?
