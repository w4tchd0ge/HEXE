---
title: The startup prompt and first run
description: What HEXE asks when it starts, and the first-run walkthrough, terminal and colour choices.
sidebar:
  order: 15
---

You will go through what HEXE shows when it starts: the **Open a project** prompt, and on the very first start the walkthrough (authorized use, trusting the CA, proxy settings, a check), **Your terminal**, **Your colours** and the question how much help you want. You can open each of them again later.

![The startup prompt Open a project in an empty terminal: an input line Type to filter, a new name, or a path, the rows Temporary project and New project, and the keys Enter open, Esc quit.](../../assets/shots/start-startup-prompt.svg)

## The startup prompt

`hexe` without `--project`, `--temp` or `--example` opens the prompt **Open a project** before anything else.

| You do | HEXE does |
|---|---|
| Pick **Temporary project** (the first row when nothing is typed) and press <kbd>Enter</kbd> | Opens a new temporary project, deleted on quit unless you save it. |
| Type a few letters | Filters your recent and known projects; <kbd>↑</kbd> <kbd>↓</kbd> and <kbd>Enter</kbd> open one. |
| Type a new name or a path | Offers `Create project <name>` or `Create project in <path>`; <kbd>Enter</kbd> creates and opens it. |
| Press <kbd>Esc</kbd> with nothing typed, or <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Quits without opening anything. |

The prompt is clickable too. If a project cannot be opened (for example another HEXE has it open), the first row says why, with the other process id, and keeps what you typed. HEXE checks and locks the project in the background while the prompt shows `Checking…`.

To skip the prompt, set `[startup] mode` in `config.toml`:

```toml
[startup]
mode = "last"        # "prompt" (default), "temporary" (like --temp) or "last"
```

`"last"` opens the project you opened last. The setting applies at the next start. See [Work in projects](/docs/guides/workspace/projects).

## First run

The first time you open a named project (not a temporary project and not the example project), HEXE walks you through four short screens. They appear in this order.

### 1. Authorized use

The walkthrough **First-run walkthrough · 1 of 4** opens with a statement: use HEXE only on systems you own or have written permission to test. Press <kbd>Enter</kbd> (or click `[ I understand ]`). HEXE remembers it (`[startup] walkthrough_seen = true` in `config.toml`). If you press <kbd>Esc</kbd> instead, the walkthrough closes and comes back at the next start.

![The first-run walkthrough, step 1 of 4: the step strip Authorized use, Trust the CA, Proxy settings, Check, the authorized-use statement and the button I understand.](../../assets/shots/start-startup-walkthrough.svg)

### 2. Your terminal

**Your terminal** shows which terminal HEXE detected, so it can use that terminal's keys and pictures. Pick yours from kitty, WezTerm, Ghostty, Alacritty, foot, iTerm2, Terminal.app, Windows Terminal, GNOME Terminal / VTE, Konsole, xterm, Linux console or Other, and tick tmux, zellij or screen under **Also inside** if HEXE runs in one. <kbd>Enter</kbd> uses the row; <kbd>Esc</kbd> or `[ Skip ]` (`[ Use auto ]` from the palette) keeps automatic detection.

![The Your terminal box: the list of 13 terminals with Other (best guess) selected, the Also inside boxes tmux, zellij and screen, and the buttons Use this and Use auto.](../../assets/shots/start-startup-terminal.svg)

Accepting the detected row or skipping only records that you saw it. Picking another row also writes `[ui] terminal` and `[ui] multiplexer`. Either way HEXE checks the terminal's abilities at every start (keyboard protocol, background colour, pictures, cell size, tmux passthrough) without delaying the first screen.

### 3. Your colours

**Your colours** lets you pick a palette (Match my terminal, Graphite, Graphite light, Nightshade, High contrast, High contrast light) and an accent (Default, Ember, Plum, Berry, Indigo, Teal, Moss, or Custom… with a hex value). The screen behind changes as you move. <kbd>↑</kbd> <kbd>↓</kbd> pick the palette, <kbd>←</kbd> <kbd>→</kbd> the accent, <kbd>Tab</kbd> moves between the parts. `[ Use this ]` saves `[ui] theme` and `[ui] accent`; `[ Skip ]` (`[ Cancel ]` when you opened it from the palette) or <kbd>Esc</kbd> saves nothing.

![The Your colours box: Palette with Match my terminal (detected: dark) selected and five more palettes, the Accent swatches from Default to Moss and Custom, and the buttons Use this and Cancel.](../../assets/shots/start-startup-colours.svg)

This screen appears only while no theme or accent is set. Change them later in Settings › Display ([Themes](/docs/guides/workspace/themes)).

### 4. How much help do you want?

**Welcome to HEXE** asks how much help you want: **Full tutorial** (about ten minutes, finding three flaws in a demo shop), **Live tips only** (a one-line tip when it is useful) or **No tutorial**. Move with the arrows and press <kbd>Enter</kbd>. <kbd>Esc</kbd> decides later: the question comes back at the next start. Your answer is saved as `[tutorial] mode` and can be changed in Settings › Tutorial.

![The Welcome to HEXE box: How much help do you want, with Full tutorial 10 min selected, Live tips only and No tutorial, the line The demo shop runs on this machine, and the Start button.](../../assets/shots/start-startup-question.svg)

**Full tutorial** restarts HEXE into the example project and starts the tutorial; the certificate and proxy steps wait until the tutorial ends. See [Learn with the tutorial](/docs/guides/workspace/tutorial).

### 5. Trust the CA, proxy settings, check

The walkthrough then goes on:

- **2 Trust the CA** shows where HEXE's CA certificate is (on Linux `~/.local/state/hexe/ca/hexe-ca-cert.pem`) and the commands to trust it, per platform: Firefox, Chrome (Linux), Debian/Ubuntu, Fedora/Arch, macOS, Windows. <kbd>Tab</kbd> switches platform, <kbd>c</kbd> (or <kbd>Ctrl</kbd>+<kbd>C</kbd>) copies the commands. Trust it only in a browser profile kept for testing.
- **3 Proxy settings** shows the address to give your browser (by default `127.0.0.1:8080`) and that the browser can download the certificate from `http://hexe/cert` as `hexe-ca.pem`.
- **4 Check** watches for a first request, then a first HTTPS request, through the proxy, and marks each `✓`, `…` or `✗`.

HEXE never runs these commands and never changes a trust store or your proxy settings: you run them yourself. Move with <kbd>Enter</kbd> (next), <kbd>←</kbd> <kbd>→</kbd>, the digits <kbd>1</kbd> to <kbd>4</kbd> (once you have acknowledged step 1) or the mouse; <kbd>Esc</kbd> closes. The details are in [Set up the proxy](/docs/guides/proxy/proxy-setup).

## Open them again

Each first-run screen is also a palette action (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), with no default key:

| Palette action | Opens |
|---|---|
| **First-run walkthrough: trust the CA, set up the proxy** | The walkthrough (also from the help overlay, <kbd>?</kbd>) |
| **Choose your terminal** | Your terminal |
| **Choose your colours** | Your colours |

To get the whole walkthrough at the next start, set `[startup] walkthrough_seen = false` in `config.toml`.

## Other things you may see at start

- **A config file with an error.** HEXE never refuses to start because of your `config.toml`, `keymap.toml` or `theme.toml`: it uses the built-in defaults for that file, leaves the file alone, and tells you on the terminal before the screen opens, in a dialog, and under Settings › Problems.
- **The classic shell note.** If your `config.toml` still says `[ui] shell = "classic"`, a toast says `classic shell removed · using lens` once at start.
- **The window title** shows the project, `<name> · hexe`, and is put back when you quit.
- The first screen draws at once; the CA, the proxy, the database and the terminal checks finish in the background.

## Next

- [Work in projects](/docs/guides/workspace/projects)
- [Learn with the tutorial](/docs/guides/workspace/tutorial)
- [Set up the proxy](/docs/guides/proxy/proxy-setup)

<!-- covers: startup.*, onboarding.*, tutorial.first_start_question -->
