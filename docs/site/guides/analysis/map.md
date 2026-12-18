---
title: Explore the Map
description: Browse hosts, services, paths and parameters, and pivot from any of them to the requests and tools behind it.
sidebar:
  order: 60
---

You will walk the Map from a host down to a service, a path and the request behind it, and use the pivot menu to jump from anything you select to what is related.

![The Map lens: the surface tree on the left lists 127.0.0.1, its http service and the demo shop's paths with request counts; the card on the right shows the host's Facts, its service, a Next row and one import.](../../assets/shots/an-map-1.svg)

The Map is HEXE's picture of the target, built from everything the project knows: history, tool imports, findings and credentials. The tree shows the surface (host › service › path); the card beside it shows what is known about the selected node and what to do next. The same data forms an entity graph: requests, hosts, services, endpoints, parameter names, values, cookies, JWTs, credentials, findings, insertion points and sessions, linked to each other. HEXE builds it when the project opens and keeps it current as traffic arrives.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>m</kbd> to open the Map (or <kbd>m</kbd> in the <kbd>Space</kbd> menu). The `surface` view opens with the host selected and its card on the right.
2. Press <kbd>j</kbd> (or <kbd>↓</kbd>) to move to the service row, and <kbd>Enter</kbd> to show its card. The card changes to the service: its Facts, its cookies, the URLs tools found, and Next.

   ![The Map with the http service row selected; its card shows Facts, the cookies sid and prefs each in 16 requests, URLs 1 found, and a Next row for the 20 requests in Traffic.](../../assets/shots/an-map-2.svg)
   *Service: the cookies the demo shop sets and how often they were sent.*

3. Move to `/search` and press <kbd>Enter</kbd>. The card shows the endpoint: the requests sent to it, its parameters with the values seen, its cookies (masked: click to reveal) and a preview of the selected request.

   ![The card of GET /search: Requests 3 with #6 selected, Params q, sort and page with their values, Cookies masked, Next rows to reveal insertion points or send to Recast, and a brief preview of request 6.](../../assets/shots/an-map-3.svg)
   *Endpoint: three requests, three parameters, and the request selected in the card.*

4. Select a row of the `Requests` section and press <kbd>Enter</kbd>. The exchange opens full width. <kbd>Esc</kbd> goes back to the card.

   ![Request 6, GET /search?q=hexe&sort=name&page=1, opened from the Map with its request and response side by side; the status line offers Esc back.](../../assets/shots/an-map-4.svg)
   *The request behind the path, one Enter away.*

<video src="/docs/clips/map-pivot.webm" aria-label="The Map opens with Ctrl+G m; the selection moves down and right through the host, its service and a path; v peeks at the card; t shows the request behind it in Traffic, filtered to that host and port." autoplay loop muted playsinline></video>

5. Press <kbd>t</kbd> on any tree row or card to show that node's requests in Traffic instead (<kbd>w</kbd> in the <kbd>Space</kbd> menu).

## Read the tree

Each row shows the request count, a status mix bar and the methods used. A path sent with several methods (`42  GET PUT DELETE`) opens with <kbd>→</kbd> into one row per method. A path that a tool found but nobody has requested yet is dim and marked `unseen`, with the tool that found it (`/backup  unseen · ffuf import 200` in the example project).

| Key | Action |
|---|---|
| <kbd>→</kbd> / <kbd>l</kbd>, <kbd>←</kbd> / <kbd>h</kbd> | Expand, collapse (or click the arrow, or double-click) |
| <kbd>*</kbd> | Expand everything below |
| <kbd>Enter</kbd> | Show the row's card |
| <kbd>v</kbd> | Below 100 columns, peek at the card; from 100 columns, move focus to it |
| <kbd>t</kbd> | Show the node's requests in Traffic |
| <kbd>/</kbd> | Filter the tree by text |
| <kbd>x</kbd> | Clear the filters |
| <kbd>a</kbd>, <kbd>e</kbd>, <kbd>u</kbd> | Include the node (and what is below it) in scope, exclude it, undo |
| <kbd>.</kbd> | Pivot |

The chips at the top toggle `in scope` only, hiding paths that answered 404 (`hide:404`), and hiding static files. The tree shows up to 50,000 rows and a folder's first 2,000 children; `updating…` appears while a large rebuild runs. New rows carry `+` and an `N new ↓` badge as traffic arrives, without moving your selection.

The Map lens has three views: `surface`, `scope` and `creds`. Switch with a click on the view name or <kbd>Alt</kbd>+<kbd>V</kbd>.

## Read the card

A card has the sections that apply to its node: Facts, Services, URLs, Requests, Params, Cookies, Findings, Credentials, Jobs, Imports and Next.

- **Facts**: when the node was seen, which tools reported it (`Sources proxy · ffuf import`), which scope rule covers it, its tags and note (see [Tags and notes](/docs/guides/analysis/tags-and-notes)).
- **Drill in**: <kbd>Enter</kbd> on a parameter, cookie, JWT, credential or session row opens that node's card. A breadcrumb trail shows the way back: <kbd>Esc</kbd> goes back one node, then to the tree. `map.back` and `map.forward` (command palette) and a click on a crumb move along the trail.
- **Masked values**: cookie values and other secrets show as `•••`. Click one, or run `Reveal a masked value on the Map card`, to see it.
- **Next**: suggested actions for this node, such as `these 20 requests in Traffic`, `insertion points on #6 · in Recast`, `recast #6`. <kbd>Enter</kbd> runs one, with the usual confirms. On a service, <kbd>r</kbd> opens `Run ▸`.

## Pivot

Select anything (a request, host, service, endpoint, parameter, value, cookie, JWT, credential, finding, insertion point or session) and press <kbd>.</kbd> (`Pivot (next actions)`; also <kbd>.</kbd> in the <kbd>Space</kbd> menu). The pivots are also the first section of every context menu.

![The pivot menu for /search: a Related row leads to the 3 requests under /search; below it scope actions, Run, Send to Recast, Send to Ritual, Create finding from this, Add as evidence, Show these requests in Traffic, Copy URL, and Tags and Note.](../../assets/shots/an-map-pivot.svg)

A pivot row does one of four things:

- narrows Traffic to the related requests (with their count), or shows a request or finding;
- moves to a related node (a host, service, parameter);
- hands a request to a tool (Recast, Ritual, Scry, Transmuter, insertion points), without sending it;
- runs the right next tool for the node, for example `run ffuf: common paths` on a host, through the normal scope and command confirms (see [Run tools](/docs/guides/tools/run-tools)).

Plugins can add their own pivot rows. You can also pivot on bytes: select a parameter, cookie or value inside a message and press <kbd>.</kbd>; the selection becomes a node. The pivot menu can show `loading` for a few seconds on a large project.

## Scope from the Map

<kbd>a</kbd> includes the selected node in scope, <kbd>e</kbd> excludes it, <kbd>u</kbd> undoes (50 steps, this session only). `Remove from scope…` is in the menu only and asks first. With no include rule enabled, everything not excluded counts as in scope, and the views say so; the first include asks once.

The `scope` view lists the rules: <kbd>a</kbd> adds an include, <kbd>e</kbd> an exclude, <kbd>F2</kbd> or <kbd>Enter</kbd> edits, <kbd>Space</kbd> turns a rule on or off, <kbd>Delete</kbd> removes it. Import and export rules from the command palette. See [Scope](/docs/guides/proxy/scope).

## Result

You moved from the host to the request behind one of its paths, and you know how to jump from any node to its requests, its related nodes or the next tool.

## Next

- [Tags and notes](/docs/guides/analysis/tags-and-notes): mark what you want to come back to.
- [Credentials](/docs/guides/analysis/credentials): the third view of the Map.

<!-- covers: map.* -->
