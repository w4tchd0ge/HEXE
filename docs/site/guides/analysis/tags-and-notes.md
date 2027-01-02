---
title: Annotate an entity
description: Put tags and a short note on a host, service, path, parameter or finding so you can find it again.
sidebar:
  order: 70
---

You will tag the demo shop's host and write a note on it, so it stands out the next time you open the Map.

![The Map card of 127.0.0.1 with the tag #login-flow and the note Demo shop. Admin panel answers 401. in its Facts section.](../../assets/shots/an-tags-3.svg)

Tags and notes work on any entity of the Map: a host, service, endpoint, parameter, finding and so on. They are saved with the project.

## Steps

1. Open the Map (<kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>m</kbd>) and select the entity, here the host `127.0.0.1`.
2. Run `Add a tag…` from the command palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), or click `Tags` on the card. The `Tags` dialog opens.
3. Type a tag, for example `login-flow`, and press <kbd>Enter</kbd>. The tag is saved at once and appears in the list. A tag uses `a-z 0-9 - _ . :` and starts with a letter; a refused tag shows its reason on the hint line. To add several, paste them one per line.

   ![The Tags dialog for 127.0.0.1 with the tag login-flow in its list next to a Remove button, the Add field below and the counter 1 of 256 tags.](../../assets/shots/an-tags-1.svg)
   *Each tag saves as you add it.*

4. Click `[ Done ]` (or press <kbd>Esc</kbd>) to close the dialog.
5. Run `Edit the note…` from the command palette, or click `Note` on the card. Type the note. <kbd>Enter</kbd> starts a new line.

   ![The Note dialog for 127.0.0.1 with the text Demo shop. Admin panel answers 401. and the Save and Cancel buttons.](../../assets/shots/an-tags-2.svg)
   *A note is plain text, up to 16 KiB.*

6. Click `[ Save ]`, or press <kbd>Tab</kbd> to reach it and <kbd>Enter</kbd>. Clicking outside the window saves too. <kbd>Esc</kbd> closes without saving; if you changed something, HEXE asks first.

In both dialogs <kbd>Tab</kbd> and <kbd>Shift</kbd>+<kbd>Tab</kbd> move between the field, the list and the buttons; the arrow keys move in the list. If a save fails, the dialog stays open with your text.

## Remove a tag or clear a note

- Run `Remove a tag…`, or open the Tags dialog, move to the tag in the list and press <kbd>Delete</kbd> or <kbd>Enter</kbd> (or click `[ Remove ]`).
- To clear a note, empty the text and click `[ Save ]`. HEXE asks first; Cancel is the default.

An entity holds up to 256 tags of up to 256 characters each.

## Result

The card's Facts show the tag and the note. They stay with the project.

## Next

- [Explore the Map](/docs/guides/analysis/map)
- [Record a finding](/docs/guides/analysis/findings)

<!-- covers: entity.* -->
