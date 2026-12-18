---
title: Learn with the tutorial
description: Start, pause, resume and reset HEXE's built-in tutorial, and use the practice tasks.
sidebar:
  order: 25
---

You will start HEXE's built-in tutorial, pause it and pick it up again, and know what each of its eight chapters teaches. The tutorial runs in the example project: "You are testing the Acme demo shop. Three things are wrong with it. Find them." It takes about ten minutes.

![The first tutorial card over Traffic: Tutorial · Look around, leads found 0 of 3, the text Someone browsed the Acme demo shop for you. These are the 20 requests HEXE saw, and the buttons Show me, Next, Back and Skip.](../../assets/shots/start-tutorial-card.svg)

## Before you start

- HEXE is installed.

## Steps

1. Start HEXE in the example project:

   ```sh
   hexe --example
   ```

2. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>k</kbd> (**Start the tutorial** in the navigation menu's Learn block; also in the command palette). The first card, **Tutorial · Look around**, appears.

3. Do what the card says. There are three kinds of step:
   - a **look** step lights a part of the screen: read it, then press <kbd>Enter</kbd> or click `[ Next ]`;
   - a **press** step names a key: press it, or click the lit control;
   - a **do** step asks for a result (a filter applied, a body changed, a finding made): reach it any way you like, by keyboard or mouse. Steps with several parts tick them off one by one.

4. To pause, press <kbd>Esc</kbd> when nothing else is open. The bottom line says `Tutorial paused · Ctrl+G k continues`. Your progress is kept, also after you quit.

5. To resume, press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>k</kbd> (the row now reads **Continue the tutorial**). The tutorial map opens: the eight chapters with a mark on those you finished. `[ Continue ]` (or <kbd>Enter</kbd>) goes on where you left off; click a chapter to play it again.

   ![The tutorial map: the eight chapters from 1 Look around to 8 Settings with their minutes and topics, leads found 0 of 3, and the buttons Continue, Start over and Close.](../../assets/shots/start-tutorial-map.svg)

## Result

The tutorial runs, pauses with <kbd>Esc</kbd> and continues from the navigation menu. When the last chapter is done, a card lists the leads you found and the keys you learned, and offers `[ Keep exploring ]`, `[ Set up my browser ]` and `[ Open a project ]`.

## Start it from your own project

**Start the tutorial** works in any project. Outside the example project HEXE asks **Start the tutorial?**:

- <kbd>Enter</kbd> (`Restart`) restarts HEXE into the example project and starts there. Your project is closed and comes back when you close the example project.
- <kbd>w</kbd> (`Without sending`) stays in your project and skips the two chapters that send requests (Recast and Scan).
- <kbd>Esc</kbd> stays and does not start.

If you chose **Full tutorial** at the first start, HEXE does the restart for you ([The startup prompt and first run](/docs/guides/workspace/startup)).

## When you are stuck

- The card's buttons help: `[ Show me ]` lets HEXE do the step and says what it did; `[ Take me back ]` (offered when the lit part is no longer on screen) returns to where the step starts; `[ Back ]` goes to the previous step; `[ Skip ]` skips the rest of the chapter. Each is also a palette action, with no default key.
- An action the step does not allow does not run; the card adds a `Not yet · …` line instead.
- After ten seconds without the right action the card switches to plainer words, and after three keys that do nothing the help hint lights up.
- The words on the cards are built from your keymap, so a key you rebound shows as you bound it. The keys on this page are the defaults.

## What each chapter teaches

| # | Chapter | Minutes | You learn |
|---|---|---|---|
| 1 | Look around | 1 | The request list, the top line, moving the selection, the bottom line, the help overlay, <kbd>Esc</kbd>. |
| 2 | Traffic | 2 | Filter to the failed request, peek it, read the stack trace (lead 1), brief and raw views, open the exchange, go back, clear the filter. |
| 3 | Getting around | 1 | The navigation menu and its one-letter rows, the Space menu, the command palette. |
| 4 | Map | 1 | The host › service › path tree, opening rows, `unseen` rows, one row per method, the card's Facts and Next, showing a path's requests in Traffic. |
| 5 | Recast | 3 | Send the cart request to Recast, cast it, change `qty` to `-3`, cast again (lead 2), step through attempts, read the change marks, make a finding. Sends requests. |
| 6 | Insertion points | 1 | Open the search request, show its insertion points, move between them to `param.value q`. |
| 7 | Scan | 2 | List the checks at a point, run Reflected input, watch the scan on the bench, open the issue, read the evidence (lead 3), make a finding, see rerun. Sends requests. |
| 8 | Settings | 1 | Open Settings, find a setting by typing, change the theme (it goes back when the chapter ends), where Keymap and Tutorial are. |

The chapters add up to about ten minutes (the minutes above sum to twelve).

## Practice tasks

After the tutorial, or instead of it, try the practice tasks: press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>b</kbd> (**Practice tasks**). Ten unguided tasks in the example project tick themselves off when you do them; each has a `[ Hint ]`. Outside the example project the card offers `Open example project`.

![The Practice box: Tasks for you in the demo shop, each ticks itself off, 0 of 10 done, ten tasks from Find the request that redirects to Find a passive issue in the demo shop, each with a Hint button.](../../assets/shots/start-tutorial-practice.svg)

The tasks: Find the request that redirects · Read an account you should not · Cast two requests as a group · Run the scan again with a recipe · Decode a value and edit it · Find a path nobody has requested yet · Make a withheld variable fill · Tag a host you will come back to · Turn the prefs cookie dark with a recipe · Find a passive issue in the demo shop.

## Tips and first-visit tours

Besides the tutorial, HEXE teaches as you go:

- **Live tips**: 18 one-line tips that appear in a strip above the bottom line when their moment comes, at most three times each. `[ OK ]` closes one, `[ Don't show again ]` retires it.
- **First-visit tours**: a one-card introduction the first time Held, Map, Findings, Signals, Jobs, the bench, Ritual, Recast, Transmuter, a recipe, the Apprentice, variables or a plugin tab has content. Any key closes it and still does its job.

## Change how much help you get

`[tutorial] mode` in `config.toml` decides what appears by itself:

```toml
[tutorial]
mode = "tips"   # "full", "tips" (also when unset) or "off"
```

`full` and `tips` show tips and tours; `off` shows neither. **Start the tutorial** works in every mode. Settings › Tutorial (letter <kbd>h</kbd> in the Sections list) changes the mode and turns single tips, or all of them, on or off.

## Reset the tutorial

Run **Reset tutorial progress** from the command palette, or click `[ Start over ]` on the tutorial map. The dialog **Forget tutorial progress?** says `Chapters, tours, tips and practice start over.` `[ Cancel ]` is the default; press <kbd>y</kbd> (or <kbd>Tab</kbd>, then <kbd>Enter</kbd>) to forget. Your `[tutorial] mode` stays as it is.

Progress lives in `tutorial.toml` in the data directory (on Linux `~/.local/state/hexe/tutorial.toml`); `--data-dir` moves it.

## Next

- [Your first ten minutes](/docs/get-started/first-10-minutes)
- [The example project](/docs/guides/workspace/example-project)
- [Settings](/docs/guides/workspace/settings)

<!-- covers: tutorial.first_start_question, tutorial.mode, tutorial.start, tutorial.switch_question, tutorial.map, tutorial.step.look, tutorial.step.press, tutorial.step.do, tutorial.gate, tutorial.stuck_help, tutorial.show_me, tutorial.take_back, tutorial.back, tutorial.skip, tutorial.leave, tutorial.reset, tutorial.progress_file, tutorial.ch1, tutorial.ch2, tutorial.ch3, tutorial.ch4, tutorial.ch5, tutorial.ch6, tutorial.ch7, tutorial.ch8, tutorial.last_card, tutorial.practice, tutorial.tips, tutorial.tours, tutorial.settings_page -->
