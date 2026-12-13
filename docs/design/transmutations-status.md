# Transmutations — status report (TX-DONE, 2026-12-02)

The closing report of the Transmutations line (design
`docs/design/transmutations-engine.md`, UX `docs/ux/transmuter-recipe.md`):
what is built, what was skipped and why, what CyberChef has that HEXE does
not, the deferred follow-ups, and the user decisions that may be revisited.
Branch `feat/tx-t17-magic` holds the whole line on top of `main` @ `79816fb9`.

**Built:** the operation engine (`OpDef`, typed arguments, registry, plugin
seam), the executor with flow control and per-profile budgets, the TOML recipe
format with secrets and share strings, **146 operations** (Tier 1, Tier 2
and Magic), the Transmuter recipe view, the selection and payload integrations
(Transmute with recipe…, Ritual, Casts, insertion dropdown, scanner checks),
plugin operations (native and Rhai, API 1.2) and Magic with its Suggest recipe
overlay.

**Parity:** 56 of the 146 operations deliberately differ from
CyberChef in a way a test pins (the "why" is on each row); the rest match
CyberChef's own test pairs (quoted as data under
`crates/hexe-core/src/ops/testdata/cyberchef/`) or the standard's vectors.

## (a) Implemented operations by category

### Text (15)

| Id | Name | CyberChef parity |
|---|---|---|
| `count-occurrences` | Count occurrences | matched |
| `diff` | Diff | differs: text markers instead of coloured HTML |
| `filter` | Filter | matched |
| `find-replace` | Find & replace | matched |
| `head` | Head | matched |
| `lower-case` | Lower case | matched |
| `pad-lines` | Pad lines | matched |
| `remove-null-bytes` | Remove null bytes | matched |
| `remove-whitespace` | Remove whitespace | matched |
| `reverse` | Reverse | matched |
| `sort` | Sort | matched |
| `split` | Split | matched |
| `tail` | Tail | matched |
| `unique` | Unique | differs: `display_count` keeps input order (CyberChef hoists integer-like items) |
| `upper-case` | Upper case | matched |

### Encoding (35)

| Id | Name | CyberChef parity |
|---|---|---|
| `base32-decode` | Base32 decode | matched |
| `base32-encode` | Base32 encode | matched |
| `base58-encode` | Base58 encode | matched |
| `base58-decode` | Base58 decode | matched |
| `base64-decode` | Base64 decode | differs: `strict` on by default (CyberChef drops stray characters); `strict = false` is CyberChef's |
| `base64-encode` | Base64 encode | matched |
| `base85-encode` | Base85 encode | matched |
| `base85-decode` | Base85 decode | matched |
| `binary-encode` | Binary encode | matched |
| `binary-decode` | Binary decode | matched |
| `charcode-encode` | Charcode encode | matched |
| `charcode-decode` | Charcode decode | differs: invalid UTF-8 fails (`NotUtf8`) |
| `decimal-encode` | Decimal encode | matched |
| `decimal-decode` | Decimal decode | matched |
| `defang-ip` | Defang IP addresses | matched |
| `fang-ip` | Fang IP addresses | no CyberChef counterpart |
| `defang-url` | Defang URL | matched |
| `fang-url` | Fang URL | matched |
| `hex-decode` | Hex decode | matched |
| `hex-encode` | Hex encode | differs: no delimiter by default (CyberChef: space); `delimiter` reaches it |
| `hexdump-encode` | Hex dump | matched |
| `hexdump-decode` | Hex dump decode | matched |
| `html-decode` | HTML decode | matched |
| `html-encode` | HTML encode | matched |
| `ip-format` | Change IP format | matched |
| `octal-encode` | Octal encode | matched |
| `octal-decode` | Octal decode | matched |
| `punycode-encode` | Punycode encode | matched |
| `punycode-decode` | Punycode decode | matched |
| `quoted-printable-encode` | Quoted-printable encode | matched |
| `quoted-printable-decode` | Quoted-printable decode | matched |
| `unicode-escape` | Unicode escape | matched (outside the tiers) |
| `unicode-unescape` | Unicode unescape | matched (outside the tiers) |
| `url-decode` | URL decode | matched |
| `url-encode` | URL encode | differs: three modes instead of two levels; the mapping is tested |

### Formats (6)

| Id | Name | CyberChef parity |
|---|---|---|
| `json-beautify` | JSON beautify | differs: default indent 2 (CyberChef 4); empty input gives empty output as CyberChef |
| `json-minify` | JSON minify | matched |
| `sql-beautify` | SQL beautify | matched |
| `sql-minify` | SQL minify | differs: removes whitespace only, comments kept |
| `xml-beautify` | XML beautify | differs: a tokeniser; mixed content copied as written |
| `xml-minify` | XML minify | matched |

### Compression (11)

| Id | Name | CyberChef parity |
|---|---|---|
| `bzip2-decode` | Bzip2 decompress | matched |
| `gzip-decode` | Gzip decompress | matched |
| `deflate-decode` | Deflate decompress | matched |
| `gzip-encode` | Gzip compress | differs: no fixed-Huffman type (flate2 cannot write it) |
| `zlib-encode` | Zlib deflate | differs: no fixed-Huffman type |
| `deflate-encode` | Raw deflate | differs: no fixed-Huffman type |
| `lz4-encode` | LZ4 compress | matched |
| `lz4-decode` | LZ4 decompress | matched |
| `lzma-encode` | LZMA compress | matched |
| `lzma-decode` | LZMA decompress | matched |
| `zlib-decode` | Zlib inflate | matched |

### Hashing (16)

| Id | Name | CyberChef parity |
|---|---|---|
| `argon2` | Argon2 | differs: explicit salt; memory·passes ≤ 2^21 |
| `bcrypt` | Bcrypt | differs: explicit salt; cost ≤ 15 |
| `crc32` | CRC-32 | matched (CRC-32 IEEE only; other CRCs not built) |
| `sha224` | SHA-224 | matched |
| `sha384` | SHA-384 | matched |
| `sha512-224` | SHA-512/224 | matched |
| `sha512-256` | SHA-512/256 | matched |
| `sha3` | SHA-3 | matched |
| `keccak` | Keccak | matched |
| `ripemd` | RIPEMD | matched |
| `md5` | MD5 | matched |
| `sha1` | SHA-1 | matched |
| `sha256` | SHA-256 | matched |
| `sha512` | SHA-512 | matched |
| `hmac` | HMAC | differs: default hash SHA-256 (CyberChef MD5) |
| `scrypt` | Scrypt | differs: explicit salt; N·r·p ≤ 2^23 |

### Extract (8)

| Id | Name | CyberChef parity |
|---|---|---|
| `extract-domains` | Extract domains | matched (patterns rewritten without look-around; pinned by CyberChef's pairs) |
| `extract-emails` | Extract email addresses | matched (patterns rewritten without look-around; pinned by CyberChef's pairs) |
| `extract-hashes` | Extract hashes | matched (patterns rewritten without look-around; pinned by CyberChef's pairs) |
| `extract-ips` | Extract IP addresses | matched (patterns rewritten without look-around; pinned by CyberChef's pairs) |
| `regex` | Regular expression | differs: `.` is one byte with `unicode` off; no highlight (HTML) output |
| `strings` | Strings | matched |
| `extract-urls` | Extract URLs | matched (patterns rewritten without look-around; pinned by CyberChef's pairs) |
| `magic` | Magic | differs: own scoring; no Render Image, charsets or 284 language tables (top suggestion matches CyberChef's tests) |

### Crypto (28)

| Id | Name | CyberChef parity |
|---|---|---|
| `a1z26-encode` | A1Z26 encode | matched |
| `a1z26-decode` | A1Z26 decode | differs: whole decimals only |
| `aes-encrypt` | AES encrypt | differs: no CFB/OFB; GCM tag appended (CyberChef prints `Tag:`) |
| `aes-decrypt` | AES decrypt | differs: no CFB/OFB; GCM tag an argument or appended |
| `affine-encode` | Affine cipher encode | differs: ASCII letters only (CyberChef's JS case mapping also catches a few others) |
| `affine-decode` | Affine cipher decode | differs: ASCII letters only (CyberChef's JS case mapping also catches a few others) |
| `atbash` | Atbash cipher | differs: ASCII letters only (CyberChef's JS case mapping also catches a few others) |
| `bacon-encode` | Bacon cipher encode | matched |
| `bacon-decode` | Bacon cipher decode | differs: without CyberChef's `replace(undefined)` quirk |
| `blowfish-encrypt` | Blowfish encrypt | differs: as DES |
| `blowfish-decrypt` | Blowfish decrypt | differs: as DES |
| `des-encrypt` | DES encrypt | differs: CTR carries past the low 32 bits; no CFB/OFB |
| `des-decrypt` | DES decrypt | differs: as DES encrypt |
| `jwt-decode` | JWT decode | matched |
| `jwt-sign` | JWT sign | differs: no ES*/PS* signing (ring signs with fresh randomness), no ES512 |
| `jwt-verify` | JWT verify | differs: no ES512 (ring has no P-521); `now` is an argument |
| `pbkdf2` | Derive PBKDF2 key | differs: explicit salt argument (no random salt per bake) |
| `rail-fence-encode` | Rail fence encode | differs: refuses invalid UTF-8 |
| `rail-fence-decode` | Rail fence decode | differs: refuses invalid UTF-8 |
| `rc4` | RC4 | differs: RC4 Drop is `drop` in bytes (CyberChef: words) |
| `rot13` | ROT13 | matched |
| `rot47` | ROT47 | matched |
| `triple-des-encrypt` | Triple DES encrypt | differs: as DES |
| `triple-des-decrypt` | Triple DES decrypt | differs: as DES |
| `vigenere-encode` | Vigenère encode | differs: ASCII letters only (CyberChef's JS case mapping also catches a few others) |
| `vigenere-decode` | Vigenère decode | differs: ASCII letters only (CyberChef's JS case mapping also catches a few others) |
| `xor` | XOR | matched |
| `xor-brute-force` | XOR brute force | differs: key length ≤ 2 |

### Date and time (5)

| Id | Name | CyberChef parity |
|---|---|---|
| `datetime-to-unix` | To UNIX timestamp | differs: UTC and fixed offsets only; strict parsing |
| `filetime-to-unix` | Windows FILETIME to UNIX timestamp | matched |
| `unix-to-filetime` | UNIX timestamp to Windows FILETIME | matched |
| `translate-datetime` | Translate date and time format | differs: fixed layout list, no Moment strings |
| `unix-to-datetime` | From UNIX timestamp | differs: UTC and fixed offsets only; fixed layouts; strict parsing |

### Public key (4)

| Id | Name | CyberChef parity |
|---|---|---|
| `asn1-parse` | Parse ASN.1 hex string | differs: HEXE's own layout; strict DER, depth ≤ 64 |
| `pem-to-hex` | PEM to hex | differs: strict Base64 body (CyberChef drops stray characters) |
| `hex-to-pem` | Hex to PEM | matched |
| `x509-parse` | Parse X.509 certificate | differs: HEXE's own report layout |

### Logic (9)

| Id | Name | CyberChef parity |
|---|---|---|
| `add` | ADD | differs: an empty key leaves the input unchanged (CyberChef: key 00) |
| `sub` | SUB | differs: an empty key leaves the input unchanged (CyberChef: key 00) |
| `and` | AND | differs: an empty key leaves the input unchanged (CyberChef: key 00) |
| `or` | OR | differs: an empty key leaves the input unchanged (CyberChef: key 00) |
| `not` | NOT | differs: an empty key leaves the input unchanged (CyberChef: key 00) |
| `rotate-left` | Rotate left | matched |
| `rotate-right` | Rotate right | matched |
| `shift-left` | Bit shift left | matched |
| `shift-right` | Bit shift right | matched |

### Flow (9)

| Id | Name | CyberChef parity |
|---|---|---|
| `fork` | Fork | differs: a failing branch stops the run by default; no error text in data (§5.1) |
| `merge` | Merge | matched |
| `register` | Register | differs: fails on no match unless `if_unmatched = leave`; unset registers are build errors |
| `subsection` | Subsection | differs: real group offsets; empty pattern is a build error |
| `label` | Label | matched |
| `jump` | Jump | differs: an unknown label is a build error |
| `jump-if` | Conditional Jump | differs: regex dialect `regex` (no look-around) |
| `return` | Return | matched |
| `comment` | Comment | matched |

## (b) Skipped operations and why

| Skipped | Reason |
|---|---|
| `bzip2-encode` | no acceptable pure-Rust encoder (`bzip2` is a large `unsafe` C port; rejected at the vet) |
| `html-beautify`, `html-minify` | ambiguous: inserting or removing whitespace between tags is visible without a full HTML model (inline elements, CSS `white-space`) |
| AES / DES / Triple DES / Blowfish CFB and OFB | no vetted crate in the tree (`cfb-mode` / `ofb` not vetted) |
| JWT ES512 (sign and verify) | `ring` has no P-521 |
| JWT ES256/384 and PS256/384/512 signing | safety: `ring` signs them with fresh randomness and a recipe draws none (verification is built) |
| CRC variants other than CRC-32 (IEEE) | needs a vetted `crc` crate |
| Deflate "Fixed Huffman Coding" | `flate2` cannot write it |
| Regex highlight, Diff as HTML, Render Image | HEXE's data is bytes; there is no HTML output |
| Parse DateTime, DateTime Delta, Get Time | outside the backlog; Get Time would read the clock, which no operation does (determinism) |
| Sum, Subtract, Multiply, Divide, Mean, Median | outside the Tier-2 row (planned below) |
| Parse X.509 CRL, Hex to / from Object Identifier | outside the backlog (planned below) |
| CSS / JavaScript beautify and minify | each needs a parser crate |
| LZString, Zip / Unzip | outside the backlog; need crates |
| Magic: Render Image, charsets, 284 language tables | no image output, no charset operations yet, scripts named instead (§16) |
| Rhai Magic checks | the Rhai bridge declares none yet (native plugins can) |

## (c) Remaining backlog against CyberChef

CyberChef `src/core/config/Categories.json` (read 2026-12-02, reference only)
lists 506 distinct operations; **365 of them are not in HEXE**
(385 rows below: a few operations sit in two categories). "Planned" means
own code fits the existing model; "needs a crate" means a dependency to vet
first; "out of scope" says why.

### Data format (46 of 80 not in HEXE)

| CyberChef operation | Status |
|---|---|
| To Float | planned |
| From Float | planned |
| To Base45 | planned |
| From Base45 | planned |
| To Bech32 | planned |
| From Bech32 | planned |
| To Base62 | planned |
| From Base62 | planned |
| Show Base64 offsets | planned |
| To Base92 | planned |
| From Base92 | planned |
| To Base | planned |
| From Base | planned |
| To BCD | planned |
| From BCD | planned |
| Text-Integer Conversion | planned |
| Normalise Unicode | planned |
| Escape Smart Characters | planned |
| AMF Encode | planned |
| AMF Decode | planned |
| To Hex Content | planned |
| From Hex Content | planned |
| Encode text | planned (`encoding_rs` is already a direct dependency) |
| Decode text | planned (`encoding_rs` is already a direct dependency) |
| Text Encoding Brute Force | planned (`encoding_rs` is already a direct dependency) |
| Swap endianness | planned |
| To MessagePack | planned |
| From MessagePack | planned |
| To Braille | planned |
| From Braille | planned |
| Parse TLV | planned |
| CSV to JSON | planned |
| JSON to CSV | planned |
| Avro to JSON | planned |
| CBOR Encode | planned |
| CBOR Decode | planned |
| YAML to JSON | planned |
| JSON to YAML | planned |
| Caret/M-decode | planned |
| Rison Encode | planned |
| Rison Decode | planned |
| To Modhex | planned |
| From Modhex | planned |
| MIME Decoding | planned |
| To COBS | planned |
| From COBS | planned |

### Encryption / Encoding (64 of 95 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Fernet Encrypt | needs a vetted crypto crate |
| Fernet Decrypt | needs a vetted crypto crate |
| LS47 Encrypt | planned (own code: classical cipher or encoding) |
| LS47 Decrypt | planned (own code: classical cipher or encoding) |
| RC2 Encrypt | needs a vetted crypto crate |
| RC2 Decrypt | needs a vetted crypto crate |
| ChaCha | needs a vetted crypto crate |
| Salsa20 | needs a vetted crypto crate |
| XSalsa20 | needs a vetted crypto crate |
| Rabbit | needs a vetted crypto crate |
| SM4 Encrypt | needs a vetted crypto crate |
| SM4 Decrypt | needs a vetted crypto crate |
| RC6 Encrypt | needs a vetted crypto crate |
| RC6 Decrypt | needs a vetted crypto crate |
| Ascon Encrypt | needs a vetted crypto crate |
| Ascon Decrypt | needs a vetted crypto crate |
| PRESENT Encrypt | needs a vetted crypto crate |
| PRESENT Decrypt | needs a vetted crypto crate |
| Twofish Encrypt | needs a vetted crypto crate |
| Twofish Decrypt | needs a vetted crypto crate |
| GOST Encrypt | needs a vetted crypto crate |
| GOST Decrypt | needs a vetted crypto crate |
| GOST Sign | needs a vetted crypto crate |
| GOST Verify | needs a vetted crypto crate |
| GOST Key Wrap | needs a vetted crypto crate |
| GOST Key Unwrap | needs a vetted crypto crate |
| ROR13 | planned (own code: classical cipher or encoding) |
| ROT13 Brute Force | planned (own code: classical cipher or encoding) |
| ROT47 Brute Force | planned (own code: classical cipher or encoding) |
| ROT8000 | planned (own code: classical cipher or encoding) |
| TEA Encrypt | needs a vetted crypto crate |
| TEA Decrypt | needs a vetted crypto crate |
| XTEA Encrypt | needs a vetted crypto crate |
| XTEA Decrypt | needs a vetted crypto crate |
| XXTEA Encrypt | needs a vetted crypto crate |
| XXTEA Decrypt | needs a vetted crypto crate |
| To Morse Code | planned (own code: classical cipher or encoding) |
| From Morse Code | planned (own code: classical cipher or encoding) |
| Bifid Cipher Encode | planned (own code: classical cipher or encoding) |
| Bifid Cipher Decode | planned (own code: classical cipher or encoding) |
| Caesar Box Cipher | planned (own code: classical cipher or encoding) |
| CipherSaber2 Encrypt | needs a vetted crypto crate |
| CipherSaber2 Decrypt | needs a vetted crypto crate |
| Cetacean Cipher Encode | planned (own code: classical cipher or encoding) |
| Cetacean Cipher Decode | planned (own code: classical cipher or encoding) |
| Substitute | planned (own code: classical cipher or encoding) |
| Derive EVP key | planned (own code: classical cipher or encoding) |
| Derive HKDF key | planned (own code: classical cipher or encoding) |
| Citrix CTX1 Encode | planned (own code: classical cipher or encoding) |
| Citrix CTX1 Decode | planned (own code: classical cipher or encoding) |
| AES Key Wrap | needs a vetted crypto crate |
| AES Key Unwrap | needs a vetted crypto crate |
| Pseudo-Random Number Generator | planned (own code: classical cipher or encoding) |
| Pseudo-Random Prime Generator | planned (own code: classical cipher or encoding) |
| Enigma | out of scope: cipher-machine simulators |
| Bombe | out of scope: cipher-machine simulators |
| Multiple Bombe | out of scope: cipher-machine simulators |
| Typex | out of scope: cipher-machine simulators |
| Lorenz | out of scope: cipher-machine simulators |
| Colossus | out of scope: cipher-machine simulators |
| SIGABA | planned (own code: classical cipher or encoding) |
| Flask Session Decode | planned (own code: classical cipher or encoding) |
| Flask Session Sign | planned (own code: classical cipher or encoding) |
| Flask Session Verify | planned (own code: classical cipher or encoding) |

### Public Key (29 of 33 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Parse X.509 certificate bundles | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Parse X.509 CRL | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Hex to Object Identifier | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Object Identifier to Hex | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PEM to JWK | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| JWK to PEM | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Generate PGP Key Pair | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PGP Encrypt | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PGP Decrypt | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PGP Sign | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PGP Verify | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PGP Encrypt and Sign | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| PGP Decrypt and Verify | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Parse PGP Key | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Generate RSA Key Pair | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| RSA Sign | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| RSA Verify | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| RSA Encrypt | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| RSA Decrypt | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Generate ECDSA Key Pair | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| ECDSA Signature Conversion | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| ECDSA Sign | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| ECDSA Verify | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Parse SSH Host Key | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Parse CSR | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Public Key from Certificate | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| Public Key from Private Key | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| SM2 Encrypt | needs a crate (RSA/EC/PGP keys; vet) or out of scope |
| SM2 Decrypt | needs a crate (RSA/EC/PGP keys; vet) or out of scope |

### Arithmetic / Logic (19 of 31 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Set Union | planned |
| Set Intersection | planned |
| Set Difference | planned |
| Symmetric Difference | planned |
| Cartesian Product | planned |
| Power Set | planned |
| Sum | planned |
| Subtract | planned |
| Multiply | planned |
| Divide | planned |
| MOD | planned |
| Extended GCD | planned |
| Modular Exponentiation | planned |
| Modular Inverse | planned |
| Mean | planned |
| Median | planned |
| Standard Deviation | planned |
| ROR13 | planned |
| ROT8000 | planned |

### Networking (32 of 38 not in HEXE)

| CyberChef operation | Status |
|---|---|
| HTTP request | out of scope: a recipe never makes a request (rule 9; the proxy and Recast do) |
| DNS over HTTPS | out of scope: a recipe never makes a request (rule 9; the proxy and Recast do) |
| Strip HTTP headers | planned |
| Dechunk HTTP response | planned |
| Parse Ethernet frame | planned |
| Parse User Agent | planned |
| Parse IP range | planned |
| Parse IPv6 address | planned |
| IPv6 Transition Addresses | planned |
| Parse IPv4 header | planned |
| Strip IPv4 header | planned |
| Parse TCP | planned |
| Strip TCP header | planned |
| Parse TLS record | planned |
| Parse UDP | planned |
| Strip UDP header | planned |
| Parse SSH Host Key | planned |
| Parse URI | planned |
| Protobuf Decode | planned |
| Protobuf Encode | planned |
| VarInt Encode | planned |
| VarInt Decode | planned |
| JA3 Fingerprint | planned |
| JA3S Fingerprint | planned |
| JA4 Fingerprint | planned |
| JA4Server Fingerprint | planned |
| HASSH Client Fingerprint | planned |
| HASSH Server Fingerprint | planned |
| Format MAC addresses | planned |
| Group IP addresses | planned |
| Encode NetBIOS Name | planned |
| Decode NetBIOS Name | planned |

### Language (6 of 7 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Encode text | planned (`encoding_rs` is already a direct dependency) |
| Decode text | planned (`encoding_rs` is already a direct dependency) |
| Unicode Text Format | needs a crate or data tables (language detection, charsets) |
| Remove Diacritics | needs a crate or data tables (language detection, charsets) |
| Convert to NATO alphabet | needs a crate or data tables (language detection, charsets) |
| Convert Leet Speak | needs a crate or data tables (language detection, charsets) |

### Utils (36 of 52 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Remove ANSI Escape Codes | planned |
| Swap case | planned |
| Alternating Caps | planned |
| To Case Insensitive Regex | planned |
| From Case Insensitive Regex | planned |
| Add line numbers | planned |
| Remove line numbers | planned |
| Get All Casings | planned |
| To Table | planned |
| Shuffle | planned |
| Expand alphabet range | planned |
| Drop bytes | planned |
| Take bytes | planned |
| Fuzzy Match | planned |
| Offset checker | planned |
| Hamming Distance | planned |
| Levenshtein Distance | planned |
| Convert distance | planned |
| Convert area | planned |
| Convert mass | planned |
| Convert speed | planned |
| Convert data units | planned |
| Convert co-ordinate format | planned |
| Show on map | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Parse UNIX file permissions | planned |
| Parse ObjectID timestamp | planned |
| Swap endianness | planned |
| Parse colour code | planned |
| Escape string | planned |
| Unescape string | planned |
| Pseudo-Random Number Generator | planned |
| Sleep | planned |
| File Tree | planned |
| Wrap | planned |
| Take nth bytes | planned |
| Drop nth bytes | planned |

### Date / Time (5 of 10 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Parse DateTime | planned |
| DateTime Delta | planned |
| Extract dates | planned |
| Get Time | planned |
| Sleep | planned |

### Extractors (13 of 20 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Extract MAC addresses | planned |
| Extract file paths | planned |
| Extract dates | planned |
| XPath expression | planned |
| JPath expression | planned |
| Jsonata Query | planned |
| CSS selector | planned |
| Extract EXIF | planned |
| Extract ID3 | planned |
| Extract Audio Metadata | planned |
| Extract Files | planned |
| RAKE | planned |
| Template | planned |

### Compression (10 of 21 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Zip | needs a crate (zip/tar/lzstring/etc.; vet) |
| Unzip | needs a crate (zip/tar/lzstring/etc.; vet) |
| Bzip2 Compress | needs a crate (zip/tar/lzstring/etc.; vet) |
| Tar | needs a crate (zip/tar/lzstring/etc.; vet) |
| Untar | needs a crate (zip/tar/lzstring/etc.; vet) |
| LZString Decompress | needs a crate (zip/tar/lzstring/etc.; vet) |
| LZString Compress | needs a crate (zip/tar/lzstring/etc.; vet) |
| LZNT1 Decompress | needs a crate (zip/tar/lzstring/etc.; vet) |
| XPRESS Decompress | needs a crate (zip/tar/lzstring/etc.; vet) |
| XPRESS LZ77+Huffman Decompress | needs a crate (zip/tar/lzstring/etc.; vet) |

### Hashing (39 of 50 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Analyse hash | needs a hash crate (vet) |
| Generate all checksums | needs a hash crate (vet) |
| Generate all hashes | needs a hash crate (vet) |
| MD2 | needs a hash crate (vet) |
| MD4 | needs a hash crate (vet) |
| MD6 | needs a hash crate (vet) |
| SHA0 | needs a hash crate (vet) |
| SM3 | needs a hash crate (vet) |
| Shake | needs a hash crate (vet) |
| HAS-160 | needs a hash crate (vet) |
| Whirlpool | needs a hash crate (vet) |
| Snefru | needs a hash crate (vet) |
| BLAKE2b | needs a hash crate (vet) |
| BLAKE2s | needs a hash crate (vet) |
| BLAKE3 | needs a hash crate (vet) |
| Ascon Hash | needs a hash crate (vet) |
| Ascon MAC | needs a hash crate (vet) |
| GOST Hash | needs a hash crate (vet) |
| Streebog | needs a hash crate (vet) |
| SSDEEP | needs a crate (fuzzy hashing; vet) |
| CTPH | needs a crate (fuzzy hashing; vet) |
| Compare SSDEEP hashes | needs a crate (fuzzy hashing; vet) |
| Compare CTPH hashes | needs a crate (fuzzy hashing; vet) |
| CMAC | needs a hash crate (vet) |
| Bcrypt compare | needs a crate (fuzzy hashing; vet) |
| Bcrypt parse | needs a hash crate (vet) |
| Argon2 compare | needs a crate (fuzzy hashing; vet) |
| NT Hash | needs a hash crate (vet) |
| LM Hash | needs a hash crate (vet) |
| MurmurHash3 | needs a hash crate (vet) |
| Fletcher-8 Checksum | needs a hash crate (vet) |
| Fletcher-16 Checksum | needs a hash crate (vet) |
| Fletcher-32 Checksum | needs a hash crate (vet) |
| Fletcher-64 Checksum | needs a hash crate (vet) |
| Adler-32 Checksum | needs a hash crate (vet) |
| Luhn Checksum | needs a hash crate (vet) |
| TCP/IP Checksum | needs a hash crate (vet) |
| XOR Checksum | needs a hash crate (vet) |
| Parity Bit | needs a hash crate (vet) |

### Code tidy (23 of 30 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Syntax highlighter | planned |
| Generic Code Beautify | needs a parser crate (vet) |
| JavaScript Parser | needs a parser crate (vet) |
| JavaScript Beautify | needs a parser crate (vet) |
| JavaScript Minify | needs a parser crate (vet) |
| CSS Beautify | needs a parser crate (vet) |
| CSS Minify | needs a parser crate (vet) |
| XPath expression | needs a parser crate (vet) |
| JPath expression | needs a parser crate (vet) |
| Jq | planned |
| CSS selector | needs a parser crate (vet) |
| PHP Deserialize | needs a parser crate (vet) |
| PHP Serialize | needs a parser crate (vet) |
| Microsoft Script Decoder | planned |
| Strip HTML tags | needs a parser crate (vet) |
| To Snake case | planned |
| To Camel case | planned |
| To Kebab case | planned |
| BSON serialise | planned |
| BSON deserialise | planned |
| To MessagePack | planned |
| From MessagePack | planned |
| Render Markdown | out of scope: needs an image or HTML output (HEXE's data is bytes) |

### Forensics (12 of 12 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Detect File Type | out of scope for now: file carving and metadata need file-format crates |
| Scan for Embedded Files | out of scope for now: file carving and metadata need file-format crates |
| Extract Files | out of scope for now: file carving and metadata need file-format crates |
| YARA Rules | out of scope for now: file carving and metadata need file-format crates |
| Remove EXIF | out of scope for now: file carving and metadata need file-format crates |
| Extract EXIF | out of scope for now: file carving and metadata need file-format crates |
| Extract RGBA | out of scope for now: file carving and metadata need file-format crates |
| View Bit Plane | out of scope for now: file carving and metadata need file-format crates |
| Randomize Colour Palette | out of scope for now: file carving and metadata need file-format crates |
| Extract LSB | out of scope for now: file carving and metadata need file-format crates |
| ELF Info | out of scope for now: file carving and metadata need file-format crates |
| Extract Audio Metadata | out of scope for now: file carving and metadata need file-format crates |

### Multimedia (29 of 29 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Render Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Play Media | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Generate Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Optical Character Recognition | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Remove EXIF | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Extract EXIF | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Split Colour Channels | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Rotate Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Resize Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Blur Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Dither Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Invert Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Flip Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Crop Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Image Brightness / Contrast | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Image Opacity | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Image Filter | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Contain Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Cover Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Image Hue/Saturation/Lightness | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Sharpen Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Normalise Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Convert Image Format | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Add Text To Image | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Hex Density chart | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Scatter chart | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Series chart | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Heatmap chart | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Render PDF | out of scope: needs an image or HTML output (HEXE's data is bytes) |

### Other (22 of 22 not in HEXE)

| CyberChef operation | Status |
|---|---|
| Entropy | planned |
| Frequency distribution | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Index of Coincidence | planned |
| Chi Square | planned |
| P-list Viewer | planned |
| Disassemble x86 | planned |
| Disassemble ARM | planned |
| Pseudo-Random Number Generator | planned |
| Pseudo-Random Integer Generator | planned |
| Generate De Bruijn Sequence | planned |
| Generate UUID | planned |
| Analyse UUID | planned |
| Generate TOTP | planned |
| Generate HOTP | planned |
| Generate QR Code | out of scope: needs an image or HTML output (HEXE's data is bytes) |
| Parse QR Code | planned |
| Haversine distance | planned |
| HTML To Text | planned |
| Generate Lorem Ipsum | planned |
| Numberwang | planned |
| XKCD Random Number | planned |
| Automated Validation Test Op | planned |

## (d) Deferred follow-ups

| Follow-up | From | Notes |
|---|---|---|
| Incremental re-bake (checkpoints per top-level node) | TX-T8 §13, TX-T9 §14.4 | every bake runs the whole recipe (inline under the budget, else off-thread) |
| Canary match forms naming a recipe | TX-T9 §14.3 | the `canary.toml` form format changes |
| Cast Settings Transmute… recipe rows | TX-T9 §14.3 | its picker builds a transform chain, not a recipe |
| Quick Cast configurator Recipe field | TX-T9 §14.3 | Cast files take `recipe = "…"` already |
| Space menu Act row for Transmute with recipe… | QA-TX9-T4 | waits for the user's keymap letters pass |
| `from-base64` alias spelling in search | QA-TX8-T13 (1) | core search matcher |
| Fork/loop row meta (summed sizes, branch stats) | QA-TX8-T13 (3, 4) | design §5 |
| Lens chip give-way order | QA-TX8-T13 (6) | the shell drops rightmost first |
| Library scan: symlinks, subfolders, non-UTF-8 names | QA-TX8-T6 | left out by the cauldron.md §3.5 rules |
| Toasts at 48 cells cut long refusal tails | QA-TX10-T3, QA-TX17-T8 | the key part now leads |
| Plugin operations listed in Settings / a toggle there | TX-T10 | `plugin_ops_outside_workbench` is config-only |
| Rhai Magic checks | TX-T17 | native only |
| Apprentice compact catalog for a further tier | TX-INT2 | the `cook_recipe` schema bound is 32 KiB (145+ ops) |
| Default chords for every `transmuter.recipe.*` action | keys rule | all unbound until the user's keymap pass |

## (e) User decisions taken that may be revisited

| Decision | Where |
|---|---|
| One Transmuter tab, two views (`panels`, `recipe`); ids `transmuter.recipe.*` | UX §12 q1 |
| Kebab-case ids written; `url_encode`, case and CyberChef names read | design §11 q2 |
| Share string stays `hexe:transmutation:v1:` | design §11 q3 |
| bzip2 decode only (`bzip2-rs`); LZMA/XZ on `lzma-rust2`, not `xz2` | design §11 q4–q5 |
| No `jsonwebtoken`: JWT on `ring`; `alg: none` kept for decode and sign, never accepted by verify | design §11 q6, TX-T7 |
| Duplicate crate lines accepted (`hmac` 0.12/0.13, `base64` 0.22/0.23, `digest` 0.10/0.11, …) | design §11 q7 |
| No ambient randomness: salts, IVs and "now" are arguments, filled once at edit time | design §11 q8 |
| Regex dialect `regex` (no look-around, no back-references); `unicode` off by default | design §11 q9, TX-T6 |
| Flow differences: stop on a failing branch by default, no error text in data, `register` fails on no match, unknown labels and unset registers are build errors | design §11 q10 |
| Payloads: no loops, key derivation and brute force refused, plugin operations only with `[transmutations] plugin_ops_outside_workbench` (config only, never a recipe key) | design §11 q11, TX-T10 |
| HEXE's defaults kept where they differ from CyberChef (`hex-encode` no delimiter, `base64-decode` strict, `url-encode` modes), CyberChef's reachable by arguments | design §11 q12 |
| HMAC default hash SHA-256 (CyberChef MD5) | TX-T5 |
| Secrets stored in the 0600 library file with a mark; stripped from share strings and exports unless confirmed | design §11 q15 |
| CyberChef test pairs quoted as attributed data | design §11 q16 |
| Rhai operation values capped at 256 KiB; plugin time 5 s per workbench bake, 250 ms per payload when opted in | TX-T10 |
| Empty key = identity for the logic operations (CyberChef: key `00`) | TX-T15 |
| Dates: UTC and fixed offsets only, no named zones, no strftime strings (`time`, no `chrono`) | TX-T13 |
| Magic: crib is plain text, case-insensitive (CyberChef: a regex); Suggest searches to depth 3; Intensive results are kept only when clearly readable; Magic is workbench-only (`OpClass::Search`) | TX-T17 |
| The working recipe is session-only (the quit dialog names an unsaved one) | UX §12 q2 |
| `transmuter.send_to` goes to the view shown last | UX §12 q4 |
