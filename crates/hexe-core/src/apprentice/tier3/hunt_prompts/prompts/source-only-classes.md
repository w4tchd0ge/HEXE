# Source-only classes: what DAST can observe (and what it cannot)

Ported and *demoted* from `security-audit-skill`'s source-and-sandbox companions —
`MEMORY-SAFETY-AND-BINARY.md`, `SUPPLY-CHAIN-AND-RELEASE.md`, `CLOUD-AND-DEPLOYMENT.md`,
and `DESKTOP-MOBILE-AND-LOCAL-IPC.md`. Read `_core-discipline.md` first.

These classes are **mostly out of reach for a black-box DAST harness**. The source skill
finds them by reading code, lockfiles, CI config, IaC, and binaries, and by crashing
targets in an unshare sandbox — HEXE has none of that; it sends and matches traffic. The
purpose of this file is to **keep the coverage ledger honest**: it names the thin slice a
network probe *can* observe (almost always as `needs_validation`), and it explicitly marks
the rest **out of scope for DAST**, deferred to a source review, so Recon does not plant
coverage cells the harness can never fill and a run never implies it checked them.

> Rule for this whole file: a black-box observation here is a **lead**, not a finding.
> Externally-inferred version → CVE, a leaked cloud detail, a deep-link that a browser
> would honor — each is `needs_validation` naming the source/owner check that resolves it,
> unless you observe a concrete boundary result over HTTP (then it belongs in the matching
> web-reachable cell, not here).

## Memory-safety and binary targets → mostly out of scope

Buffer overflows, use-after-free, integer/ABI issues, JIT and parser memory bugs are
found by compiling, fuzzing, and crashing the binary in a sandbox. A DAST probe does not
get there. **Out of scope for the harness; defer to source/fuzzing review.**

What a probe *can* note, as `needs_validation` leads only:
- A server/framework **version banner** (`Server`, `X-Powered-By`, error fingerprints)
  that maps to a **known CVE** in a native component. This is an *inference*, never a
  confirmation — you have not reached the bug. Record the component, version evidence
  (transaction id), the CVE, and "owner to confirm version and patch level".
- A malformed input (`boundary-input`) that yields a **500 + stack trace** is an
  error-handling/disclosure finding (`obvious-exposures.md`), **not** a memory-safety
  finding — do not infer a crashable overflow from an error, and never try to crash a
  live host (`resource-and-availability.md`).

## Supply-chain and release targets → out of scope

Dependency resolution, lockfile integrity, CI/release/signing/promotion, update channels,
and plugin/extension trust are repo- and pipeline-shaped. **Out of scope for the harness;
defer to source/CI review.**

Thin DAST slivers, as `needs_validation` leads:
- **Served client dependencies** with versions readable in JS bundles or source maps that
  map to a known client-side CVE (e.g. an old jQuery/Angular). Record the evidence; the
  exploit path, if any, belongs in `client-side.md`.
- **Subresource integrity / third-party script** loaded without SRI from a host you can
  observe — a lead about the *target's* trust in an external origin, confirmed only by the
  deployment.
- **Exposed build/release artifacts** (source maps, `/.git`, CI config files served) are
  `obvious-exposures.md` findings, not supply-chain confirmations.

## Cloud and deployment targets → mostly out of scope

IAM policy, IaC, container/Kubernetes config, service mesh, and provider event wiring are
read from cloud config and manifests. **Out of scope for the harness; defer to
cloud/config review.**

What a probe *can* reach — and where it belongs:
- **Cloud metadata SSRF** (`169.254.169.254`, GCP/Azure metadata). This is reached via an
  SSRF primitive and is a **real, confirmable** finding — but it is driven and recorded in
  `injection.md` (the SSRF move), pointed **only at in-scope targets**; the internal reach
  to a metadata endpoint you are not authorized to hit stays `needs_validation`.
- **Ingress/route misconfig** observable as a reachable internal path, a wrong
  `Host`-routing behavior, or a missing auth on an admin route — those are
  `web-protocol-and-auth.md` / `obvious-exposures.md` findings.
- **Leaked provider detail** (a bucket URL, an internal hostname, a region/account id in a
  response or error) is an information-disclosure lead → `needs_validation` with the
  owner-side check.

## Desktop, mobile, and local-IPC targets → out of scope

Native apps, deep links, webview bridges, exported components, privileged helpers, local
daemons, and Unix-socket/XPC/Binder/D-Bus IPC are reached by instrumenting the device, not
over the network. **Out of scope for the harness; defer to a device/source review.**

The only network-adjacent slivers:
- A **webview** that loads target web content is audited as web/client-side — its
  server-side and DOM behavior go to `web-protocol-and-auth.md` / `client-side.md`. The
  **native bridge** (what JS can call into the app) is out of scope.
- A **deep-link / universal-link** endpoint whose *server* side you can reach (an
  association file like `/.well-known/apple-app-site-association` or
  `/.well-known/assetlinks.json`, an OAuth redirect to a custom scheme) is observable; the
  app-side handling of the link is `needs_validation` / device review.

## How Recon and the ledger should treat this file

- **Do not plant a coverage cell** for memory-safety, supply-chain, cloud-config, or
  local-IPC as if a Hunt agent could fill it. If such a surface matters for the
  engagement, record it as an **out-of-scope-for-DAST** ledger entry with "defer to source
  review" — never as `covered`, and never as an empty cell that reads as a gap the harness
  failed to reach.
- **Promote** the genuine black-box slivers (version→CVE leads, served-dependency CVEs,
  cloud-metadata SSRF, deep-link association files, leaked provider details) into the
  matching web-reachable cell or a `needs_validation` lead with its owner-side check.
- A run's final coverage statement **says plainly** that these classes are outside DAST's
  reach, so no reader mistakes "the harness ran" for "these were checked".

## Validation rules (before writing ANY lead here)

1. State it as a lead: the external evidence (transaction id), the inference, and the
   exact source-or-owner check that would confirm it. Never present an inference as a
   confirmed finding.
2. If you actually observed a boundary result over HTTP (an SSRF that fetched your
   in-scope collector, a served-dependency XSS), move it to the proper web-reachable cell
   and confirm it there — it does not belong in this file.
3. Default verdict here is `needs_validation`. The only `confirmed` findings that touch
   these domains are the ones a web-reachable cell proves (SSRF, disclosure, an exposed
   artifact) and records elsewhere.
4. Keep the ledger honest: mark the untestable remainder out-of-scope-for-DAST with the
   deferral, not covered.
