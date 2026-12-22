# Accessibility export (`[a11y]`, ST4)

Spec: `docs/arch/semantic-tree.md` §11 (export adapter, spike), §12 (security);
config: `docs/CONFIG.md` `[a11y]`.

With a build that has the `a11y` cargo feature and `[a11y] enabled = true`, HEXE
publishes its window's semantic tree to AT-SPI (Linux) so a screen reader can read it.
Agents read the same tree through the Apprentice's MCP tools `ui_snapshot` / `ui_act`
in every build. There is no new screen, key or mouse target: the export only reads the
tree the window already builds.

## What is exported

- Every node of the window tree that is not `HIDDEN` (a hidden subtree is left out).
- Role: the tree role's nearest AccessKit role (`Lens`/`Place` → region, `StatsBar` →
  toolbar, `RequestView` → multi-line text input or document, `ResponseView` →
  document, `InsertionPoint` → mark, `EntityRef` → link, `Finding` → article,
  `Field` → text input, check box or combo box, `Split`/custom → group; `Opaque` is gone since ST6.2).
- Name: the node's label when HEXE wrote it. A label a target or plugin wrote is moved
  to the description; such text is escaped (controls `\xNN`, hidden/bidi `\u{…}`) and
  the node is marked (AT-SPI class `hexe-untrusted`, MCP `untrusted: true`).
- State: focused (the deepest focused node), selected, disabled, expanded/collapsed,
  read-only, busy, invalid, modal.
- A virtualised list: its total (`size_of_set`), each shown row its place in the
  whole list.
- Actions: only those an agent may be offered (exposure `Read`, or `Act` in the
  reviewed table) whose resolved action is navigation; AT-SPI reaches the primary one
  only (QA-3030). Requests are refused while a dialog, menu or mode is open.

## Tree schema

No new nodes: the export and `ui_snapshot` read the existing window tree
(`docs/ux/shell.md` "Tree schema", `docs/ux/recast.md` "Tree schema") unchanged.

## Tutorial checklist

- Tutorial step: none — a setting for screen-reader users and a build feature, with no
  screen, key or mouse target of its own; a tutorial step could not show anything.
- First-visit tour: none (no new view).
- Live tip: none (a tip cannot be read by the screen reader it would advertise before
  the export is on).
- Practice task: none.
- Last card / help row: none; `docs/CONFIG.md` `[a11y]` documents it. No Settings row yet (the key is set in `config.toml`; a row would reorder the pinned Display section, left for ST5's Settings port).
