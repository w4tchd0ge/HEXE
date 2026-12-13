# Proposal L2 — python3 for intermediate steps
Status: approved 2026-12-13 (user: all as recommended). No code. Playtest item L2 (`docs/playtest-2026-12.md`). Trust and
consent are L3's (`playtest-L3-shell-step.md`); this note does not repeat them.

## 1. The ask
python3 as the scripting language for intermediate steps of a Transmutation.

## 2. Today
- Scripting is Rhai, in process: `eval` off, no modules, no file, process or environment access,
  "250 ms and 500 000 operations" per call (`hexe-core/src/plugin/rhai_bridge.rs`). A Rhai plugin
  can register a recipe operation (TX-T10).
- Lua and WASM were turned down ("NOT Lua (vendors C) or WASM (heavy …)").
- Process plugins are planned and unbuilt: `PC8` "JSON-RPC plugins over stdio with sandbox and
  kill". `runtime = "process"` is refused in a manifest today; the `exec` capability reads "not
  available yet".
- Two workers already run as isolated child processes: the PDF worker and the Chromium renderer
  (`render/pdf/sandbox.rs`: `bwrap --unshare-net`, else `unshare --net`; rlimits; kill on timeout).

## 3. Constraints and earlier decisions
- "Rhai (`rhai`, pure Rust, sandboxed by default, op/time budget) as the scripting bridge".
  **Stays.** Python does not replace it and is never loaded into HEXE's process (no embedded
  interpreter: it brings a C library and code that cannot be killed).
- `plugin-contributions.md` §6.10, process runtime: "OS process; network namespace wrapper where
  available …, rlimits, no inherited fds"; "SIGKILL of the process group"; "any language; the user
  installs a program".
- "`plugin_ops_outside_workbench` (config only, never a recipe key)": the precedent for what may run
  where a recipe runs unattended.
- Engine: a run is a function of recipe and input; no operation reads the clock. **Reversal
  needed:** a python step can read the clock, files and random numbers. As in L3, the rule becomes
  "deterministic unless it has a process step", and such a recipe is marked.
- Binaries are named in `config.toml` only (the `[browser]` and `[editors]` precedent).

## 4. Design
### 4.1 The step
```toml
[[steps]]
op = "python"
code = '''
import hmac, hashlib
def transform(data, ctx):
    return hmac.new(ctx.registers[0], data, hashlib.sha256).hexdigest()
'''
# or:  script = "sign.py"     (a file name, no path; see 4.4)
timeout_s = 5                 # 1–120, for the whole step, all branches
network = false
```
- The script defines `transform(data: bytes, ctx) -> bytes | str`. A `str` is encoded as UTF-8.
  Anything else, or an exception, fails the step; the last traceback line is the detail line and the
  full traceback (bounded, escaped) is in the Output banner.
- `ctx.registers` is a read-only list of `bytes` (the registers in scope). Setting registers is not
  in the first cut: register numbers are fixed at build, so it needs a declared count.
- `print()` goes to a per-step log (stderr, ≤ 64 KiB), never into the output.
- Exactly one of `code` (≤ 16 KiB, travels with the recipe) or `script`.

### 4.2 Interpreter
- `[transmutations.python] interpreter = ""` in `config.toml` only. Empty: the first `python3` on
  `PATH`, else a `python` that reports version 3 (Windows: `py -3`). To use a virtual environment,
  name its interpreter there. The Settings row shows the path found and its version, or `not found`.
- Started as `<interpreter> -I -B <runner>`. `-I` is isolated mode: `PYTHON*` variables and the user
  site folder are ignored and the script's folder is not on the import path, so a `json.py` beside
  a script is not imported. Installed packages of the chosen interpreter stay importable.
- HEXE's own environment variables are removed (`childenv::scrub_own`), no file handles are
  inherited except the three pipes, and the working directory is a new empty folder.

### 4.3 The contract on the pipes
HEXE writes its own small runner (a fixed text shipped in the binary) and the user's code into the
job folder (0600). The runner loads the code once, then serves calls:
```
HEXE → runner   {"v":1,"len":24,"registers":["YWxpY2U="]}\n   then 24 raw bytes
runner → HEXE   {"ok":true,"len":64}\n                         then 64 raw bytes
                {"ok":false,"error":"KeyError: 'user'"}\n
```
- One header line of JSON (≤ 64 KiB), then the data as raw bytes: no base64 for the data, so binary
  input costs nothing extra. Registers are small and go in the header.
- **One process per recipe run, many calls.** A step inside a `fork` with 5,000 branches is 5,000
  calls to one process, not 5,000 processes.
- The runner points `sys.stdout` at stderr before loading the code, so a stray write cannot corrupt
  a frame. A frame that does not parse fails the step and kills the process.

### 4.4 Where scripts live
| Place | Who wrote it | Gate |
|---|---|---|
| inline `code` in a recipe | whoever wrote the recipe | first-run confirmation of the exact code (L3 §4.5) |
| `<config dir>/scripts/python/*.py` | the user | first-run confirmation, by hash |
| `<project>/scripts/*.py` | whoever made the project | project trust (L3 §4.2), then the confirmation |

A `script` name resolves in the project's folder only for a project recipe, otherwise in the config
folder. A path separator or `..` in the name is a build error.

### 4.5 Limits and kill
| Limit | Default | How |
|---|---|---|
| time | `timeout_s` 5 (max 120), plus the run's own deadline and cancel | HEXE's timer, then kill |
| memory | 512 MiB address space | the runner calls `resource.setrlimit` before loading the code (Unix) |
| output | the profile's output cap; 8 MiB at most per call | HEXE stops reading and kills |
| processes, files | 64 open files; child processes allowed but in the same group | rlimit; group kill |
| network | none | `bwrap --unshare-net`, else `unshare --net` |
| files | with `bwrap`: the file system read-only, the job folder writable. Otherwise the user's own rights | stated in the dialog |

- Kill is SIGKILL of the process group on timeout, cancel, a new bake that supersedes the run,
  project close and quit.
- Where there is no wrapper (macOS, Windows, Linux without `bwrap`/`unshare`), `network = false`
  cannot be kept. The step shows `not isolated on this machine` in the confirmation and on its row,
  and still runs: the code is the user's own or confirmed. On Windows only time and output apply.

### 4.6 Where it may run
| Profile | Python step |
|---|---|
| Workbench (the recipe view) | yes |
| Payload (scanner checks, Ritual, Casts, Canary forms) | refused. Phase 2: allowed only with `[transmutations] python_in_payloads = true`, config only, default false |
| Sample (the Apprentice's sample run) | never. The Apprentice cannot list, cook or hand over a python step |

- In the workbench a recipe with a python step shows `runs a script`, is never `payload-safe`, bakes
  only on `transmuter.recipe.bake`, and reuses the last result while input and code are unchanged.
- The payload case is the real use (sign or encrypt each payload with the application's own scheme).
  One process serving many calls makes it cheap enough. It is held back because a payload run is
  unattended; the key above is the same kind of opt-in as `plugin_ops_outside_workbench`.

### 4.7 UI
The expanded step at 80×24 (left column of the recipe view):
```
▸≡ 3 [x] ✓ Python · sign.py           64 B ✕ 
      Source   file ▾ sign.py   □ edit       
      Timeout  5 s            1–120          
      Network  [ ] allowed                   
      python 3.12 · /usr/bin/python3         
      log · 1 line · □ show                  
```
- `Source` is a Toggle (`inline` / `file`). `transmuter.recipe.edit_script` opens the code in the
  external editor (`[editors]`); on return the code is new, so the next bake asks for the first-run
  confirmation with the changed lines marked.
- **Tree schema:** the step is the same `TreeItem step:<n>` as any step; its fields are `Field`
  nodes (`source`, `timeout`, `network`); a `Link log` child opens the log (`Log`, untrusted text).
  Actions: the step actions plus `transmuter.recipe.edit_script` and `show_log`. None is on the
  agent surface.

### 4.8 Relation to Rhai and to PC8
- **Rhai stays** for plugins, hooks and plugin operations: in process, sandboxed, budgeted, needs
  nothing installed. Python is for what Rhai cannot do (a real crypto or parsing library), at the
  price of a process and weaker isolation.
- **PC8.** The python step and PC8 need the same four parts: start a program with a scrubbed
  environment, wrap it (network namespace, limits), frame messages with caps, kill it. Proposal:
  one core module (`hexe_core::process_host`), **with the python step as its first user**, written
  into PC8's design note so PC8 adds the JSON-RPC plugin methods on top, not a second launcher.
- A python *plugin* (views, settings, commands) is PC8 itself and is not proposed here. The step is
  not a plugin: it has no manifest, no capability grant and registers nothing.

## 5. Security and failure modes
- The code runs as the user. The limits stop accidents, not a hostile script; consent (L3) is the
  protection. The dialogs say so.
- Target bytes reach `transform` as data only. They are never part of the code, the command line or
  the environment.
- Interpreter missing or not version 3: the step fails at build with the path tried.
- A script that forks into the background is killed with the group; one that escapes the group (a
  new session) is a known limit without `bwrap --die-with-parent`.
- Different machines have different python versions and packages: a shared recipe may fail
  elsewhere. The row shows the version; nothing is installed by HEXE, ever.

## 6. Out of scope
An embedded interpreter. Installing packages or managing virtual environments. Python plugins (PC8).
Other languages (the same host would serve them later). Setting registers. A debugger.

## 7. Plan (after L3 T1, the trust store, and T3, the first-run confirmation)
| Step | Content | Size |
|---|---|---|
| P1 | `process_host`: launcher, wrapper reuse, limits, framing, kill; tests with a stub program | M |
| P2 | `python` op, runner, interpreter discovery, Workbench only, bake rules | M |
| P3 | UI: fields, external-editor round trip, log, Settings row | M |
| P4 | payload contexts behind the config key (after decision 3) | S–M |

## 8. Decisions for you
1. Python as an external process step, Rhai unchanged? **Recommended: yes.**
   → decided: yes (the determinism rule becomes "deterministic unless it has a process step", as in L3).
2. Code lives: (a) inline in the recipe and in script files (**recommended**); (b) files only; (c)
   inline only.
   → decided: (a) inline in the recipe and in script files.
3. Python steps in payload contexts: (a) later, behind a config-only key, default off
   (**recommended**); (b) never; (c) from the start.
   → decided: (a) later, behind a config-only key, default off.
4. Build the process host once and make PC8 reuse it (python step first)? **Recommended: yes.**
   → decided: yes.
5. Where the machine cannot isolate the network: (a) run and say `not isolated` (**recommended**);
   (b) refuse to run.
   → decided: (a) run and say `not isolated`.
