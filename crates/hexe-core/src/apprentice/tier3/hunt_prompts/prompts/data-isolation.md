# Data isolation and lifecycle hunting (DAST)

Ported from `security-audit-skill/DATA-ISOLATION-AND-LIFECYCLE.md`. Read
`_core-discipline.md` first. Use this cell when the target stores multi-tenant or
access-controlled data and derives search/cache/analytics copies, issues object links,
exports or restores records, or promises deletion/revocation. This domain follows **one
data item through every copy and state transition** — and in DAST you follow it by
holding two in-scope dummy tenants and watching what each can observe.

**DAST vantage.** You need **two authorized principals** (two tenants, or an owner and a
non-owner) to prove isolation. If the engagement gave you only one, **wishlist the
second** — cross-tenant findings guessed from one account are not confirmable. Primary
storage, caches, search, and object stores are observed only through the endpoints that
read them; backups, replicas, and retention internals are `needs_validation`.

## Core discipline for this cell

```
- A tenant/owner field on a record is not isolation. Find the endpoint behavior that
  enforces it on each read and write path, and prove the gap by having tenant B observe
  tenant A's data (or vice versa) through a reachable endpoint.
- Trace derived copies. Data that is access-controlled in the primary endpoint can leak
  through search, cache, export, preview, RSS, or thumbnails with different rules.
- Deletion and revocation are lifecycle contracts. After A deletes/revokes, probe every
  reachable copy (direct read, search, export, cached link) for the stale record.
- A privacy/retention preference is not automatically a vulnerability. Require an
  explicit data boundary or deletion guarantee and an observed unauthorized reader.
- confirmed from a reproduced transaction where B observes A's protected data or a
  deleted record still serves. needs_validation for backup/replica/retention internals.
```

## HEXE checks to lean on

`identifier-enumeration` (counts/filters/errors/timing that reveal protected existence),
plus IDOR-style reasoning from `access-control-and-logic.md` driven with two principals
through `send_request`/`query_history`. Compose object references the graph has seen for
one tenant and replay them as the other.

## Tenant and object-isolation attack classes

**Missing tenant/owner enforcement.** A read, update, delete, list, count, or bulk query
that identifies an object without binding it to the authenticated tenant, or trusts a
body field for identity. Replay A's object reference as B across direct lookup, nested
relationship, list/count, admin, import, and legacy routes. The response carrying A's
data to B is the finding.

**Composite-key / namespace collision.** Cache keys, object paths, document ids, upload
names, or dedup keys that omit tenant/environment, so two principals overwrite or
retrieve the same logical key. Probe: write a marker under a shared-looking key as A, read
it as B. Signed/object URLs that collide across tenants belong here.

**Policy/query disagreement.** Different endpoints apply different predicates to the same
data (a report vs. the UI, a search index vs. the record, a v1 vs. v2 API). Find the path
that returns rows the primary endpoint would filter.

**Blob and signed-reference overreach.** Object keys, version ids, shared links, or signed
URLs that permit operations beyond the issuing principal's access, or stay valid after the
ACL changes. Probe expiry, audience, tenant binding, and whether a link issued to A works
for B or after A's access is revoked.

## Derived-data and disclosure attack classes

**Search / cache / index ACL drift.** A record's ACL or lifecycle changes but a
searchable, cached, embedded, thumbnail, RSS, or preview copy is not invalidated. As A,
restrict or delete a record; as B (or anonymously), query search/cache/preview and see if
the old content still returns.

**Analytics / logs / diagnostics as alternate readers.** Private content surfacing in a
system with broader access — an analytics export, a shared dashboard, a diagnostic
endpoint. Confirm the data class and a realistic reader; operator-only content under
intended policy is not enough.

**Enumeration and aggregate oracles** (`identifier-enumeration`). Counts, filters,
ordering, unique-constraint errors, timing, or existence checks that disclose protected
object/account state. Require a concrete confidential predicate and an observable
distinction, not generic variance.

## Export, backup, restore, and migration attack classes

**Export / backup scope expansion.** An export, snapshot, report, or portability package
that includes other tenants, inaccessible fields, soft-deleted data, or history above the
requester's access. As low-privilege A, trigger the export and inspect whether it contains
more than A may read. Check per-item authorization after selection and authorization to
download the final artifact.

**Import / restore authority expansion.** Restore/import that bypasses owner/ACL/
validation, overwrites existing resources, or recreates records in a tenant A cannot
write. Craft an import as A that names B's tenant/ids and observe whether it lands.

**Migration default / ownership confusion** and **backup/replication boundary drift** —
backfill defaults, ID collisions, cross-region replicas, and restoration environments with
broader scope. These are largely internal → `needs_validation` with the exact
owner-observed check, unless a reachable endpoint exposes the mis-defaulted record.

## Deletion, revocation, and lifecycle attack classes

**Soft-delete / tombstone bypass.** A direct lookup, search, relation traversal, object
link, or restore that ignores the lifecycle predicate and returns/acts on a deleted record.
As A, delete a record, then reach it through every alternate route. Check whether a
soft-deleted identifier can be re-registered.

**Stale authorization / derived-copy use.** Membership removal, ACL update, consent
withdrawal, or role downgrade that does not invalidate sessions, caches, links, or jobs
that keep authorizing. Revoke B's access as A, then act as B and observe continued access.

**Retention / queued-work overrun** and **restore reintroduces invalid state** —
deletion that completes in the primary while a queued processor or a restore recreates the
data, or a backup restore that brings back revoked permissions. Mostly `needs_validation`
(internal queues/backups); confirm the reachable part (the stale record still served).

## Universal moves

- Pick one protected record and draw its reachable paths: primary read, list/count,
  search, cache, export, object link, delete, restore. Mark principal and tenant on each
  edge you can actually reach.
- Compare two dummy tenants through the same endpoints, then repeat after ACL change,
  deletion, and account switch. Never use real user data; stay within authorized dummy
  accounts.
- Start at the paths that commonly drop request-scoped identity: bulk/export, search,
  object links, and anything cached — these leak what the interactive endpoint protects.

## Validation rules (before writing ANY finding here)

1. Name the lower-trust principal, the protected data, the affected owner/tenant, the
   alternate copy or operation, and the transaction ids where B observes A's data or the
   stale record.
2. Cite the intended-protected path and the path that omits or disagrees with it; confirm
   no other reachable layer enforces the same condition.
3. Prove cross-scope access or stale lifecycle with two in-scope dummy tenants on a
   reproduced transaction. Stop at the minimum observed record.
4. For backup, replica, retention, or migration internals you cannot reach, classify
   `needs_validation` and state the owner-observed check.
5. Return `confirmed` only with complete reachable lineage and a concrete cross-boundary
   impact. Return `needs_validation` with the exact unresolved storage, ACL,
   invalidation, retention, or restore fact.
