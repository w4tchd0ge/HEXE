# Proposal L3 — a shell-command step, and the project trust model it needs
Status: approved 2026-12-13 (user: all as recommended). No code. Playtest item L3 (`docs/playtest-2026-12.md`). L2 (python
step) uses the same gate.

## 1. The ask
> "Transmutation step that would pipe an input into a command and output just the command's
> output (when importing projects this should be disabled)"

## 2. Today
- No recipe step runs a process. The pipe-to-shell verb does (`crates/hexe-core/src/pipe.rs`,
  `crates/hexe-tui/src/engine/pipe.rs`): `sh -c`, bytes on stdin, 30 s timeout, 8 MiB kept per stream,
  group kill, HEXE's own environment variables removed. Its command line is typed, kept in memory only.
- Recipes live only in `recipes/` beside `config.toml` (`recipe/library.rs`). A project carries no
  recipe today.
- **There is no notion of a trusted or imported project, and no import flow.** A project has an id
  (`id = "<uuid>"` in `project.toml`). Machine-local state lives in the state dir
  (`recent-projects.toml`, `tutorial.toml`, `plugins/grants.toml`).

## 3. Constraints and earlier decisions
- "The command line is the **user's own** (typed at a prompt): nothing here builds one from traffic,
  and the bytes only ever reach the command's stdin, never its argv." (`pipe.rs`)
- "Definitions in `config.toml` are trusted as written." Edits in a project are not: they "travel
  with a shared project" (`actions/edit_rules.rs`).
- `[browser]`: "Global config only: none of it is read from `project.toml`."
- Plugin grants live in `<state dir>/plugins/grants.toml` with "the SHA-256 over every file of the
  plugin … A changed hash forgets the grants … and asks again." This proposal copies that pattern.
- Profiles: "`Sample` and `Payload` refuse a plugin operation at build". Determinism: no operation
  reads the clock; a recipe run is a function of recipe and input.
- **Reversal needed:** a `shell` step is not deterministic. See 4.1 for what replaces it.

## 4. Design
### 4.1 The step
```toml
[[steps]]
op = "shell"
command = "jq -c .user"     # run by `sh -c`; never interpolated: no $R0, no {{var}}
timeout_s = 10              # 1–120
network = false             # default; see 4.5
```
- Input goes to stdin. Output is **stdout only**. A non-zero exit, a timeout or output over the cap
  fails the step; the first line of stderr is the step's detail line (escaped).
- It reuses `pipe::run`. Working directory: a new empty temporary folder, never the project.
- **Workbench only.** `Sample` and `Payload` refuse it at build, with no config key to lift that: a
  payload context would start one process per payload.
- **Determinism rule, restated:** a recipe is deterministic unless it has a process step. Such a
  recipe shows the chip `runs a command`, is never `payload-safe`, runs only on
  `transmuter.recipe.bake` and reuses the last result while the step's input and command are unchanged.

### 4.2 Trusted project
A machine-local store, `<state dir>/trust/projects.toml` (0600, tag `hexe.project-trust/v1`, strict
parse, fails closed):
```toml
[[project]]
id = "7c1e…"                         # project.toml id
path = "/home/u/eng/acme"            # canonical path at the time of trust
files = "sha256:91ab…"               # hash over the command-bearing files (4.3)
approved = ["sha256:0c4f…"]          # one per approved command line or script
```

- **Trusted** = the store has an entry whose id and path both match, and `files` matches.
- A project HEXE creates here (new, `Save project as…`, adopting an empty folder) is entered as
  trusted. Changes made through HEXE's own UI update `files`: the user made them here.
- **Untrusted** = everything else: a folder copied from another machine or user, a moved or renamed
  folder, an id seen under another path, a store that does not parse.
- **Changed** = id and path match, `files` does not (a `git pull`, an edit by hand). It is treated
  as untrusted for the changed items only; the dialog lists what is new.
- Trust is never read from inside the project folder, so a project cannot trust itself.

### 4.3 What a project file can make run today, and what untrusted switches off
| Place | Today | Untrusted project |
|---|---|---|
| `[settings.actions.edited]` (edited tool commands) | safe: argv only, never the program; denylist (`edit_rules`); every edited run confirms | unchanged |
| `[settings.actions.trusted]` | **gap**: the trust key is a plain hash stored in the project, so a shared project can ship it and skip the first-run confirmation of a non-intrusive, in-scope run | ignored; the keys move to the trust store |
| `[settings.render.chromium] binary` | **gap**: `[settings.render]` is merged over `[render]` with no key filter, so a project names the program the Render view starts | key refused in the project layer always (fix now, see plan T0) |
| `[[actions]]`, `[tools.*]`, `[editors]`, `[browser]` | safe: read from `config.toml` only | unchanged |
| `<project>/checks/` with `@file` | no process; `@file` confined to the folder. A project check can replace a built-in of the same id | loaded, marked `project`, may not replace a built-in |
| `<project>/hooks.toml`, `scripts/*.rhai` | no process (Rhai: no files, no processes). A hook can put the user's `{{variables}}` into requests to a host the project names | off |
| Plugins | safe: loaded from the config dir only; grants are machine-local and hashed | unchanged |
| `<project>/browser/profile` | browser state HEXE does not fully reset | a fresh profile is used |
| Keychain lookups by project id | a copied project that claims an id gets that project's lookups | credentials not resolved |
| Pipe-to-shell verb | safe: typed, memory only | unchanged |
| Apprentice Tier 3 tool runs | safe: config actions only, empty trust set | unchanged |
| `shell` / `python` steps in project recipes (4.6) | do not exist | off: shown, not runnable |

The two gaps were found while writing this. They are worth fixing whatever is decided here.

### 4.4 The dialog
Opened by `project.trust_review`, by the `untrusted` chip, or the first time something switched off
is asked for. It never opens by itself at project open.

```
┏ Trust this project? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ acme-2026 · /home/u/eng/acme · not created on this machine                   ┃
┃                                                                              ┃
┃ Trusting it lets these run on your computer, as you:                         ┃
┃                                                                              ┃
┃  Commands (2)                                                                ┃
┃  ▸ recipes/session.toml · step 3 · shell · network off · 10 s                ┃
┃      jq -c '.user | @base64d'                                                ┃
┃    recipes/sign.toml · step 2 · python · network off · 5 s                   ┃
┃      scripts/sign.py · 41 lines · □ view                                     ┃
┃  Request hooks (1)                                                           ┃
┃    hooks.toml · adds header X-Token: {{api_token}} to host api.acme.test     ┃
┃  Also: 3 project checks may replace built-in checks · saved tool approvals   ┃
┃        (2) · credentials of this project id · the project's browser profile  ┃
┃                                                                              ┃
┃ Every line is shown as it is in the file. Long lines scroll; nothing is cut. ┃
┃                                                                              ┃
┃            [ Cancel ]   [ Trust without commands ]   [ Trust all ]           ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- `[ Cancel ]` is the default. Command lines are shown verbatim through the escape model (control,
  bidi and zero-width characters visible), never shortened; a script opens in a read-only viewer. At
  a wide size the dialog is 100 cells wide, same content.
- `[ Trust without commands ]` trusts hooks, checks, approvals, credentials and profile, and leaves
  process steps off.
- The status line shows `untrusted` while the project is. `project.untrust` forgets it.
- **Tree schema:** `AlertDialog project.trust` → `List` of `ListItem item:<hash>` (role description
  = kind, value = the command, `Origin::Target`-style untrusted text) → `Button`s. Actions
  `project.trust_all`, `project.trust_without_commands`, `nav.cancel`. None is reachable through the
  tree's agent surface.

### 4.5 Per-command confirmation, share strings, the Apprentice
- **First run of a new command line**, in any recipe (global library included, because recipes
  arrive by share string and file): `Run this command?` with the line verbatim, `[ Cancel ]`
  default, `[ Run once ]`, `[ Run and remember ]`. Remembered = its hash in `approved` (for a global
  recipe, under a `[global]` entry). A changed byte is a new line.
- **Share strings** (`hexe:transmutation:v1:`) and exports write a process step with `enabled =
  false`. On import it arrives off and unapproved. Turning it on is the confirmation above. An older
  HEXE refuses the recipe at `unknown operation "shell"`.
- **The Apprentice never runs one.** Its catalog does not list `shell` or `python`; `cook_recipe`
  refuses a recipe that has one; a Recipe handoff card that holds one cannot be imported.
  Automations (L1) cannot hold one.
- **Network.** `network = false` runs the command in a network namespace where `bwrap` or `unshare`
  exists (the PDF worker's wrapper). Where none exists, the dialogs say `network: not isolated on
  this machine`. `network = true` is shown in every dialog.
- **Master switch.** `[transmutations] process_steps` in `config.toml` only, never a project or
  recipe key.

### 4.6 Project recipes (optional)
"Disabled when importing" only has a subject if a project can carry recipes. Proposal:
`<project>/recipes/*.toml`, listed in the library after the user's own with a `project` mark.
Without this, the only way a `shell` step travels is a share string or a file.

## 5. Security and failure modes
- Target bytes reach stdin only. `command` is never interpolated, so a register filled from a
  response cannot become shell text.
- A wrong or tampered trust store is "untrusted", never "trusted".
- The trust check and the hash run off the UI thread at project open (files capped at 1 MiB each,
  512 files; more is "untrusted").
- A time-of-check gap (file changed after the dialog): the hash of the exact bytes about to run is
  compared at run time.
- Kill: cancel, timeout, project close and quit kill the process group.
- This is consent, not a sandbox. An approved command runs as the user.

## 6. Out of scope
Passing registers or variables to a command. A sandbox beyond the network namespace. Process steps
in payload contexts. Signing of projects. Coven-shared trust.

## 7. Plan
| Step | Content | Size |
|---|---|---|
| T0 | close the two gaps: refuse `binary` in `[settings.render]`; stop reading trust keys from the project | S |
| T1 | trust store, trusted/untrusted/changed, status chip, `project.*` actions, dialog | M–L |
| T2 | untrusted switches: hooks, check shadowing, credentials, browser profile | M |
| T3 | `shell` step: op, Workbench-only, bake rules, first-run confirmation, share rules | M |
| T4 | project recipes (if decision 5 is yes) | S–M |

## 8. Decisions for you
1. Trust model as in 4.2 (machine-local store; id + path + file hash)? **Recommended: yes.**
   → decided: yes.
2. Projects already on this machine at upgrade: (a) trusted if listed in the machine-local
   recent-projects list (**recommended**); (b) all untrusted until reviewed once.
   → decided: (a) trusted if listed in the machine-local recent-projects list.
3. `shell` steps without network by default where the machine can isolate it? **Recommended: yes.**
   → decided: yes.
4. Master switch `[transmutations] process_steps` default: (a) on, since every new command is
   confirmed anyway (**recommended**); (b) off.
   → decided: (a) on.
5. Add project recipes (`<project>/recipes/`)? **Recommended: yes, after T3.**
   → decided: yes, after T3.
6. Fix the two gaps (T0) now, apart from this proposal? **Recommended: yes.**
   → decided: yes; T0 is being built first, separately, as `PT-L3.0` (in build): a project-set `[settings.render.chromium] binary` is refused and project-carried `[settings.actions.trusted]` keys are no longer read.
7. In an untrusted project, project checks: (a) load but never replace a built-in (**recommended**);
   (b) do not load at all.
   → decided: (a) load but never replace a built-in.
