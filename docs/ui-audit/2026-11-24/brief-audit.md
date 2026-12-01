# Screen auditor brief (audit pass 2)

You audit one group of closely related screens of hexe against the
hyperskills TUI design skill. You change no source code.

## Read, in this order

1. `brief-common.md`, all of it. **Do its section 0 first: load the skill
   (`hyperskills-tui-design`) and read both reference files in full.**
2. `conventions.md`, all of it. It is the shared baseline: section 1 is what
   a screen must do to count as consistent, section 3 the known splits with
   rulings (`CONV-nn`), section 4.6 the app-wide findings (`GLOBAL-nn`),
   section 5 hostile content. Read its "tooling traps" at the top before you
   send a single key.
3. `tools/README.md`.
4. `inventory.md`: section 0, your group's table rows, your row of §19,
   §20–21. `keymap.md`: §1, the tables of your contexts, §3.1/3.2 rows that
   touch your contexts, §7 and §8 rows for your files.
5. The capture index of the agent that captured your group
   (`captures/before/cap?-index.md`, named in your prompt): the rows for
   your screen ids, the oddities column, its inventory check.
6. Your captures: `captures/before/<screen-id>/<WxH>__<state>.txt` (and
   `.ansi` for colour, focus styling and escape leakage). Look at every
   screen id of your group at **80x24, 120x40 and 200x60**.
7. Your source files (§19 "Owns" column) as needed to explain what you see
   and to give `file:line`.

You may run your own isolated instance (`tools/hx.sh`, names prefixed with
your tag, ports from your range) to try interactions, reproduce an oddity
or take a capture that is missing. Save extra captures under
`captures/before/<screen-id>/` with a new state name (never overwrite or
delete an existing file, never touch another group's folder) and mention
them. Localhost only; never run an external tool against anything.

## What to audit

For each screen id of your group, against the skill's own sections:

- **Layout paradigm fit** ("Choose the Layout from the Work" and
  `app-patterns.md`): does the layout match the repeated action and keep the
  needed data in view? Stable panel roles?
- **Behaviour at the three sizes** ("Responsive Behavior"): clipping,
  overflow, a selected item scrolled out of view, secondary panels that
  collapse and whether state is kept, anything broken at 80x24.
- **Keybinding layers and footer hints** ("Input, Focus, and Editing"): are
  the screen's main actions in the footer; is every footer hint true in this
  state; are printable keys safe in text fields; hard-coded keys that are
  shown nowhere.
- **Focus**: visible, survives NO_COLOR (see `conventions.md` §1.2), restored
  after an overlay closes.
- **Help**: are this screen's bindings in the help overlay under "Here";
  anything the screen can do that neither help, footer, menu nor palette
  shows.
- **Dialogs**: target and consequence stated, default button, key line,
  focus return; confirmation proportional to reversibility.
- **Colour slots and 16-colour fallback** ("Visual Hierarchy and
  Accessibility", "Terminal Capability Policy"): meaning carried by hue
  alone, dim text that is hard to read, status without text or shape.
- **Rendering and motion**: flicker, stale cells, spinners without state,
  anything that redraws wrongly after resize.
- **The anti-pattern table.**

And also:

- the **empty, loading and error states**: do they exist, do they say what
  happened and what to press next;
- **mouse and keyboard parity** (hexe's rule: everything the mouse can do
  has a key, and the main actions are clickable): list anything mouse-only,
  and any main action with no click target;
- **hostile or awkward content**: very long lines, binary bodies, ANSI
  escape sequences and wide Unicode from a target server must not break the
  layout or reach the terminal unescaped. Check the hostile captures of your
  group; reproduce if your group shows server data and has none;
- **first-time legibility of the witch names**: can someone new tell from
  the screen what this component does? (Never propose a rename.)
- the **pivot path**: from this screen, how many steps to a ready-to-send
  request or to the related entity; where is copy-paste needed.

Do not re-report a `GLOBAL-nn` item or an app-wide `CONV-nn` ruling as your
own finding. Where a `CONV-nn` "local fix" ruling applies to one of your
screens, write a finding for your screen that cites it and names the exact
place to change. Where your evidence contradicts `conventions.md`, say so.

## Findings

Write `audit/<group-tag>.md` (the tag is in your prompt). Start with a
5-line summary and a list "works well, leave alone" (concrete). Then the
findings. **A finding without evidence from a capture or the code does not
go in.** Each finding:

```
### <PREFIX>-NN  <title>
- Severity: blocker | major | minor | polish
- Screen: <screen-id>   Sizes: <which>
- Evidence: captures/before/<id>/<file>.txt (quote the 1–6 relevant lines), and path:line
- Skill: <section heading of the skill it breaks> (and CONV-nn if it applies)
- Change: what the user will see or do differently (not how to code it)
- Acceptance: checkable from a capture or a key sequence (give the keys and the expected text/position)
- Bucket: fix now | needs owner decision   (for the latter: 2–3 options and your recommendation)
- Files: the source file(s) a fix would touch
- Verified by: capture | live run | code only
```

Severity: **blocker** = a task can't be completed, or the screen is broken
at a supported size (80x24, 120x40, 200x60). **major** = slows down or
misleads on a common task. **minor**, **polish**.

Bucket: **fix now** = local and clearly better: missing or wrong footer
hints and help entries, clipped or broken layout at a supported size,
unclear focus, missing empty/loading/error states, contrast and
colour-fallback problems, a binding in one screen that contradicts what the
same key does everywhere else, unescaped control characters, an action the
screen offers that does nothing. **needs owner decision** = changes a
screen's whole layout, changes a binding app-wide, changes the palette or
overall look, removes something, adds a dependency, or the skill's advice
conflicts with the owner's three design decisions (`brief-common.md` §1).
Default chords are the owner's to design: report the friction, never
propose a final chord; a fix-now finding may not introduce a new default
chord (it can add a menu row, a footer hint for an existing binding, a
click target, a palette entry).

Use the PREFIX given in your prompt and number from 01. Order by severity.
End the file with: "Noticed, left alone" (things outside your group, with
evidence, one line each), "Could not verify", and "Extra captures taken".

Be skeptical of the capture indexes: several of their oddities were tooling
artefacts (see the traps). Reproduce anything you rate major or blocker in
a live instance before you write it, and say so in "Verified by".

Stop your instances when done. Final message, at most ~250 words: verdict,
counts by severity and bucket, the three most important findings by id and
title, the file path.
