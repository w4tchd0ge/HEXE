# Audit slice C — Checks (single & sequence), Send plans, Recast

Spec: `docs/hexe-spec.md` §6 (Checks: Single & Sequence; Send plans) and §8 (Recast).
Code audited read-only on branch `main`. Status ∈ {Implemented, Partial, Missing, Divergent}.
`UNVERIFIED` = no code found to confirm.

## Summary

- **No check engine exists.** The only artefacts for §6 are *reserved, metadata-only*
  plugin surfaces (`plugin::scanner::CheckMeta`, detector traits) with an explicit
  "there is no engine to drive them yet" comment; the scanner is deferred to Phase H.
  There is no `kind = single|sequence` model, no TOML check loader, no step/detect/
  capture/rewrite machinery, no send-plan type.
- **Recast is single-cast only** (the Repeater). It sends exactly one tab's request
  through `net::Client`. There is no tab binding, no bound-group sequence, no four
  send modes, no capture/rewrite (`{{csrf}}`) passing between tabs.
- **No shared send-plan primitive.** HTTP *sending of one request* is shared once
  (`net::Client::send`, consumed by both Recast and Ritual). But the spec's send-plan
  abstraction (`parallel`+`sync`, `repeat`+`rate`; modes `single` / `sequence.shared_conn`
  / `sequence.multi_conn` / `parallel.single_packet`) does not exist as a type or
  engine. Ritual's attack runner has adjacent-but-different volume controls
  (`concurrency`, `Delay`, `reuse_connections`); there is no synchronized
  single-packet/last-byte race anywhere in the tree.

## §6 — Checks: Single & Sequence

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Check model with `kind = "single" \| "sequence"` discriminator | §6 | **Missing** | `crates/hexe-core/src/plugin/scanner.rs:33` (`CheckMeta`) | `CheckMeta` is reserved registration *metadata* (id/name/class/default_enabled/api_version) only; module header (`scanner.rs:1-12`) states "The scanner engine is not built (Phase H)… there is no engine to drive them yet." No `kind` field, no single/sequence concept. |
| `single` = degenerate one-step sequence; one execution path | §6 | **Missing** | — | No check/sequence engine of any kind. **UNVERIFIED** that any shared execution path exists. |
| Any check TOML model / loader | §6 | **Missing** | — | No `[check]` TOML schema or deserializer found. Recipe TOML (`recipe/`, §7) exists but is payload-transform only, unrelated to checks. |
| Sequence: ordered steps | §6 | **Missing** | — | No `[[check.step]]` type. Ritual's `AttackPlan` (`ritual/attack.rs`: Sniper/Pitchfork/Cluster-bomb) orders *payload assignments across one request*, not multi-step request sequences. |
| Step `source = "insertion" \| "template"`; exactly one insertion step | §6 | **Missing** | `crates/hexe-core/src/insertion/` (insertion-point model, F1) | Insertion-point model exists and is shared with Ritual, but there is no step/source concept layered on it. |
| `detect.on` naming a step's response; matcher | §6 | **Missing** | `crates/hexe-core/src/plugin/scanner.rs` (`DetectorMeta`, `ContentDetector`/`TimingDetector`/`OobDetector` traits, `DetectorKind`) | Only reserved marker traits (no body). No matcher engine, no `detect.of`/signature/diff evaluation. (Ritual `grep.rs` flags responses but is display/result-row only — see capture row.) |
| Capture (`regex`/`json`/`header`) → later `{{name}}` | §6 | **Missing** (partial analog) | `crates/hexe-core/src/ritual/grep.rs:1-16` (`GrepExtract`, `ExtractRule`) | Ritual grep-extract pulls values from each attack response for *result-row display only* (capped lossy UTF-8); extracted values are **not** fed into any later request. No json/header capture modes; no variable binding. Closest existing code, but not the capture→rewrite mechanism. |
| `rewrite.point` using context taxonomy as addressing (`body.form.csrf`) | §6 | **Missing** | context taxonomy spec at `docs/hexe-spec.md:93`; insertion model `crates/hexe-core/src/insertion/` | No rewrite step; taxonomy-as-addressing for patching captured tokens not implemented. **UNVERIFIED** whether the context taxonomy itself is implemented beyond insertion points (out of slice scope). |
| Shared cookie jar across steps (opt-out) | §6 | **Missing** | — | No cross-request/cookie-jar session state in Recast or Ritual send paths. |
| Variable namespace `{{target.host}}` / `{{payload.raw}}` / `{{payload.transformed}}` / `{{capture}}` | §6 | **Missing** | Recast `template.rs` uses `{host}`/`{origin}` style placeholders for *tool/target naming*, not step variables | No `{{…}}` step-variable substitution engine. `payload.transformed` concept exists only as Ritual's `Processor` output (`ritual/process.rs`), not as a referenceable variable. |
| Required capture → `inconclusive` verdict | §6 | **Missing** | — | No verdict model (no check engine). |
| Calibration (`calibrate`, `control_samples`, `max_requests`) | §6 | **Missing** | — | No calibration/control-sample logic. |

## §6 — Send plans (the shared primitive, `[locked]`)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Send-plan type shared by Recast + scanner | §6 | **Missing** | base send shared at `crates/hexe-core/src/net/client.rs:253,337` (`Client::send`) | The *single-request* send is implemented once in `net::Client` and consumed by both `recast/engine.rs:21` and `ritual/runner.rs:56`. But there is **no `SendPlan`/send-mode abstraction** above it (grep across tree for `SendPlan`/`send_plan` = none). So base sending is shared; the spec's send-plan primitive is not. |
| Axis 1: `parallel` + `sync` (simultaneity) | §6 | **Missing** (partial) | `ritual/runner.rs:94` `AttackOptions.concurrency` (1..=`MAX_CONCURRENCY`), worker pool `runner.rs:16,1141` | Ritual runs N requests concurrently via a worker pool (volume parallelism), but workers start independently — **no `sync` barrier**, no simultaneity guarantee. Not the spec's `parallel`. |
| `sync = "single_packet" \| "last_byte"` (race sync) | §6 | **Missing** | — | No single-packet/last-byte synchronization anywhere (`grep single_packet\|last_byte` finds only an unrelated terminal decode local and test `Barrier`s). **DIVERGENT risk**: the headline race feature is absent. |
| Axis 2: `repeat` + `rate` (volume/throughput) | §6 | **Missing** (partial) | `ritual/runner.rs:77` `Delay` (`None`/`Fixed`/`Random{min,max}`) | `Delay` spaces request *starts* (a rate approximation), and payload-set size gives repeat-like volume. But there is no `repeat`/`rate` (req/sec) field pair on any shared plan; it is Ritual-internal attack config only. |
| Send mode `single` | §6 / §8 | **Implemented** (Recast) | `crates/hexe-core/src/recast/engine.rs:302` (`RecastEngine::send(set, tab)`) | Single-request cast of one tab works. This is the Repeater. |
| Send mode `sequence.shared_conn` | §6 / §8 | **Missing** | connection reuse exists: `ritual/runner.rs` `reuse_connections`, `net::Connection` (`client.rs:147`, `is_reusable` `:324`) | Keep-alive reuse exists at the connection layer, but there is no multi-step "sequence over one connection" send mode. |
| Send mode `sequence.multi_conn` | §6 / §8 | **Missing** | `net::Client::connect` (`client.rs:187`) can open fresh connections | Primitive exists; no sequence mode consuming it. |
| Send mode `parallel.single_packet` (race) | §6 / §8 | **Missing** | — | Not implemented (see `sync` row). |

## §8 — Recast

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Repeater-equivalent single cast | §8 | **Implemented** | `recast/mod.rs`, `recast/engine.rs:302` (`send`), `recast/tab.rs` (`RecastTab`, `TabOptions`, `SendSpec`), `recast/set.rs` (`RecastSet`); TUI `crates/hexe-tui/src/tools/recast/` | Full single-tab Repeater: editable request draft, per-tab target, send history + cursor, protocol/redirect/`Content-Length` options, curl import/export, smart paste. Sends one request via shared `net::Client`. |
| Bind multiple request tabs into a group | §8 | **Missing** | — | `grep -ni bind\|bound` over `recast/` and TUI recast = only unrelated hits (Ctrl+W keybind, TcpListener::bind in tests). No bound-group model. |
| Four send modes on Recast | §8 | **Missing** | — | Only `single` cast exists (above). No sequence.shared_conn / sequence.multi_conn / parallel.single_packet selector in core or TUI. |
| Capture/rewrite passing `{{csrf}}` between bound tabs (= sequence step engine minus payloads/detect) | §8 | **Missing** | — | The shared step engine the spec says Recast and the scanner both consume ("Binding is implemented once") **does not exist**; neither consumer has it. |
| Race / parallel from Recast | §8 | **Missing** | — | No race send from Recast. |

## Cross-cutting divergences / flags

- **DIVERGENT (architecture intent vs. reality):** Spec §2 Decision 2 and §6/§8 lock a
  *single shared step/send primitive* ("Binding is implemented once; Recast and the
  scanner both consume it"). In code, the only shared thing is `net::Client`'s
  single-request send; the step engine and send-plan abstraction are unbuilt, so the
  "implemented once, consumed twice" design is not yet realized. This is consistent
  with the scanner being Phase H / post-launch (see `plugin/scanner.rs` header and
  `docs/design/scanner.md`), i.e. **planned-not-built**, not a contradiction — but any
  roadmap must note that Recast's binding/sequence modes are gated on building this
  shared engine, which does not exist today.
- **Single-packet race (the primary "reason to switch" race feature)** is entirely
  absent from the tree — no sync barrier, no last-byte hold. Flag for roadmap priority.
- Ritual's `concurrency`/`Delay`/`reuse_connections` are the nearest existing volume/
  parallelism knobs but live inside the attack runner, not a reusable send plan; if the
  shared primitive is built later, these should likely be refactored onto it to avoid a
  second send path (currently Ritual and Recast each drive `net::Client` directly).
