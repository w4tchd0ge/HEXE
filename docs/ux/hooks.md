# Hooks menu and script hooks (P0.3, P0.5)

Short spec of what is built. The file format, the script API and the limits
are in `docs/CONFIG.md` ("Hooks", "Script hooks"); keys are in
`docs/ux/keybindings.md` §3.11 (`hooks.show`, `hooks.reload`, both unbound).

## What it is

A **hook** runs on traffic without being asked each time: pre-send hooks
change a request on its way out, post-receive hooks look at each recorded
exchange and raise a **flag** (a finding draft in the Extensions activity
log). A **script hook** is a post-receive hook whose check is a small Rhai
script in `scripts/` beside its `hooks.toml`; it returns its own findings.

The **Hooks menu** (`hooks.show`: palette, Space ▸ App `hooks…`) is the one
surface: every loaded hook in run order (the global file's, then the
project's), each a checkable row; `Reload hooks` (`hooks.reload`) last.

## Rows and states

| State | Row | Under the row |
|---|---|---|
| on | `✓ id · phase · [host ·] summary` | |
| off | `  id · … ` + muted `off` | |
| script, on | `✓ id · post-receive · [host ·] script name.rhai` (cut: the host first, the script's name kept) | |
| script with faults | as on | `    ! N fault(s) · <reason>` (cut to fit) |
| script stopped (3 faults) | as on (keeps its `✓`; Enter only turns it off) + muted `stopped` | `    ! stopped · choose "Reload hooks" below to retry`, then `      <last reason>` |

Header rows above the list: `N flags not shown` (flags that never reached the
screen); `N exchanges skipped this session ·` / `  script hooks were busy`
(singular `1 exchange …`; exchanges the script hooks had no room for), then
`no script saw them, so flags may be missing`; and per broken file
`! <global|project> hooks.toml (<dir>) did not load` on one row (the folder
shortened from the left with `…`), `  none of its hooks run until it is
fixed`, `  then Reload hooks` and the reason **whole**, word-wrapped, each
problem on its own row, line number first (QA-2451).

`Enter` or a click toggles a row (the menu re-opens on it; toast `Hook <id>
on|off`, `· this session only` with no file). `Esc` closes. The title carries
a muted `flags N` while flags are unseen.

## Copy

- Script fault, the note in the activity log and in a warning toast
  (`Hook <hook> · <note>`, ≤48 cells): `script failed · <reason>` (toast only
  when no other toast shows); the third fault: `script stopped after 3
  faults · <reason>` (always announced: it replaces any toast short of an
  error); too many findings: `script returned N findings · first 32 kept`
  (once per hook per session; a Reload resets it).
- Busy: warning `Hook scripts busy · N exchanges skipped` (first drop, then
  every 100th).
- A broken file at start: the status line warning is one line,
  `<scope> hooks.toml not loaded · line L, column C · <reason>`.
- A flag: activity `<hook> · <Severity> · <title> · #<row>`, toast
  `Hook <hook> · #<row> · <title>`.

## Recast request rule (QA-2452)

When the shown attempt went out as other bytes than the pane shows, the
request rule says so, focused or not: `hook <id> applied on cast · sent bytes
in Logger`, narrowing to `hook <id> applied on cast`, `hook <id> applied`,
`hooks applied`; with no room beside the title, the title becomes
`Request · hook applied`, else `hook applied` (`vars applied`, `sent h1.1`;
the variables-only note reads `{{variables}} applied on cast`). The status line keeps the
note for the focused editor.

## Tutorial checklist
- Main tutorial:  none (hooks are configuration files an engagement brings; no chapter edits files, and the tutorial never writes the user's settings)
- First visit:    none (the Hooks menu is a menu, not a lens or tool; its empty state says where `hooks.toml` goes and points at docs/CONFIG.md)
- Live tip:       the first hook flag of a session → "A flag is a lead, not a finding · Extensions: {extensions.show}" (short: "Flags are leads · Extensions: {extensions.show}"; "open Extensions and" did not fit 80 columns with the palette route of an unbound key). **Built [P0.5]:** tip `hook-flag` (moment `hook-flag`) in `assets/tutorial/tips.toml`; a script's fault note does not bring it.
- Practice:       none (a practice task would need a file edit outside the app, which no fixed state check covers)
- Last card/help: none (`hooks.show` is in the palette and the Space menu's App group; the last card lists first-day actions only)
- Data and test:  steps in data, test passes (`tutorial::live_tests::the_first_hook_flag_brings_its_tip_once`, and the tip in `every_tip_fits_one_line_at_80_columns_and_its_keys_resolve`)
