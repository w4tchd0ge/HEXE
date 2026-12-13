# SC7 baseline — detectors and plugin matchers, tests first, core pass (2026-12-07)

Phase 2, pass 1 of 2 (`hexe-core` only) of milestone SC7 (plan
`docs/design/scanner-checks-plan.md` §3 SC7, §8 "SC7 detectors"; ideas §7).
Run against the SC7 compile stubs on `feat/scanner-sc7` (SC6 tip `bf16ac34d`),
before any detector or check exists. The TUI reveal / Ritual wiring tests are
pass 2.

`cargo test -p hexe-core --no-fail-fast`: every binary passes except the two
SC7 ones. `--test sc7_detectors`: **15 pass, 24 fail**; `--test scanner_gt`:
**1242 pass, 112 fail** (all SC7: the filter `sc7` gives the same 112). Every
failure is `unknown check`, `no point … (SC7 detector not built?)` / `no
insertion point`, `unknown matcher type plugin:…` (the stub loader) or the
QA-2802 merge order. No `HARNESS ERROR`.

Passes already (pinned, not new behaviour): every lookalike test, every
hostile-input test (the stubs find nothing, so they hold trivially until the
detectors exist), `xml_entities_are_never_expanded`, the detector ids /
API version, out-of-bounds plugin points skipped, a plugin matcher refused by
the plain loader, the catalogue tests.

## Stubs (compile only; each says "SC7 compile stub")

- `insertion::Encoding::Chain(Box<ChainEncoding>)` and `ChainEncoding { inner,
  start, end, inner_encoding, layers: transmuter::Chain }` +
  `ChainEncoding::inner_value()`. Stub: `apply` returns the payload as is,
  `inner_value` is empty; `scanner::derive::decode_value` passes it through.
- `plugin::{NestedEncodingDetector, JwtDetector, XmlDetector, GraphqlDetector,
  MultipartMetaDetector}` (ids `builtin.nested-encoding`, `builtin.jwt`,
  `builtin.xml`, `builtin.graphql`, `builtin.multipart-meta`): find nothing.
- `plugin::register_builtin_detectors(&PluginRegistry)` — registers
  `BuiltinInsertionDetector` and the five under plugin id `builtin`, returns
  the six handles.
- `PluginRegistry::discover_all_points(req, opts) -> DetectedPoints { points,
  layered }`. Stub: `points` = `discover_insertion_points`, `layered` empty.
- `plugin::{MAX_DETECTED_POINTS = 256, MAX_NESTED_DEPTH = 3}`.
- `scanner::Check::from_toml_with_plugins(bytes, payloads, recipes,
  &PluginRegistry)`. Stub: ignores the registry (so `plugin:<id>` is today's
  "unknown matcher type", unpositioned).

Harness: `fixture::find_point` takes `^<label>[#<name>]` (a point the
built-in detectors find through the registry, ordinary or layered); SC7
budgets; catalogue test and scorecard section "Detector checks (SC7)".

## Tests

| Area | File | Tests |
|---|---|---|
| (a) detectors | `tests/sc7_detectors.rs` | nested (cookie base64 JSON, URL-encoded JSON param, base64 form, two levels, depth cap, lookalikes, JWT not a blob, hostile, non-UTF-8 round trip, byte-exact re-encoding); JWT (cookie, Bearer, placement keeps header + signature, lookalikes incl. JWE / `1.2.3` / domain, hostile); XML (text + attr points, placement escapes, prolog position, SOAP / `+xml` / `text/xml`, lookalikes, hostile, entities never expanded); GraphQL (argument literals, GraphQL-then-JSON escaping, `application/graphql` and `?query=`, variables are not literals, lookalikes, hostile); multipart (filename + type points, placement never adds a header line, lookalikes, hostile) |
| (c) merge | `tests/sc7_detectors.rs` | ids + API version, handles drop every point, `points` = `discover_insertion_points`, only chain points are layered, an overlapping plain plugin point is dropped (not promoted), a fitting plugin point and a plugin layered point are kept, a panicking detector is contained (built-ins still run), out-of-bounds / inverted points skipped |
| (b) plugin matcher | `scanner_gt/sc7_plugin.rs` | loads when registered; unknown id / empty id / unloaded → positioned error at the `type` line; decides the run (fires / `NotMatched`); a panicking matcher → `Inconclusive` + plugin disabled + fault; unloaded after load → `Inconclusive`; mixes with built-in members |
| (d) checks | `scanner_gt/checks/sc7.rs` | per check TP / twin / traps / variants + T5 / T6 / T9 (cancel, huge, endless); `sc7_check_classes_and_caps`, `sc7_checks_are_offered_where_they_apply`, `jwt_probes_keep_the_signature`, `jwt_checks_send_one_request_without_the_token`, `xml_probe_names_only_the_oracle_label` |
| nested acceptance | `scanner_gt/checks/sc7.rs` | `reflected-input`, `error-dialect-sql`, `error-dialect-xml` fire at `prefs>lang` inside `cookie=base64(json)`; quiet twins; probes keep the carrier well-formed (siblings intact) |

## Defaults chosen (for review)

1. **Layered points.** Nested-encoding, JWT and GraphQL-argument points carry
   an `Encoding::Chain` whose span is the whole *carrier* value it rebuilds.
   They overlap ordinary points, so the registry returns them in a separate
   `DetectedPoints::layered` list (each valid on its own, like SC4's
   structural points). The rule is the encoding: a chain point is layered, a
   plain point that overlaps is dropped as before (rule 7). XML and multipart
   metadata points do not overlap anything and stay in `points`.
2. **Nested point context and name.** A nested point keeps the carrier's
   context (`cookie.value`, `param.value`), so exactly the checks offered at
   the carrier run inside it. Name: `<carrier>><inner>` (`prefs>lang`,
   `c>inner>x`). Consequence: the nested acceptance needs `reflected-input`
   offered at `cookie.value` (today it is not) — either add the context or
   offer it at nested points only; the implementer picks, QA reviews.
3. **Nested lookalikes.** Only an object or array (JSON) or a `k=v&…` form
   counts as a blob; base64 of text, a number, a JSON string scalar, binary,
   or an id that merely decodes, gets no inner point. A JWT is the JWT
   detector's, never a nested blob.
4. **Depth cap** `MAX_NESTED_DEPTH = 3` (at most three `>` in a name); every
   detector emits at most `MAX_DETECTED_POINTS = 256` points per request; a
   hostile input finishes within 5 s per detector (debug build).
5. **JWT points.** Payload claims named by claim key (`sub`, `exp`), header
   parameters `header.<key>` (`header.alg`), context `jwt.claim`. Found in
   any cookie and in `Authorization: Bearer`. Placement re-encodes the
   claims segment base64url without padding (as the token had it) and keeps
   the header and signature segments byte for byte. A JWE (5 parts) and
   non-JSON segments are not tokens.
6. **XML points.** `body.xml.text` named by element (`item`),
   `body.xml.attr` named `<element>@<attr>` (`order@id`), and one empty
   `body.xml.prolog` point (`prolog`) between the XML declaration and the
   root element (body start without a declaration). XML content types
   (`*/xml`, `*+xml`) only; HTML, JSON, form and plain text are not XML.
   Placement escapes for the place (the parsed text / attribute equals the
   payload). Entities are never expanded.
7. **GraphQL points.** `graphql.field` points on argument literals named
   `<field>.<arg>` (`user.id`, `orders.status`), in a JSON `query` member,
   `?query=` and an `application/graphql` body. Variables (`$id`) are not
   literals. A string literal is GraphQL-escaped, then JSON-escaped.
8. **Multipart metadata.** `body.multipart.filename` and
   `body.multipart.type` (no new `Context` variant required; the label is what
   is tested), named by the part's `name`. Placement can never add a part
   header line (CR/LF neutralised). A form field or a part *body* mentioning a
   filename is no point.
9. **Plugin matcher.** `type = "plugin:<id>"` loads through
   `Check::from_toml_with_plugins` only when `<id>` is registered and its
   plugin enabled; otherwise a load error that names `plugin:<id>` and the
   `type` line (`line N`). The check evaluates through the registry at run
   time (contained): a panic, or a matcher unloaded after load, ends
   `Inconclusive`. "Unloading removes the check from the dropdown" is pass 2
   (TUI).
10. **JWT checks.** `jwt-signature-not-verified` (high · firm) at any
    `jwt.claim`, `jwt-expired-accepted` (medium · firm) at `jwt.claim.exp`;
    budget 4 + 1 = **5** (the request without the token, plan §8 trap). The
    precondition: that request answers 401, else not applicable. Probes never
    re-sign or drop the signature. A server that verifies signatures but
    ignores `exp` is **not claimed** by `jwt-expired-accepted` (the moved
    `exp` breaks the signature): expected quiet (plan Q7).
11. **`xml-external-resolution`** (high · certain) at `body.xml.prolog`
    only, `callback` only, budget **3**, must state `oast_wait_secs` (the
    harness patches it to 1 s). Its probe names only the Oracle label (no
    `file:`, no local path). Twin and the echo trap: no issue (a miss is
    inconclusive).
12. **GraphQL checks are document checks**, offered at the document's
    carrier (`body.json.value.query`, `param.query`) and never at a
    `graphql.field`: `graphql-introspection-enabled` (info · certain, budget
    **1**: no baseline, so its signature must be structural, e.g.
    `"__schema":{`), `graphql-field-suggestions` (info · certain, budget
    **2**; a "Did you mean" help text on every page is a trap, so the
    baseline counts), `graphql-alias-batching` (low · firm, **intrusive**,
    budget **3**). The fixture treats any field name starting with `hexe` as
    unknown and answers every `alias: field(` it sees.
13. **Upload checks** (both **intrusive**, budget **4**):
    `upload-filename-reflection` (low · firm) at `body.multipart.filename`,
    `upload-type-trust` (info · tentative) at `body.multipart.type`. The
    `encoded` trap is N/A for the filename check (an alphanumeric marker is
    unchanged by encoding, as for `reflected-input`).
14. **Plan §8 open point Q8 (multipart scope):** kept, with both checks
    intrusive; re-ask the user at the SC7 close.
15. **Merge priority (QA-2802).** On an overlap in `points` the built-in
    detector's point wins whatever the span order; today the merge is
    greedy by span start, so a plugin span that starts earlier (or covers
    the whole request) hides built-in points.

## Deferred: the JWT checks (decided 2026-12-12)

`jwt-signature-not-verified` and `jwt-expired-accepted` (default 10) are
**dropped from SC7 and owed**. The coordinator recommended this and the
user said "go on"; it is plan §29. The JWT *point detector* ships, and its
tests stay live. The two checks were never designed or built in this pass,
and their 27 tests can only fail until they are. They stay in the tree,
`#[ignore = "deferred: JWT checks not built in SC7 (plan §29)"]`:
- per check: 7 fixture tests and 5 standard tests (T5, T6, three T9)
- `jwt_checks_are_offered_at_claims`
- `jwt_checks_send_one_request_without_the_token`
- `jwt_probes_keep_the_signature`

`SC7_CHECKS` lists the six built checks, so `sc7_check_classes_and_caps`
(the 28th failure, which now passes),
the offer test and the catalogue test hold all six. The two JWT checks
move to `SC7_DEFERRED`, which the scorecard prints as deferred, never as
false negatives. Their fixtures stay catalogued for when the checks are
built: re-adding them is moving the two ids back and dropping the ignores.

## Not covered here (pass 2, `hexe-tui`)

The reveal and Ritual Auto use `discover_all_points` (a plugin detector's
point appears in both; an invalid Rhai label is skipped; a panicking
detector is contained); unloading a plugin removes a `plugin:<id>` check from
the dropdown; the layered points in the reveal strip.
