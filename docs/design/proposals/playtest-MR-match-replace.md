# Proposal MR: match and replace on proxied traffic

Status: awaiting decision. Playtest item MR (`docs/playtest-2026-12.md`), top priority (user,
2026-12-15). Written against local `main` at `a09595eb5`. Docs only; nothing here was run.

## 1. The ask

> "Add a match&replace feature in proxy settings where the user can create rules that change the
> request that is being sent."

What prompted it was gzip: the user wanted `Accept-Encoding` gone so bodies arrive readable.

## 2. Today

- **Pre-send hooks exist, but not on the proxy.** `crates/hexe-core/src/hooks/` reads
  `hooks.toml` (global next to `config.toml`, project in the project directory), runs them in file
  order (global first) and offers `set_header`, `remove_header` and `replace` (regex over the whole
  request, `$1`/`${name}`, `fix_length`, 4 KiB patterns, no empty match, 1 MiB growth cap).
  `docs/CONFIG.md:438` says proxied traffic gets **no** pre-send hook ("match and replace on the
  proxy is a later item"); the module header already names it as a future `HookAction`.
- **Proxy chain** (`crates/hexe-tui/src/engine/mod.rs` ~2016): `ScopeHooks` wraps the
  `InterceptController`; both implement `ProxyHooks::on_request`. The connection's target is fixed
  by the `CONNECT` or the absolute-form line, so editing `Host` never changes where bytes go.
- **History keeps only the sent request.** `ProxyExchange.request` is "as forwarded (after
  hooks)". The WebSocket table already has an `original` column for edited messages; HTTP rows
  have none.
- `HttpHandler::on_request` of plugins (`plugin/registry.rs:914`) exists but is called only from
  tests.
- `docs/design/managed-browser.md:214` and `CONFIG.md:1858` already say HEXE's browser traffic
  meets "intercept, match-and-replace" like the main listener. This design keeps that true.

## 3. Options

| | Model | For | Against |
|---|---|---|---|
| **A** | Proxy rules are pre-send hooks in `hooks.toml` with `tools = ["proxy"]`; Settings › Proxy is an editor over them | one rule model, one file, one order, already tested regex caps; Recast and Scanner can share a rule | `hooks.toml` gains a few keys |
| B | A separate `[[proxy.match_replace]]` table in `config.toml` | self-contained | a second rule engine and syntax for the same job |

**Recommendation: A.** The hook syntax fits; this proposal only adds targets and a literal mode.

## 4. Design

### 4.1 Rule model (additions to `[[hook]] on = "pre-send"`)

```toml
[[hook]]
id = "no-gzip"                 # shipped, enabled = false
name = "Remove Accept-Encoding"
on = "pre-send"
enabled = false
tools = ["proxy"]
remove_header = "Accept-Encoding"

[[hook]]
id = "swap-role"
on = "pre-send"
tools = ["proxy"]
in_scope = true                # new: only requests in the project scope
replace = { in = "body", pattern = "\"role\":\"user\"", with = "\"role\":\"admin\"",
            literal = true, fix_length = true }
```

- New keys: `name` (display), `in_scope` (default false), and on `replace`: `in = "request" |
  "first-line" | "headers" | "body"` (default `request`, today's meaning) and `literal` (default
  false: regex). Existing `set_header` / `remove_header` cover header add, set, remove.
- **Proxy opt-in:** a hook applies to proxied traffic only when its `tools` names `proxy`
  explicitly. Existing hooks without `tools` keep not touching the proxy (no silent change).
- Order: file order, global then project, each sees the previous result (unchanged).

### 4.2 Where rules run

`on_request` order: **rules → scope → intercept hold → (later) plugin `on_request` → upstream.**

- Before the hold, so the intercept view shows the rewritten request, with a line
  `rule no-gzip applied · {traffic.show_original}`; what the user then edits is what is sent.
- Scope sees the rewritten request, as the Scanner's hooks do; the host cannot change (§2).
- Plugin `HttpHandler::on_request` wiring is **out of phase 1**; when wired it runs after the
  rules, so a plugin sees what will go out.
- HTTP/2: rules act on the HTTP/1-form message the proxy already builds per stream and converted
  back, as intercept edits are. WebSocket messages: not in this proposal (phase 3).

### 4.3 Bodies and framing

- `fix_length = true` (the UI's default for body rules) rewrites `Content-Length` after a body
  change. Without it, `framing_is_ambiguous` applies as for any hook edit (relayed, then closed).
- A body rule is **skipped and counted** (never applied to wrong bytes) when the body is chunked,
  has a non-identity `Content-Encoding`, or was streamed past the in-memory limit
  (`request_truncated`). The skip reason shows on the row (`rule swap-role skipped · chunked`).
- Safety: Rust `regex` (linear time), patterns ≤ 4 KiB, size-limited compile, no empty match,
  growth ≤ 1 MiB per request, at most 256 proxy rules. A failing expansion is a skip, never a
  panic; hostile bytes are only ever haystacks.

### 4.4 History (rule 2: raw bytes stay authoritative)

- `ProxyExchange` gains `request_original: Option<HttpMessage>` (set only when a rule changed the
  request) and `rewritten_by: Vec<String>` (rule ids). History stores both byte buffers (a nullable
  `original` blob, as WebSocket rows do) and the ids.
- Traffic marks the row `⇄` with `rewritten by no-gzip`; `traffic.show_original` flips the request
  pane between **sent** (default) and **received from the client**. Send to Recast/Ritual takes
  the sent bytes. The filter language gets `rewritten:` (E9 field, phase 2).

### 4.5 UI: Settings › Proxy › Match and replace

One row per rule: on/off, id, name or a short `match → replace`, file (global/project), target,
`ⓢ` when in scope only; under it `[ Add rule ]`, `[ Pause all ]` and `3 rules · 1 on · 12 rewritten`.
Ordered list editor (`docs/ux/settings.md` §4.7: `alt+up`/`alt+down` move) and a rule form
dialog (name, target, match, literal/regex, replacement, `fix_length`, in scope only, file).
Writes go through the Settings write pipeline (`toml_edit`, comments kept). A header chip
`M&R n` (warn colour) shows while any proxy rule is on, so the tester knows traffic is altered.
Phase 2 adds **Test rule**: run the rule on the selected Traffic row and show before/after.

Actions (no chords; `docs/ux/keybindings.md` §3.11): `proxy.rules.open`, `proxy.rule.add`,
`proxy.rule.edit`, `proxy.rule.toggle`, `proxy.rule.delete`, `proxy.rules.pause_all`,
`traffic.show_original`, phase 2 `proxy.rule.test`.

### 4.6 Tree schema sketch

`Section proxy.match_replace` › `List rules` › `TreeItem rule:<origin>:<id>` (state: enabled,
origin, target, skipped count; actions toggle, edit, delete, move_up, move_down) · `Button add` ·
`Button pause_all` · `Status counts`. `Dialog rule_edit` › `Field` per key. Traffic detail:
`Toggle request_view` (sent / original). Rule text is the user's (trusted); match previews from
traffic are untrusted. **No rule action is on the agent surface** (rule 10: it changes what is
sent); the list is readable.

## 5. Out of scope
Response rules (phase 2 if decided), WebSocket rules, Ritual pre-send, rules that change the
connection target, decompress-rewrite-recompress of bodies, re-chunking.

## 6. Plan

| Phase | Content | Size |
|---|---|---|
| 1 | Request rules: headers and body, literal and regex, `in_scope`, `tools = ["proxy"]` opt-in, run before intercept, `fix_length`, skip rules; history original + sent with mark and `traffic.show_original`; Settings › Proxy list + form; `M&R` chip; shipped `no-gzip` rule off; `CONFIG.md:438` row updated to "yes, as `proxy`"; proxy integration tests (h1, h2, chunked skip, CL fix, hostile regex input proptest) | M |
| 2 | Test rule on a Traffic row; response rules (if decided); `first-line` UI; `rewritten:` filter term | S–M |
| 3 | WebSocket message rules; plugin `on_request` wiring after rules; Ritual pre-send | M |

## 7. Decisions for the user

1. Rules run before the intercept hold, so a held request already shows the rewrite?
   **Recommended: yes.**
2. Response rules as well? **Recommended: later** (phase 2).
3. Which file do new rules from Settings go to by default? **Recommended: project.**
4. Fix `Content-Length` automatically after a body rewrite? **Recommended: yes.**
5. Should existing hooks without a `tools` list start applying to proxied traffic?
   **Recommended: no** (only hooks that name `proxy`).
6. Show an `M&R n` header chip while any proxy rule is on? **Recommended: yes.**

## Review fixes (user 2026-12-15/16, `playtest/mr-review-fixes`)

An independent review of phase 1 found, and this branch fixed: (1) a
project's `hooks.toml` proxy rules applied on open with no trust gate; they
now wait for machine-local consent (`hexe_core::project::consent`, the
PT-L3.0 pattern, `docs/ux/settings.md` §19.11); (2) on a streamed request a
rule could change `Content-Length` / `Transfer-Encoding` while the body kept
the client's framing; such a rule is now skipped and the proxy refuses any
rewrite that changes a streamed request's framing; (3) `in = "request"`
regexes ran over chunk-size lines and compressed bytes; they now search the
head only there, and every proxy rule fixes `Content-Length` after a body
change (§4.3 decision 4); (4) the Settings test's line diff was quadratic on
the UI thread; it is linear; (5) the rules now share a 512 MiB per-request
work cap and header rules no longer copy the body. QA-3020..QA-3027.

## Tutorial checklist
- Main tutorial:  none
- First visit:    Settings › Proxy › Match and replace: the shipped `no-gzip` rule, toggle it on
- Live tip:       first rewrite → "Rule <id> changed this request · {traffic.show_original} shows what the browser sent"
- Practice:       none
- Last card/help: proxy.rules.open — opens the match and replace rules (never a hard-coded key)
- Data and test:  the tip and first-visit step are in the tutorial data and the tutorial test passes (owed until built)
