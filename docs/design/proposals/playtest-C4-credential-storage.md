# Proposal C4: credentials without a system keychain

Status: approved 2026-12-13 (user: all as recommended). Playtest item C4 (`docs/playtest-2026-12.md`). Written against
local `main` at `9c8ea63c0`.

## 1. The ask

> "Ability to add a keychain or store the credentials without a keychain in
> project (the project file traffic stores the credentials anyway)"

## 2. Today

- `crates/hexe-core/src/creds/backend.rs`: `SecretBackend`; backends keychain (`keyring` 3.6),
  unavailable, memory (tests). `crates/hexe-tui/src/engine/creds.rs`: `KeychainChoice`;
  `HEXE_KEYCHAIN=memory` is a debug-build testing switch.
- References (label, kind, user, domain, hosts) are in `<project>/credentials.toml` (0600). Secrets
  are only in the OS keychain, account `<project id>/<credential id>`, service `hexe`.
- No keychain (headless, SSH, bare tty): the store is unavailable and every action that needs a
  credential is disabled, with the reason.
- Secrets reach tools through a 0600 job file or one environment variable (`creds/deliver.rs`).

## 3. Decisions this touches

- **Asks to reverse** `creds/mod.rs:23-25`: "There is no plaintext fallback and no encrypted-file
  fallback (cut in S6: a sound one needs a passphrase prompt, a KDF and a file format of its own;
  see `docs/design/target-overhaul.md` §6)". This proposal supplies exactly those three things.
- Plugin contributions (PC, D10): "Plugin secrets live in the OS keychain (`plugin/<key>/<field>`),
  no plain-text fallback." **Kept** (section 5.5).
- Coven: "Credentials are never part of a Coven sync." **Kept.**
- Managed browser (2026-11-18): the project CA private key already lives in the project as a 0600
  file. So "a secret file in the project" has a precedent.

## 4. The user's argument, answered plainly

It is partly right. The traffic database holds session cookies, bearer tokens and posted passwords
in the clear, and the browser profile holds saved logins. A project directory is already sensitive,
and HEXE says so.

It does not settle the matter, for three reasons:

1. **Concentrated and labelled.** `user`, `domain`, `host` and the secret in one small text file is
   ready to use. In traffic the same secret has to be found first.
2. **Longer-lived and wider.** Stored credentials are often domain accounts or NTLM hashes that are
   valid beyond the target and after the test. Captured session material mostly expires.
3. **Projects travel.** They get zipped, shared and put in git. A traffic file is handed over on
   purpose; a small secrets file rides along unnoticed.

So: a project file store is reasonable, encrypted by default, and plaintext only as an explicit,
visible choice.

## 5. Proposed design

### 5.1 Backends (pick per project)

`project.toml` `[settings.creds] backend = "keychain" | "vault" | "plain"`. Global `[creds] backend =
"auto"`: keychain when it probes fine, else the Credentials view offers the choice below.

| Backend | Where | Protection |
|---|---|---|
| `keychain` (today) | OS keychain | the OS |
| `vault` (new, recommended fallback) | `<project>/secrets.vault`, 0600 | passphrase, Argon2id + AEAD |
| `plain` (new, opt-in) | `<project>/secrets.plain.toml`, 0600 | file permissions only |
| `command` (later) | an external command, global config | whatever that tool does |

### 5.2 The vault

- **KDF:** Argon2id (64 MiB, 3 passes, 1 lane; parameters stored in the file so they can rise). One
  new crate, `argon2` (pure Rust, MIT OR Apache-2.0). **AEAD:** ChaCha20-Poly1305 from `ring`,
  already in the tree.
- **Format** (`hexe.vault/v1`, one JSON document, atomic write): `{ format, kdf: {alg, m, t, p,
  salt}, check: {nonce, ct}, entries: { "<account>": {nonce, ct} } }`. Each entry is sealed on its
  own with a fresh random nonce; the account name and the project id are the associated data, so an
  entry cannot be moved to another account or project. Account names are visible (they are in
  `credentials.toml` anyway). `check` lets a wrong passphrase be told at once.
- **When the passphrase is asked:** on first use in a session (run an action with a credential, add
  or edit one, "test unlock"), never at project open and never from argv or the environment. Masked
  dialog; the KDF (about 0.5 s) runs off the UI thread.
- **Memory:** the derived key is a `Secret` (wiped on drop), kept until project close or `creds.lock`;
  the passphrase is wiped after derivation. No promise against core dumps or swap (documented).
- **Wrong passphrase:** `Wrong passphrase`, retry, growing delay. **Forgotten:** no recovery.
  `creds.vault_reset` deletes the vault; references stay and show `secret missing`.

### 5.3 The plaintext file

One consent per project; the dialog has no "don't ask again". While active, the Credentials view
header always reads `secrets: plain text file` in the warning colour.

```
┌ Store secrets as plain text? ──────────────────────────┐
│ Passwords, hashes and tokens will be written readable   │
│ to  acme/secrets.plain.toml  (only your user can read   │
│ it). Anyone who gets a copy of this project folder      │
│ gets them. A passphrase vault avoids this.              │
│ [ Use a passphrase vault ]  [ Store as plain text ]     │
│ [ Cancel ]                                              │
└─────────────────────────────────────────────────────────┘
```

### 5.4 "Add a keychain"

- On Linux any Secret Service provider already works (the unavailable text names two). New: `[creds]
  collection = "<name>"` uses a named keyring collection instead of the default (the `keyring` crate
  can address one; to verify); the Credentials view shows which service and collection answered.
- `command` backend, later: `[creds] command = ["pass", "show", "hexe/{account}"]`. Read-only
  (`set`/`delete` answer "managed outside HEXE"), argv not a shell line, timeout, off the UI thread,
  first output line is the secret. **Global `config.toml` only**, never `project.toml`: a shared
  project must not make HEXE run a command.

### 5.5 What stays keychain-only; moving, exporting, sharing

- Plugin secrets and the Apprentice model key are the user's own, not engagement data. They never go
  into a project file (a user-level vault for a headless box is decision 6).
- `creds.move_secrets`: copies every secret to the chosen backend, reads each back, then deletes it
  from the old one. A failure leaves both intact.
- Both files are skipped by findings export, any project export and Coven
  (`CredStore::coven_references` is unchanged: references only, on request).
- HEXE appends `secrets.vault`, `secrets.plain.toml`, `credentials.toml`, `ca/` and `browser/` to a
  `.gitignore` inside the project directory when it creates the first of the two files.
- A copied vault is useless without the passphrase; a copied plain file is not. Deleting a
  credential rewrites the file; old bytes may remain on disk (said in the docs).

Actions (no chords chosen): `creds.choose_backend`, `creds.unlock`, `creds.lock`,
`creds.move_secrets`, `creds.vault_change_passphrase`, `creds.vault_reset`.

## 6. Failure modes and security

- Offline guessing of a weak vault passphrase: Argon2id slows it; the dialog gives a length hint.
- A hostile `project.toml` setting `backend = "plain"` only makes HEXE read a file in that project;
  writing still needs the consent dialog on this machine (consent is recorded in the machine-local
  state directory, not in the project).
- A corrupt vault is moved aside as `secrets.vault.bad` and reported; never silently replaced.

## 7. Out of scope

Hardware tokens, an agent protocol, sharing secrets through Coven, encrypting the traffic database
or the browser profile, a recovery key.

## 8. Plan

| Phase | Content | Size |
|---|---|---|
| 1 | Vault backend, format, unlock dialog, lock action, backend choice in the Credentials view, `.gitignore`, UX spec + tree schema + tutorial checklist | L |
| 2 | Plain backend with consent, `creds.move_secrets`, header warning | M |
| 3 | Named collection, backend/collection shown in the view | S |
| 4 | `command` backend | M |

## 9. Decisions for the user

1. Reverse "no plaintext fallback and no encrypted-file fallback"? **Recommended: yes for the
   encrypted vault.**
   → decided: yes for the encrypted vault (reverses `creds/mod.rs` "no plaintext fallback and no encrypted-file fallback").
2. Also allow the plaintext file, behind the consent dialog? **Recommended: yes** (you asked for it;
   it is opt-in and always labelled).
   → decided: yes, the plaintext file is allowed, opt-in behind the consent dialog and always labelled.
3. With no keychain, what is offered first: vault or plain text? **Recommended: vault.**
   → decided: vault.
4. KDF: Argon2id (one new small crate) or PBKDF2 from `ring` (no new crate, weaker against GPUs)?
   **Recommended: Argon2id.**
   → decided: Argon2id (new crate `argon2`, through `dep-vetter` first).
5. Build the `command` source (phase 4)? **Recommended: yes, later.**
   → decided: yes, later (phase 4).
6. Plugin secrets and the Apprentice key on a box with no keychain: keep them unavailable, or add a
   user-level vault with the same format? **Recommended: user-level vault, after phase 1.**
   → decided: a user-level vault with the same format, after phase 1.
7. Should HEXE write the `.gitignore` into the project directory? **Recommended: yes.**
   → decided: yes.
