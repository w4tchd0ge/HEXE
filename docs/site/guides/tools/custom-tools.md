---
title: Add your own tool or action
description: Register an external tool or a service action in config.toml, without code, and set how many jobs run at once.
sidebar:
  order: 28
---

You will add an external tool of your own to the Run a tool form and a service action of your own to the Run ▸ menu, both in `config.toml`, and set the limits every job runs under.

![Settings, Tools section, which is read-only: it says "No custom tools" and "Add a [tools.<id>] table to config.toml".](../../assets/shots/tools-settings-tools.svg)

## Before you start

- Know where your `config.toml` is. See [Config files](/docs/guides/workspace/config-files).
- The program you want to run, installed on your `PATH` (or give its full path).

## Steps

1. Open `config.toml` in an editor and add a `[tools.<id>]` table. This one runs `curl` to fetch a target's response headers:

   ```toml
   [tools.headers]
   name = "headers"                 # shown on the chip (default: the id)
   binary = "curl"                  # executable name or path
   args = ["-sI", "{target}"]       # must contain {target} or {host}
   output = "lines"                 # "lines", "jsonl" or "none"
   finding = "note"                 # "host", "url" or "note"
   ```

   | Key | Meaning |
   |---|---|
   | `binary` | The program. Required. |
   | `args` | The arguments. Each element is exactly one argument, so a target can never add arguments or shell syntax. `{target}` is what you type in the form, `{host}` its host. |
   | `output` | `lines`: one entry per non-empty line. `jsonl`: one JSON object per line, the entry taken from `field`. `none`: output is shown, never parsed. |
   | `field` | For `jsonl`: the JSON field that holds the entry. Without it HEXE tries `url`, `host`, `name`, `domain`, `ip`, `input`. |
   | `finding` | What each entry becomes in the job's Results: a host, a URL or a note. |
   | `install_hint` | The line shown when the program is not found. |
   | `version_args` | How to ask the program for its version (default `["--version"]`). |

2. To add a service action, add an `[[actions]]` table. This one fingerprints HTTP services:

   ```toml
   [[actions]]
   id = "web.whatweb"
   label = "whatweb: fingerprint"
   tool = "whatweb"
   class = "passive"                # passive | active | intrusive
   match = { service = ["http*", "ssl/http*"] }
   args = ["--color=never", "{scheme}://{host}:{port}/"]
   output = "lines"
   ```

   `match` picks the services the action is offered for (`service` name patterns, `port`, `proto`, `tls`, or `any = true`). The placeholders are `{host}` `{ip}` `{port}` `{scheme}` `{origin}` `{wordlist}` `{output_file}` `{creds.user}` `{creds.domain}` `{creds.file}`. Set `wordlist` to the name of a wordlist (see [Run an action on a service](/docs/guides/tools/service-actions)) and `cred_kinds` for an action that needs a stored credential. Values are checked before they are put in; a bad value disables the action with the reason.
3. Optional: set the limits for every job in `[jobs]`. They are read at startup, and Settings › **Jobs** shows them:

   ```toml
   [jobs]
   max_concurrent = 4               # jobs running at once
   per_host_concurrent = 1          # jobs at once against one host
   per_host_min_interval_ms = 0     # pause between jobs on one host
   timeout_secs = 3600              # a job is stopped after this
   kill_grace_ms = 3000             # SIGTERM, then SIGKILL after this
   scrollback_lines = 5000          # output lines kept live
   # temp_dir = "/path/to/tmp"      # where private job folders go
   ```

   ![Settings, Jobs section: Max concurrent 4, Per host 1, Min interval per host 0 ms, Timeout 3600 s, Kill grace 3000 ms, Scrollback 5000 lines, Temp dir unset, with the help line "Jobs running at once, over all hosts".](../../assets/shots/tools-settings-jobs.svg)

4. Restart HEXE.

## Result

Your tool is an extra chip in the **Run a tool** form (Jobs lens, <kbd>n</kbd>), and Settings › **Tools** lists it. Every run of a tool of your own shows the exact command for confirmation, because HEXE has never reviewed its arguments. Your action appears in **Run ▸** for the services it matches, and Settings › **Actions** (read-only) shows your actions beside the count of built-in ones. An `intrusive` action always asks, with **Cancel** as the default.

External tools are configured here, in `config.toml`, where you read and vet the command line. A **plugin cannot declare an external binary or its process arguments**: plugin tools (plugin API 1.8) are isolated pure-data Rhai computation, so a plugin can never route process execution through a consent dialog. Their declared `ToolDecl.args` are validated data passed explicitly to `tool_run`, not command-line arguments. PC10 is engine-only: an explicit engine caller uses `PluginToolRequest` and `PluginToolJob::start`; no Jobs-tab row or Action exists yet. See [Add an extension](/docs/guides/tools/extensions).

## Next

- [Run an external tool](/docs/guides/tools/run-tools)
- [Run an action on a service](/docs/guides/tools/service-actions)
- [Configuration reference](/docs/reference/config)

<!-- covers: jobs.tool.custom, services.action.custom, jobs.limits -->
