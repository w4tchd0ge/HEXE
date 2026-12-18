---
title: Store credentials
description: Keep passwords, hashes, tokens and key files for service actions in the OS keychain, referenced from the project.
sidebar:
  order: 80
---

You will add a credential to the project so that service actions (for example an SMB share listing) can use it without the secret ever showing on screen.

![The Map's creds view on a machine without a keychain: the warning Keychain unavailable, no Secret Service is running, the action bar Check again, Add, Edit, Test unlock, Delete, and a message explaining how to start a keychain and that Add stays off until one answers.](../../assets/shots/an-creds.svg)

The secret itself goes to the operating system's keychain only: Secret Service on Linux, Keychain on macOS, Credential Manager on Windows. The project keeps a reference without the secret, in `<project>/credentials.toml` (readable by you only). Secrets never come back to the screen and are never written to the history database, `config.toml` or logs.

The credentials store is used by service actions only. Recast, the proxy and other HTTP tools do not read it.

## Before you start

- A running keychain. On Linux, a desktop session with gnome-keyring, KeePassXC (Secret Service on) or KWallet.

The screenshot above shows the view on a machine without one: HEXE says why (`no Secret Service is running`, `no D-Bus session bus`, `Keychain locked or not answering`), and `+ Add` stays off until a keychain answers. Start or unlock a keychain, then press <kbd>r</kbd> to check again. There is no file fallback: without a keychain no credential can be stored, and actions that need one are disabled.

## Steps

1. Open the Map (<kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>m</kbd>) and click `creds`, or run `Show credentials` from the command palette. The first line names the keychain (`Keychain: <name>`).
2. Press <kbd>a</kbd> (`Add credential…`). The `Add credential` form opens.
3. Fill in the fields; <kbd>Tab</kbd> moves to the next one:

   | Field | Content |
   |---|---|
   | `Label` | Required. Shown as `«cred:<label>»` wherever the secret would be. |
   | `Kind` | `Password`, `NTLM hash`, `Token` or `Key file`. <kbd>←</kbd> / <kbd>→</kbd> or <kbd>Space</kbd> changes it. |
   | `User` | `{creds.user}` in an action; may be empty. |
   | `Domain` | `{creds.domain}` in an action; may be empty. |
   | `Key file` | For key files only: the absolute path of the private key. |
   | `Hosts` | Hints: addresses, names or `*.domain`. The credential is listed first for these hosts. |
   | `Password`, `Hash`, `Token` or `Passphrase` | The secret (its name follows the kind). Required, except a key file's passphrase. |

   The secret field shows one `•` per character and refuses copy and cut. When you edit a credential, a stored secret shows as eight `•`; leave it empty to keep it.
4. Save the form. The list shows the credential's `Label`, `Kind`, `User`, whether a `Secret` is stored, and its `Hosts`.

## Manage credentials

| Key | Action |
|---|---|
| <kbd>a</kbd> | Add a credential |
| <kbd>F2</kbd>, <kbd>Enter</kbd> or a double click | Edit the selected one |
| <kbd>t</kbd> | Test that the secret can be read from the keychain (the keychain may ask you to unlock it) |
| <kbd>Delete</kbd> | Delete it; HEXE asks first, Cancel is the default |
| <kbd>r</kbd> | Check the keychain again, after you started or unlocked one |

## Use a credential in a service action

1. In the Map, select a service, for example an SMB service, and press <kbd>r</kbd> to open `Run ▸`.
2. Choose an action that needs a credential, such as `nxc: shares (password)`, and pick the credential from its submenu. Credentials hinted for the host come first.
3. Review the command. It shows `«cred:<label>»`, never the secret. Confirm.

How the secret reaches the tool:

- **As a file** (`{creds.file}`, used by the built-in nxc password and hash actions): a one-line file readable by you only, in the job's private folder, deleted after the run. A secret with a line break is refused.
- **As an environment variable**: a user action in `[[actions]]` sets `secret_env` to the variable name.
- **On the command line**: only when a user action sets `secret_in_argv = true`. Other local users can see it there, so every run warns and asks.

In the stored command and the job's output, HEXE replaces the secret and its common encodings with `«cred:<label>»`. For the nxc credential actions, set `Domain`; for a local account use the host's NetBIOS name. See [Run tools](/docs/guides/tools/run-tools).

In the [example project](/docs/guides/workspace/example-project), the view works and you can add a credential if your machine has a keychain, but no action can use it there: external tools do not run in the example project.

## Result

The credential is listed with its kind, user and host hints, `Test unlock` reads its secret from the keychain, and service actions offer it by label.

## Next

- [Run tools](/docs/guides/tools/run-tools)
- [Explore the Map](/docs/guides/analysis/map)

<!-- covers: creds.view, creds.add, creds.edit, creds.test, creds.delete, creds.recheck, creds.keychain, creds.references, creds.use_in_action, creds.file_delivery, creds.env_delivery, creds.argv_delivery, creds.masking, creds.secret_field -->
