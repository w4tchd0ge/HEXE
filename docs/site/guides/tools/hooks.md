---
title: Hooks
description: Change requests HEXE sends and flag matching responses with rules in hooks.toml.
sidebar:
  order: 70
---

You will write a `hooks.toml` with rules that change requests HEXE sends and flag exchanges that match a pattern, load it, and turn single hooks on and off.

![The Hooks menu over Traffic in its empty state: "No hooks yet. Create hooks.toml in the project folder or next to config.toml · docs/CONFIG.md", with a Reload hooks row.](../../assets/shots/cfg-hooks.svg)

## What hooks are

A hook is a small, ordered rule written in TOML. There are two kinds:

- **pre-send** hooks change a request just before HEXE sends it: set a header, remove a header, or a regex replace.
- **post-receive** hooks look at each recorded exchange and raise a **flag** when a regex matches, or run a sandboxed script that decides.

Hooks are not plugins (see [Add an extension](/docs/guides/tools/extensions)) and they never change proxied traffic.

| Traffic | pre-send hooks change it | post-receive hooks see it |
|---|---|---|
| Recast casts, each followed redirect, group casts | yes | yes |
| Scanner sends (Quick Cast, insertion scans) | yes | yes |
| Proxied browser traffic | **no** | yes |
| Ritual attacks | **no** | yes |
| Apprentice sends | **never** | yes |

Recast keeps showing your request as you wrote it; its header rule says `hook <id> applied on cast`, and the attempt and the history row hold the bytes really sent. For the Scanner, the scope check sees the hooked request.

## Before you start

- A project of your own. The example project (`hexe --example`) reads no user hooks, so its Hooks menu always shows the empty state above.

## Steps

1. Create `hooks.toml` in one of two places:
   - next to `config.toml` (`~/.config/hexe/hooks.toml` on Linux): global, for every project;
   - in the project folder: for this engagement only.

   Both are read; the global file's hooks run first, then the project's, each seeing what the one before it made.

2. Add one `[[hook]]` table per rule:

   ```toml
   [[hook]]
   id = "test-header"             # letters, digits, _ - . ; unique in the file
   on = "pre-send"
   host = "app.example.com"       # optional: one host, or "*.example.com"
   tools = ["recast", "scanner"]  # optional: which traffic
   set_header = { name = "X-Test-Run", value = "test" }

   [[hook]]
   id = "no-xff"
   on = "pre-send"
   remove_header = "X-Forwarded-For"

   [[hook]]
   id = "v1-to-v2"
   on = "pre-send"
   replace = { pattern = "(?i)/v1/", with = "/v2/", fix_length = false }

   [[hook]]
   id = "stack-trace"
   on = "post-receive"
   match = "(?i)traceback|stack trace"
   in = "response"
   finding = { title = "Stack trace in response", severity = "low" }
   ```

3. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>, type `Reload hooks` and press <kbd>Enter</kbd>. HEXE shows `Reloading hooks…`, then `Hooks reloaded`. Hooks are not reloaded when you save the file: run **Reload hooks** after each edit.
4. Open the Hooks menu: **Hooks…** in the palette, or the `hooks…` row in the Space menu's App group. It lists every loaded hook in run order under a header per file, as `id · pre-send|post-receive · host · summary` with a check mark.
5. To turn a hook off or on, select its row and press <kbd>Enter</kbd> (or click it). It applies at once, and HEXE rewrites only that hook's `enabled` value in its file. The toast says `Hook <id> on` or `off` (`· this session only` if the file cannot be written). The last row, **Reload hooks**, re-reads both files.

Neither **Hooks…** nor **Reload hooks** has a default key; bind one in [Rebind a key](/docs/guides/workspace/keymap) if you use them often.

## The keys of a hook

| Key | For | Meaning |
|---|---|---|
| `id` | all | Required, unique in its file. |
| `on` | all | `"pre-send"` or `"post-receive"`. |
| `enabled` | all | `true` (default) or `false`. |
| `host` | all | Limits the hook to one host, or `*.example.com` for its subdomains (not `example.com` itself). It is the host HEXE connects to, never the `Host` header. |
| `tools` | all | Which traffic, by source: `proxy`, `recast`, `ritual`, `scanner`, `apprentice`, `extension`. Default: all. |
| `set_header` | pre-send | `{ name, value }`: sets the first header of that name, added when absent. |
| `remove_header` | pre-send | Removes every header of that name. |
| `replace` | pre-send | `{ pattern, with, fix_length }`: a regex over the whole request; `$1`, `${name}` and `$$` work in `with`. `Content-Length` changes only with `fix_length = true`. |
| `match`, `in` | post-receive | A regex, searched in the first 1 MiB of the `"response"` (default) or `"request"`. |
| `finding` | post-receive | `{ title, severity }` for the flag; severity `none`, `info`, `low`, `medium`, `high` or `critical`. Without it the flag is `Hook <id> matched`, severity info. |
| `script` | post-receive | A Rhai script that decides instead of `match` (below). |

A pre-send hook has exactly one of `set_header`, `remove_header` and `replace`. Unknown keys are refused.

**Header safety.** A header name or value with a line break is refused when the file loads. A `{{name}}` user variable in a `set_header` value is filled in only for a hook with a `host` filter, so a value from your variables never goes to a host you did not name; a hook without `host` that uses one is refused at load. A filled-in value that would contain a line break skips the hook for that request.

## Flags

A post-receive hook never writes a finding by itself. Each match raises a flag on the recorded row:

- a line in the **Activity** log of the Extensions tool, with the hook id and row number;
- a toast, `Hook <id> · #<row> · <title>`;
- a muted `flags N` count (on Extensions, and in the Hooks menu title) until you have seen them.

Turning a flag into a finding is a separate step you take yourself.

## Script hooks

A post-receive hook can name a Rhai script instead of a `match`:

```toml
[[hook]]
id = "debug-page"
on = "post-receive"
script = "flag-debug.rhai"
```

The script lives in a `scripts/` folder next to that `hooks.toml` (for the global file, `~/.config/hexe/scripts/`) and defines `fn post_receive(ex)`, returning nothing, a finding, or a list of findings:

```rust
fn post_receive(ex) {
    if ex.response == () { return []; }
    let at = find_bytes(ex.response.raw, "DEBUG=true");
    if at < 0 { return []; }
    [finding("Debug mode on at " + ex.url, "medium", "response", at, at + 10)]
}
```

- **Sandboxed:** no file, network, process, environment or module access, with an operation, time and size budget per call. Scripts run one after another on a background thread, never on the path that records traffic.
- **In scope only:** without a `host` filter, a script sees only exchanges whose host is in the project scope (an empty scope has nothing in it).
- **Faults:** an error, a budget overrun or a panic is reported under the hook's row (`! N faults · why`) and that exchange is skipped. After 3 faults the script stops for the session (`! stopped · choose "Reload hooks" below to retry`). When a burst of traffic fills the queue, the menu says `N exchanges skipped this session · script hooks were busy`.

:::caution[Experimental]
This is not finished. What works today: scripts on post-receive hooks. A `script` on a pre-send hook is refused at load; pre-send hooks only use `set_header`, `remove_header` and `replace`.
:::

## When a file does not load

A file with one bad hook loads **none** of its hooks, so you never run half a chain. The Hooks menu names the file (`! global hooks.toml did not load`, `none of its hooks run until it is fixed`) and every bad hook with its line, and a reload toast says `<origin> hooks.toml failed · <why>`. HEXE never rewrites a file that did not load: fix it and run **Reload hooks**.

Limits: a hooks file is at most 256 KiB and 256 hooks; a regex at most 4 KiB; a header value or replacement at most 8 KiB; a finding title at most 200 characters; a `replace` may grow a request by at most 1 MiB, or it is skipped and reported. A script file is at most 64 KiB.

## Result

The Hooks menu lists your hooks with their state, Recast marks a cast a pre-send hook changed, and matching exchanges show up as flags.

## Next

- [Add an extension](/docs/guides/tools/extensions)
- [Cast a request in Recast](/docs/guides/requests/recast)
- [Every configuration key](/docs/reference/config)

<!-- covers: hooks.* -->
