---
title: Define the scope
description: Write the include and exclude rules that say which hosts you may test, and learn what the scope changes.
sidebar:
  order: 100
---

You will tell HEXE which targets you are allowed to test, with include and exclude rules, so that filters, the map and the tools that send requests can tell in-scope from out-of-scope.

![The Map lens in its scope view: "Scope · 2 include · 0 exclude", the buttons Include, Exclude, Edit, Remove, Import and Export, the include rules "http 127.0.0.1 port 9000" and "*.shop.example", both ticked, and an empty Exclude list.](../../assets/shots/proxy-scope-added.svg)

## Before you start

- The hosts you have written permission to test.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>m</kbd> to open the Map. Press <kbd>Alt</kbd>+<kbd>V</kbd> and choose `scope`. The view lists the include rules, then the exclude rules, and where the scope is saved.

   ![The scope view of the example project before any change: one include rule "http 127.0.0.1 port 9000" and no exclude rule.](../../assets/shots/proxy-scope.svg)

   *The example project starts with the demo shop as its only include rule.*
2. Press <kbd>a</kbd> (or click **+ Include**) to add an include rule. Fill the fields; <kbd>Tab</kbd> moves to the next one.

   | Field | Accepts |
   |---|---|
   | Protocol | `any`, `http` or `https`; <kbd>←</kbd> / <kbd>→</kbd> or <kbd>Space</kbd> changes it. |
   | Host | Required for an include rule (`*` means any host): a name, `*.domain`, an IP address, a CIDR range (IPv4 or IPv6), or `re:<regex>`. |
   | Port | Empty for any, or `443`, `80,443`, `8000-8100`. |
   | Path | Empty for any, or a prefix such as `/api`, or `re:<regex>`. |
   | Comment | Free text. |

   ![The "Add include rule" form over the scope view: Protocol "any", Host "*.shop.example", empty Port, Path and Comment, the help line "Required · name, *.domain, IP, CIDR, re:regex" and the buttons Save and Cancel.](../../assets/shots/proxy-scope-add.svg)

   *An include rule for every subdomain of shop.example.*
3. Press <kbd>Enter</kbd> to save the rule. The scope is saved to the project's `scope.toml` at once.
4. Press <kbd>e</kbd> (**+ Exclude**) to add an exclude rule, for parts you must not touch, such as a logout path. Its host may stay empty, meaning any host. An exclude rule always wins over an include rule.
5. Manage the rules: <kbd>F2</kbd>, <kbd>Enter</kbd> or a double click edits the selected rule; <kbd>Space</kbd> (or a click on its check mark) turns it off and on without removing it; <kbd>Delete</kbd> removes it after the question `Remove scope rule?` (**Cancel** is the default; <kbd>Delete</kbd> again or <kbd>y</kbd> removes); <kbd>u</kbd> undoes the last scope change (up to 50 steps, this session).
6. Faster from the Map's tree: select a host or path and press <kbd>a</kbd> to include it (and what is below it) or <kbd>e</kbd> to exclude it. The context menu also has **Add host to scope**, **Exclude host from scope** and **Remove from scope…**. Your first include asks `Start the target scope?` (`Only <x> will be in scope`).
7. To reuse a scope, run **Export scope rules** or **Import scope rules** from the palette and type a path (`~` is your home). Export writes TOML, or scope JSON when the name ends in `.json` (comments are left out of JSON); it never replaces an existing file. Import reads either format, up to 1 MiB and 10 000 rules, of which at most 128 may use a regex.

## Result

The rules are in effect at once and saved with the project. Matching is literal: no DNS lookup is made, so a host name that resolves to an in-scope IP address is not in scope, and the other way round.

What the scope changes:

| Where | Effect |
|---|---|
| Traffic | The `scope` chip shows only in-scope requests, and follows rule changes at once. |
| Map | The `in scope` filter follows the rules. |
| Recast and quick scans | A request to an out-of-scope host asks first: `<host> is out of scope`, with **[ Send once ]**, **[ Turn enforcement off ]** (<kbd>t</kbd>) and **[ Cancel ]**, the default for <kbd>Enter</kbd> and <kbd>Esc</kbd>. An excluded host is not scanned (`Not scanned · <host> is excluded from the scope`). |
| External tools | An excluded host is never targeted; with no include rule, a launch still asks. |
| WebSocket intercept | Only connections opened to in-scope hosts are held. |

With no include rule switched on, everything not excluded counts as in scope for the `scope` chip, the map and intercept (`No rules · all in scope`). Scanner checks, the Apprentice and tool launches read it strictly: they need an include rule.

To stop the out-of-scope question, choose **[ Turn enforcement off ]** or untick it in Settings › Scope (`[scope] manual_enforcement`, on by default). Then nothing asks, and a muted `scope not enforced` marker shows on the Recast bar and the status line. If the setting cannot be saved, the message `Scope enforcement is off this session only · not saved` says so.

What the scope does not change: the proxy records every host, in scope or not, and intercept holds out-of-scope HTTP requests too.

The file `scope.toml` holds `[[include]]` and `[[exclude]]` tables with `host`, `port`, `path`, `protocol`, `comment` and `enabled`. Edit it only while HEXE is not running; a file HEXE cannot read is moved to `scope.toml.bad` with a warning.

## Next

- [Filter and search traffic](/docs/guides/proxy/filter-and-search)
- [Hold and edit a request](/docs/guides/proxy/intercept)
- [Resend a request with Recast](/docs/guides/requests/recast)

<!-- covers: scope.* -->
