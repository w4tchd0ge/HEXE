# Capture agent brief (step 2 of the UI audit)

You capture screens; you do not audit them and you change no source code.
Read `brief-common.md` first (all of it), then `tools/README.md`, then the
sections of `inventory.md` for your groups (section 0, your groups' tables,
section 19 row, sections 20–21) and your contexts in `keymap.md`.

## What you produce

For the audit groups named in your prompt:

1. **A replayable capture script** `tools/cap/<tag>.sh` (bash, sources
   `tools/cap/lib.sh`, takes one argument `before|after`). Running it again
   after the fixes must reproduce the same screens in the same states, so:
   - it starts fresh instances itself (`fresh`), named `<tag>-…`, and stops
     them at the end; no dependence on leftover state;
   - it navigates by key sequences or mouse clicks that are unlikely to
     change when a footer hint or label changes (prefer action keys, the
     palette `Ctrl+P` + typed action name + Enter, or the Space menu, over
     counting arrow presses through long lists);
   - it uses only ports from your port range for anything you start
     yourself (the example project picks its own);
   - each capture goes through `shot` / `shot3`, so files land in
     `captures/<phase>/<screen-id>/<WxH>__<state>.txt` and `.ansi`. Use the
     inventory's screen ids exactly. `<state>` is a short kebab-case name:
     `data`, `empty`, `loading`, `error`, `focus-list`, `focus-editor`,
     `menu-open`, `hostile-ansi`, `hostile-wide`, `hostile-long`,
     `hostile-binary`, `nocolor`, `16color`, …
2. **The captures themselves** under `captures/before/` (run your script
   with `before`). For every screen id in your groups that is reachable:
   - realistic data at **80x24, 120x40 and 200x60** (`shot3`). If a state
     does not survive a resize (an overlay closes, focus is lost), capture
     each size from a fresh navigation and write that down: it is evidence;
   - its **empty** state, its **loading** state and its **error** state
     where the inventory names one and you can reach it on localhost
     (a `--temp` project is empty; the hostile origin's `/slow`, `/hang`,
     `/reset` and the example project's refusal of other origins give
     loading and error states; a deliberately broken `config.toml` in your
     instance's own config dir gives the config error states);
   - where the screen shows data from a target server: **hostile content**
     captures (`/ansi`, `/ansihdr`, `/wide`, `/long`, `/binary`, `/badutf`)
     at 80x24 and 120x40;
   - focus variants: one capture per focusable pane with that pane focused
     (120x40 is enough);
   - for group 1 (shell) only: the main screen under `HX_ENV="NO_COLOR=1"`,
     `HX_ENV="COLORTERM= TERM=xterm"` (16-colour) and
     `HX_ENV="COLORTERM= TERM=xterm-256color"`, state names `nocolor`,
     `16color`, `256color`.
   Do not chase completeness at the cost of correctness: a capture whose
   file name says one thing while the screen shows another is worse than a
   missing one. Look at every capture you keep (`cat` the `.txt`).
3. **`captures/before/<tag>-index.md`**: one row per capture set:
   screen id · state · sizes · how it was reached (exact keys) · one line
   on what is visible · anything odd you saw (clipped text, overflow, lost
   focus, a key that did nothing). Then a section **Inventory check** for
   your groups: for each screen id `confirmed` / `not reachable (why)` /
   `differs from inventory (how)`, the answers to the items of inventory
   sections 20–21 that fall in your groups, and any surface you found that
   the inventory does not list. Then **Could not capture** with reasons.

You are not auditing, but you are the first person to look at these
screens at three sizes: put every oddity in the index's last column. The
auditors read it.

## Limits

- Localhost only, your own instances only (see `brief-common.md` §2).
  Never run a scan, tool or request against anything but your instance's
  demo shop or your own hostile origin on 127.0.0.1. If a screen can only
  be populated by running an external tool (nmap, ffuf, nxc, a browser),
  do not run it against anything; capture the confirm/review dialog and
  cancel, and note it. The Oracle stays Off. The Apprentice gets no API key.
- Do not edit anything outside `docs/ui-audit/2026-11-24/`. No cargo, no
  git commits.
- Time-box: if one state costs more than ~15 minutes to reach, write it
  under "Could not capture" and move on.
- Stop every instance and kill every origin you started (by PID).

Final message (≤250 words): counts (screen ids covered / not reachable,
capture files), the script path, the index path, and the five most
striking oddities.
