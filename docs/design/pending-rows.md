# Pending Traffic rows (CQ-5)

A proxied request that has gone upstream and is not answered yet has a row.

## When

Scope: **every proxied HTTP/1 and HTTP/2 exchange of the operator proxy**, by
one mechanism, but only when it is slow. After the request hooks let a request
go, the proxy arms a mark for the exchange. It announces
`EngineEvent::ProxyPending` (the request as sent, no response)

- at once, when the request waited in a hook (held for intercept) for 50 ms or
  more: a forwarded held request has its row immediately;
- else after 300 ms without an end, so a fast exchange costs one insert as
  before and never shows a pending state.

Every end the proxy already reports (`ProxyExchange`, `ProxyError`) clears the
mark. An announced exchange whose task ends without one (client gone while the
answer streams, connection handler dropped) reports `ProxyError`
`client-gone`. Announce and end are sent under one lock: never out of order.
WebSocket upgrades, Recast, Ritual, Scanner, the managed browser's and the
Apprentice's listeners are unchanged (their forwarders drop the new event).

## Store

No schema change: `entries.outcome` is text and gains `pending` (an older hexe
reads it as `unknown`). The recorder inserts the row (`HistoryOutcome::Pending`,
`exchange_id` set) and keeps `exchange id → row id`. At the end it calls
`HistoryStore::complete(id, entry)`: one transaction, `WHERE outcome =
'pending'`; same id, uuid, comment and highlight; the derived columns are
written again; the new request and response blobs gain a reference, the old
request blob loses one (collected at zero); the FTS row is deleted and
inserted. A row deleted meanwhile stays deleted. Pending and end in one
unflushed batch become a single plain insert. On open, rows still `pending`
(quit or crash) become `failed` · `interrupted: hexe closed before the answer
arrived`.

## What each consumer sees

- `InsertObserver`s (Canary, hooks, graph): called **once per row, at its
  end**, with request and response (or none), exactly as for an ordinary
  insert. Never for the pending insert, so nothing is counted twice. A row
  interrupted by a quit is not observed.
- `for_each_message()` (Canary rescan) skips pending rows; their end reaches
  Canary through the observer. `exchanges()` (the world's paged reads)
  returns them flagged (`StoredExchange::pending`): a world rebuild or
  catch-up leaves such a row out and takes its id back out of the range it
  marks as covered, so the row is folded in once, at its end, through the
  observer like a live row (CQ-5 review).
- Events: `HistoryEvent::Pending(summary)` then `Completed(summary)`.
  The sitemap takes the row at the first (it is built in id order), counted
  as a request only: no status class, MIME, 404 or static count, so it is
  never a "no status" response; `Completed` asks for a rebuild, which counts
  it whole (QA-CQ4-6; the Map coalesces rebuilds). The recorder retries an
  end that meets a locked database like a batch; a shutdown reports no end
  (the row is closed as interrupted on the next open). The UI gets
  `HistoryAdded` (counted once) then `HistoryUpdated`, coalesced like every
  notice; a dropped one is healed by the existing resync requery.
- Traffic and Logger: status cell `wait` (`···` in the lens list's three
  cells; text, not colour); the row is replaced in place by id, selection
  and scroll untouched; with a filter on, the list is asked again (a row
  may match only now). Detail: `Waiting for the server` · `Only the request
  was recorded so far`, loaded again at the end. Target's Map has the path
  from the pending row; its contents list is updated like Traffic.
- Readers by id (findings evidence, exports, Apprentice digests, Go to id) see
  a row without a response, like a failed one, with outcome `pending`.
