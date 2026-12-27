# Supply-chain checks

hexe gates its dependency tree with [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny)
(advisories, licences, bans, crate sources) and [`cargo-audit`](https://github.com/rustsec/rustsec)
(RustSec advisories). CI runs both in the `supply-chain` job of
`.github/workflows/ci.yml`; the configuration lives in `deny.toml` at the repo
root.

## Running locally

```sh
cargo install cargo-deny cargo-audit   # once
cargo deny check                       # advisories + licences + bans + sources
cargo audit --ignore RUSTSEC-2023-0071 --ignore RUSTSEC-2026-0459 \
  --ignore RUSTSEC-2026-0253 --ignore RUSTSEC-2026-0194 \
  --ignore RUSTSEC-2026-0195           # advisories only
```

`cargo deny check` reads `deny.toml`. Keep the `cargo audit --ignore` list
(here and in `ci.yml`) in sync with the `[advisories].ignore` entries there.

## Licence allow-list

`deny.toml`'s `[licenses].allow` list is the **actual** set of SPDX identifiers
in the locked tree (derived from `cargo metadata`, not guessed): the permissive
MIT/Apache-2.0/BSD/ISC/0BSD/Zlib/BSL-1.0/Unlicense/WTFPL family, the
Unicode-3.0 / Unicode-DFS-2016 data licences, CC0-1.0 (`notify`),
CDLA-Permissive-2.0 (`webpki-roots` CA data) and the weak, file-level
MPL-2.0 (`option-ext`, pulled transitively via `directories`, linked
unmodified). There is **no** GPL/AGPL-style strong copyleft in the tree; in
particular no mupdf-backed PDF render dependency. If one is ever added it must
sit behind an opt-in, off-by-default feature and be noted in `deny.toml`.

When a dependency bump adds a new licence, `cargo deny check licenses` fails;
review and update the allow-list deliberately rather than widening it blindly.

## Ported third-party content (not a dependency)

The Apprentice Tier-3 hunt-prompt library
(`crates/hexe-core/src/apprentice/tier3/hunt_prompts/prompts/*.md`) is a **verbatim
port of Cloudflare's `security-audit-skill` attack-class methodology files**
(<https://github.com/cloudflare/security-audit-skill>), MIT-licensed, Copyright (c)
2025-2026 Cloudflare, Inc. The text is prose methodology (not code or a dependency);
the MIT notice is retained alongside it as `prompts/LICENSE-MIT` and in the
`hunt_prompts::ATTRIBUTION` const, per the licence terms. Port version
`hunt-prompts/v1`. MIT is already in the licence allow-list, so no `deny.toml` change
is needed.

## Accepted advisory: RUSTSEC-2023-0071 (rsa 0.9, "Marvin")

Four more advisories are carried for now, each with its reason in `deny.toml`:
QA-3127 in `docs/qa/ISSUES.md`. This one is the Marvin timing side-channel in
`rsa` 0.9's non-constant-time decryption. `rsa` is used solely by the interactsh OAST client
(`crates/hexe-core/src/oast/interactsh/crypto.rs`) to unwrap the AES-256 session
key the interactsh **server** wraps and returns on each poll — not an
attacker-controlled padding oracle in hexe's own surface. The unwrap is cached
and the private-key path is rate-limited (token bucket), and timing is only
observable across the network. The full rationale is in `deny.toml` and in
crypto.rs's `# Marvin (RUSTSEC-2023-0071)` doc section. Revisit when `rsa` 0.10
(constant-time `crypto-bigint`) is stable.
