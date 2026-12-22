# Proposal BX-E: user extensions in HEXE's browser

Status: approved 2026-12-15 (user: "BX yes" = all six recommended answers). Playtest item BX-E (`docs/playtest-2026-12.md`), top priority (user,
2026-12-15). Written against local `main` at `a09595eb5`. Chromium behaviour marked **V** is to
be verified by test before building, **U** is unverified; nothing here was run.

## 1. The ask

> "HEXE browser should allow loading plugins."

In Chromium "plugins" are extensions (NPAPI/PPAPI plugins are gone). Three kinds exist:
**unpacked folders** (`--load-extension`, no signature, no update URL needed), **`.crx` files**
(signed zip; off-store installs are blocked or prompt-only on most platforms, **U** on Linux), and
**store installs** (downloaded from the vendor's store, auto-updated from its update service).

## 2. Today

- `docs/design/managed-browser.md` §5: `--disable-extensions`,
  `--disable-component-extensions-with-background-pages`, `--disable-default-apps`; `check_argv`
  refuses `--load-extension` and `--disable-extensions-except`.
- Hexglass (`docs/design/hexglass.md` §4, decisions BX0/BX2): with `[browser] extension = true`
  one pair `--disable-extensions-except=<P>/hexglass` + `--load-extension=<P>/hexglass`, built
  from typed values in `crates/hexe-core/src/browser/args.rs`; the guard allows exactly that path,
  never a list, never from `extra_flags`. The T2 idle run with Hexglass loaded showed only the
  known `*.hexe.invalid` residue.
- The egress guarantee: every byte the browser sends goes to HEXE's managed listener (or the
  Hexglass bridge); nothing else contacts the network on its own.

## 3. What loading an extension does to the guarantee

| Surface | Effect | Keeps the guarantee? |
|---|---|---|
| Background service worker, content-script `fetch`, `webRequest` | use the browser's network stack, so go through `--proxy-server` and appear in Traffic | yes (**V**, T2 with a test extension) |
| Update checks (`update_url`) | off under `--disable-background-networking`; if one fires it is proxied | yes, and an unpacked folder updates only when you change it |
| The extension's own telemetry | proxied; recorded like page traffic; refused out of scope when B2's opt-in is on | yes, but visible only as traffic |
| `proxy` permission (`chrome.proxy`) | extension-controlled prefs rank above command-line prefs, so it can replace `--proxy-server` (**U**, likely) | **no** |
| `privacy` permission | can set `webRTCIPHandlingPolicy` and network prediction back on (STUN around the proxy, QA-1766) | **no** |
| `nativeMessaging` | starts a program on the host that may dial out directly | **no** |
| `debugger`, `management` | drive other tabs over CDP; disable or replace Hexglass | weakens the control-channel rules |

So the guarantee holds for ordinary extensions and breaks for five permissions. Those are checked
in `manifest.json`, in both `permissions` and `optional_permissions` (optional ones can be asked
for at run time).

## 4. Options

| | What | For | Against |
|---|---|---|---|
| **A** | User-listed **unpacked folders**, opt-in, pinned by hash, manifest checked | no store traffic, no silent updates, works with the guard's typed-argv model | the user unpacks a store extension once (or loads their own) |
| B | A + store installs | familiar | needs the store and update hosts let through, background networking on, code that changes under you without asking |
| C | A separate "unmanaged" profile with no guarantees | anything goes | is just another browser pointed at the proxy, which the user can already run; two profiles to explain |

**Recommendation: A.** `.crx` unpacking (a signed zip, untrusted input) can come later as phase 3.

## 5. Design (option A)

### 5.1 Config

```toml
# config.toml: the catalogue, for every project
[[browser.extensions]]
name = "cookie-editor"          # letters, digits, - _ ; unique
path = "/home/me/ext/cookie-editor"

# project.toml: which ones this engagement loads
[browser]
extensions = ["cookie-editor"]
```

### 5.2 Launch

- For each enabled entry: the folder must exist, be a directory, hold a `manifest.json` ≤ 1 MiB
  that parses (`serde_json`, untrusted), `manifest_version = 3` (MV2 is Chromium's call, **U**),
  and have **no comma** in its path (Chromium splits the flag on commas).
- **Refused permissions** (in `permissions` or `optional_permissions`): `proxy`, `privacy`,
  `nativeMessaging`, `debugger`, `management`, plus `certificateProvider` and
  `enterprise.*` (could touch the pin). A refused extension is not loaded; the confirm dialog
  says why.
- A `key` that yields Hexglass's id `oepedfibnkakchpgiaefhmoefgpfgkep` is refused.
- **Pin:** a SHA-256 over the folder's files (≤ 2,000 files, ≤ 64 MiB) is recorded when the user
  approves it, in `<state dir>/browser/extensions.toml`, like plugin autoload grants (PC6). Files
  changed since → not loaded until approved again (one question at launch).
- Argv: `--disable-extensions-except=<hexglass>,<a>,<b>` and `--load-extension=` with the same
  list, Hexglass first when on; with Hexglass off the same pair without it. `check_managed_argv`
  allows exactly the list HEXE built from the approved entries; `extra_flags` still may not hold
  either flag. `--disable-component-extensions-with-background-pages` and
  `--disable-default-apps` stay.

### 5.3 How HEXE shows that the guarantee changed

- Launch confirm dialog: one line per extension, `Extension  cookie-editor · cookies, storage ·
  approved 14:02`, or `refused · asks for proxy`.
- Header chip `ext n` (warn colour) while user extensions are loaded; the landing page
  `http://hexe/` lists them.
- Traffic rows whose `Origin` is `chrome-extension://<id>` of a user extension get a source tag
  `ext:<name>` (phase 2), so extension traffic is told apart from page traffic.

### 5.4 UI and tree schema

Settings › Browser › Extensions: the catalogue as an ordered list (path field with K4 completion),
a per-project on/off column, `Approve` after a change. Tree: `Section browser.extensions` › `List`
› `TreeItem ext:<name>` (state: on in project, approved, changed, refused + reason; actions
toggle, approve, remove, edit_path). Extension names and manifest text are **untrusted** (a
folder's `manifest.json` is someone else's). Approve and toggle change what the browser loads and
can send, so they are **not on the agent surface**. Actions (no chords): `browser.extensions.open`,
`browser.extension.toggle`, `browser.extension.approve`, `browser.extension.remove`.

## 6. Egress tests to re-run

With a test extension (MV3, a service worker that fetches an external URL at start and every 5 s,
an `update_url`, a content script that fetches):

- **T0** argv and guard: the list, the comma refusal, the five-plus refusals, the Hexglass-id
  refusal, `extra_flags` still refused.
- **T2** idle 8 s and 60 s: every extension request reaches the listener; nothing leaves directly.
- **T3** typing and WebRTC with the extension loaded.
- **T4** a loopback page on another port is still proxied.
- **New T10**: an extension asking for `proxy` or `privacy` (also as optional) is never loaded;
  run once with the check disabled to show what the check prevents (**V** of the §3 **U** rows).
- Not re-run: T1 (netns not built), T5 (positive control, no HEXE flags), T6 (pin; the refused
  permissions cover it), T7 (no browser), T8 (lifecycle unchanged), T9 snapshots re-taken with the
  dialog line.

## 7. Plan

| Phase | Content | Size |
|---|---|---|
| 1 | Config catalogue + project list, manifest check, hash pin and approval, argv + guard, confirm lines, `ext n` chip, T0/T2/T3/T4/T10 | M |
| 2 | Settings › Browser › Extensions editor, `ext:<name>` row tag, landing page list | S–M |
| 3 | `.crx` import (unpack into the state dir, then as phase 1) | S |

## 8. Decisions for the user

1. Allow user-listed unpacked extension folders (option A)? **Recommended: yes.** → decided: yes (user, 2026-12-15).
2. Also allow store installs (option B)? **Recommended: no.** → decided: no (user, 2026-12-15).
3. A separate unmanaged browser profile (option C)? **Recommended: no.** → decided: no (user, 2026-12-15).
4. Extensions asking for `proxy`, `privacy`, `nativeMessaging`, `debugger` or `management`:
   refuse or warn? **Recommended: refuse.** → decided: refuse (user, 2026-12-15).
5. Are extensions turned on per project or for all projects? **Recommended: project.** → decided: project (user, 2026-12-15).
6. Ask again before loading an extension whose files changed? **Recommended: yes.** → decided: yes (user, 2026-12-15).

## Tutorial checklist
- Main tutorial:  none
- First visit:    none
- Live tip:       first launch with a user extension → "Extensions run inside HEXE's browser; their traffic goes through HEXE · {browser.extensions.open}"
- Practice:       none
- Last card/help: browser.extensions.open — lists the extensions HEXE's browser loads (never a hard-coded key)
- Data and test:  the tip is in the tutorial data and the tutorial test passes (owed until built)
