# Proposal C2: HEXE's browser may outlive HEXE

Status: approved 2026-12-13 (user: all as recommended). Playtest item C2 (`docs/playtest-2026-12.md`). Written against
local `main` at `9c8ea63c0`. Chromium behaviour marked **V** is to be verified by test before
building; nothing here was run.

## 1. The ask

> "When exiting HEXE, ask if HEXE's browser should be closed too. If not, keep
> it running. Keeping it running should be the default, the same way it
> shouldn't close on HEXE's crash."

## 2. Today

- `crates/hexe-core/src/browser/process.rs`: the browser is a child in its own process group,
  `kill_on_drop(true)`, stderr piped into a 500-line scrollback held in HEXE's memory. `Drop for
  Running` kills the group. `setpriv` (when found) sits in front of it so it also dies when HEXE is
  killed.
- `crates/hexe-tui/src/engine/browser.rs`: the browser's only proxy is a listener inside the HEXE
  process on `127.0.0.1:0`. Quit, project switch and `browser.close` send SIGTERM to the group,
  SIGKILL after 3 s.
- `crates/hexe-core/src/browser/profile.rs`: a `throwaway` profile is removed when the launch is
  dropped; a stale `SingletonLock` is cleared, a live one refuses the launch.
- `crates/hexe-tui/src/dialog.rs`: the quit dialog (`Dialog::quit`) can carry one checkbox.

## 3. Decisions this touches

- **Asks to reverse** `docs/design/managed-browser.md` §3: "HEXE never leaves the browser running: a
  browser that outlives its listener would keep talking to a dead or reused port." Test T8 ("quit,
  project close and a SIGKILL of HEXE … leave no browser process") is reversed with it.
- **Asks to change** §8: "the managed browser gets its own listener, `127.0.0.1:0` (ephemeral),
  bound only while it runs" and §12: "the browser is killed before the listener closes so a reused
  port never receives its traffic". The reason behind both must still hold. Section 4 keeps it.
- Kept as they are: per-project CA pinned at launch, the self-traffic list,
  `ScopeMode::ManagedBrowser`, loopback only, "never tunnelled", the argv guard, B2 (refusing out of
  scope is opt-in).

## 4. Proposed design

### 4.1 The hard problem

A browser whose proxy is gone must not (a) connect directly, and must not (b) send its traffic to
whoever binds the old port next. For (a): with a fixed `--proxy-server` Chromium does not fall back
to a direct connection; it shows its own `ERR_PROXY_CONNECTION_FAILED` page (**V**, a new test). For
(b) a stable port number alone is not enough: any local process could bind it while HEXE is away and
receive cookies and plain-HTTP bodies.

### 4.2 A keeper process owns the browser and its port

A small process, `hexe --browser-keeper` (same binary, hidden mode, like `--render-worker`), is
started by HEXE with `setsid`. It, not HEXE, is the browser's parent. It lives exactly as long as
the browser.

- **It binds the browser's port** (`127.0.0.1:<port>`) and keeps it bound the whole time. The port
  is never free while the browser lives, so (b) cannot happen. The port is picked once per project
  and stored, so a restarted browser keeps its origin-bound state.
- **It holds no policy and no key.** While HEXE is attached it passes each accepted connection (the
  file descriptor, over a Unix socket) to HEXE's managed listener. Scope, self-traffic list,
  interception, the project CA and recording all stay in HEXE, unchanged.
- **While HEXE is gone it refuses everything.** Plain HTTP gets a fixed `503` page: `HEXE is not
  running · open project <name> in HEXE to continue · nothing was sent`. An HTTPS `CONNECT` gets
  `503`; Chromium then shows its own `ERR_TUNNEL_CONNECTION_FAILED` page (**V**), because the keeper
  has no CA key to speak inside TLS. Nothing is dialled, nothing is recorded.
- It drains the browser's stderr into `<project>/browser/browser.log` (0600, capped at 1 MiB,
  rotated once). HEXE reads the tail for the Jobs item.
- When the browser exits it removes a throwaway profile, deletes its state file and socket, and
  exits.

This is the relay of managed-browser.md §10 (designed, not built) turned into the lifetime owner.
With `isolation = "netns"` the keeper is what runs inside the namespace, and (a) holds by
construction instead of by test.

### 4.3 Files (all under `<project>/browser/`, directory 0700)

`keeper.toml` (0600, written atomically by the keeper): format version, keeper pid and its start time
(from `/proc/<pid>/stat`, guards pid reuse), browser pid, port, a random token, the CA pin the browser
was launched with, the profile kind or throwaway path, the HEXE version. `keeper.sock` (0600): the
Unix socket HEXE attaches to.

### 4.4 Attach, detach, adopt

- **Attach** (launch or adoption): HEXE connects to `keeper.sock`, checks the peer's uid and pid
  (`SO_PEERCRED`) against `keeper.toml`, sends the token and its version. The keeper then forwards
  connections. One HEXE at a time.
- **Detach** (clean quit with the box unticked, or a crash): the socket closes. The keeper switches
  to refusing. Crash and clean quit are the same path, so the crash case needs no handler in HEXE.
- **Adopt** (project opened): if `keeper.toml` exists and the keeper answers, HEXE attaches without
  asking and the Jobs item reappears as `HEXE's browser · running since 14:02 · adopted`. If the pid
  is gone or the start time differs, the files are stale and are removed.
- **Refused adoption**, each with one line and `[ Close that browser ]`: the project CA changed
  since launch (pin mismatch), the keeper speaks another protocol version (HEXE was upgraded), the
  token is wrong.
- A throwaway profile keeps living with its browser and is deleted by the keeper, not by HEXE.
  HEXE's start-up sweep skips a directory a live keeper names.
- Policy continuity: scope and `block_out_of_scope` are read by HEXE per request, so an adopted
  browser gets the project's current rules at once.

### 4.5 UI

Quit dialog while the browser runs (the box is unticked by default):

```
┌ Quit hexe? ────────────────────────────────────────────┐
│ HEXE's browser stays open. Its pages will not load      │
│ until this project is open in HEXE again.               │
│ [ ] Close HEXE's browser too                            │
│ <quit key> quits · Esc stays                            │
└─────────────────────────────────────────────────────────┘
```

Closing or switching the project asks the same way. Actions (no chords chosen): `browser.close`
(exists; closes through the keeper), `browser.detach` (leave it running, drop the Jobs item),
`browser.adopt` (retry after a refusal). Setting: `[browser] on_quit = "ask" | "keep" | "close"`,
default `ask` with the box unticked. Tree schema: the Jobs item is one node with these actions; the
dialog checkbox is a node, so no new chrome.

## 5. Failure modes and security

- **Lingering sessions.** A browser left open keeps logged-in target sessions on screen after the
  engagement tool is gone. The dialog says it stays; the profile is already documented as sensitive.
- **Other local processes** can reach the port, as today. Detached they get the refusal; attached
  they get the managed listener's strict rules.
- **Keeper killed:** the port frees and the browser shows the proxy error. The browser is not killed
  by this. HEXE sees a stale file with a live browser pid and offers `[ Close that browser ]` only;
  it never adopts a browser that has no keeper, because the port's history is unknown.
- **HEXE never signals a pid it read from a file** without the start-time check and the socket
  handshake.
- **Machine reboot:** all gone; stale files are removed at the next open.
- **Not Linux/unix:** today's behaviour stays (closed with HEXE); the dialog shows the box ticked
  and greyed with the reason.
- **Example project (tutorial):** always closed with HEXE; its project directory is temporary.

## 6. Out of scope

A HEXE-styled offline page for HTTPS hosts (needs the CA key outside HEXE); restoring a browser
after a reboot; several browsers per project; the keeper recording or queueing traffic while HEXE is
away.

## 7. Plan

| Phase | Content | Size |
|---|---|---|
| 0 | Tests for the two **V** points on the installed Chromium | S |
| 1 | Keeper mode, fd passing, state file, stderr file, fixed project port | L |
| 2 | Detach on quit and crash, adoption, refusals, throwaway handling | M |
| 3 | Quit/switch dialog, `on_quit`, Jobs item states, UX spec + tree schema + tutorial checklist | M |
| 4 | netns isolation on the keeper (§10), reversal of T8, new lifecycle tests | M |

## 8. Decisions for the user

1. Reverse "HEXE never leaves the browser running"? **Recommended: yes**, with the keeper, so the
   reason behind the old rule still holds.
   → decided: yes, with the keeper (reverses `docs/design/managed-browser.md` §3 "HEXE never leaves the browser running" and test T8).
2. Keeper process, or only a fixed port with no keeper (simpler; the old port can be taken by
   another local process while HEXE is away)? **Recommended: keeper.**
   → decided: keeper process.
3. On the next start, adopt a running browser without asking? **Recommended: yes**, with a toast.
   → decided: yes, adopt without asking, with a toast.
4. Does switching or closing the project ask the same question as quitting? **Recommended: yes.**
   → decided: yes, the same question as quitting.
5. Default of `[browser] on_quit`: `ask` with the box unticked, or `keep` with no question?
   **Recommended: `ask`, unticked.**
   → decided: `ask`, with the box unticked.
6. Should a detached browser close itself after a time with no HEXE? **Recommended: no** (you asked
   for it to stay).
   → decided: no, a detached browser does not close itself.
