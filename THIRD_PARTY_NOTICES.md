# Third-party notices

HEXE is a clean-room project: no third-party source code is copied into it.
The items below are **test data** and **prompt texts** that come from other
projects, with their origin and licence.

## CyberChef test vectors

- **Where:** `crates/hexe-core/src/ops/testdata/cyberchef/`
- **What:** input / expected-output pairs (test names, inputs, expected
  outputs) quoted from CyberChef's own operation tests, used to check that
  HEXE's operations and flow control agree with CyberChef where no standard
  defines the behaviour. Each file names the upstream paths and the commit it
  was read at. The recipe steps beside each pair are HEXE's own translation.
  No CyberChef code is included.
- **Source:** <https://github.com/gchq/CyberChef>: `tests/operations/tests/*.mjs`
  and `tests/node/tests/operations.mjs` (each data file lists the files it quotes)
- **Keys in the data:** the private keys in `crypto.toml` are the public test
  keys of that suite; those in `crates/hexe-core/src/ops/crypto/rfc_jws.toml` are
  the example keys printed in RFC 7515, RFC 7520 and RFC 8037. They are test
  vectors, not secrets
- **Copyright** (as each quoted file states it, at commit
  `2d82ad577c8a99a279b65deb7c601e614f655d60`):
  - Crown Copyright 2016–2018: `tests/node/tests/operations.mjs` and the
    operation tests quoted in `flow.toml`, `encoding.toml`, `text.toml`
    (`StrUtils.mjs`), `hashing.toml` (`Hash.mjs`), `crypto.toml` (`Rotate.mjs`,
    `Crypt.mjs`, `JWTDecode.mjs`, `JWTSign.mjs`, `JWTVerify.mjs`,
    `Ciphers.mjs`), `compression.toml` (`Compress.mjs`), `datetime.toml`
    (`DateTime.mjs`, `TranslateDateTimeFormat.mjs`), `logic.toml`
    (`BitwiseOp.mjs`, `Rotate.mjs`), `formats.toml` (`JSONBeautify.mjs`) and
    `pubkey.toml` (the `operations.mjs` cases)
  - Crown Copyright 2019–2026: `Gzip.mjs`, `Gunzip.mjs` (2019),
    `CRCChecksum.mjs` (2025), the extractor tests in `extract.toml` and the
    format tests in `formats.toml` (2017–2025), `A1Z26CipherDecode.mjs` (2026)
  - Copyright 2017 Chris van Marle: `SeqUtils.mjs` (`text.toml`)
  - Copyright 2019 Karsten Silkenbäumer: `BaconCipher.mjs` (`crypto.toml`)
  - cplussharp: `PEMtoHex.mjs` (`pubkey.toml`)
  - and the CyberChef contributors
- **Licence:** Apache License, Version 2.0 (every file above)
  (<https://www.apache.org/licenses/LICENSE-2.0>)

## Cloudflare security-audit-skill (hunt prompts)

- **Where:** `crates/hexe-core/src/apprentice/tier3/hunt_prompts/prompts/`
  (compiled into the binary)
- **What:** the texts of the hunt-prompt library: the shared
  `_core-discipline.md` and ten attack-class files. They are adapted, not copied
  one to one: reworked for testing a running target through HEXE instead of
  reading source code, regrouped, and extended with HEXE's own tool and check
  names. The head of each file says what it was ported from:
  - the skill's core principles: `_core-discipline.md`
  - `ATTACK-CLASSES.md`: `injection.md`, `access-control-and-logic.md`,
    `obvious-exposures.md`
  - the companion file of the same subject: `ai-and-llm.md`, `client-side.md`,
    `data-isolation.md`, `protocols-rpc-and-messaging.md`,
    `resource-and-availability.md`, `web-protocol-and-auth.md`
  - several source-only companion files, shortened: `source-only-classes.md`
- **Source:** <https://github.com/cloudflare/security-audit-skill>
- **Copyright:** Copyright (c) 2025-2026 Cloudflare, Inc.
- **Licence:** MIT, in full (also in `prompts/LICENSE-MIT` beside the files):

```text
MIT License

Copyright (c) 2025-2026 Cloudflare, Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
