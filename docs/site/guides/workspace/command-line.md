---
title: Start HEXE from the command line
description: The options of the hexe command, its environment variables and its exit codes.
sidebar:
  order: 30
---

You will start HEXE the way you need it: in a given project, in a throwaway or example project, with its files somewhere else, or with more logging. The full option list is in the [command line reference](/docs/reference/cli); this page explains when to use which.

![The output of hexe --help: the usage lines, the launch command with --term and --no-user-style, the options from --debug to --version with their default directories, and the environment variables HEXE_LOG and HEXE_LAUNCHED.](../../assets/shots/start-install-help.svg)

## Before you start

- HEXE is installed ([Install HEXE](/docs/get-started/install)).
- HEXE itself runs in an interactive terminal. Without one (in a pipe, a cron job or a script) it stops with `hexe 0.3.0 needs an interactive terminal (stdin and stdout must be a TTY)`. The options that only print and exit (`--help`, `--version`, `--print-default-config`, `--list-projects`) work anywhere.

## Steps

1. Pick what to open:

   ```sh
   hexe                          # the startup prompt: pick or create a project
   hexe --project acme-test      # open (or create) the named project
   hexe --project ./engagement   # a folder of your choice
   hexe --temp                   # a new temporary project, deleted on quit unless saved
   hexe --example                # the example project with the demo shop
   ```

   `--project`, `--temp` and `--example` exclude each other.

2. Add options that change where HEXE reads and writes, or how much it logs:

   ```sh
   hexe --project acme-test --config-dir ~/hexe-test/config --data-dir ~/hexe-test/data --debug
   ```

## Result

HEXE opens what you asked for, with the directories and logging you chose. A mistake in the command line never starts the screen: HEXE prints what is wrong and the usage, and exits with code 2.

## Options

| Option | What it does |
|---|---|
| `--project <NAME\|PATH>` | Open this project, creating it if it is missing. A name lives under `projects/` in the data directory; a path (with `/`, or starting with `.` or `~`) is any folder. See [Work in projects](/docs/guides/workspace/projects). |
| `--temp` | Start in a new temporary project, without the startup prompt. |
| `--example` | Start in a fresh example project. See [The example project](/docs/guides/workspace/example-project). |
| `--list-projects` | Print the projects and exit. |
| `--print-default-config` | Print the built-in `config.toml`, every key with its comment, and exit. Redirect it to start your own: `hexe --print-default-config > ~/.config/hexe/config.toml`. |
| `--config-dir <PATH>` | Read `config.toml`, `keymap.toml` and `theme.toml` from this folder instead of `~/.config/hexe`. |
| `--data-dir <PATH>` | Keep the CA (`ca/`), the projects (`projects/`) and the tutorial progress (`tutorial.toml`) here instead of `~/.local/state/hexe`. Logs do not move with it. |
| `--log-dir <PATH>` | Write log files here, and crash reports in its `crash/` folder. |
| `--debug` | Log HEXE's own modules at debug level (the default is info). |
| `-h`, `--help` | Print the usage and exit. It wins even after an unknown option. |
| `-V`, `--version` | Print the version and exit. |

Value options take `--option VALUE` or `--option=VALUE`. An empty value counts as missing, and every option, also a switch, may appear only once. Two separate setups never mix if you give each its own `--config-dir` and `--data-dir`.

## Open HEXE in its own window

:::caution[Experimental]
This is not finished: the generated terminal configs are tested, but `hexe launch` has been tried only in Konsole, not in a real kitty, Ghostty or WezTerm window. What works today: the command below and its options.
:::

`hexe launch` opens HEXE in a new kitty, Ghostty, WezTerm or Konsole window with a terminal config written by HEXE, so the terminal's own shortcuts do not take <kbd>Ctrl</kbd> and <kbd>Alt</kbd> keys:

```sh
hexe launch --term kitty -- --project acme-test
```

`--term` picks the terminal (`kitty`, `wezterm`, `ghostty` or `konsole`), `--no-user-style` leaves your own colours and font out, and everything after `--` goes to the HEXE in the window. With no supported terminal installed, HEXE runs in the current terminal instead. The desktop entry uses this command.

`hexe konsole install` and `hexe konsole remove` put HEXE's Konsole profile into your own Konsole and take it out again: see [Konsole](/docs/guides/workspace/konsole).

## Environment variables

| Variable | What it does |
|---|---|
| `HEXE_LOG` | A log filter, for example `HEXE_LOG=hexe=trace,info`. It overrides `--debug` and `[logging] level`; an invalid value is ignored with a warning in the log. |
| `HEXE_LAUNCHED` | Set to `1` by `hexe launch` in the window it opens. `hexe launch` inside such a window runs HEXE there instead of opening another window. You do not set it yourself. |
| `HEXE_APPRENTICE_API_KEY` | An API key for the Apprentice's model, for example `HEXE_APPRENTICE_API_KEY=<your-token> hexe`. HEXE reads it once at start and removes it from its environment. It is not listed in `--help`. |

`--render-worker` is not an option for you: HEXE starts copies of itself with it to render pages in a sandbox. It is not listed in `--help`.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Help, version, printed config or project list, or a normal quit. |
| `1` | A project could not be opened, `hexe launch` failed, HEXE crashed, no interactive terminal, or the built-in defaults themselves did not load. |
| `2` | A command-line mistake: an unknown option, a missing value, an option given twice, options that exclude each other (`--temp` with `--project`, `--example` with `--project` or `--temp`) or a bad `--term`. |

```sh
hexe --temp --project acme-test
```

```text
hexe: --temp and --project cannot be used together
```

A broken `config.toml`, `keymap.toml` or `theme.toml` is not an error: HEXE starts on the built-in defaults for that file and tells you.

## Next

- [Command line reference](/docs/reference/cli)
- [Config files](/docs/guides/workspace/config-files)
- [Work in projects](/docs/guides/workspace/projects)

<!-- covers: cli.* -->
