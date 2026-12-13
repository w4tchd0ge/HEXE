# UI/UX audit 2026-11-24: common brief for every subagent

Read this whole file before doing anything else. It is the same for every
agent in this run; your own task is in the prompt you were given.

## 0. First action: load the standard

The standard for this audit is the **hyperskills TUI design skill**. Load it
as your first action:

- If you have a `Skill` tool: invoke `hyperskills-tui-design`.
- Otherwise read these three files **in full** (they are short):
  - `/home/user/.claude/skills/hyperskills-tui-design/SKILL.md`
  - `/home/user/.claude/skills/hyperskills-tui-design/references/app-patterns.md`
  - `/home/user/.claude/skills/hyperskills-tui-design/references/visual-catalog.md`

Either way also read the two reference files. Nothing in this brief is a
substitute for the skill's text. Cite the skill by section heading (for
example "Input, Focus, and Editing › Modal dialog" or "Anti-Patterns › Global
mnemonic shortcuts consume text input") whenever you say something breaks it.

The repo also has its own house style at `.claude/skills/hexe-tui-design/`
and `docs/ux/*.md`. Those describe hexe's existing intent and are useful
context, but the hyperskills skill is what findings are judged against.

## 1. What hexe is (the owner's words)

hexe is my terminal-native web security testing tool, an alternative to
other proxy software, written in Rust with ratatui. I'm building it because
other proxy software is unfriendly to work in, so the interface is the point of the project. Three
design decisions are deliberate, and where they differ from the skill's
defaults, they win:

- Keyboard-first, with the mouse as a real second input: click, scroll, drag
  to resize the request/response panes. The skill treats mouse support as
  optional. For hexe, audit parity instead: everything the mouse can do has a
  key, and the main actions are clickable.
- The core idea is the entity graph and pivoting. Hosts, ports, endpoints,
  params, creds and findings are linked, and getting from a finding or scan
  result to a request that is ready to send should take very few steps and no
  copy-paste. Friction on that path matters more than polish anywhere else.
- Component names are witch-themed on purpose (Recast, Canary, Oracle,
  Transmutations, Coven, Apprentice, Quick Cast). Don't propose renaming
  them. Do check whether someone new can tell from the screen what each one
  does.

## 2. Hard rules

- **Localhost only.** hexe sends real traffic. Use only the bundled example
  project (`--example`, a demo shop served on 127.0.0.1) and loopback. No
  scan, request, DNS lookup or tool run against any other host. Do not enable
  a public OAST/interactsh backend. Do not start the Apprentice against a
  real model/API.
- **Your own instance.** Every agent that runs hexe uses its own state
  directories and its own tmux session (section 3). Never use the user's real
  `~/.config/hexe` or `~/.local/state/hexe`. Never attach to or send keys to
  a tmux session you did not create. Never use `DISPLAY`/X input.
- **Do not `git push`.** Do not touch other worktrees under
  `.claude/worktrees/` or other branches.
- **Judge rendered output.** A finding about layout, colour, focus, footer or
  help needs a capture as evidence, plus the `file:line` that produces it.
  Reading draw code alone is not enough; say so explicitly if code is all you
  could check.
- **Stay in scope.** Do what your prompt asks; note anything else you see in
  a "noticed, left alone" list.
- **Output goes to files** under `docs/ui-audit/2026-11-24/` as your prompt
  says. Your final message is a short summary (at most ~300 words): verdict
  first, counts, file paths, blockers.
- Kill your tmux session and remove your scratch state when done.

## 3. How to run and capture hexe

The audited binary is prebuilt (do not rebuild it unless your prompt says you
are an implementer):

    /home/user/.cache/hexe-ui-audit/bin/hexe-before   (a frozen copy; override with HEXE_BIN=…)

Use the helper script; it gives each run isolated dirs and a detached tmux
session at a fixed size:

    docs/ui-audit/2026-11-24/tools/hx.sh start <name> <cols> <rows> [hexe args…]   # default args: --example
    docs/ui-audit/2026-11-24/tools/hx.sh keys  <name> <tmux send-keys args…>       # e.g. keys a1 C-r  /  keys a1 -l 'text'
    docs/ui-audit/2026-11-24/tools/hx.sh cap   <name> <out-basename>               # writes <out>.ansi (with colour codes) and <out>.txt (plain)
    docs/ui-audit/2026-11-24/tools/hx.sh size  <name> <cols> <rows>                # resize the window
    docs/ui-audit/2026-11-24/tools/hx.sh click <name> <col> <row> [button]         # SGR mouse press+release, 1-based cell
    docs/ui-audit/2026-11-24/tools/hx.sh wheel <name> <col> <row> up|down
    docs/ui-audit/2026-11-24/tools/hx.sh drag  <name> <c1> <r1> <c2> <r2>
    docs/ui-audit/2026-11-24/tools/hx.sh stop  <name>                              # kills the session, deletes its state
    docs/ui-audit/2026-11-24/tools/hx.sh ports <name>                              # prints the proxy and demo-shop addresses of this instance

`<name>` must be unique to you: prefix it with your agent tag from the prompt
(for example `recast-a`). State lives in
`/home/user/.cache/hexe-ui-audit/<name>/`. The example project picks free
loopback ports by itself (proxy 8080 upward, shop 9000 upward), so parallel
instances do not collide; read the real ones with `hx.sh ports` or from the
status bar.

Sizes that matter: **80x24, 120x40, 200x60**. After `keys`, wait briefly
(`sleep 0.3`) before `cap`. `.txt` captures are easiest to read; use the
`.ansi` one when judging colour, focus styling or escape leakage
(`cat -v file.ansi | less`, or grep for SGR codes).

tmux forwards only what tmux understands: the kitty keyboard protocol is not
active inside it, so `ctrl+shift+letter` chords arrive as plain `ctrl+letter`
or not at all. Use the documented Alt fallbacks, the command palette, the
Space menu or the mouse to reach those actions, and record "could not send
chord X under tmux" rather than calling the binding broken.

To put traffic in the example project, send requests through this instance's
proxy to this instance's demo shop only, e.g.

    curl -s -x http://127.0.0.1:<proxy-port> http://127.0.0.1:<shop-port>/

`docs/ui-audit/2026-11-24/tools/README.md` lists helper notes found so far
(how to seed hostile responses, etc.).

## 4. Where things are

- `inventory.md`: every screen, with its id, source files, how to reach it.
- `keymap.md`: every binding per context/mode.
- `conventions.md`: the conventions hexe already follows and the known
  cross-screen disagreements (exists from audit pass 1 on).
- `captures/before/<screen-id>/…`: captures taken before any fix.
- TUI source: `crates/hexe-tui/src/` (`tools/<tool>/` per tool, `ui/`,
  `shell/`, `theme/`, `keymap/`, `help/`, `menu/`, `palette.rs`,
  `dialog.rs`, `toast.rs`, `tutorial/`, `onboarding/`, `hit.rs`).
  Default keymap: `crates/hexe-tui/assets/keymap.default.toml`.
- Project rules: `CLAUDE.md` (architecture rules; rendering is a pure
  function of state; `Action` is the single input choke point).
