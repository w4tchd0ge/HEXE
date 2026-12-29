---
title: Glossary
description: Every product and component name used in HEXE, Coven and Familiar, in one sentence each.
sidebar:
  order: 90
---

You will find every name the HEXE documentation and the HEXE screen use, defined in one sentence, in alphabetical order. The guides use the same words.

**Apprentice**: HEXE's built-in assistant, a local server that language-model clients connect to, which reads your project and sends requests (inside scope only) when you start it at Tier 2; it is also a lens.

**attempt**: one cast of a Recast request, kept with its response in the numbered strip at the top of Recast so you can step back to it.

**bench**: the list of work in progress (Recast tabs, Ritual attacks and Scanner tasks) shown on the rail and in the navigation menu.

**brief, raw and hex**: the three ways to show a message in the lens shell: brief folds headers that rarely matter into one line, raw shows every byte as text, hex shows the bytes as hexadecimal.

**Canary**: a tool that mints unique marker tokens and finds every stored request or response that carries one, in any of several encodings; it is a view of the Signals lens.

**cast**: to send a request from Recast (<kbd>Ctrl</kbd>+<kbd>Space</kbd>); a saved **Cast** is a reusable set of test values that Quick Cast runs at a selection.

**Cast Settings**: the pane under Recast's response that describes the selected bytes, the request's parts and the options used when it is cast.

**command palette**: the searchable list of every HEXE action with its keys, opened with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> or <kbd>Ctrl</kbd>+<kbd>P</kbd>.

**context line**: the top row of the lens shell, naming the lens, its view, the filter, the quick filters and the row count.

**Coven**: a separate, self-hosted server (`hexe-coven`, with the `covenctl` client) that keeps a team's projects in sync; HEXE 0.3.0 has no Coven client yet.

**Credentials**: the project's store of logins and secrets, shown in the Map lens as the `creds` view.

**example project**: a throwaway project, opened with `hexe --example`, in which a demo shop runs on your machine and 20 recorded requests are ready to explore, with nothing leaving the machine.

**exchange**: one request together with its response.

**Extensions**: the tool that loads, enables and unloads plugins written as Rhai scripts.

**Familiar**: a separate agent runtime meant to run on an isolated host and work for HEXE over a single channel; HEXE 0.3.0 cannot connect to it yet.

**Findings**: the lens where you record what you found, each finding with its evidence, made from any request with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd>.

**first-run walkthrough**: the four steps shown at the first start (Authorized use, Trust the CA, Proxy settings, Check) that explain how to trust HEXE's certificate and point a browser at its proxy.

**flow**: one row of recorded traffic, an exchange as the Traffic list counts it (`19 of 20 flows`).

**Held**: the lens that holds requests and responses stopped by intercept until you forward, edit or drop them.

**help overlay**: the list of every key that works where you are, generated from your keymap and opened with <kbd>?</kbd> or <kbd>F1</kbd>.

**HEXE**: the HTTP EXploitation Engine, a terminal workbench for testing web applications you are authorized to test, run as the `hexe` command.

**hexe-oracle**: a server you host yourself that collects out-of-band interactions for Oracle.

**hooks**: rules in `hooks.toml` files that change requests and responses as they pass through HEXE.

**insertion point**: a place in a request where a test value can go, such as a parameter value, a header or a cookie, shown with <kbd>F9</kbd> and named like `param.value q`.

**intercept**: the proxy setting that stops each request or response in Held until you act on it, switched with <kbd>Ctrl</kbd>+<kbd>T</kbd>.

**issue**: something the Scanner reported, with a severity, a confidence and the bytes that are its evidence.

**Jobs**: the lens for running work: external tools such as nmap and ffuf (view `tools`) and Scanner tasks and issues (view `scans`).

**lead**: one of the three flaws the tutorial asks you to find in the demo shop; the tutorial counts them as `leads found`.

**lens**: a way of looking at your work in the lens shell: Traffic, Held, Map, Findings, Signals, Jobs or Apprentice.

**lens shell**: HEXE's default screen layout, with the context line on top, the status bar at the bottom, frameless panes and, on wide terminals, the rail.

**Logger**: every request sent by any HEXE tool in one table, shown as the `all` view of Traffic.

**Map**: the lens that lists every host, service and path HEXE has seen or a tool has found, with scope and credentials as further views.

**mode menu**: the menu of modes (insertion points, mark rows, resize panes, intercept), opened with <kbd>F8</kbd>.

**navigation menu**: the **Go to** menu opened with <kbd>Ctrl</kbd>+<kbd>G</kbd>, with one letter per lens, tool and tutorial entry.

**Oracle**: HEXE's client for out-of-band testing, which gives you payload addresses and shows the DNS, HTTP and SMTP interactions they cause; it is a view of the Signals lens and is off until you configure a server.

**peek**: a look at the selected request or card without leaving the list, with <kbd>v</kbd>.

**practice tasks**: ten unguided tasks in the example project that tick themselves off when you do them, opened from the navigation menu.

**project**: a folder that holds one engagement's traffic, scope, Recast tabs, findings and notes; HEXE works in exactly one project at a time.

**proxy**: HEXE's intercepting proxy, which your browser uses (by default at `127.0.0.1:8080`) so that HEXE records and can stop its traffic.

**Quick Cast**: a menu that runs a saved Cast or a matching check at the selected bytes or insertion point of a request.

**rail**: the left panel of the lens shell on terminals at least 100 columns wide: the view's name, then the view's own page or the places, with the project, the lenses and their counts, the bench, the Apprentice and the proxy.

**Recast**: the tool where you change a request by hand and send it again, as often as you like, with every attempt kept.

**recipe**: an ordered list of Transmuter operations that you build once and apply to any value.

**Ritual**: the tool that sends a request many times with test values placed at marked positions and lists every result.

**Scanner**: HEXE's checker: passive checks read recorded traffic without sending anything, active checks send test requests at insertion points; it is the `scans` view of the Jobs lens.

**Scope**: the include and exclude rules that say which hosts, ports and paths you may test; HEXE keeps its tools inside them.

**Scry**: the compare tool: it shows the differences between two requests or responses, by words or by bytes. The **Scry overlay** compares a response you marked as A with another one without leaving the tool you are in.

**Settings**: the tool that edits HEXE's configuration, with sections such as Proxy, Display, Keymap and Tutorial.

**Signals**: the lens for signals from outside your requests: Oracle interactions and Canary hits.

**Space menu**: the menu of every verb for the current selection, in the columns Go, Act on, Find and App, opened with <kbd>Space</kbd> in a list or <kbd>Alt</kbd>+<kbd>;</kbd> anywhere.

**startup prompt**: the **Open a project** box shown when you start `hexe` without options, to pick, create or skip a project.

**status bar**: the bottom row, showing where you are, the proxy state and the keys that work now.

**temporary project**: a project that is deleted when you quit unless you save it under a name.

**tip and tour**: a one-line tip or a one-card introduction that HEXE shows the first time a moment or a screen comes, unless you turn them off.

**Traffic**: the lens that lists recorded requests, with the views `proxy` (what the proxy saw), `all` (the Logger) and `sockets` (WebSocket messages).

**Transmuter**: the tool that encodes, decodes, hashes and otherwise transforms bytes, step by step or as a recipe.

**tutorial**: HEXE's built-in, eight-chapter guided tour, run in the example project, in which you find three flaws in the demo shop.

<!-- covers: projects.model, example.cli -->
