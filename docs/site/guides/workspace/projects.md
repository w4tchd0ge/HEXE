---
title: Work in projects
description: Create, open and switch projects, use a temporary project and keep it.
sidebar:
  order: 10
---

You will create a project for an engagement, open it again later, switch between projects, and use a temporary project that you can keep if it turns out to matter. HEXE always works in exactly one project: its traffic, scope, Recast tabs and findings live there and nowhere else.

![The startup prompt Open a project with acme-test typed: the first row reads Create project acme-test with its folder under ~/.local/state/hexe/projects, the second row Temporary project.](../../assets/shots/start-projects-prompt.svg)

## Before you start

- HEXE is installed ([Install HEXE](/docs/get-started/install)).
- A project name is 1 to 64 characters: ASCII letters, digits, `-`, `_` and `.`, not starting with `.` or `-`.

## Steps

1. Start HEXE without options:

   ```sh
   hexe
   ```

   The startup prompt **Open a project** appears, with **Temporary project** first and your recent projects below it.

2. Type a name for the new project, for example `acme-test`. The first row becomes `Create project acme-test`, with the folder it will use.

3. Press <kbd>Enter</kbd>. HEXE creates the project and opens it. The window title reads `acme-test · hexe`.

4. Next time, start `hexe` and pick the project from the prompt (type a few letters to filter, then <kbd>Enter</kbd>), or open it directly:

   ```sh
   hexe --project acme-test
   ```

## Result

You work in the project `acme-test`. Everything you record and do is saved in its folder as you go; there is no Save command for a named project. `hexe --list-projects` lists it.

## Create, open and switch from inside HEXE

The project actions have no default key. Reach them from the command palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), from the Space menu (**App › projects…**) or by right-clicking the project name (`◆ name` on the rail or in the status bar).

| Palette action | What it does |
|---|---|
| **New project…** | The name is prefilled with today's date: press <kbd>Enter</kbd> to create it, or type a name, or a path for a folder elsewhere. |
| **Open project…** | Pick a known project or type a path. |
| **Recent projects** | Pick one of the last ten projects you opened, newest first. |
| **Save project as…** | Keep the temporary project you are in under a name or path (see below). |

![The New project box over Traffic: the input prefilled with today's date, the row Create project with that date and the hint "Enter creates it · or type a name, or a path", and the footer now: example (unsaved).](../../assets/shots/start-projects-new.svg)

*New project… from the command palette.*

Opening another project asks **Switch project?** first, then restarts HEXE into the new project (on Linux and macOS; on Windows HEXE exits and prints the command that opens it).

## Use a temporary project

A temporary project is for a quick look: it is deleted when you quit, unless you save it.

1. Start one with `hexe --temp`, or pick **Temporary project** in the startup prompt. To start every session this way, set `[startup] mode = "temporary"` in `config.toml`.
2. Work as usual. The folder is under `temporary/` in the data directory, named after the time it was made.
3. To keep it, run **Save project as…** from the palette, type a name or a path and confirm **Save project as?** with <kbd>Enter</kbd> (<kbd>Esc</kbd> stays). HEXE moves it out of `temporary/`; from then on it is a normal project.
4. If you quit without saving, <kbd>Ctrl</kbd>+<kbd>Q</kbd> asks **Quit hexe?** and says `The temporary project will be deleted`. <kbd>Enter</kbd> quits and deletes it, <kbd>Esc</kbd> stays.

![The Quit hexe? dialog of a temporary project: The temporary project will be deleted, the proxy will stop, Enter or Ctrl+Q quits, Esc stays.](../../assets/shots/start-projects-quit-temp.svg)

*Quitting a temporary project.*

If HEXE crashes, the temporary project is left behind. HEXE deletes leftovers older than a day at a later start; until then you can open one with `hexe --project <its folder>` and save it.

## List your projects

```sh
hexe --list-projects
```

![The output of hexe --list-projects: Projects in ~/.local/state/hexe/projects, one row * acme-test with its creation time and id, and the hint Open one with: hexe --project <name|path>.](../../assets/shots/start-projects-list.svg)

`*` marks the project you opened last; `[open, pid N]` marks one that a running HEXE holds. With no projects yet, the list says `none yet`. `--list-projects` honours `--data-dir`.

## Where projects live and what is in them

- A **name** (`--project acme-test`) means a folder under `projects/` in the data directory, on Linux `~/.local/state/hexe/projects/acme-test/`.
- A **path** (anything with a `/`, or starting with `.` or `~`, such as `--project ./engagement`) is any folder you choose. HEXE creates it if it is missing. It adopts an empty folder or one that holds only HEXE's files, and refuses a folder with other content.
- The folder holds `project.toml` (the manifest), `project.lock`, `history.sqlite` (traffic), `scope.toml`, `recast.json` (your Recast tabs, restored next time), `findings.sqlite`, `assets.sqlite` and `oast/`.
- `[settings.render]` in `project.toml` overrides the `[render]` settings of `config.toml` for this project only.
- On Linux and macOS the folder is readable only by you (mode 0700, files 0600), files are written atomically, and a folder owned by another user is refused.
- One HEXE per project: a second HEXE that tries to open a project in use is refused, and the message names the process id that holds it. On some network file systems this lock does not keep two machines apart.
- A manifest written by a newer HEXE is refused; a damaged one is set aside as `project.toml.bad`.

## Next

- [The startup prompt and first run](/docs/guides/workspace/startup)
- [Start HEXE from the command line](/docs/guides/workspace/command-line)
- [Set up the proxy](/docs/guides/proxy/proxy-setup)

<!-- covers: projects.model, projects.new, projects.open, projects.recent, projects.temp, projects.save-as, projects.cli-open, projects.list, projects.lock, projects.adopt, projects.permissions, projects.sweep, projects.quit-warning, projects.recast-tabs, projects.render-override, startup.create, startup.temp-row, cli.project, cli.temp, cli.list-projects -->
