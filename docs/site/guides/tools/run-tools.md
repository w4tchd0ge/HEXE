---
title: Run an external tool
description: Run nmap, ffuf or subfinder from HEXE, review the exact command first and read the job's output and results.
sidebar:
  order: 10
---

You will run an external tool (nmap, ffuf or subfinder) on a target from inside HEXE, confirm the exact command before anything is sent, and read the job's output and parsed results in the Jobs list.

![The Jobs lens, tools view, in the example project. The job table is empty and says that external tools (nmap, ffuf, subfinder) are unavailable there and that in your own project n runs one after showing the exact command; the Output pane below says no job is selected.](../../assets/shots/tools-jobs-empty.svg)

## Before you start

- Open your own project, not the example project. The example project never leaves your machine, so it refuses to run external tools: the Jobs list opens empty and pressing <kbd>n</kbd> shows `External tools are unavailable in the example project`. See [Projects](/docs/guides/workspace/projects).
- Install the tool you want to run. HEXE runs the program found on your `PATH`. A tool that is not installed is marked in the form (its chip shows `✗` and the line `<tool> is not installed (not found on PATH)` with the install command for your system), and nothing runs.
- Set your scope so the target is in it. See [Set the scope](/docs/guides/proxy/scope).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>J</kbd> (or <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>j</kbd>). The Jobs lens opens on its `tools` view: the hosts on the left bar, the chosen host's jobs and scans, and the output beside them (in a narrow window, one of the two at a time).
2. Press <kbd>n</kbd>. The **Run a tool** form opens with three parts: the tool chips, **Target** and, for ffuf only, **Wordlist**.
3. With the chips focused, press <kbd>Left</kbd> or <kbd>Right</kbd> to pick the tool. The help line says what the target is for each one:

   | Tool | Target | What happens |
   |---|---|---|
   | nmap | A host, IP address or CIDR block | Scans the top 1000 ports with service versions. Its XML output is parsed and imported into the Map's services. |
   | ffuf | A URL with `FUZZ` where the words go, plus a wordlist | Its JSON output is parsed into discovered URLs. `FUZZ` in the scheme or the host is refused. |
   | subfinder | A domain | Passive lookups only, no traffic to the domain. The subdomains appear in the job's Results only; they are not added to the Map or to the scope. |

   Tools you added yourself appear as extra chips (see [Add your own tool or action](/docs/guides/tools/custom-tools)).
4. Press <kbd>Tab</kbd> to move to **Target** and type one target, without spaces, for example `192.0.2.10` or `http://app.example.com/FUZZ`. For ffuf, press <kbd>Tab</kbd> again and type the path of your wordlist.
5. Press <kbd>Enter</kbd>. Nothing runs yet: HEXE checks the target against your scope, then shows the confirmation **Run &lt;tool&gt;?** with the exact command, word-wrapped and never cut. Read it.
   - The last line says `In scope: <target>`. <kbd>Enter</kbd> runs it, <kbd>Esc</kbd> cancels.
   - If the target is out of scope, the line says `Not in scope: <target> · runs only if you confirm (recorded)`. **Cancel** is selected and no letter runs it: press <kbd>Tab</kbd> then <kbd>Enter</kbd> to override for this one run. The override is stored with the job and logged, and never remembered for the next run. **Add to scope** adds the host instead and runs nothing.
   - If the target matches an exclude rule, nothing is shown: the run is refused with `<target> is excluded from scope · will not run`.
   - If an argument sends the run somewhere other than the target (ffuf `-x`, `-H Host:`, a second `-u`, `-r`; nmap `-iL`, `--proxies`, `--resolve-all`; subfinder `-dL`), the confirmation names it on a line `Also points the run elsewhere: …` and asks as for an out-of-scope run.
   - A CIDR block shows how many addresses it covers. A block wider than 65,536 addresses is marked `! Wide range` and needs <kbd>Tab</kbd> then <kbd>Enter</kbd>.
   - If the window is too small to show the whole command, the dialog says `Terminal too small to review this command` and only <kbd>Esc</kbd> answers it. Enlarge the terminal and try again.
6. Confirm. A toast says `Job <n> queued` and the job appears under its host. **Running now** above the list shows everything that runs, on every host; click an entry to go to it.
7. Watch the **Output** pane. It shows the tool's live output, then the stored transcript once the job ends. ffuf's progress line updates in place. Control characters in the output are shown escaped. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> (or <kbd>Alt</kbd>+<kbd>z</kbd>) to switch between wrapped and cut lines.
8. A finished job shows its first results in the list, marked `new` or `known`. Press <kbd>Enter</kbd> on it to open **Results**: the parsed hosts, open ports, URLs, subdomains, TLS and SMB results and notes. <kbd>Esc</kbd> goes back to the jobs. See [Use tool results](/docs/guides/tools/tool-results).

While a job runs you can leave the Jobs lens. When it finishes, fails or is cancelled, a toast tells you from any lens, for example `ffuf: common paths done · 37 URLs`; several jobs ending together collapse into one summary.

To act on a job, select its row and press:

| Key | What it does |
|---|---|
| <kbd>Del</kbd> | Cancels a queued or running job. While it runs HEXE asks first: <kbd>Del</kbd> again or <kbd>y</kbd> confirms. Output so far is kept. |
| <kbd>r</kbd> | Runs the job again. The scope is checked again and the command shown again. Not offered for a job whose command carried a secret, because that command is not kept. |
| <kbd>c</kbd> | Copies the job's command, with secrets masked. |
| <kbd>s</kbd> | Shows the hosts the job found in the Map's services. |

## Result

The job is under its host with a status mark (`✓` done, `✗` failed, `■` cancelled, `!` needs a look) and its output and results are stored in the project. When you reopen the project, earlier jobs are still listed with their output and results; a job that was still queued or running when HEXE closed shows as `Interrupted`.

What HEXE did for you while the job ran:

- It ran the tool directly, without a shell, in its own process group and a private directory, with the proxy variables and every `HEXE_*` variable removed from its environment.
- It masked secrets in the stored command and scrubbed them from the output, results and errors: declared credentials and recognised patterns (`Authorization:` and `Cookie:` headers, `user:pass@`, `password=`, secret-named environment variables). An inline secret it does not recognise can be missed; store it as a credential instead.
- It kept to the limits in `[jobs]` (at most 4 jobs at once, 1 per host, a one-hour timeout by default). See [Add your own tool or action](/docs/guides/tools/custom-tools).
- Cancelling or quitting stops a job with SIGTERM, then SIGKILL after the grace time.

:::caution[Experimental]
HEXE's managed browser can appear as a strip above the Jobs table with a `[ Close ]` button. It is opened from the command palette (actions `browser.*`, no default key). This is not finished: browsing through it has not been verified on a display.
:::

## Next

- [Use tool results](/docs/guides/tools/tool-results)
- [Run an action on a service](/docs/guides/tools/service-actions)
- [Add your own tool or action](/docs/guides/tools/custom-tools)

<!-- covers: jobs.show, jobs.new, jobs.tool.nmap, jobs.tool.ffuf, jobs.tool.subfinder, jobs.presence, jobs.confirm_command, jobs.scope.excluded, jobs.scope.override, jobs.scope.retarget, jobs.scope.fuzz_host, jobs.small_terminal, jobs.table, jobs.output, jobs.live_progress, jobs.toggle_wrap, jobs.cancel, jobs.rerun, jobs.copy_command, jobs.toasts, jobs.persistence, jobs.isolation, jobs.redaction, jobs.browser_strip -->
