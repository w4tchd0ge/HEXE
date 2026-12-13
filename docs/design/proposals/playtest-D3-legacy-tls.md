# Proposal D3: servers that only speak TLS 1.0, TLS 1.1 or SSLv3

Status: approved 2026-12-13 (user: all as recommended). Playtest item D3 and question Q6 (`docs/playtest-2026-12.md`).
Written against local `main` at `9c8ea63c0`. Facts about OpenSSL builds marked **V** are to be
verified before building.

## 1. The ask

Connect to servers that only speak old TLS versions. Triage: "Ship the clear warning now and bring a
proposal for real support of old versions (it needs a second TLS library, most likely OpenSSL)". The
warning has shipped.

## 2. Today

- `crates/hexe-core/src/net/tls.rs`: rustls 0.23, `ring` provider,
  `with_safe_default_protocol_versions()` = TLS 1.2 and 1.3, modern suites. rustls has no TLS
  1.0/1.1/SSLv3 code at all; this cannot be switched on.
- `crates/hexe-core/src/net/client.rs:391-494`: two client configs (h1, h2+h1) and one
  `TlsConnector::connect`. Recast, Ritual, the scanner, the proxy's upstream side, HEXE's browser
  listener and Apprentice sends all go through this `net::Client`.
- `crates/hexe-core/src/net/tls_words.rs` classifies handshake failures; "old protocol" is named.
- `Cargo.lock` holds no other TLS stack. `deny.toml` allows permissive licences and checks the
  default feature set (`all-features = false`).

## 3. Decisions this touches

- "Upstream TLS roots: `webpki-roots` (+ configurable extra roots), `ring` provider everywhere — no
  aws-lc." **Kept for the default build.** The proposal adds a second stack only behind a feature
  that is off by default.
- The pure-Rust preference stated across the decisions list (no C zstd, no libdbus/openssl for the
  keychain, no vendored C for scripting). **This proposal asks for an exception**, opt-in at build
  time.
- MSRV 1.88: not affected (the `openssl` crates build on far older compilers).

## 4. Options

| | A. Never | B. Feature `legacy-tls`, in-process OpenSSL | C. Separate helper binary |
|---|---|---|---|
| What | keep the warning; tell the user to put a TLS-terminating tool in front | `openssl` + `tokio-openssl` as optional deps of `hexe-core`; a second connector | a small `hexe-legacy-tls` binary is the only thing linking OpenSSL; HEXE gets a plaintext stream over a socket pair |
| Default build | unchanged | unchanged | unchanged |
| Cost | none | C toolchain (+ perl, make when vendored), about 3–4 MB, `unsafe` FFI in the process that holds the project, an OpenSSL advisory stream to follow | all of B plus process plumbing, a second artifact to ship |
| Gain | none | works everywhere `net::Client` is used | old-protocol parsing sits outside the main process and can be rlimit-caged like the render workers |

**System vs vendored OpenSSL (for B and C):**

- **System** (`openssl-sys` finds the distribution's library): simple build, the distribution
  patches it. But distributions build OpenSSL 3 without SSLv3 and without the weak cipher suites
  (RC4, export, single DES), and some set a minimum protocol in the system config (**V**). TLS
  1.0/1.1 work when HEXE's own context sets security level 0 and the minimum version (**V**). So:
  TLS 1.0/1.1 with CBC/3DES-era suites yes, SSLv3 and RC4 no.
- **Vendored** (`openssl-src`, built from source with `enable-ssl3`, `enable-ssl3-method`,
  `enable-weak-ssl-ciphers`): everything the ask names, the same on every machine. HEXE then owns
  the version bump for every OpenSSL advisory, and the build needs perl and make. Whether
  `openssl-src` exposes these switches as features or needs a patched build script is **V**.
- Licence: OpenSSL 3 is Apache-2.0; `openssl` is Apache-2.0, `openssl-sys` and `tokio-openssl` MIT
  or MIT/Apache. All inside `deny.toml`'s allow list.

## 5. Recommendation: B, vendored, off by default, per-host allow-list

A pentest tool meets old gear exactly where it matters (appliances, embedded admin pages). "Never"
leaves the user with a second tool for those hosts and no history rows. C is safer but doubles the
work; B's risk is bounded by the allow-list below. If the user prefers the stricter process split, C
can reuse all of 5.1–5.3.

### 5.1 How it plugs in

- New module `net/legacy_tls.rs` behind `#[cfg(feature = "legacy-tls")]` (`hexe-tui` forwards the
  feature, as with `render-chromium`). It builds an `SslConnector` with minimum version SSLv3 or TLS
  1.0, maximum TLS 1.1, cipher string `ALL:@SECLEVEL=0`, and returns a stream.
- `net::Client`'s connection stream becomes an enum over the rustls stream and the legacy stream.
  Everything above it (HTTP/1 codec, race priming, timings, keep-alive) is unchanged.
- **HTTP/2 is never offered on the legacy path** (h2 requires TLS 1.2). ALPN is omitted; the
  connection is HTTP/1.1.
- Certificate checking follows the existing `UpstreamTls` setting. With verification on, the same
  roots (`webpki-roots` + extra roots) are loaded into the OpenSSL store; old servers with MD5/SHA-1
  or 1024-bit certificates then fail as "bad certificate" through the same `tls_words` classes, and
  the user decides per host as today.

### 5.2 When it is used: never by itself

- Order per connection: rustls first, always. Only when the failure class is "server only speaks an
  old protocol / no shared cipher" **and** the host is on the project's allow-list does the client
  open a **new** TCP connection with the legacy connector. No silent downgrade for any other host.
- Allow-list, per project (an engagement fact, not a machine fact): `project.toml` `[settings.tls]
  legacy_hosts = ["old-admin.example:8443", "10.0.3.7:443"]`.
- No global "allow legacy everywhere" switch. A wildcard entry is refused.
- Scope still decides whether anything is sent at all; the allow-list only picks the connector.

### 5.3 UI

Failure, build without the feature (ships today, wording kept): `old-admin.example only speaks TLS
1.0 · this build cannot connect to it`, plus one new clause: `· build with the legacy-tls feature`.

Failure, build with the feature, host not on the list:

```
┌ Allow legacy TLS for this host? ───────────────────────┐
│ old-admin.example:8443 only speaks TLS 1.0.             │
│ HEXE can connect with an old, weak protocol version.    │
│ Traffic to this host can be read and changed by anyone  │
│ on the path. Applies to this project only.              │
│ [ Allow for this host ]   [ Cancel ]                    │
└─────────────────────────────────────────────────────────┘
```

- Actions (no chords chosen): `tls.allow_legacy_host`, `tls.remove_legacy_host`; the list is
  editable in Settings › Network › Legacy TLS hosts (project).
- Every exchange sent this way carries `TLS 1.0 · <suite>` in the exchange header's meta, and rows
  get a `legacy-tls` filter term.
- `hexe --version` and Settings › About name the feature and the OpenSSL version when built in.
- Recast, Ritual, the scanner, the proxy and HEXE's browser need no code of their own: they all send
  through `net::Client`. The Apprentice's sends too, under its cage; the agent cannot add a host to
  the list (it changes how traffic is sent, so it is not on the tree's agent surface, rule 10).

## 6. Failure modes and security

- A memory-safety bug in OpenSSL's old-protocol code would run inside HEXE. Limits: the code is
  reached only for allow-listed hosts, only after rustls failed, and only in builds that opted in.
- A network attacker can force "old protocol" failures. That only produces the question for a host
  the user then has to allow; an allowed host is always tried with rustls first.
- Vendored OpenSSL falls behind unless bumped: a CI job with the feature on runs `cargo deny` for
  that feature set, so advisories fail the build.

## 7. Tests

- The feature's own test server: `openssl`'s `SslAcceptor` on loopback, pinned to TLS 1.0, to TLS
  1.1 and (vendored only) SSLv3, security level 0. Cases: not on the list → the old-protocol
  failure, no second connection (accept counter 0 on a second sink); on the list → exchange recorded
  with the protocol tag; h2 never negotiated; verification on with a SHA-1 leaf → the certificate
  class, not a panic; a hostile server sending garbage after the hello → an error, no panic.
- CI: one extra job `--features legacy-tls` (build, tests, deny); the default and 1.88 jobs stay.

## 8. Out of scope

Old TLS on the listener side; DTLS; STARTTLS protocols; a scanner check that reports "server only
speaks TLS 1.0" (a good follow-up: the failure class is already known); client certificates on the
legacy path in phase 1.

## 9. Plan

| Phase | Content | Size |
|---|---|---|
| 0 | Verify the **V** points: what a system OpenSSL 3 still negotiates at level 0; whether `openssl-src` can enable SSLv3 and weak suites | S |
| 1 | Feature, connector, stream enum, retry rule, allow-list in `project.toml`, tests, CI job | L |
| 2 | Dialog, Settings list, protocol tag on rows, filter term, UX spec + tree schema + tutorial checklist (`none` expected) | M |
| 3 | Optional: move the connector into a helper process (option C) | L |

## 10. Decisions for the user

1. Real support: build-time feature, or never? **Recommended: feature `legacy-tls`, off by
   default.**
   → decided: cargo feature `legacy-tls`, off by default (an exception to the pure-Rust / `ring`-only TLS decision; the default build is unchanged).
2. Vendored OpenSSL (SSLv3 and RC4 possible, HEXE follows its advisories) or system OpenSSL (TLS
   1.0/1.1 only, simpler)? **Recommended: vendored**, if phase 0 confirms it can be built with the
   old parts; else system.
   → decided: vendored OpenSSL, if phase 0 confirms it can be built with the old parts; else system OpenSSL.
3. In-process (B) or helper process (C)? **Recommended: B first.** → decided: B (in-process) first.
4. Per-host allow-list per project, with no global switch? **Recommended: yes.**
   → decided: yes, a per-host allow-list per project, no global switch.
5. Do the published release binaries include the feature, or only source builds? **Recommended:
   source builds only at first**; a second `hexe-legacy` artifact later if it is used.
   → decided: source builds only at first; a second `hexe-legacy` artifact later if it is used.
6. Is SSLv3 itself required, or are TLS 1.0/1.1 enough? **Recommended: TLS 1.0/1.1 first**; SSLv3
   only if it costs nothing extra in phase 0.
   → decided: TLS 1.0/1.1 first; SSLv3 only if it costs nothing extra in phase 0.
